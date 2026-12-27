use crate::error::{DiskExpertError, Result};
use crate::partition::alignment::{align_down_lba, align_up_lba, sectors_per_mib, MIB};
use crate::types::{
    DiskInfo, ExecutionPlan, FilesystemKind, FreeRegion, PartitionInfo, PlanStep,
    SimulatedDiskLayout, StagedOperation,
};
use uuid::Uuid;

pub fn simulate_and_plan(
    original: &DiskInfo,
    operations: &[StagedOperation],
) -> SimulatedDiskLayout {
    let mut disk = original.clone();
    let mut steps: Vec<PlanStep> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut estimated_bytes_moved: u64 = 0;
    let mut destructive = false;

    for op in operations {
        if let Err(e) = apply_op_to_sim(&mut disk, op, &mut steps, &mut warnings, &mut estimated_bytes_moved, &mut destructive) {
            errors.push(e.to_string());
        }
    }

    if !steps.is_empty() {
        steps.push(PlanStep::VerifyPartitionTable);
    }

    recompute_free_regions(&mut disk);

    let est_secs = (estimated_bytes_moved / (150 * MIB)).max(if steps.is_empty() { 0 } else { 2 });
    let requires_elevation = disk.image_path.is_none();

    SimulatedDiskLayout {
        disk,
        plan: ExecutionPlan {
            plan_id: Uuid::new_v4().to_string(),
            target_disk: original
                .image_path
                .clone()
                .unwrap_or_else(|| original.device_path.clone()),
            operations: operations.to_vec(),
            steps,
            estimated_bytes_moved,
            estimated_seconds: est_secs,
            requires_elevation,
            warnings,
            destructive,
        },
        errors,
    }
}

#[derive(Debug, Clone)]
pub struct UpsizeReachability {
    pub min_start_lba: u64,
    pub immediate_max_end_lba: u64,
    pub reachable_max_end_lba: u64,
    pub downstream_shift_count: usize,
    pub max_bytes_without_move: u64,
    pub max_bytes_total: u64,
}

fn is_movable_partition(p: &PartitionInfo) -> bool {
    p.can_move
        && p.filesystem.is_movable_start_lba()
        && !p.is_boot_volume
        && !p.is_system_reserved
}

/// Compute how far partition `idx` can expand leftwards (if movable) and rightwards
/// (including downstream unallocated space reachable by shifting contiguous movable neighbors).
pub fn compute_upsize_bounds(disk: &DiskInfo, idx: usize) -> UpsizeReachability {
    let n = disk.partitions.len();
    let p = &disk.partitions[idx];
    let ss = disk.sector_size as u64;

    let prev_end = if idx > 0 {
        disk.partitions[idx - 1].end_lba
    } else {
        disk.first_usable_lba.saturating_sub(1)
    };
    let min_start_lba = if is_movable_partition(p) {
        align_up_lba(prev_end + 1, disk.sector_size).min(p.start_lba)
    } else {
        p.start_lba
    };

    let immediate_max_end_lba = if idx + 1 < n {
        disk.partitions[idx + 1].start_lba.saturating_sub(1)
    } else {
        disk.last_usable_lba
    };

    let mut wall_exclusive = idx + 1;
    while wall_exclusive < n && is_movable_partition(&disk.partitions[wall_exclusive]) {
        wall_exclusive += 1;
    }

    let right_wall_end_lba = if wall_exclusive < n {
        disk.partitions[wall_exclusive].start_lba.saturating_sub(1)
    } else {
        disk.last_usable_lba
    };

    let mut limit_end = right_wall_end_lba;
    for j in (idx + 1..wall_exclusive).rev() {
        let pj = &disk.partitions[j];
        let len_j = pj.end_lba.saturating_sub(pj.start_lba) + 1;
        let max_start_j =
            align_down_lba(limit_end.saturating_sub(len_j - 1), disk.sector_size)
                .max(pj.start_lba);
        limit_end = max_start_j.saturating_sub(1);
    }

    let reachable_max_end_lba = limit_end.max(immediate_max_end_lba).max(p.end_lba);
    let max_bytes_without_move =
        (immediate_max_end_lba.saturating_sub(p.start_lba) + 1) * ss;
    let max_bytes_total = (reachable_max_end_lba.saturating_sub(min_start_lba) + 1) * ss;

    UpsizeReachability {
        min_start_lba,
        immediate_max_end_lba,
        reachable_max_end_lba,
        downstream_shift_count: wall_exclusive.saturating_sub(idx + 1),
        max_bytes_without_move,
        max_bytes_total,
    }
}

fn find_part_idx(disk: &DiskInfo, id: &str) -> Result<usize> {
    disk.partitions
        .iter()
        .position(|p| p.id == id)
        .ok_or_else(|| DiskExpertError::InvalidOperation(format!("Partition '{}' not found", id)))
}

fn guard_disk_writable(disk: &DiskInfo) -> Result<()> {
    if disk.is_boot_disk
        || disk.kind == crate::types::DiskKind::Internal
        || disk.is_read_only
        || disk.protection_reason.is_some()
    {
        let reason = disk
            .effective_protection_reason()
            .unwrap_or_else(|| format!("Disk '{}' is write-protected", disk.name));
        return Err(DiskExpertError::BootVolumeProtected(reason));
    }
    Ok(())
}

fn guard_modifiable(disk: &DiskInfo, p: &PartitionInfo) -> Result<()> {
    guard_disk_writable(disk)?;
    if p.is_boot_volume {
        let reason = p
            .protection_reason
            .clone()
            .unwrap_or_else(|| format!("Partition '{}' is a protected boot/system volume", p.name));
        return Err(DiskExpertError::BootVolumeProtected(reason));
    }
    if p.is_system_reserved {
        let reason = p
            .protection_reason
            .clone()
            .unwrap_or_else(|| format!("Partition '{}' is a reserved EFI/system partition", p.name));
        return Err(DiskExpertError::BootVolumeProtected(reason));
    }
    if let Some(reason) = &p.protection_reason {
        return Err(DiskExpertError::BootVolumeProtected(format!(
            "Partition '{}' is protected: {}",
            p.name, reason
        )));
    }
    Ok(())
}

fn apply_op_to_sim(
    disk: &mut DiskInfo,
    op: &StagedOperation,
    steps: &mut Vec<PlanStep>,
    warnings: &mut Vec<String>,
    bytes_moved: &mut u64,
    destructive: &mut bool,
) -> Result<()> {
    guard_disk_writable(disk)?;
    let ss = disk.sector_size as u64;
    let align_unit = sectors_per_mib(disk.sector_size);

    match op {
        StagedOperation::Resize {
            partition_id,
            new_size_bytes,
        } => {
            let idx = find_part_idx(disk, partition_id)?;
            let p = disk.partitions[idx].clone();
            guard_modifiable(disk, &p)?;

            let target_bytes = if *new_size_bytes == p.size_bytes {
                p.size_bytes
            } else if *new_size_bytes < p.size_bytes {
                new_size_bytes.div_ceil(MIB) * MIB
            } else {
                (*new_size_bytes / MIB).max(1) * MIB
            };
            if target_bytes > p.size_bytes && !p.can_grow {
                return Err(DiskExpertError::UnsupportedFilesystem(format!(
                    "{} partition '{}' does not support growing",
                    p.filesystem.display_name(),
                    p.name
                )));
            }
            if target_bytes < p.size_bytes && !p.can_shrink {
                return Err(DiskExpertError::UnsupportedFilesystem(format!(
                    "{} partition '{}' does not support shrinking",
                    p.filesystem.display_name(),
                    p.name
                )));
            }
            if let Some(min_b) = p.min_size_bytes {
                if target_bytes < min_b {
                    return Err(DiskExpertError::InsufficientFreeSpace(format!(
                        "Cannot shrink '{}' below minimum safe size ({} bytes)",
                        p.name, min_b
                    )));
                }
            }
            let new_secs = (target_bytes / ss).max(align_unit);
            let max_secs = disk.last_usable_lba.saturating_sub(p.start_lba) + 1;
            let new_end = if target_bytes == p.size_bytes {
                p.end_lba
            } else {
                p.start_lba + new_secs - 1
            };
            if new_secs > max_secs && target_bytes != p.size_bytes {
                return Err(DiskExpertError::InsufficientFreeSpace(
                    "New end LBA exceeds disk usable range".into(),
                ));
            }
            if new_end > disk.last_usable_lba {
                return Err(DiskExpertError::InsufficientFreeSpace(
                    "New end LBA exceeds disk usable range".into(),
                ));
            }
            if target_bytes > p.size_bytes
                && idx + 1 < disk.partitions.len()
                && new_end >= disk.partitions[idx + 1].start_lba
            {
                let mut wall_exclusive = idx + 1;
                while wall_exclusive < disk.partitions.len()
                    && is_movable_partition(&disk.partitions[wall_exclusive])
                {
                    wall_exclusive += 1;
                }
                if wall_exclusive == idx + 1 {
                    let neighbor = &disk.partitions[idx + 1];
                    return Err(DiskExpertError::InsufficientFreeSpace(format!(
                        "Growing '{}' would collide with immovable partition '{}' ({}).",
                        p.name,
                        neighbor.name,
                        neighbor.filesystem.display_name()
                    )));
                }
                let right_wall_end = if wall_exclusive < disk.partitions.len() {
                    disk.partitions[wall_exclusive].start_lba - 1
                } else {
                    disk.last_usable_lba
                };
                let mut req_min_start = align_up_lba(new_end + 1, disk.sector_size);
                let mut shifts: Vec<(String, u64)> = Vec::new();
                for j in (idx + 1)..wall_exclusive {
                    let pj = &disk.partitions[j];
                    let len_j = pj.end_lba - pj.start_lba + 1;
                    if pj.start_lba < req_min_start {
                        let shifted_end = req_min_start + len_j - 1;
                        if shifted_end > right_wall_end {
                            let blocker = if wall_exclusive < disk.partitions.len() {
                                format!(
                                    "immovable partition '{}'",
                                    disk.partitions[wall_exclusive].name
                                )
                            } else {
                                "end of disk".to_string()
                            };
                            return Err(DiskExpertError::InsufficientFreeSpace(format!(
                                "Growing '{}' would collide with '{}' — not enough downstream free space before {}.",
                                p.name, disk.partitions[idx + 1].name, blocker
                            )));
                        }
                        shifts.push((pj.id.clone(), req_min_start));
                        req_min_start = align_up_lba(shifted_end + 1, disk.sector_size);
                    } else {
                        break;
                    }
                }
                let shifted_count = shifts.len();
                // Move rightmost downstream partition FIRST so each move lands in already-free space!
                for (pid, target_start) in shifts.into_iter().rev() {
                    apply_op_to_sim(
                        disk,
                        &StagedOperation::Move {
                            partition_id: pid,
                            new_start_lba: target_start,
                        },
                        steps,
                        warnings,
                        bytes_moved,
                        destructive,
                    )?;
                }
                if shifted_count > 0 {
                    warnings.push(format!(
                        "Upsizing '{}' automatically shifts {} downstream partition(s) right to free space.",
                        p.name, shifted_count
                    ));
                }
            }

            let idx = find_part_idx(disk, partition_id)?;
            if matches!(p.filesystem, FilesystemKind::Apfs | FilesystemKind::HfsPlus) {
                steps.push(PlanStep::AppleResize {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    target_bytes,
                });
            } else if target_bytes < p.size_bytes {
                steps.push(PlanStep::CheckFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    repair: true,
                });
                steps.push(PlanStep::ShrinkFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    target_bytes,
                });
                steps.push(PlanStep::UpdatePartitionBounds {
                    partition_id: p.id.clone(),
                    new_start_lba: p.start_lba,
                    new_end_lba: new_end,
                });
                steps.push(PlanStep::VerifyFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                });
                *bytes_moved += p.used_bytes.unwrap_or(0) / 4;
            } else if target_bytes > p.size_bytes {
                steps.push(PlanStep::CheckFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    repair: true,
                });
                steps.push(PlanStep::UpdatePartitionBounds {
                    partition_id: p.id.clone(),
                    new_start_lba: p.start_lba,
                    new_end_lba: new_end,
                });
                steps.push(PlanStep::GrowFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    target_bytes,
                });
                steps.push(PlanStep::VerifyFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                });
            }

            disk.partitions[idx].end_lba = new_end;
            disk.partitions[idx].size_bytes = (new_end - p.start_lba + 1) * ss;
            if let Some(u) = disk.partitions[idx].used_bytes {
                disk.partitions[idx].free_bytes = Some(disk.partitions[idx].size_bytes.saturating_sub(u));
            }
        }

        StagedOperation::Move {
            partition_id,
            new_start_lba,
        } => {
            let idx = find_part_idx(disk, partition_id)?;
            let p = disk.partitions[idx].clone();
            guard_modifiable(disk, &p)?;
            if !p.filesystem.is_movable_start_lba() {
                return Err(DiskExpertError::UnsupportedFilesystem(format!(
                    "{} partition start LBA cannot be moved by format specification",
                    p.filesystem.display_name()
                )));
            }
            let aligned_start = align_up_lba(*new_start_lba, disk.sector_size).max(align_unit);
            let len_secs = p.end_lba - p.start_lba + 1;
            let new_end = aligned_start + len_secs - 1;
            if aligned_start < disk.first_usable_lba || new_end > disk.last_usable_lba {
                return Err(DiskExpertError::InsufficientFreeSpace(
                    "Moved partition exceeds usable disk range".into(),
                ));
            }
            for (j, other) in disk.partitions.iter().enumerate() {
                if j == idx {
                    continue;
                }
                if !(new_end < other.start_lba || aligned_start > other.end_lba) {
                    return Err(DiskExpertError::InsufficientFreeSpace(format!(
                        "Move collides with partition '{}'",
                        other.name
                    )));
                }
            }
            if aligned_start != p.start_lba {
                steps.push(PlanStep::CheckFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    repair: true,
                });
                steps.push(PlanStep::MovePartitionData {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    old_start_lba: p.start_lba,
                    new_start_lba: aligned_start,
                    len_bytes: p.size_bytes,
                });
                steps.push(PlanStep::UpdatePartitionBounds {
                    partition_id: p.id.clone(),
                    new_start_lba: aligned_start,
                    new_end_lba: new_end,
                });
                steps.push(PlanStep::FixupAfterMove {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    new_start_lba: aligned_start,
                });
                steps.push(PlanStep::VerifyFs {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                });
                *bytes_moved += p.size_bytes;
                warnings.push(format!(
                    "Moving '{}' shifts {} across LBAs using an out-of-band WAL recovery journal.",
                    p.name,
                    crate::types::human_bytes(p.size_bytes)
                ));
                disk.partitions[idx].start_lba = aligned_start;
                disk.partitions[idx].end_lba = new_end;
                disk.partitions.sort_by_key(|x| x.start_lba);
            }
        }

        StagedOperation::ResizeAndMove {
            partition_id,
            new_start_lba,
            new_size_bytes,
        } => {
            let idx = find_part_idx(disk, partition_id)?;
            let p = disk.partitions[idx].clone();
            let target_bytes = new_size_bytes.div_ceil(MIB) * MIB;
            // Shrink first before moving (moves fewer bytes!), or move first before growing.
            if target_bytes < p.size_bytes {
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Resize {
                        partition_id: partition_id.clone(),
                        new_size_bytes: target_bytes,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Move {
                        partition_id: partition_id.clone(),
                        new_start_lba: *new_start_lba,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
            } else {
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Move {
                        partition_id: partition_id.clone(),
                        new_start_lba: *new_start_lba,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Resize {
                        partition_id: partition_id.clone(),
                        new_size_bytes: target_bytes,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
            }
        }

        StagedOperation::DragDivider {
            left_partition_id,
            right_partition_id,
            new_divider_lba,
        } => {
            let li = find_part_idx(disk, left_partition_id)?;
            let ri = find_part_idx(disk, right_partition_id)?;
            let left = disk.partitions[li].clone();
            let right = disk.partitions[ri].clone();
            guard_modifiable(disk, &left)?;
            guard_modifiable(disk, &right)?;

            if !right.filesystem.is_movable_start_lba() {
                return Err(DiskExpertError::UnsupportedFilesystem(format!(
                    "Cannot drag divider across {}: {} cannot shift its starting LBA.",
                    right.name,
                    right.filesystem.display_name()
                )));
            }

            let aligned_div = align_down_lba(*new_divider_lba, disk.sector_size)
                .max(left.start_lba + align_unit);
            if aligned_div <= left.start_lba + align_unit || aligned_div >= right.end_lba {
                return Err(DiskExpertError::InvalidOperation(
                    "Divider position out of range for adjacent partitions".into(),
                ));
            }
            // Floor to 1 MiB so non-1MiB-aligned left partitions never round up past aligned_div.
            let mut new_left_bytes = (((aligned_div - left.start_lba) * ss) / MIB) * MIB;
            if aligned_div < right.start_lba
                && matches!(left.filesystem, FilesystemKind::Apfs | FilesystemKind::HfsPlus)
                && (left.start_lba + new_left_bytes / ss) >= aligned_div
                && new_left_bytes > MIB
            {
                new_left_bytes -= MIB;
            }
            let new_right_bytes = (((right.end_lba - aligned_div + 1) * ss) / MIB) * MIB;

            if aligned_div > right.start_lba {
                // Moving divider RIGHT: shrink right -> move right -> grow left!
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Resize {
                        partition_id: right.id.clone(),
                        new_size_bytes: new_right_bytes,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Move {
                        partition_id: right.id.clone(),
                        new_start_lba: aligned_div,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Resize {
                        partition_id: left.id.clone(),
                        new_size_bytes: new_left_bytes,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
            } else if aligned_div < right.start_lba {
                // Moving divider LEFT: shrink left -> move right leftwards -> grow right!
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Resize {
                        partition_id: left.id.clone(),
                        new_size_bytes: new_left_bytes,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Move {
                        partition_id: right.id.clone(),
                        new_start_lba: aligned_div,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Resize {
                        partition_id: right.id.clone(),
                        new_size_bytes: new_right_bytes,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
            }
        }

        StagedOperation::Split {
            partition_id,
            new_size_bytes,
            new_filesystem,
            new_label,
        } => {
            let idx = find_part_idx(disk, partition_id)?;
            let p = disk.partitions[idx].clone();
            guard_modifiable(disk, &p)?;
            let aligned_size = (*new_size_bytes / MIB) * MIB;
            if aligned_size >= p.size_bytes || p.size_bytes - aligned_size < 16 * MIB {
                return Err(DiskExpertError::InsufficientFreeSpace(
                    "Split must leave at least 16 MiB for the new partition".into(),
                ));
            }
            let new_start = p.start_lba + (aligned_size / ss);
            let new_end = p.end_lba;

            if matches!(p.filesystem, FilesystemKind::Apfs | FilesystemKind::HfsPlus) {
                steps.push(PlanStep::AppleSplit {
                    partition_id: p.id.clone(),
                    filesystem: p.filesystem,
                    target_bytes: aligned_size,
                    new_filesystem: *new_filesystem,
                    new_label: new_label.clone(),
                });
                disk.partitions[idx].end_lba = new_start - 1;
                disk.partitions[idx].size_bytes = aligned_size;
                let new_id = Uuid::new_v4().to_string().to_uppercase();
                disk.partitions.push(PartitionInfo {
                    id: new_id.clone(),
                    index: disk.partitions.len(),
                    name: new_label.clone(),
                    label: Some(new_label.clone()),
                    uuid: new_id,
                    type_guid: None,
                    start_lba: new_start,
                    end_lba: new_end,
                    size_bytes: (new_end - new_start + 1) * ss,
                    used_bytes: Some(0),
                    free_bytes: Some((new_end - new_start + 1) * ss),
                    filesystem: *new_filesystem,
                    device_node: None,
                    mount_point: None,
                    is_boot_volume: false,
                    is_system_reserved: false,
                    is_dirty: false,
                    can_shrink: true,
                    can_grow: true,
                    can_move: new_filesystem.is_movable_start_lba(),
                    min_size_bytes: None,
                    protection_reason: None,
                });
                disk.partitions.sort_by_key(|x| x.start_lba);
            } else {
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Resize {
                        partition_id: p.id.clone(),
                        new_size_bytes: aligned_size,
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
                apply_op_to_sim(
                    disk,
                    &StagedOperation::Create {
                        start_lba: new_start,
                        size_bytes: (new_end - new_start + 1) * ss,
                        filesystem: *new_filesystem,
                        label: new_label.clone(),
                    },
                    steps,
                    warnings,
                    bytes_moved,
                    destructive,
                )?;
            }
        }

        StagedOperation::Create {
            start_lba,
            size_bytes,
            filesystem,
            label,
        } => {
            let aligned_start = align_up_lba(*start_lba, disk.sector_size).max(disk.first_usable_lba);
            let min_bytes = if *filesystem == FilesystemKind::Fat32 {
                34 * MIB
            } else {
                MIB
            };
            if *size_bytes < min_bytes {
                return Err(DiskExpertError::InsufficientFreeSpace(format!(
                    "{} partition requires at least {} MiB",
                    filesystem.display_name(),
                    min_bytes / MIB
                )));
            }
            let secs = (size_bytes / ss).max(align_unit);
            let end_lba = (aligned_start + secs - 1).min(disk.last_usable_lba);
            if end_lba <= aligned_start {
                return Err(DiskExpertError::InsufficientFreeSpace(
                    "Unallocated region is too small for a new partition".into(),
                ));
            }
            for other in &disk.partitions {
                if !(end_lba < other.start_lba || aligned_start > other.end_lba) {
                    return Err(DiskExpertError::InsufficientFreeSpace(format!(
                        "New partition overlaps '{}'",
                        other.name
                    )));
                }
            }
            let pid = Uuid::new_v4().to_string().to_uppercase();
            steps.push(PlanStep::CreatePartition {
                partition_id: pid.clone(),
                start_lba: aligned_start,
                end_lba,
                filesystem: *filesystem,
                label: label.clone(),
            });
            steps.push(PlanStep::FormatPartition {
                partition_id: pid.clone(),
                filesystem: *filesystem,
                label: label.clone(),
                start_lba: Some(aligned_start),
            });
            let actual_bytes = (end_lba - aligned_start + 1) * ss;
            disk.partitions.push(PartitionInfo {
                id: pid.clone(),
                index: disk.partitions.len(),
                name: label.clone(),
                label: Some(label.clone()),
                uuid: pid,
                type_guid: None,
                start_lba: aligned_start,
                end_lba,
                size_bytes: actual_bytes,
                used_bytes: Some(0),
                free_bytes: Some(actual_bytes),
                filesystem: *filesystem,
                device_node: None,
                mount_point: None,
                is_boot_volume: false,
                is_system_reserved: false,
                is_dirty: false,
                can_shrink: true,
                can_grow: true,
                can_move: filesystem.is_movable_start_lba(),
                min_size_bytes: None,
                protection_reason: None,
            });
            disk.partitions.sort_by_key(|x| x.start_lba);
        }

        StagedOperation::Delete { partition_id } => {
            let idx = find_part_idx(disk, partition_id)?;
            let p = disk.partitions[idx].clone();
            guard_modifiable(disk, &p)?;
            *destructive = true;
            warnings.push(format!(
                "Deleting '{}' ({}) permanently removes its partition entry and data.",
                p.name,
                p.filesystem.display_name()
            ));
            steps.push(PlanStep::DeletePartition {
                partition_id: p.id.clone(),
                label: p.name.clone(),
            });
            disk.partitions.remove(idx);
        }

        StagedOperation::Format {
            partition_id,
            filesystem,
            label,
        } => {
            let idx = find_part_idx(disk, partition_id)?;
            let p = disk.partitions[idx].clone();
            guard_modifiable(disk, &p)?;
            *destructive = true;
            warnings.push(format!(
                "Formatting '{}' as {} ERASES all existing files on it.",
                p.name,
                filesystem.display_name()
            ));
            steps.push(PlanStep::FormatPartition {
                partition_id: p.id.clone(),
                filesystem: *filesystem,
                label: label.clone(),
                start_lba: Some(p.start_lba),
            });
            disk.partitions[idx].filesystem = *filesystem;
            disk.partitions[idx].label = Some(label.clone());
            disk.partitions[idx].name = label.clone();
            disk.partitions[idx].used_bytes = Some(0);
            disk.partitions[idx].free_bytes = Some(p.size_bytes);
            disk.partitions[idx].can_move = filesystem.is_movable_start_lba();
        }

        StagedOperation::MergeIntoLeft {
            left_partition_id,
            right_partition_id,
        } => {
            let ri = find_part_idx(disk, right_partition_id)?;
            let right_end = disk.partitions[ri].end_lba;
            let li = find_part_idx(disk, left_partition_id)?;
            let left_start = disk.partitions[li].start_lba;
            let merged_bytes = (right_end - left_start + 1) * ss;
            apply_op_to_sim(
                disk,
                &StagedOperation::Delete {
                    partition_id: right_partition_id.clone(),
                },
                steps,
                warnings,
                bytes_moved,
                destructive,
            )?;
            apply_op_to_sim(
                disk,
                &StagedOperation::Resize {
                    partition_id: left_partition_id.clone(),
                    new_size_bytes: merged_bytes,
                },
                steps,
                warnings,
                bytes_moved,
                destructive,
            )?;
        }

        StagedOperation::EraseDisk {
            scheme,
            filesystem,
            label,
            zero_headers,
        } => {
            guard_disk_writable(disk)?;
            if disk.partitions.iter().any(|p| p.is_boot_volume) {
                return Err(DiskExpertError::BootVolumeProtected(
                    "Cannot erase a disk containing a boot volume".into(),
                ));
            }
            if *filesystem == Some(FilesystemKind::Fat32) && disk.total_bytes < 36 * MIB {
                return Err(DiskExpertError::InsufficientFreeSpace(
                    "Disk too small for FAT32 (requires >= 36 MiB)".into(),
                ));
            }
            *destructive = true;
            warnings.push(format!(
                "Erasing '{}' as {:?} permanently destroys ALL partitions and files on this disk.",
                disk.name, scheme
            ));
            steps.push(PlanStep::EraseDisk {
                scheme: *scheme,
                filesystem: *filesystem,
                label: label.clone(),
                zero_headers: *zero_headers,
            });
            disk.scheme = *scheme;
            disk.partitions.clear();
            if let Some(fs) = filesystem {
                let start = align_up_lba(disk.first_usable_lba.max(2048), disk.sector_size);
                let end = align_down_lba(disk.last_usable_lba, disk.sector_size).saturating_sub(1).max(start + align_unit);
                let size_bytes = (end - start + 1) * ss;
                let pid = Uuid::new_v4().to_string().to_uppercase();
                disk.partitions.push(PartitionInfo {
                    id: pid.clone(),
                    index: 0,
                    name: label.clone(),
                    label: Some(label.clone()),
                    uuid: pid,
                    type_guid: None,
                    start_lba: start,
                    end_lba: end,
                    size_bytes,
                    used_bytes: Some(0),
                    free_bytes: Some(size_bytes),
                    filesystem: *fs,
                    device_node: None,
                    mount_point: None,
                    is_boot_volume: false,
                    is_system_reserved: false,
                    is_dirty: false,
                    can_shrink: true,
                    can_grow: true,
                    can_move: fs.is_movable_start_lba(),
                    min_size_bytes: None,
                    protection_reason: None,
                });
            }
        }

        StagedOperation::Rename {
            partition_id,
            new_label,
        } => {
            let idx = find_part_idx(disk, partition_id)?;
            let p = disk.partitions[idx].clone();
            guard_modifiable(disk, &p)?;
            let trimmed = new_label.trim();
            if trimmed.is_empty() {
                return Err(DiskExpertError::InvalidOperation(
                    "Volume label cannot be empty".into(),
                ));
            }
            steps.push(PlanStep::RenamePartition {
                partition_id: p.id.clone(),
                filesystem: p.filesystem,
                new_label: trimmed.to_string(),
            });
            disk.partitions[idx].name = trimmed.to_string();
            disk.partitions[idx].label = Some(trimmed.to_string());
        }

        StagedOperation::ExpandVirtualDisk { new_total_bytes } => {
            if disk.image_path.is_none() {
                return Err(DiskExpertError::InvalidOperation(
                    "Only virtual disk images (.img) can be expanded in place".into(),
                ));
            }
            let target_bytes = new_total_bytes.div_ceil(MIB) * MIB;
            if target_bytes <= disk.total_bytes {
                return Err(DiskExpertError::InvalidOperation(format!(
                    "New virtual disk size ({}) must be larger than current size ({})",
                    crate::types::human_bytes(target_bytes),
                    crate::types::human_bytes(disk.total_bytes)
                )));
            }
            let new_total_sectors = target_bytes / ss;
            let new_last_usable = match disk.scheme {
                crate::types::PartitionScheme::Gpt => {
                    let arr_secs = crate::partition::gpt::GptTable::entry_array_sectors(
                        crate::partition::gpt::GPT_NUM_ENTRIES,
                        crate::partition::gpt::GPT_ENTRY_SIZE,
                        disk.sector_size,
                    );
                    new_total_sectors.saturating_sub(2 + arr_secs)
                }
                crate::types::PartitionScheme::Mbr => {
                    if new_total_sectors > u32::MAX as u64 {
                        return Err(DiskExpertError::InvalidPartitionTable(
                            "Expanded MBR disk exceeds 32-bit sector limit".into(),
                        ));
                    }
                    new_total_sectors.saturating_sub(1)
                }
                crate::types::PartitionScheme::Raw => new_total_sectors.saturating_sub(1),
            };
            steps.push(PlanStep::ExpandVirtualDisk {
                new_total_bytes: target_bytes,
            });
            disk.total_bytes = target_bytes;
            disk.total_sectors = new_total_sectors;
            disk.last_usable_lba = new_last_usable;
        }
    }

    for (i, p) in disk.partitions.iter_mut().enumerate() {
        p.index = i;
    }
    Ok(())
}

pub fn recompute_free_regions(disk: &mut DiskInfo) {
    disk.partitions.sort_by_key(|p| p.start_lba);
    let mut regions = Vec::new();
    let ss = disk.sector_size as u64;
    let mut cursor = disk.first_usable_lba.max(2048).min(disk.last_usable_lba);

    for p in &disk.partitions {
        if p.start_lba > cursor {
            let end = p.start_lba - 1;
            let size = (end - cursor + 1) * ss;
            if size >= MIB {
                regions.push(FreeRegion {
                    id: format!("free-{}", cursor),
                    start_lba: cursor,
                    end_lba: end,
                    size_bytes: size,
                });
            }
        }
        cursor = cursor.max(p.end_lba + 1);
    }

    if cursor <= disk.last_usable_lba {
        let size = (disk.last_usable_lba - cursor + 1) * ss;
        if size >= MIB {
            regions.push(FreeRegion {
                id: format!("free-{}", cursor),
                start_lba: cursor,
                end_lba: disk.last_usable_lba,
                size_bytes: size,
            });
        }
    }
    disk.free_regions = regions;
}
