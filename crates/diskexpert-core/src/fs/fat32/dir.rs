use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::fat32::fat::Fat32Table;
use crate::fs::fat32::layout::Fat32Boot;
use std::collections::HashMap;

pub const ATTR_VOLUME_ID: u8 = 0x08;
pub const ATTR_DIRECTORY: u8 = 0x10;
pub const ATTR_LFN: u8 = 0x0F;

#[derive(Debug, Clone)]
pub struct Fat32Node {
    pub id: usize,
    pub is_root: bool,
    pub is_dir: bool,
    pub parent_id: Option<usize>,
    /// Offset of the 8.3 directory entry inside the parent directory's byte stream
    pub entry_offset_in_parent: usize,
    pub name: String,
    pub first_cluster: u32,
    pub clusters: Vec<u32>,
    pub children: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct Fat32Tree {
    pub nodes: Vec<Fat32Node>,
    pub root_id: usize,
    pub label: Option<String>,
    pub cluster_owner: HashMap<u32, usize>,
}

pub fn read_cluster_stream(
    dev: &mut dyn BlockDevice,
    boot: &Fat32Boot,
    clusters: &[u32],
) -> Result<Vec<u8>> {
    let bpc = boot.bytes_per_cluster() as usize;
    let mut out = Vec::with_capacity(clusters.len() * bpc);
    for &c in clusters {
        let chunk = dev.read_vec_at(boot.cluster_byte_offset(c), bpc)?;
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

pub fn write_entry_cluster_field(
    dev: &mut dyn BlockDevice,
    boot: &Fat32Boot,
    dir_clusters: &[u32],
    entry_offset: usize,
    new_first_cluster: u32,
) -> Result<()> {
    let bpc = boot.bytes_per_cluster() as usize;
    let ci = entry_offset / bpc;
    let off_in_c = entry_offset % bpc;
    let cluster = *dir_clusters.get(ci).ok_or_else(|| {
        DiskExpertError::FsCorrupted("FAT32 directory entry offset out of bounds".into())
    })?;
    let base = boot.cluster_byte_offset(cluster) + off_in_c as u64;
    let hi = ((new_first_cluster >> 16) as u16).to_le_bytes();
    let lo = ((new_first_cluster & 0xFFFF) as u16).to_le_bytes();
    // DIR_FstClusHI at +20..+22, DIR_FstClusLO at +26..+28
    dev.write_all_at(base + 20, &hi)?;
    dev.write_all_at(base + 26, &lo)?;
    Ok(())
}

pub fn read_entry_cluster_field(entry: &[u8]) -> u32 {
    let hi = u16::from_le_bytes([entry[20], entry[21]]) as u32;
    let lo = u16::from_le_bytes([entry[26], entry[27]]) as u32;
    (hi << 16) | lo
}

pub fn scan_fat32_tree(
    dev: &mut dyn BlockDevice,
    boot: &Fat32Boot,
    fat: &Fat32Table,
) -> Result<Fat32Tree> {
    let max_c = boot.cluster_count() + 2;
    let root_clusters = fat.read_chain(boot.root_cluster, max_c)?;

    let mut nodes = vec![Fat32Node {
        id: 0,
        is_root: true,
        is_dir: true,
        parent_id: None,
        entry_offset_in_parent: 0,
        name: "/".to_string(),
        first_cluster: boot.root_cluster,
        clusters: root_clusters.clone(),
        children: Vec::new(),
    }];
    let mut cluster_owner: HashMap<u32, usize> = HashMap::new();
    for &c in &root_clusters {
        cluster_owner.insert(c, 0);
    }

    let mut label: Option<String> = None;
    let mut queue = vec![0usize];
    let mut qi = 0usize;

    while qi < queue.len() {
        let dir_id = queue[qi];
        qi += 1;
        let dir_clusters = nodes[dir_id].clusters.clone();
        let data = read_cluster_stream(dev, boot, &dir_clusters)?;

        let mut off = 0usize;
        while off + 32 <= data.len() {
            let entry = &data[off..off + 32];
            let first = entry[0];
            if first == 0x00 {
                break;
            }
            if first == 0xE5 {
                off += 32;
                continue;
            }
            let attr = entry[11];
            if attr == ATTR_LFN {
                off += 32;
                continue;
            }
            if (attr & ATTR_VOLUME_ID) != 0 {
                if dir_id == 0 {
                    let lbl = String::from_utf8_lossy(&entry[0..11]).trim().to_string();
                    if !lbl.is_empty() {
                        label = Some(lbl);
                    }
                }
                off += 32;
                continue;
            }
            let name_bytes = &entry[0..11];
            if name_bytes == b".          " || name_bytes == b"..         " {
                off += 32;
                continue;
            }

            let is_dir = (attr & ATTR_DIRECTORY) != 0;
            let first_c = read_entry_cluster_field(entry);
            let clusters = if first_c >= 2 {
                fat.read_chain(first_c, max_c)?
            } else {
                Vec::new()
            };
            let name = String::from_utf8_lossy(name_bytes).trim().to_string();

            let nid = nodes.len();
            nodes.push(Fat32Node {
                id: nid,
                is_root: false,
                is_dir,
                parent_id: Some(dir_id),
                entry_offset_in_parent: off,
                name,
                first_cluster: first_c,
                clusters: clusters.clone(),
                children: Vec::new(),
            });
            nodes[dir_id].children.push(nid);

            for &c in &clusters {
                if let Some(prev) = cluster_owner.insert(c, nid) {
                    if prev != nid {
                        return Err(DiskExpertError::FsCorrupted(format!(
                            "Cross-linked FAT32 cluster {} between nodes {} and {}",
                            c, prev, nid
                        )));
                    }
                }
            }

            if is_dir && !clusters.is_empty() {
                queue.push(nid);
            }
            off += 32;
        }
    }

    Ok(Fat32Tree {
        nodes,
        root_id: 0,
        label,
        cluster_owner,
    })
}

/// Relink a FAT32 node after its `first_cluster` changes:
/// - Updates parent's 8.3 entry (or `boot.root_cluster` if root).
/// - If directory: updates own `.` entry AND every immediate child subdirectory's `..` entry!
pub fn relink_node_and_dot_entries(
    dev: &mut dyn BlockDevice,
    boot: &mut Fat32Boot,
    tree: &Fat32Tree,
    node_id: usize,
) -> Result<()> {
    let node = &tree.nodes[node_id];
    if node.is_root {
        boot.root_cluster = node.first_cluster;
    } else if let Some(pid) = node.parent_id {
        write_entry_cluster_field(
            dev,
            boot,
            &tree.nodes[pid].clusters,
            node.entry_offset_in_parent,
            node.first_cluster,
        )?;
    }

    if node.is_dir && !node.is_root && !node.clusters.is_empty() {
        let dir_bytes = read_cluster_stream(dev, boot, &node.clusters)?;
        // Update own `.` entry (always first 32-byte entry if present)
        if dir_bytes.len() >= 32 && &dir_bytes[0..11] == b".          " {
            write_entry_cluster_field(dev, boot, &node.clusters, 0, node.first_cluster)?;
        }
        // Update `..` entry of every immediate child subdirectory!
        for &child_id in &node.children {
            let child = &tree.nodes[child_id];
            if child.is_dir && !child.clusters.is_empty() {
                let cbytes = dev.read_vec_at(boot.cluster_byte_offset(child.clusters[0]), 64)?;
                if cbytes.len() >= 64 && &cbytes[32..43] == b"..         " {
                    write_entry_cluster_field(dev, boot, &child.clusters, 32, node.first_cluster)?;
                }
            }
        }
    } else if node.is_root {
        // Immediate child subdirs of root have `..` cluster = 0 per FATGEN103 spec!
        for &child_id in &node.children {
            let child = &tree.nodes[child_id];
            if child.is_dir && !child.clusters.is_empty() {
                let cbytes = dev.read_vec_at(boot.cluster_byte_offset(child.clusters[0]), 64)?;
                if cbytes.len() >= 64 && &cbytes[32..43] == b"..         " {
                    write_entry_cluster_field(dev, boot, &child.clusters, 32, 0)?;
                }
            }
        }
    }

    Ok(())
}
