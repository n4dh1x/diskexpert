use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::fat32::dir::{relink_node_and_dot_entries, scan_fat32_tree};
use crate::fs::fat32::fat::{Fat32Table, FAT32_BAD, FAT32_FREE};
use crate::fs::fat32::layout::{Fat32Boot, MIN_FAT32_CLUSTERS};
use crate::fs::{ProgressSink, ResizeReport};
use std::collections::{HashMap, HashSet};

pub fn compute_min_fat32_bytes(boot: &Fat32Boot, fat: &Fat32Table) -> u64 {
    let used = fat.count_allocated(boot.cluster_count());
    let data_clusters_needed = used
        .saturating_add((used / 50).max(16))
        .max(MIN_FAT32_CLUSTERS as u64);
    let min_sectors =
        boot.data_start_sector() + data_clusters_needed * boot.sectors_per_cluster as u64;
    min_sectors * boot.bytes_per_sector as u64
}

pub fn shrink_fat32(
    dev: &mut dyn BlockDevice,
    boot: &mut Fat32Boot,
    target_bytes: u64,
    dry_run: bool,
    progress: &mut dyn ProgressSink,
) -> Result<ResizeReport> {
    let old_size = boot.volume_size_bytes();
    let bps = boot.bytes_per_sector as u64;
    let spc = boot.sectors_per_cluster as u64;
    let bpc = boot.bytes_per_cluster();

    let new_total_sectors = u32::try_from(target_bytes / bps).map_err(|_| {
        DiskExpertError::InvalidOperation(
            "FAT32 volume exceeds 2 TiB / 32-bit sector limit".into(),
        )
    })?;
    if new_total_sectors as u64 <= boot.data_start_sector() {
        return Err(DiskExpertError::InsufficientFreeSpace(
            "Target size smaller than FAT32 reserved + FAT region".into(),
        ));
    }
    let new_cc = ((new_total_sectors as u64 - boot.data_start_sector()) / spc) as u32;
    if new_cc < MIN_FAT32_CLUSTERS {
        return Err(DiskExpertError::MinimumClusterLimit {
            actual: new_cc as u64,
            minimum: MIN_FAT32_CLUSTERS as u64,
        });
    }
    let old_cc = boot.cluster_count();
    if new_cc > old_cc {
        return grow_fat32(dev, boot, target_bytes, dry_run, progress);
    }

    progress.on_progress(10.0, "Scanning FAT32", "Reading FAT table and directory tree");
    let mut fat = Fat32Table::read_from(dev, boot)?;
    let mut tree = scan_fat32_tree(dev, boot, &fat)?;

    let new_max_excl = new_cc + 2;
    let old_max_excl = old_cc + 2;
    let used = fat.count_allocated(old_cc);
    if used > new_cc as u64 {
        return Err(DiskExpertError::InsufficientFreeSpace(format!(
            "FAT32 uses {} clusters, cannot shrink to {} clusters",
            used, new_cc
        )));
    }

    let mut to_evacuate = Vec::new();
    for c in new_max_excl..old_max_excl {
        if fat.is_allocated(c) {
            to_evacuate.push(c);
        }
    }

    let mut free_lower = Vec::new();
    for c in 2..new_max_excl {
        let v = fat.get(c);
        if v == FAT32_FREE && v != FAT32_BAD {
            free_lower.push(c);
        }
    }

    if free_lower.len() < to_evacuate.len() {
        return Err(DiskExpertError::InsufficientFreeSpace(format!(
            "Need {} free lower clusters for FAT32 shrink, found {}",
            to_evacuate.len(),
            free_lower.len()
        )));
    }

    if dry_run {
        return Ok(ResizeReport {
            dry_run: true,
            old_size_bytes: old_size,
            new_size_bytes: new_total_sectors as u64 * bps,
            clusters_relocated: to_evacuate.len() as u64,
            heap_shifted_clusters: 0,
            message: format!(
                "Dry-run: would relocate {} FAT32 clusters and shrink {} -> {} clusters",
                to_evacuate.len(),
                old_cc,
                new_cc
            ),
        });
    }

    let mut free_iter = free_lower.into_iter();
    let mut buf = vec![0u8; bpc as usize];
    let mut relocated = 0u64;
    let mut modified_nodes: HashSet<usize> = HashSet::new();
    let mut moved_sources: HashSet<u32> = HashSet::new();

    let affected: Vec<usize> = tree
        .nodes
        .iter()
        .filter(|n| n.clusters.iter().any(|&c| c >= new_max_excl))
        .map(|n| n.id)
        .collect();

    progress.on_progress(
        25.0,
        "Relocating FAT32 clusters",
        &format!("Moving {} clusters below boundary", to_evacuate.len()),
    );

    for nid in affected {
        let old_chain = tree.nodes[nid].clusters.clone();
        let mut new_chain = old_chain.clone();
        let mut changed = false;

        for (i, &src_c) in old_chain.iter().enumerate() {
            if src_c >= new_max_excl {
                let dst_c = free_iter.next().ok_or_else(|| {
                    DiskExpertError::InsufficientFreeSpace("Exhausted lower FAT32 clusters".into())
                })?;
                dev.read_exact_at(boot.cluster_byte_offset(src_c), &mut buf)?;
                dev.write_all_at(boot.cluster_byte_offset(dst_c), &buf)?;
                new_chain[i] = dst_c;
                moved_sources.insert(src_c);
                relocated += 1;
                changed = true;
            }
        }
        if changed {
            fat.write_chain(&new_chain);
            for &old_c in &old_chain {
                if old_c >= new_max_excl {
                    fat.set(old_c, FAT32_FREE);
                }
            }
            tree.nodes[nid].first_cluster = new_chain[0];
            tree.nodes[nid].clusters = new_chain;
            modified_nodes.insert(nid);
        }
    }

    // Clear any unowned allocated clusters past the new boundary
    for &c in &to_evacuate {
        if !moved_sources.contains(&c) && !tree.cluster_owner.contains_key(&c) {
            fat.set(c, FAT32_FREE);
        }
    }

    dev.flush()?;

    progress.on_progress(75.0, "Relinking directories", "Updating 8.3 entries, '.' and '..' links, FAT1/FAT2, and FSInfo");

    // Relink every modified node (including `.` and child `..` entries if a directory's first_cluster moved!)
    for &nid in &modified_nodes {
        relink_node_and_dot_entries(dev, boot, &tree, nid)?;
    }
    dev.flush()?;

    // Update boot sector total_sectors_32 & FSInfo counts
    let (free_count, next_free) = fat.count_free(new_cc);
    boot.total_sectors_32 = new_total_sectors;
    boot.free_count = free_count;
    boot.next_free = next_free;

    fat.write_to(dev, boot)?;
    boot.write_to(dev)?;

    progress.on_progress(100.0, "Complete", "FAT32 shrink finished");
    Ok(ResizeReport {
        dry_run: false,
        old_size_bytes: old_size,
        new_size_bytes: new_total_sectors as u64 * bps,
        clusters_relocated: relocated,
        heap_shifted_clusters: 0,
        message: format!(
            "Shrank FAT32 {} -> {} clusters (relocated {} clusters)",
            old_cc, new_cc, relocated
        ),
    })
}

pub fn grow_fat32(
    dev: &mut dyn BlockDevice,
    boot: &mut Fat32Boot,
    target_bytes: u64,
    dry_run: bool,
    progress: &mut dyn ProgressSink,
) -> Result<ResizeReport> {
    let old_size = boot.volume_size_bytes();
    let bps = boot.bytes_per_sector as u64;
    let spc = boot.sectors_per_cluster as u64;
    let bpc = boot.bytes_per_cluster();

    let new_total_sectors = u32::try_from(target_bytes / bps).map_err(|_| {
        DiskExpertError::InvalidOperation(
            "FAT32 volume exceeds 2 TiB / 32-bit sector limit".into(),
        )
    })?;
    let old_cc = boot.cluster_count();
    let old_fat_sz = boot.fat_size_32;
    let old_data_start = boot.data_start_sector();
    let num_fats = boot.num_fats as u64;

    let candidate_cc = ((new_total_sectors as u64 - old_data_start) / spc) as u32;
    let req_fat_fast = boot.required_fat_sectors(candidate_cc);

    if req_fat_fast <= old_fat_sz {
        // FAST PATH: zero data movement!
        progress.on_progress(20.0, "Growing FAT32", "Fast-path grow (existing FAT covers new cluster count)");
        let fat = Fat32Table::read_from(dev, boot)?;
        if dry_run {
            return Ok(ResizeReport {
                dry_run: true,
                old_size_bytes: old_size,
                new_size_bytes: new_total_sectors as u64 * bps,
                clusters_relocated: 0,
                heap_shifted_clusters: 0,
                message: format!(
                    "Dry-run: fast-path grow FAT32 {} -> {} clusters (0 clusters moved)",
                    old_cc, candidate_cc
                ),
            });
        }
        let (free_count, next_free) = fat.count_free(candidate_cc);
        boot.total_sectors_32 = new_total_sectors;
        boot.free_count = free_count;
        boot.next_free = next_free;
        boot.write_to(dev)?;
        progress.on_progress(100.0, "Complete", "Fast-path FAT32 grow finished");
        return Ok(ResizeReport {
            dry_run: false,
            old_size_bytes: old_size,
            new_size_bytes: new_total_sectors as u64 * bps,
            clusters_relocated: 0,
            heap_shifted_clusters: 0,
            message: format!("Grew FAT32 {} -> {} clusters (fast path)", old_cc, candidate_cc),
        });
    }

    // HEAP-SHIFT PATH: grow `fat_size_32` so `num_fats * (new_fat_sz - old_fat_sz)` is an exact
    // multiple of `sectors_per_cluster`! That keeps EVERY un-evacuated cluster cluster-aligned!
    let mut delta_fat = req_fat_fast - old_fat_sz;
    let (new_fat_sz, k_clusters, new_cc) = loop {
        // Round delta_fat up so (num_fats * delta_fat) % spc == 0
        let total_add = num_fats * delta_fat as u64;
        let k = total_add.div_ceil(spc);
        let needed_total_add = k * spc;
        // Pick largest delta_fat where num_fats * delta_fat <= needed_total_add
        let aligned_delta = if needed_total_add % num_fats == 0 {
            needed_total_add / num_fats
        } else {
            // Bump k until divisible by num_fats (at most 1 extra iteration for num_fats == 2)
            let k2 = k.div_ceil(num_fats) * num_fats;
            delta_fat = ((k2 * spc) / num_fats) as u32;
            continue;
        };
        let cand_fat = old_fat_sz + aligned_delta as u32;
        let new_data_start = boot.reserved_sectors as u64 + num_fats * cand_fat as u64;
        if new_data_start + MIN_FAT32_CLUSTERS as u64 * spc > new_total_sectors as u64 {
            return Err(DiskExpertError::InsufficientFreeSpace(
                "Target size insufficient after FAT32 FAT expansion".into(),
            ));
        }
        let cc = ((new_total_sectors as u64 - new_data_start) / spc) as u32;
        let req = boot.required_fat_sectors(cc);
        if req <= cand_fat {
            break (cand_fat, k, cc);
        }
        delta_fat = req - old_fat_sz;
    };

    let k = k_clusters as u32;
    progress.on_progress(
        15.0,
        "Planning FAT32 heap shift",
        &format!(
            "Expanding FAT {} -> {} sectors (shifting heap +{} clusters)",
            old_fat_sz, new_fat_sz, k
        ),
    );

    let old_fat = Fat32Table::read_from(dev, boot)?;
    let mut tree = scan_fat32_tree(dev, boot, &old_fat)?;

    let evacuate_end = (2 + k).min(old_cc + 2);
    let mut evacuate_list = Vec::new();
    for c in 2..evacuate_end {
        if old_fat.is_allocated(c) {
            evacuate_list.push(c);
        }
    }

    let phys_max_excl = 2 + k + new_cc;
    let mut phys_dests = Vec::new();
    for c in (2 + old_cc).max(2 + k)..phys_max_excl {
        phys_dests.push(c);
        if phys_dests.len() >= evacuate_list.len() + 64 {
            break;
        }
    }
    if phys_dests.len() < evacuate_list.len() {
        for c in (2 + k)..(2 + old_cc).min(phys_max_excl) {
            if !old_fat.is_allocated(c) {
                phys_dests.push(c);
                if phys_dests.len() >= evacuate_list.len() + 64 {
                    break;
                }
            }
        }
    }
    if phys_dests.len() < evacuate_list.len() {
        return Err(DiskExpertError::InsufficientFreeSpace(
            "Insufficient free clusters to evacuate head of FAT32 heap".into(),
        ));
    }

    if dry_run {
        return Ok(ResizeReport {
            dry_run: true,
            old_size_bytes: old_size,
            new_size_bytes: new_total_sectors as u64 * bps,
            clusters_relocated: evacuate_list.len() as u64,
            heap_shifted_clusters: k_clusters,
            message: format!(
                "Dry-run: grow FAT32 {} -> {} clusters (heap shift +{} clusters, {} evacuated)",
                old_cc, new_cc, k, evacuate_list.len()
            ),
        });
    }

    let phys_off = |phys_c: u32| -> u64 {
        (old_data_start + (phys_c as u64 - 2) * spc) * bps
    };
    let mut dest_iter = phys_dests.into_iter();
    let mut remap: HashMap<u32, u32> = HashMap::new();
    let mut buf = vec![0u8; bpc as usize];

    for (i, &src_c) in evacuate_list.iter().enumerate() {
        let dst_phys = dest_iter.next().unwrap();
        dev.read_exact_at(phys_off(src_c), &mut buf)?;
        dev.write_all_at(phys_off(dst_phys), &mut buf)?;
        remap.insert(src_c, dst_phys - k);
        if i % 32 == 0 {
            progress.on_progress(
                20.0 + 40.0 * (i as f64 / evacuate_list.len().max(1) as f64),
                "Evacuating FAT32 heap head",
                &format!("Moved {} / {}", i + 1, evacuate_list.len()),
            );
        }
    }
    dev.flush()?;

    let map_c = |old_c: u32| -> u32 {
        remap.get(&old_c).copied().unwrap_or_else(|| old_c - k)
    };

    let mut new_boot = boot.clone();
    new_boot.fat_size_32 = new_fat_sz;
    new_boot.total_sectors_32 = new_total_sectors;

    let mut new_fat = Fat32Table::new_sized(
        new_fat_sz,
        boot.bytes_per_sector,
        old_fat.entry0(),
        old_fat.entry1(),
    );

    for nid in 0..tree.nodes.len() {
        let old_chain = tree.nodes[nid].clusters.clone();
        if old_chain.is_empty() {
            continue;
        }
        let new_chain: Vec<u32> = old_chain.iter().map(|&c| map_c(c)).collect();
        new_fat.write_chain(&new_chain);
        tree.nodes[nid].first_cluster = new_chain[0];
        tree.nodes[nid].clusters = new_chain;
    }

    // Relink EVERY node (root, parent 8.3 entries, `.`, and child `..` entries) in new coordinates!
    for nid in 0..tree.nodes.len() {
        relink_node_and_dot_entries(dev, &mut new_boot, &tree, nid)?;
    }
    dev.flush()?;

    // Write expanded FAT1 + FAT2 (safe now since [2 .. 2 + k) are evacuated & flushed!)
    new_fat.write_to(dev, &new_boot)?;

    let (free_count, next_free) = new_fat.count_free(new_cc);
    new_boot.free_count = free_count;
    new_boot.next_free = next_free;
    new_boot.write_to(dev)?;
    *boot = new_boot;

    progress.on_progress(100.0, "Complete", "FAT32 grow with heap shift finished");
    Ok(ResizeReport {
        dry_run: false,
        old_size_bytes: old_size,
        new_size_bytes: new_total_sectors as u64 * bps,
        clusters_relocated: evacuate_list.len() as u64,
        heap_shifted_clusters: k_clusters,
        message: format!(
            "Grew FAT32 {} -> {} clusters (FAT {} -> {} sectors, heap shift +{} clusters)",
            old_cc, new_cc, old_fat_sz, new_fat_sz, k
        ),
    })
}
