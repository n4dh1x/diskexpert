use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::exfat::bitmap::AllocationBitmap;
use crate::fs::exfat::dir::{persist_node_entry, scan_tree, ExFatTree, NodeKind};
use crate::fs::exfat::fat::{is_contiguous, ExFatTable, FAT_FREE};
use crate::fs::exfat::layout::ExFatBootRegion;
use crate::fs::{ProgressSink, ResizeReport};
use std::collections::{HashMap, HashSet};

pub fn compute_min_volume_bytes(boot: &ExFatBootRegion, bitmap: &AllocationBitmap) -> u64 {
    let used_clusters = bitmap.count_allocated();
    // Reserve small headroom (2% or at least 8 clusters) for metadata safety
    let min_clusters = used_clusters.saturating_add((used_clusters / 50).max(8));
    let bps = boot.bytes_per_sector() as u64;
    let spc = boot.sectors_per_cluster() as u64;
    let min_sectors = boot.cluster_heap_offset as u64 + min_clusters * spc;
    min_sectors * bps
}

pub fn shrink_exfat(
    dev: &mut dyn BlockDevice,
    boot: &mut ExFatBootRegion,
    target_bytes: u64,
    dry_run: bool,
    progress: &mut dyn ProgressSink,
) -> Result<ResizeReport> {
    let old_size = boot.volume_size_bytes();
    let bps = boot.bytes_per_sector() as u64;
    let spc = boot.sectors_per_cluster() as u64;
    let bpc = boot.bytes_per_cluster();

    let new_volume_sectors = target_bytes / bps;
    if new_volume_sectors <= boot.cluster_heap_offset as u64 + spc {
        return Err(DiskExpertError::InsufficientFreeSpace(
            "Target size is too small for exFAT boot, FAT, and cluster heap".into(),
        ));
    }

    let new_cluster_count_u64 = (new_volume_sectors - boot.cluster_heap_offset as u64) / spc;
    if new_cluster_count_u64 < 4 || new_cluster_count_u64 > u32::MAX as u64 - 16 {
        return Err(DiskExpertError::InsufficientFreeSpace(
            "Target exFAT cluster count out of valid range".into(),
        ));
    }
    let new_cc = new_cluster_count_u64 as u32;
    let new_max_excl = new_cc + 2;

    if new_cc > boot.cluster_count {
        return grow_exfat(dev, boot, target_bytes, dry_run, progress);
    }

    progress.on_progress(10.0, "Scanning exFAT", "Reading FAT, Allocation Bitmap, and directory tree");
    let mut fat = ExFatTable::read_from(dev, boot)?;
    let (mut tree, mut bitmap) = scan_tree(dev, boot, &fat)?;

    // Check if total used clusters fit inside new_cc (plus 1 cluster safety for possible bitmap rounding)
    let used_clusters = bitmap.count_allocated();
    if used_clusters > new_cc as u64 {
        return Err(DiskExpertError::InsufficientFreeSpace(format!(
            "exFAT uses {} clusters ({} bytes), cannot shrink to {} clusters",
            used_clusters,
            used_clusters * bpc,
            new_cc
        )));
    }

    // Collect every allocated cluster >= new_max_excl
    let old_max_excl = boot.cluster_count + 2;
    let mut to_evacuate: Vec<u32> = Vec::new();
    for c in new_max_excl..old_max_excl {
        if bitmap.is_allocated(c) {
            to_evacuate.push(c);
        }
    }

    // Count free clusters strictly inside [2 .. new_max_excl)
    let mut free_lower: Vec<u32> = Vec::new();
    for c in 2..new_max_excl {
        if !bitmap.is_allocated(c) {
            free_lower.push(c);
        }
    }

    if free_lower.len() < to_evacuate.len() {
        return Err(DiskExpertError::InsufficientFreeSpace(format!(
            "Need {} free lower clusters to relocate data, only {} available",
            to_evacuate.len(),
            free_lower.len()
        )));
    }

    if dry_run {
        return Ok(ResizeReport {
            dry_run: true,
            old_size_bytes: old_size,
            new_size_bytes: new_volume_sectors * bps,
            clusters_relocated: to_evacuate.len() as u64,
            heap_shifted_clusters: 0,
            message: format!(
                "Dry-run: would relocate {} exFAT clusters and shrink {} -> {} clusters",
                to_evacuate.len(),
                boot.cluster_count,
                new_cc
            ),
        });
    }

    // Check if any cluster in `to_evacuate` is orphaned (allocated in bitmap, unowned in tree)
    let mut free_iter = free_lower.into_iter();
    let mut remap: HashMap<u32, u32> = HashMap::new();
    let mut relocated = 0u64;

    // Group evacuation by node for better contiguous relocation of NoFatChain files
    let mut affected_nodes: Vec<usize> = tree
        .nodes
        .iter()
        .filter(|n| n.clusters.iter().any(|&c| c >= new_max_excl))
        .map(|n| n.id)
        .collect();
    // Relocate Allocation Bitmap last or carefully (we update bitmap bytes in memory and write at end)
    affected_nodes.sort_by_key(|&id| {
        if id == tree.active_bitmap_node_id {
            2
        } else if matches!(tree.nodes[id].kind, NodeKind::RootDir | NodeKind::Directory) {
            1
        } else {
            0
        }
    });

    let mut used_dests: HashSet<u32> = HashSet::new();

    let total_to_move = to_evacuate.len().max(1);
    let mut buf = vec![0u8; bpc as usize];
    let mut modified_nodes: HashSet<usize> = HashSet::new();
    let mut moved_orphans = 0u64;

    progress.on_progress(
        25.0,
        "Relocating clusters",
        &format!("Moving {} clusters inside new boundary", to_evacuate.len()),
    );

    for nid in affected_nodes {
        let node = tree.nodes[nid].clone();
        let all_oob = node.clusters.iter().all(|&c| c >= new_max_excl);
        let mut new_chain = node.clusters.clone();
        let mut node_changed = false;

        // If a NoFatChain file has clusters OOB and a contiguous free run fits inside lower region,
        // move it contiguously to preserve NoFatChain!
        if node.no_fat_chain && all_oob && node.clusters.len() > 1 {
            if let Some(run_start) = find_free_run_in_pool(&bitmap, &used_dests, node.clusters.len(), new_max_excl) {
                for (idx, &src_c) in node.clusters.iter().enumerate() {
                    let dst_c = run_start + idx as u32;
                    dev.read_exact_at(boot.cluster_byte_offset(src_c), &mut buf)?;
                    dev.write_all_at(boot.cluster_byte_offset(dst_c), &buf)?;
                    remap.insert(src_c, dst_c);
                    used_dests.insert(dst_c);
                    bitmap.set_allocated(dst_c, true);
                    new_chain[idx] = dst_c;
                    relocated += 1;
                    if relocated % 64 == 0 {
                        let pct = 25.0 + 45.0 * (relocated as f64 / total_to_move as f64);
                        progress.on_progress(pct, "Relocating clusters", &format!("Moved {} / {}", relocated, to_evacuate.len()));
                    }
                }
                node_changed = true;
            }
        }

        if !node_changed {
            for (idx, &src_c) in node.clusters.iter().enumerate() {
                if src_c >= new_max_excl {
                    let dst_c = next_free_from_pool(&mut free_iter, &used_dests, &bitmap).ok_or_else(|| {
                        DiskExpertError::InsufficientFreeSpace(
                            "Exhausted lower free clusters during exFAT relocation".into(),
                        )
                    })?;
                    dev.read_exact_at(boot.cluster_byte_offset(src_c), &mut buf)?;
                    dev.write_all_at(boot.cluster_byte_offset(dst_c), &buf)?;
                    remap.insert(src_c, dst_c);
                    used_dests.insert(dst_c);
                    bitmap.set_allocated(dst_c, true);
                    new_chain[idx] = dst_c;
                    relocated += 1;
                    node_changed = true;
                    if relocated % 64 == 0 {
                        let pct = 25.0 + 45.0 * (relocated as f64 / total_to_move as f64);
                        progress.on_progress(pct, "Relocating clusters", &format!("Moved {} / {}", relocated, to_evacuate.len()));
                    }
                }
            }
        }

        if node_changed {
            // Decide FAT chain vs NoFatChain for the updated node
            let contig = is_contiguous(&new_chain);
            let old_no_fat = tree.nodes[nid].no_fat_chain;

            // Clear old FAT links for moved source clusters
            for &old_c in &node.clusters {
                if old_c >= new_max_excl {
                    fat.set(old_c, FAT_FREE);
                }
            }

            match tree.nodes[nid].kind {
                NodeKind::RootDir => {
                    fat.write_chain(&new_chain);
                    tree.nodes[nid].first_cluster = new_chain[0];
                    boot.first_cluster_of_root_dir = new_chain[0];
                }
                NodeKind::Bitmap { .. } | NodeKind::Upcase { .. } => {
                    if contig && new_chain.len() > 1 {
                        // System files: keep explicit FAT chain if previously chained, or clear if contiguous
                        if !old_no_fat {
                            fat.write_chain(&new_chain);
                        } else {
                            fat.clear_chain(&new_chain);
                        }
                    } else if new_chain.len() == 1 && old_no_fat {
                        fat.set(new_chain[0], FAT_FREE);
                    } else {
                        fat.write_chain(&new_chain);
                    }
                    tree.nodes[nid].first_cluster = new_chain[0];
                    tree.nodes[nid].no_fat_chain = contig && old_no_fat;
                }
                NodeKind::File | NodeKind::Directory => {
                    if contig && old_no_fat {
                        // Still completely contiguous, keep NoFatChain = 1
                        fat.clear_chain(&new_chain);
                        tree.nodes[nid].no_fat_chain = true;
                    } else {
                        // Materialize full FAT chain and clear NoFatChain!
                        fat.write_chain(&new_chain);
                        tree.nodes[nid].no_fat_chain = false;
                    }
                    tree.nodes[nid].first_cluster = new_chain[0];
                }
            }

            tree.nodes[nid].clusters = new_chain;
            modified_nodes.insert(nid);
        }
    }

    // Track any unowned (orphaned) allocated cluster >= new_max_excl — free them cleanly
    for &c in &to_evacuate {
        if !remap.contains_key(&c) && !tree.cluster_owner.contains_key(&c) {
            fat.set(c, FAT_FREE);
            moved_orphans += 1;
        }
    }

    // Free old source clusters in bitmap
    for &old_c in remap.keys() {
        bitmap.set_allocated(old_c, false);
    }

    // Flush all relocated data clusters BEFORE updating metadata!
    dev.flush()?;

    progress.on_progress(75.0, "Updating metadata", "Updating directory entry sets, checksums, and bitmap");

    // Persist modified directory entries in two passes: children first, or any order since we read parent's CURRENT chain!
    // Because `persist_node_entry` resolves `tree.nodes[parent_id].clusters`, writing after updating all `tree.nodes`
    // writes directly into each directory's brand-new relocated clusters!
    for &nid in &modified_nodes {
        persist_node_entry(dev, boot, &tree, nid)?;
    }

    // Shrink Allocation Bitmap to new_cc
    let new_bm_bytes = (new_cc as usize).div_ceil(8) as u64;
    let new_bm_clusters_needed = new_bm_bytes.div_ceil(bpc) as usize;
    let bm_id = tree.active_bitmap_node_id;
    if tree.nodes[bm_id].clusters.len() > new_bm_clusters_needed {
        let removed: Vec<u32> = tree.nodes[bm_id]
            .clusters
            .drain(new_bm_clusters_needed..)
            .collect();
        for c in removed {
            bitmap.set_allocated(c, false);
            fat.set(c, FAT_FREE);
        }
        let bm_chain = tree.nodes[bm_id].clusters.clone();
        if !tree.nodes[bm_id].no_fat_chain || !is_contiguous(&bm_chain) {
            fat.write_chain(&bm_chain);
            tree.nodes[bm_id].no_fat_chain = false;
        }
    }
    bitmap.resize_and_zero_tail(new_cc);
    tree.nodes[bm_id].data_length = new_bm_bytes;
    tree.nodes[bm_id].valid_data_length = new_bm_bytes;
    persist_node_entry(dev, boot, &tree, bm_id)?;

    // Write updated bitmap into its current chain
    bitmap.write_to_chain(dev, boot, &tree.nodes[bm_id].clusters)?;
    dev.flush()?;

    // Write FAT table(s)
    fat.write_to(dev, boot)?;

    // Update Boot Region and mirror to Backup Boot Region
    boot.volume_length = new_volume_sectors;
    boot.cluster_count = new_cc;
    boot.percent_in_use = bitmap.percent_in_use();
    boot.write_to(dev)?;

    progress.on_progress(100.0, "Complete", "exFAT shrink finished");

    Ok(ResizeReport {
        dry_run: false,
        old_size_bytes: old_size,
        new_size_bytes: new_volume_sectors * bps,
        clusters_relocated: relocated,
        heap_shifted_clusters: 0,
        message: format!(
            "Shrank exFAT from {} to {} clusters (relocated {} clusters, cleared {} orphans)",
            old_max_excl - 2,
            new_cc,
            relocated,
            moved_orphans
        ),
    })
}

pub fn grow_exfat(
    dev: &mut dyn BlockDevice,
    boot: &mut ExFatBootRegion,
    target_bytes: u64,
    dry_run: bool,
    progress: &mut dyn ProgressSink,
) -> Result<ResizeReport> {
    let old_size = boot.volume_size_bytes();
    let bps = boot.bytes_per_sector() as u64;
    let spc = boot.sectors_per_cluster() as u64;
    let bpc = boot.bytes_per_cluster();

    let new_volume_sectors = target_bytes / bps;
    if new_volume_sectors < boot.volume_length {
        return shrink_exfat(dev, boot, target_bytes, dry_run, progress);
    }

    let old_cc = boot.cluster_count;
    let old_heap_offset = boot.cluster_heap_offset;
    let fat_space_available = old_heap_offset.saturating_sub(boot.fat_offset);
    let num_fats = boot.number_of_fats as u32;

    let candidate_cc = ((new_volume_sectors - old_heap_offset as u64) / spc) as u32;
    let req_fat_secs_fast = boot.required_fat_sectors(candidate_cc);

    if num_fats * req_fat_secs_fast <= fat_space_available {
        // FAST PATH: zero user data movement!
        progress.on_progress(15.0, "Scanning exFAT", "Fast-path exFAT growth (no heap shift needed)");
        let mut fat = ExFatTable::read_from(dev, boot)?;
        let (mut tree, mut bitmap) = scan_tree(dev, boot, &fat)?;

        let new_cc = candidate_cc;
        if dry_run {
            return Ok(ResizeReport {
                dry_run: true,
                old_size_bytes: old_size,
                new_size_bytes: new_volume_sectors * bps,
                clusters_relocated: 0,
                heap_shifted_clusters: 0,
                message: format!(
                    "Dry-run: fast-path grow exFAT {} -> {} clusters (0 clusters moved)",
                    old_cc, new_cc
                ),
            });
        }

        let new_fat_len = boot.fat_length.max(req_fat_secs_fast);
        if new_fat_len > boot.fat_length {
            fat.resize_entries(new_fat_len, boot.bytes_per_sector());
            boot.fat_length = new_fat_len;
        }

        expand_bitmap(dev, boot, &mut fat, &mut tree, &mut bitmap, new_cc)?;
        dev.flush()?;
        fat.write_to(dev, boot)?;

        boot.volume_length = new_volume_sectors;
        boot.cluster_count = new_cc;
        boot.percent_in_use = bitmap.percent_in_use();
        boot.write_to(dev)?;

        progress.on_progress(100.0, "Complete", "Fast-path exFAT grow finished");
        return Ok(ResizeReport {
            dry_run: false,
            old_size_bytes: old_size,
            new_size_bytes: new_volume_sectors * bps,
            clusters_relocated: 0,
            heap_shifted_clusters: 0,
            message: format!("Grew exFAT from {} to {} clusters (fast path)", old_cc, new_cc),
        });
    }

    // HEAP-SHIFT PATH: FAT needs to grow beyond current ClusterHeapOffset!
    // Iteratively solve k_clusters so new_heap_offset accommodates expanded FAT(s) aligned to cluster size.
    let mut k_clusters: u64 = ((num_fats * req_fat_secs_fast - fat_space_available) as u64).div_ceil(spc);
    let (new_heap_offset, new_cc, new_fat_len) = loop {
        let heap = old_heap_offset as u64 + k_clusters * spc;
        if heap + 4 * spc >= new_volume_sectors {
            return Err(DiskExpertError::InsufficientFreeSpace(
                "Target size insufficient after FAT expansion".into(),
            ));
        }
        let cc = ((new_volume_sectors - heap) / spc) as u32;
        let req = boot.required_fat_sectors(cc);
        let needed_heap = boot.fat_offset as u64 + (num_fats as u64) * (req as u64);
        if needed_heap <= heap {
            break (heap as u32, cc, req);
        }
        k_clusters = ((needed_heap - old_heap_offset as u64).div_ceil(spc)).max(k_clusters + 1);
    };

    let k = k_clusters as u32;
    progress.on_progress(
        15.0,
        "Planning heap shift",
        &format!("Expanding FAT requires shifting heap forward by {} clusters", k),
    );

    let old_fat = ExFatTable::read_from(dev, boot)?;
    let (mut tree, old_bitmap) = scan_tree(dev, boot, &old_fat)?;

    // In old-physical cluster coordinates:
    // Clusters [2 .. 2 + k) will be overwritten by the expanded FAT region!
    // Clusters [2 + k .. 2 + k + new_cc) remain intact and map to new logical cluster (c_phys - k).
    let evacuate_end = (2 + k).min(old_cc + 2);
    let mut evacuate_list: Vec<u32> = Vec::new();
    for c in 2..evacuate_end {
        if old_bitmap.is_allocated(c) {
            evacuate_list.push(c);
        }
    }

    // Candidate physical destinations for evacuated clusters:
    // 1. Brand-new expanded region [2 + old_cc .. 2 + k + new_cc) (zero chance of touching existing data!)
    // 2. If needed, free slots inside [2 + k .. 2 + old_cc)
    let phys_max_excl = 2 + k + new_cc;
    let mut phys_dests: Vec<u32> = Vec::new();
    let new_area_start = (2 + old_cc).max(2 + k);
    for c in new_area_start..phys_max_excl {
        phys_dests.push(c);
        if phys_dests.len() >= evacuate_list.len() + 64 {
            break;
        }
    }
    if phys_dests.len() < evacuate_list.len() {
        for c in (2 + k)..(2 + old_cc).min(phys_max_excl) {
            if !old_bitmap.is_allocated(c) {
                phys_dests.push(c);
                if phys_dests.len() >= evacuate_list.len() + 64 {
                    break;
                }
            }
        }
    }
    if phys_dests.len() < evacuate_list.len() {
        return Err(DiskExpertError::InsufficientFreeSpace(format!(
            "Need {} physical clusters to evacuate head of heap for FAT expansion",
            evacuate_list.len()
        )));
    }

    if dry_run {
        return Ok(ResizeReport {
            dry_run: true,
            old_size_bytes: old_size,
            new_size_bytes: new_volume_sectors * bps,
            clusters_relocated: evacuate_list.len() as u64,
            heap_shifted_clusters: k_clusters,
            message: format!(
                "Dry-run: grow exFAT {} -> {} clusters with heap shift of {} clusters ({} clusters evacuated)",
                old_cc, new_cc, k, evacuate_list.len()
            ),
        });
    }

    // Build evacuation map: old_cluster -> new_logical_cluster (in new coordinate space after -k shift!)
    let mut dest_iter = phys_dests.into_iter();
    let mut remap: HashMap<u32, u32> = HashMap::new();
    let mut buf = vec![0u8; bpc as usize];

    let phys_offset = |phys_c: u32| -> u64 {
        (old_heap_offset as u64 + (phys_c as u64 - 2) * spc) * bps
    };

    for (i, &src_c) in evacuate_list.iter().enumerate() {
        let dst_phys = dest_iter.next().unwrap();
        dev.read_exact_at(phys_offset(src_c), &mut buf)?;
        dev.write_all_at(phys_offset(dst_phys), &buf)?;
        remap.insert(src_c, dst_phys - k);
        if i % 32 == 0 {
            let pct = 20.0 + 40.0 * (i as f64 / evacuate_list.len().max(1) as f64);
            progress.on_progress(pct, "Evacuating heap head", &format!("Moved {} / {}", i + 1, evacuate_list.len()));
        }
    }
    dev.flush()?;

    let map_cluster = |old_c: u32| -> u32 {
        if let Some(&mapped) = remap.get(&old_c) {
            mapped
        } else {
            old_c - k
        }
    };

    // Construct the new BootRegion view (in memory only until final commit!)
    let mut new_boot = boot.clone();
    new_boot.volume_length = new_volume_sectors;
    new_boot.fat_length = new_fat_len;
    new_boot.cluster_heap_offset = new_heap_offset;
    new_boot.cluster_count = new_cc;

    let mut new_fat = ExFatTable::new_sized(new_cc, new_fat_len, boot.bytes_per_sector());
    let mut new_bitmap = AllocationBitmap::new_empty(new_cc);

    // Remap every node's cluster chain into new logical coordinates
    for nid in 0..tree.nodes.len() {
        let old_chain = tree.nodes[nid].clusters.clone();
        if old_chain.is_empty() {
            continue;
        }
        let new_chain: Vec<u32> = old_chain.iter().map(|&c| map_cluster(c)).collect();
        for &nc in &new_chain {
            new_bitmap.set_allocated(nc, true);
        }
        let contig = is_contiguous(&new_chain);
        let old_no_fat = tree.nodes[nid].no_fat_chain;

        match tree.nodes[nid].kind {
            NodeKind::RootDir => {
                new_fat.write_chain(&new_chain);
                new_boot.first_cluster_of_root_dir = new_chain[0];
                tree.nodes[nid].first_cluster = new_chain[0];
            }
            NodeKind::Bitmap { .. } | NodeKind::Upcase { .. } => {
                if contig && old_no_fat {
                    new_fat.clear_chain(&new_chain);
                    tree.nodes[nid].no_fat_chain = true;
                } else {
                    new_fat.write_chain(&new_chain);
                    tree.nodes[nid].no_fat_chain = false;
                }
                tree.nodes[nid].first_cluster = new_chain[0];
            }
            NodeKind::File | NodeKind::Directory => {
                if contig && old_no_fat {
                    new_fat.clear_chain(&new_chain);
                    tree.nodes[nid].no_fat_chain = true;
                } else {
                    new_fat.write_chain(&new_chain);
                    tree.nodes[nid].no_fat_chain = false;
                }
                tree.nodes[nid].first_cluster = new_chain[0];
            }
        }
        tree.nodes[nid].clusters = new_chain;
    }

    // Expand bitmap size (allocating extra clusters from free new tail if needed)
    expand_bitmap(dev, &new_boot, &mut new_fat, &mut tree, &mut new_bitmap, new_cc)?;

    progress.on_progress(80.0, "Committing shifted metadata", "Writing directory tree, bitmap, FAT, and boot sectors");

    // Persist ALL nodes' entry metadata into their new shifted directory locations
    for nid in 1..tree.nodes.len() {
        persist_node_entry(dev, &new_boot, &tree, nid)?;
    }
    dev.flush()?;

    // Write expanded FAT table(s) (safe now because [2..2+k) have been evacuated and flushed!)
    new_fat.write_to(dev, &new_boot)?;

    // Write updated boot region & mirror backup boot region
    new_boot.percent_in_use = new_bitmap.percent_in_use();
    new_boot.write_to(dev)?;
    *boot = new_boot;

    progress.on_progress(100.0, "Complete", "exFAT grow with heap shift finished");
    Ok(ResizeReport {
        dry_run: false,
        old_size_bytes: old_size,
        new_size_bytes: new_volume_sectors * bps,
        clusters_relocated: evacuate_list.len() as u64,
        heap_shifted_clusters: k_clusters,
        message: format!(
            "Grew exFAT {} -> {} clusters (heap shifted +{} clusters, evacuated {} clusters)",
            old_cc, new_cc, k, evacuate_list.len()
        ),
    })
}

fn expand_bitmap(
    dev: &mut dyn BlockDevice,
    boot: &ExFatBootRegion,
    fat: &mut ExFatTable,
    tree: &mut ExFatTree,
    bitmap: &mut AllocationBitmap,
    new_cc: u32,
) -> Result<()> {
    let bpc = boot.bytes_per_cluster();
    let new_bm_bytes = (new_cc as u64).div_ceil(8);
    let needed_clusters = new_bm_bytes.div_ceil(bpc) as usize;
    bitmap.resize_and_zero_tail(new_cc);

    let bm_id = tree.active_bitmap_node_id;
    let mut chain = tree.nodes[bm_id].clusters.clone();
    while chain.len() < needed_clusters {
        // Prefer extending contiguously right after last bitmap cluster if free
        let candidate = *chain.last().unwrap() + 1;
        let next_c = if candidate >= 2 && candidate < new_cc + 2 && !bitmap.is_allocated(candidate) {
            candidate
        } else {
            bitmap
                .find_free_in_range(2, new_cc + 2, &[])
                .ok_or_else(|| DiskExpertError::InsufficientFreeSpace("No free cluster to expand exFAT bitmap".into()))?
        };
        bitmap.set_allocated(next_c, true);
        chain.push(next_c);
    }

    let contig = is_contiguous(&chain);
    if !contig || !tree.nodes[bm_id].no_fat_chain {
        fat.write_chain(&chain);
        tree.nodes[bm_id].no_fat_chain = false;
    }
    tree.nodes[bm_id].first_cluster = chain[0];
    tree.nodes[bm_id].data_length = new_bm_bytes;
    tree.nodes[bm_id].valid_data_length = new_bm_bytes;
    tree.nodes[bm_id].clusters = chain.clone();

    bitmap.write_to_chain(dev, boot, &chain)?;
    persist_node_entry(dev, boot, tree, bm_id)?;
    Ok(())
}

fn next_free_from_pool(
    iter: &mut impl Iterator<Item = u32>,
    used_dests: &HashSet<u32>,
    bitmap: &AllocationBitmap,
) -> Option<u32> {
    for c in iter.by_ref() {
        if !used_dests.contains(&c) && !bitmap.is_allocated(c) {
            return Some(c);
        }
    }
    None
}

fn find_free_run_in_pool(
    bitmap: &AllocationBitmap,
    used_dests: &HashSet<u32>,
    len: usize,
    max_excl: u32,
) -> Option<u32> {
    let mut run_start = 2u32;
    let mut run_len = 0usize;
    for c in 2..max_excl {
        if !bitmap.is_allocated(c) && !used_dests.contains(&c) {
            if run_len == 0 {
                run_start = c;
            }
            run_len += 1;
            if run_len == len {
                return Some(run_start);
            }
        } else {
            run_len = 0;
        }
    }
    None
}
