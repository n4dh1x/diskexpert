use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::exfat::bitmap::AllocationBitmap;
use crate::fs::exfat::fat::ExFatTable;
use crate::fs::exfat::layout::ExFatBootRegion;
use std::collections::HashMap;

pub const ENTRY_EOD: u8 = 0x00;
pub const ENTRY_BITMAP: u8 = 0x81;
pub const ENTRY_UPCASE: u8 = 0x82;
pub const ENTRY_LABEL: u8 = 0x83;
pub const ENTRY_FILE: u8 = 0x85;
pub const ENTRY_STREAM: u8 = 0xC0;
pub const ENTRY_NAME: u8 = 0xC1;
pub const ATTR_DIRECTORY: u16 = 0x0010;
pub const STREAM_FLAG_ALLOC_POSSIBLE: u8 = 0x01;
pub const STREAM_FLAG_NO_FAT_CHAIN: u8 = 0x02;

#[derive(Debug, Clone)]
pub enum NodeKind {
    RootDir,
    Bitmap { bitmap_flags: u8, was_contiguous: bool },
    Upcase { was_contiguous: bool },
    Directory,
    File,
}

#[derive(Debug, Clone)]
pub struct FsNode {
    pub id: usize,
    pub kind: NodeKind,
    /// Parent directory node id (`None` for RootDir)
    pub parent_dir_id: Option<usize>,
    /// Byte offset of the primary directory entry (`0x81`/`0x82`/`0x85`) inside parent dir stream
    pub entry_offset_in_parent: usize,
    /// Number of 32-byte entries in this entry set (1 for system entries, `1 + SecondaryCount` for `0x85`)
    pub entry_set_count: usize,
    pub name: String,
    pub first_cluster: u32,
    pub data_length: u64,
    pub valid_data_length: u64,
    pub no_fat_chain: bool,
    pub clusters: Vec<u32>,
}

#[derive(Debug, Clone)]
pub struct ExFatTree {
    pub label: Option<String>,
    pub nodes: Vec<FsNode>,
    pub root_id: usize,
    pub active_bitmap_node_id: usize,
    pub upcase_node_id: Option<usize>,
    /// Map from cluster index -> node index (owner)
    pub cluster_owner: HashMap<u32, usize>,
}

/// Exact Microsoft exFAT 16-bit SetChecksum across an entire entry set (`0x85` + secondary entries),
/// skipping byte indices 2 and 3 (the checksum field itself).
pub fn compute_set_checksum(entry_set: &[u8]) -> u16 {
    let mut sum: u16 = 0;
    for (idx, &b) in entry_set.iter().enumerate() {
        if idx == 2 || idx == 3 {
            continue;
        }
        sum = sum.rotate_right(1).wrapping_add(b as u16);
    }
    sum
}

pub fn read_stream_bytes(
    dev: &mut dyn BlockDevice,
    boot: &ExFatBootRegion,
    clusters: &[u32],
    max_len: Option<u64>,
) -> Result<Vec<u8>> {
    let bpc = boot.bytes_per_cluster() as usize;
    let total = clusters.len() * bpc;
    let target = max_len.map(|m| (m as usize).min(total)).unwrap_or(total);
    let mut out = Vec::with_capacity(target);
    let mut remaining = target;
    for &c in clusters {
        if remaining == 0 {
            break;
        }
        let take = remaining.min(bpc);
        let chunk = dev.read_vec_at(boot.cluster_byte_offset(c), take)?;
        out.extend_from_slice(&chunk);
        remaining -= take;
    }
    Ok(out)
}

pub fn write_stream_bytes(
    dev: &mut dyn BlockDevice,
    boot: &ExFatBootRegion,
    clusters: &[u32],
    data: &[u8],
) -> Result<()> {
    let bpc = boot.bytes_per_cluster() as usize;
    for (i, &c) in clusters.iter().enumerate() {
        let start = i * bpc;
        if start >= data.len() {
            break;
        }
        let end = (start + bpc).min(data.len());
        dev.write_all_at(boot.cluster_byte_offset(c), &data[start..end])?;
    }
    Ok(())
}

/// Recursively scan the entire exFAT volume, building `ExFatTree` and verifying
/// cluster ownership against `AllocationBitmap` (if `validate_bitmap` is passed).
pub fn scan_tree(
    dev: &mut dyn BlockDevice,
    boot: &ExFatBootRegion,
    fat: &ExFatTable,
) -> Result<(ExFatTree, AllocationBitmap)> {
    let bpc = boot.bytes_per_cluster();
    let max_c = boot.cluster_count + 2;
    let root_first = boot.first_cluster_of_root_dir;

    // Root directory always follows FAT chain (usually single cluster or chained; handle FAT_FREE for 1-cluster root)
    let root_clusters = read_root_dir_chain(fat, root_first, max_c)?;
    let root_bytes = read_stream_bytes(dev, boot, &root_clusters, None)?;

    let mut nodes = Vec::new();
    let mut cluster_owner: HashMap<u32, usize> = HashMap::new();

    let root_id = 0usize;
    nodes.push(FsNode {
        id: root_id,
        kind: NodeKind::RootDir,
        parent_dir_id: None,
        entry_offset_in_parent: 0,
        entry_set_count: 0,
        name: "/".to_string(),
        first_cluster: root_first,
        data_length: (root_clusters.len() as u64) * bpc,
        valid_data_length: (root_clusters.len() as u64) * bpc,
        no_fat_chain: false,
        clusters: root_clusters.clone(),
    });
    for &c in &root_clusters {
        cluster_owner.insert(c, root_id);
    }

    let mut label: Option<String> = None;
    let mut active_bitmap_node_id: Option<usize> = None;
    let mut upcase_node_id: Option<usize> = None;
    let mut dir_queue: Vec<usize> = vec![root_id];

    // Pre-scan root directory for 0x81, 0x82, 0x83 entries
    let active_bm_flag = boot.active_fat_index();
    let mut off = 0usize;
    while off + 32 <= root_bytes.len() {
        let etype = root_bytes[off];
        if etype == ENTRY_EOD {
            break;
        }
        match etype {
            ENTRY_BITMAP => {
                let bm_flags = root_bytes[off + 1];
                let first_c = u32::from_le_bytes(root_bytes[off + 20..off + 24].try_into().unwrap());
                let data_len = u64::from_le_bytes(root_bytes[off + 24..off + 32].try_into().unwrap());
                let (chain, was_contig) = fat.read_system_chain(first_c, data_len, bpc, max_c)?;
                let nid = nodes.len();
                nodes.push(FsNode {
                    id: nid,
                    kind: NodeKind::Bitmap {
                        bitmap_flags: bm_flags,
                        was_contiguous: was_contig,
                    },
                    parent_dir_id: Some(root_id),
                    entry_offset_in_parent: off,
                    entry_set_count: 1,
                    name: format!("$Bitmap{}", bm_flags & 1),
                    first_cluster: first_c,
                    data_length: data_len,
                    valid_data_length: data_len,
                    no_fat_chain: was_contig,
                    clusters: chain.clone(),
                });
                for &c in &chain {
                    register_owner(&mut cluster_owner, c, nid)?;
                }
                if (bm_flags & 1) == active_bm_flag || active_bitmap_node_id.is_none() {
                    active_bitmap_node_id = Some(nid);
                }
                off += 32;
            }
            ENTRY_UPCASE => {
                let first_c = u32::from_le_bytes(root_bytes[off + 20..off + 24].try_into().unwrap());
                let data_len = u64::from_le_bytes(root_bytes[off + 24..off + 32].try_into().unwrap());
                let (chain, was_contig) = fat.read_system_chain(first_c, data_len, bpc, max_c)?;
                let nid = nodes.len();
                nodes.push(FsNode {
                    id: nid,
                    kind: NodeKind::Upcase {
                        was_contiguous: was_contig,
                    },
                    parent_dir_id: Some(root_id),
                    entry_offset_in_parent: off,
                    entry_set_count: 1,
                    name: "$UpCase".to_string(),
                    first_cluster: first_c,
                    data_length: data_len,
                    valid_data_length: data_len,
                    no_fat_chain: was_contig,
                    clusters: chain.clone(),
                });
                for &c in &chain {
                    register_owner(&mut cluster_owner, c, nid)?;
                }
                upcase_node_id = Some(nid);
                off += 32;
            }
            ENTRY_LABEL => {
                let char_count = root_bytes[off + 1] as usize;
                let mut u16s = Vec::with_capacity(char_count.min(11));
                for i in 0..char_count.min(11) {
                    u16s.push(u16::from_le_bytes([
                        root_bytes[off + 2 + i * 2],
                        root_bytes[off + 3 + i * 2],
                    ]));
                }
                let lbl = String::from_utf16_lossy(&u16s).trim().to_string();
                if !lbl.is_empty() {
                    label = Some(lbl);
                }
                off += 32;
            }
            _ => {
                off += 32;
            }
        }
    }

    let active_bitmap_node_id = active_bitmap_node_id.ok_or_else(|| {
        DiskExpertError::FsCorrupted("exFAT root directory missing Allocation Bitmap (0x81)".into())
    })?;

    // Now BFS every directory (starting with root) for 0x85 file/dir entry sets
    let mut qi = 0usize;
    while qi < dir_queue.len() {
        let dir_id = dir_queue[qi];
        qi += 1;
        let dir_clusters = nodes[dir_id].clusters.clone();
        let dir_bytes = read_stream_bytes(dev, boot, &dir_clusters, None)?;

        let mut p = 0usize;
        while p + 32 <= dir_bytes.len() {
            let etype = dir_bytes[p];
            if etype == ENTRY_EOD {
                break;
            }
            if etype == ENTRY_FILE {
                let sec_count = dir_bytes[p + 1] as usize;
                let set_count = 1 + sec_count;
                let set_end = p + set_count * 32;
                if sec_count < 2 || set_end > dir_bytes.len() {
                    return Err(DiskExpertError::FsCorrupted(format!(
                        "Truncated exFAT file entry set in dir node {} at offset {}",
                        dir_id, p
                    )));
                }
                let stream_off = p + 32;
                if dir_bytes[stream_off] != ENTRY_STREAM {
                    p += 32;
                    continue;
                }

                let file_attrs = u16::from_le_bytes([dir_bytes[p + 4], dir_bytes[p + 5]]);
                let is_dir = (file_attrs & ATTR_DIRECTORY) != 0;
                let stream_flags = dir_bytes[stream_off + 1];
                let no_fat_chain = (stream_flags & STREAM_FLAG_NO_FAT_CHAIN) != 0;
                let name_len = dir_bytes[stream_off + 3] as usize;
                let valid_len = u64::from_le_bytes(
                    dir_bytes[stream_off + 8..stream_off + 16]
                        .try_into()
                        .unwrap(),
                );
                let first_c = u32::from_le_bytes(
                    dir_bytes[stream_off + 20..stream_off + 24]
                        .try_into()
                        .unwrap(),
                );
                let data_len = u64::from_le_bytes(
                    dir_bytes[stream_off + 24..stream_off + 32]
                        .try_into()
                        .unwrap(),
                );

                // Extract UTF-16 name from 0xC1 entries
                let mut name_u16 = Vec::with_capacity(name_len);
                for s in 2..set_count {
                    let eoff = p + s * 32;
                    if dir_bytes[eoff] != ENTRY_NAME {
                        continue;
                    }
                    for ch in 0..15 {
                        if name_u16.len() >= name_len {
                            break;
                        }
                        let code = u16::from_le_bytes([
                            dir_bytes[eoff + 2 + ch * 2],
                            dir_bytes[eoff + 3 + ch * 2],
                        ]);
                        name_u16.push(code);
                    }
                }
                let name = String::from_utf16_lossy(&name_u16);

                let clusters = if first_c != 0 && data_len > 0 {
                    fat.read_chain(first_c, data_len, bpc, no_fat_chain, max_c)?
                } else {
                    Vec::new()
                };

                let nid = nodes.len();
                nodes.push(FsNode {
                    id: nid,
                    kind: if is_dir {
                        NodeKind::Directory
                    } else {
                        NodeKind::File
                    },
                    parent_dir_id: Some(dir_id),
                    entry_offset_in_parent: p,
                    entry_set_count: set_count,
                    name,
                    first_cluster: first_c,
                    data_length: data_len,
                    valid_data_length: valid_len,
                    no_fat_chain,
                    clusters: clusters.clone(),
                });
                for &c in &clusters {
                    register_owner(&mut cluster_owner, c, nid)?;
                }
                if is_dir && !clusters.is_empty() {
                    dir_queue.push(nid);
                }

                p = set_end;
            } else {
                p += 32;
            }
        }
    }

    let bm_node = &nodes[active_bitmap_node_id];
    let bitmap = AllocationBitmap::read_from_chain(
        dev,
        boot,
        &bm_node.clusters,
        bm_node.data_length,
        boot.cluster_count,
    )?;

    // Cross-validate ownership against Allocation Bitmap (every owned cluster MUST be marked allocated).
    for (&cluster, &owner_id) in &cluster_owner {
        if !bitmap.is_allocated(cluster) {
            return Err(DiskExpertError::FsCorrupted(format!(
                "exFAT cluster {} owned by '{}' is marked FREE in Allocation Bitmap",
                cluster, nodes[owner_id].name
            )));
        }
    }

    Ok((
        ExFatTree {
            label,
            nodes,
            root_id,
            active_bitmap_node_id,
            upcase_node_id,
            cluster_owner,
        },
        bitmap,
    ))
}

fn read_root_dir_chain(fat: &ExFatTable, first_cluster: u32, max_c: u32) -> Result<Vec<u32>> {
    let mut chain = Vec::new();
    let mut cur = first_cluster;
    let limit = (max_c as usize).min(1_048_576);
    loop {
        if cur < 2 || cur >= max_c {
            return Err(DiskExpertError::FsCorrupted(format!(
                "Invalid exFAT root directory cluster {}",
                cur
            )));
        }
        if chain.len() >= limit {
            return Err(DiskExpertError::FsCorrupted(
                "exFAT root directory FAT chain cycle".into(),
            ));
        }
        chain.push(cur);
        let next = fat.get(cur);
        if next == 0xFFFF_FFFF || next == 0xFFFF_FFF8 || next == 0 {
            break;
        }
        if next == 0xFFFF_FFF7 {
            return Err(DiskExpertError::FsCorrupted(
                "exFAT root directory hits bad cluster".into(),
            ));
        }
        cur = next;
    }
    Ok(chain)
}

fn register_owner(map: &mut HashMap<u32, usize>, cluster: u32, owner_id: usize) -> Result<()> {
    if let Some(prev) = map.insert(cluster, owner_id) {
        if prev != owner_id {
            return Err(DiskExpertError::FsCorrupted(format!(
                "Cross-linked exFAT cluster {} claimed by nodes {} and {}",
                cluster, prev, owner_id
            )));
        }
    }
    Ok(())
}

/// Write back a node's directory entry metadata (`FirstCluster`, `DataLength`, `NoFatChain`,
/// and recomputed `SetChecksum` for `0x85` entry sets) into its parent directory's CURRENT cluster chain.
pub fn persist_node_entry(
    dev: &mut dyn BlockDevice,
    boot: &ExFatBootRegion,
    tree: &ExFatTree,
    node_id: usize,
) -> Result<()> {
    let node = &tree.nodes[node_id];
    let Some(parent_id) = node.parent_dir_id else {
        return Ok(());
    };
    let parent_clusters = &tree.nodes[parent_id].clusters;
    let mut parent_bytes = read_stream_bytes(dev, boot, parent_clusters, None)?;
    let off = node.entry_offset_in_parent;

    match node.kind {
        NodeKind::Bitmap { .. } | NodeKind::Upcase { .. } => {
            if off + 32 > parent_bytes.len() {
                return Err(DiskExpertError::FsCorrupted(
                    "System entry offset out of bounds in root directory".into(),
                ));
            }
            parent_bytes[off + 20..off + 24].copy_from_slice(&node.first_cluster.to_le_bytes());
            parent_bytes[off + 24..off + 32].copy_from_slice(&node.data_length.to_le_bytes());
        }
        NodeKind::File | NodeKind::Directory => {
            let set_len = node.entry_set_count * 32;
            if off + set_len > parent_bytes.len() {
                return Err(DiskExpertError::FsCorrupted(format!(
                    "Entry set offset out of bounds for '{}'",
                    node.name
                )));
            }
            let stream_off = off + 32;
            let mut flags = parent_bytes[stream_off + 1];
            if node.no_fat_chain {
                flags |= STREAM_FLAG_NO_FAT_CHAIN;
            } else {
                flags &= !STREAM_FLAG_NO_FAT_CHAIN;
            }
            parent_bytes[stream_off + 1] = flags;
            parent_bytes[stream_off + 8..stream_off + 16]
                .copy_from_slice(&node.valid_data_length.to_le_bytes());
            parent_bytes[stream_off + 20..stream_off + 24]
                .copy_from_slice(&node.first_cluster.to_le_bytes());
            parent_bytes[stream_off + 24..stream_off + 32]
                .copy_from_slice(&node.data_length.to_le_bytes());

            let chk = compute_set_checksum(&parent_bytes[off..off + set_len]);
            parent_bytes[off + 2..off + 4].copy_from_slice(&chk.to_le_bytes());
        }
        NodeKind::RootDir => {}
    }

    // Write only the touched sectors/clusters back for efficiency
    let bpc = boot.bytes_per_cluster() as usize;
    let end_off = off + node.entry_set_count.max(1) * 32;
    let start_idx = off / bpc;
    let end_idx = (end_off.saturating_sub(1)) / bpc;
    for ci in start_idx..=end_idx {
        if let Some(&c) = parent_clusters.get(ci) {
            let slice_start = ci * bpc;
            let slice_end = (slice_start + bpc).min(parent_bytes.len());
            dev.write_all_at(
                boot.cluster_byte_offset(c),
                &parent_bytes[slice_start..slice_end],
            )?;
        }
    }
    Ok(())
}
