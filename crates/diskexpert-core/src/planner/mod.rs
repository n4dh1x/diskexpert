pub mod simulator;

use crate::block::{BlockDevice, FileBlockDevice, SliceBlockDevice};
use crate::error::{DiskExpertError, Result};
use crate::fs::{engine_for, FsTarget, ProgressSink};
use crate::mover::journal::{default_journal_dir, list_incomplete_journals};
use crate::mover::{mark_journal_state, move_partition_data, MoveSpec, DEFAULT_MOVE_CHUNK_BYTES};
use crate::partition::alignment::{align_down_lba, align_up_lba};
use crate::partition::{gpt, MbrTable, PartitionTable};
use crate::planner::simulator::simulate_and_plan;
use crate::platform::{attach_raw_image, detach_if_attached, detach_image, unmount_disk};
use crate::probe::probe_filesystem;
use crate::types::{
    DiskInfo, DiskKind, ExecutionPlan, ExecutionSummary, FilesystemKind, FirstAidPartitionResult,
    FirstAidReport, ImageTransferReport, JournalState, PartitionInfo, PartitionScheme, PlanStep,
    ProgressEvent, ResizeLimits, StagedOperation,
};
use chrono::Utc;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Inspect a raw disk image file (`.img`) entirely in pure Rust (zero attach needed!).
pub fn inspect_disk_image(
    image_path: &Path,
    lab_id: Option<String>,
    display_name: Option<String>,
) -> Result<DiskInfo> {
    let mut dev = FileBlockDevice::open_image(image_path, true)?;
    let table = PartitionTable::read_from(&mut dev)?;
    let ss = dev.sector_size();
    let total_bytes = dev.total_bytes();
    let total_sectors = dev.total_sectors();

    let (disk_guid, first_usable, last_usable, raw_parts) = match &table {
        PartitionTable::Gpt(g) => (
            Some(gpt::format_guid(&g.disk_guid)),
            g.first_usable_lba,
            g.last_usable_lba,
            g.entries
                .iter()
                .enumerate()
                .map(|(idx, e)| {
                    (
                        idx,
                        e.name.clone(),
                        gpt::format_guid(&e.unique_guid),
                        Some(gpt::format_guid(&e.type_guid)),
                        e.starting_lba,
                        e.ending_lba,
                    )
                })
                .collect::<Vec<_>>(),
        ),
        PartitionTable::Mbr(m) => (
            None,
            2048u64.min(total_sectors),
            total_sectors.saturating_sub(1),
            m.entries
                .iter()
                .enumerate()
                .map(|(idx, e)| {
                    (
                        idx,
                        format!("Partition {}", idx + 1),
                        format!("MBR-SLOT-{}", e.slot),
                        None,
                        e.starting_lba,
                        e.ending_lba(),
                    )
                })
                .collect::<Vec<_>>(),
        ),
    };

    let mut partitions = Vec::new();
    for (idx, gpt_name, uuid_str, type_guid, start_lba, end_lba) in raw_parts {
        let size_bytes = (end_lba.saturating_sub(start_lba) + 1) * ss as u64;
        let offset_bytes = start_lba * ss as u64;
        let parsed_type_guid = type_guid
            .as_deref()
            .and_then(|s| gpt::parse_guid(s).ok());
        let sys_reason = parsed_type_guid
            .as_ref()
            .and_then(gpt::system_reserved_guid_reason);
        let probe = {
            let mut slice = SliceBlockDevice::new(&mut dev, offset_bytes, size_bytes)?;
            probe_filesystem(&mut slice).ok()
        };
        let mut fs = probe
            .as_ref()
            .map(|p| p.filesystem)
            .unwrap_or(FilesystemKind::Unknown);
        if parsed_type_guid == Some(gpt::EFI_SYSTEM) {
            fs = FilesystemKind::Efi;
        }
        let label = probe.as_ref().and_then(|p| p.label.clone());
        let target = FsTarget {
            container_path: image_path.to_path_buf(),
            os_device_node: None,
            partition_start_lba: start_lba,
            partition_len_bytes: size_bytes,
            sector_size: ss,
        };
        let (used_bytes, free_bytes, is_dirty, inspected_label) = match fs {
            FilesystemKind::ExFat | FilesystemKind::Fat32 => {
                if let Some(eng) = engine_for(fs) {
                    if let Ok(ins) = eng.inspect(&target) {
                        (Some(ins.used_bytes), Some(ins.free_bytes), ins.is_dirty, ins.label)
                    } else {
                        (None, None, false, None)
                    }
                } else {
                    (None, None, false, None)
                }
            }
            _ => (None, None, false, None),
        };
        let final_label = inspected_label.or(label);
        let display_name = final_label
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if gpt_name.is_empty() {
                    format!("Partition {}", idx + 1)
                } else {
                    gpt_name.clone()
                }
            });

        let eng_caps = engine_for(fs).map(|e| e.capabilities());
        let is_sys = fs == FilesystemKind::Efi || sys_reason.is_some();
        partitions.push(PartitionInfo {
            id: uuid_str.clone(),
            index: idx,
            name: display_name,
            label: final_label,
            uuid: uuid_str,
            type_guid,
            start_lba,
            end_lba,
            size_bytes,
            used_bytes,
            free_bytes,
            filesystem: fs,
            device_node: None,
            mount_point: None,
            is_boot_volume: false,
            is_system_reserved: is_sys,
            is_dirty,
            can_shrink: !is_sys && eng_caps.as_ref().map(|c| c.can_shrink).unwrap_or(false),
            can_grow: !is_sys && eng_caps.as_ref().map(|c| c.can_grow).unwrap_or(false),
            can_move: !is_sys && eng_caps.as_ref().map(|c| c.can_move).unwrap_or(false),
            min_size_bytes: None,
            protection_reason: sys_reason.map(|s| s.to_string()),
        });
    }

    let file_name = display_name.unwrap_or_else(|| {
        image_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "disk.img".to_string())
    });

    Ok(DiskInfo {
        id: lab_id
            .clone()
            .unwrap_or_else(|| image_path.to_string_lossy().to_string()),
        name: file_name,
        device_path: image_path.to_string_lossy().to_string(),
        image_path: Some(image_path.to_string_lossy().to_string()),
        kind: DiskKind::VirtualImage,
        scheme: table.scheme(),
        sector_size: ss,
        total_bytes,
        total_sectors,
        first_usable_lba: first_usable,
        last_usable_lba: last_usable,
        disk_guid,
        is_boot_disk: false,
        is_read_only: false,
        is_mounted: false,
        partitions,
        free_regions: table.free_regions(),
        lab_id,
        protection_reason: None,
    })
}

pub fn build_plan(disk: &DiskInfo, operations: &[StagedOperation]) -> Result<ExecutionPlan> {
    let sim = simulate_and_plan(disk, operations);
    if !sim.errors.is_empty() {
        return Err(DiskExpertError::InvalidOperation(sim.errors.join("; ")));
    }
    Ok(sim.plan)
}

pub fn compute_resize_limits(disk: &DiskInfo, partition_id: &str) -> Result<ResizeLimits> {
    let mut sorted_disk = disk.clone();
    sorted_disk.partitions.sort_by_key(|p| p.start_lba);
    let idx = sorted_disk
        .partitions
        .iter()
        .position(|p| p.id == partition_id || p.name == partition_id)
        .ok_or_else(|| DiskExpertError::InvalidOperation("Partition not found".into()))?;
    let p = &sorted_disk.partitions[idx];
    let reach = simulator::compute_upsize_bounds(&sorted_disk, idx);

    let container = sorted_disk
        .image_path
        .clone()
        .unwrap_or_else(|| sorted_disk.device_path.clone());
    let eng = engine_for(p.filesystem).ok_or_else(|| {
        DiskExpertError::UnsupportedFilesystem(p.filesystem.display_name().to_string())
    })?;
    let needs_attach = sorted_disk.image_path.is_some()
        && p.device_node.is_none()
        && matches!(
            p.filesystem,
            FilesystemKind::Ext2
                | FilesystemKind::Ext3
                | FilesystemKind::Ext4
                | FilesystemKind::Ntfs
                | FilesystemKind::Apfs
                | FilesystemKind::HfsPlus
        );
    let container_path = PathBuf::from(&container);
    let is_image = sorted_disk.image_path.is_some();
    let mut lim = with_optional_attach(&container_path, needs_attach, p.index, |node| {
        let resolved_node = p.device_node.clone().or(node).or_else(|| {
            if !is_image {
                physical_partition_node(&container_path, p.index)
            } else {
                None
            }
        });
        let tgt = FsTarget {
            container_path: container_path.clone(),
            os_device_node: resolved_node,
            partition_start_lba: p.start_lba,
            partition_len_bytes: p.size_bytes,
            sector_size: sorted_disk.sector_size,
        };
        eng.limits(&tgt, reach.max_bytes_total)
    })?;

    lim.max_bytes = lim.max_bytes.max(reach.max_bytes_total).max(p.size_bytes);
    if reach.max_bytes_total > reach.max_bytes_without_move {
        let extra = crate::types::human_bytes(reach.max_bytes_total - reach.max_bytes_without_move);
        let extra_note = if reach.downstream_shift_count > 0 && reach.min_start_lba < p.start_lba {
            format!(
                "Includes {} reachable by shifting {} downstream partition(s) and reclaiming preceding free space.",
                extra, reach.downstream_shift_count
            )
        } else if reach.downstream_shift_count > 0 {
            format!(
                "Includes {} reachable by auto-shifting {} downstream partition(s) right.",
                extra, reach.downstream_shift_count
            )
        } else {
            format!(
                "Includes {} reachable by reclaiming preceding free space.",
                extra
            )
        };
        lim.note = Some(match lim.note {
            Some(existing) if !existing.is_empty() => format!("{} {}", existing, extra_note),
            _ => extra_note,
        });
    }
    Ok(lim)
}

struct StepProgressBridge<'a, F> {
    job_id: &'a str,
    step_index: usize,
    total_steps: usize,
    cb: &'a mut F,
}

impl<'a, F: FnMut(ProgressEvent)> ProgressSink for StepProgressBridge<'a, F> {
    fn on_progress(&mut self, percent: f64, phase: &str, message: &str) {
        (self.cb)(ProgressEvent {
            job_id: self.job_id.to_string(),
            step_index: self.step_index,
            total_steps: self.total_steps,
            percent,
            phase: phase.to_string(),
            message: message.to_string(),
            throughput_bps: None,
            wal_checkpoint: None,
        });
    }
}

fn plan_requires_raw_disk_access(plan: &ExecutionPlan) -> bool {
    plan.steps.iter().any(|step| match step {
        PlanStep::AppleResize { .. }
        | PlanStep::AppleSplit { .. }
        | PlanStep::VerifyPartitionTable => false,
        PlanStep::CheckFs { filesystem, .. } | PlanStep::VerifyFs { filesystem, .. } => {
            !matches!(filesystem, FilesystemKind::Apfs | FilesystemKind::HfsPlus)
        }
        _ => true,
    })
}

fn open_device_rw(target_path: &Path, is_image: bool) -> Result<FileBlockDevice> {
    if is_image {
        return FileBlockDevice::open_image(target_path, false);
    }
    for attempt in 0..4 {
        match FileBlockDevice::open_image(target_path, false) {
            Ok(dev) => return Ok(dev),
            Err(DiskExpertError::Io(ref e)) if e.raw_os_error() == Some(16) && attempt < 3 => {
                let _ = unmount_disk(&target_path.to_string_lossy());
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Err(e) => return Err(e),
        }
    }
    FileBlockDevice::open_image(target_path, false)
}

fn wipe_partition_edges(
    dev: &mut FileBlockDevice,
    start_lba: u64,
    len_bytes: u64,
    sector_size: u32,
) -> Result<()> {
    let mut slice = SliceBlockDevice::new(dev, start_lba * sector_size as u64, len_bytes)?;
    let head_len = len_bytes.min(1024 * 1024) as usize;
    if head_len > 0 {
        let zeros = vec![0u8; head_len];
        slice.write_all_at(0, &zeros)?;
    }
    if len_bytes > 2 * 1024 * 1024 {
        let tail_len = 65536usize;
        let zeros = vec![0u8; tail_len];
        slice.write_all_at(len_bytes - tail_len as u64, &zeros)?;
    }
    slice.flush()?;
    Ok(())
}

fn wait_for_partition_node(target_path: &Path, p_idx: usize) {
    if let Some(node) = physical_partition_node(target_path, p_idx) {
        let p = Path::new(&node);
        for _ in 0..25 {
            if p.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        #[cfg(target_os = "macos")]
        {
            if p.exists() {
                let dev_id = node.trim_start_matches("/dev/");
                for _ in 0..10 {
                    if crate::platform::macos::diskutil_info(dev_id).is_ok() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
    }
}

fn resolve_step_node(target_path: &Path, is_image: bool, p_idx: usize, node: Option<String>) -> Option<String> {
    node.or_else(|| {
        if !is_image {
            physical_partition_node(target_path, p_idx)
        } else {
            None
        }
    })
}

/// Execute an `ExecutionPlan` against either a `.img` Virtual Disk or a physical device path.
/// Enforces the critical macOS rule: NEVER hold `hdiutil` attached while performing raw Rust file I/O.
pub fn execute_plan<F: FnMut(ProgressEvent)>(
    target_path: &Path,
    is_image: bool,
    plan: &ExecutionPlan,
    dry_run: bool,
    mut on_event: F,
) -> Result<ExecutionSummary> {
    if !is_image {
        crate::platform::assert_device_writable(target_path)?;
    }

    let raw_access = plan_requires_raw_disk_access(plan);

    let journal_dir = default_journal_dir();
    if !dry_run {
        let incomplete = list_incomplete_journals(&journal_dir)?;
        if let Some(j) = incomplete
            .iter()
            .find(|j| j.target_path == target_path.to_string_lossy())
        {
            return Err(DiskExpertError::JournalRecoveryRequired {
                journal_id: j.id.clone(),
            });
        }
    }

    // Hard defense-in-depth check: even hand-crafted ExecutionPlans cannot mutate
    // EFI, Apple_APFS_ISC, Apple_APFS_Recovery, Apple_Boot, MSR, WinRE, or BIOS Boot entries.
    for step in &plan.steps {
        let maybe_pid = match step {
            PlanStep::ShrinkFs { partition_id, .. }
            | PlanStep::GrowFs { partition_id, .. }
            | PlanStep::UpdatePartitionBounds { partition_id, .. }
            | PlanStep::MovePartitionData { partition_id, .. }
            | PlanStep::FixupAfterMove { partition_id, .. }
            | PlanStep::DeletePartition { partition_id, .. }
            | PlanStep::FormatPartition { partition_id, .. }
            | PlanStep::RenamePartition { partition_id, .. }
            | PlanStep::AppleResize { partition_id, .. }
            | PlanStep::AppleSplit { partition_id, .. } => Some(partition_id.as_str()),
            _ => None,
        };
        if let Some(pid) = maybe_pid {
            assert_partition_not_system_reserved(target_path, pid)?;
        }
    }

    let job_id = Uuid::new_v4().to_string();
    let total_steps = plan.steps.len();
    let mut logs = Vec::new();
    let verification_passed = true;

    if is_image && !dry_run {
        let _ = detach_if_attached(target_path);
    } else if !is_image && !dry_run && raw_access {
        unmount_disk(&target_path.to_string_lossy())?;
        // Step-0 pre-flight: probe raw device read access before running Step 1
        // (e.g., AppleResize via storagekitd) so macOS TCC EPERM aborts cleanly
        // at 0% with zero partial partition mutations.
        if let Err(e) = FileBlockDevice::open_image(target_path, true) {
            let _ = crate::platform::mount_disk(&target_path.to_string_lossy());
            return Err(e);
        }
    }

    let exec_res: Result<()> = (|| {
    for (idx, step) in plan.steps.iter().enumerate() {
        let desc = step.description();
        logs.push(format!("[{}/{}] {}", idx + 1, total_steps, desc));
        on_event(ProgressEvent {
            job_id: job_id.clone(),
            step_index: idx,
            total_steps,
            percent: (idx as f64 / total_steps.max(1) as f64) * 100.0,
            phase: "Starting step".to_string(),
            message: desc.clone(),
            throughput_bps: None,
            wal_checkpoint: None,
        });

        match step {
            PlanStep::CheckFs {
                partition_id,
                filesystem,
                repair,
            } => {
                if !is_image && !dry_run && *repair {
                    let _ = unmount_disk(&target_path.to_string_lossy());
                }
                if let Some((start_lba, len_bytes, ss, p_idx)) =
                    locate_partition(target_path, is_image, partition_id)?
                {
                    if let Some(eng) = engine_for(*filesystem) {
                        let needs_node = matches!(
                            filesystem,
                            FilesystemKind::Ext2
                                | FilesystemKind::Ext3
                                | FilesystemKind::Ext4
                                | FilesystemKind::Ntfs
                                | FilesystemKind::Apfs
                                | FilesystemKind::HfsPlus
                        );
                        let res = with_optional_attach(
                            target_path,
                            is_image && needs_node,
                            p_idx,
                            |node| {
                                let tgt = FsTarget {
                                    container_path: target_path.to_path_buf(),
                                    os_device_node: resolve_step_node(target_path, is_image, p_idx, node),
                                    partition_start_lba: start_lba,
                                    partition_len_bytes: len_bytes,
                                    sector_size: ss,
                                };
                                eng.check(&tgt, *repair && !dry_run)
                            },
                        )?;
                        logs.push(format!("  -> {}", res.details.lines().next().unwrap_or("ok")));
                        if !res.clean {
                            return Err(DiskExpertError::FsCorrupted(res.details));
                        }
                    }
                }
            }

            PlanStep::ShrinkFs {
                partition_id,
                filesystem,
                target_bytes,
            }
            | PlanStep::GrowFs {
                partition_id,
                filesystem,
                target_bytes,
            } => {
                if !is_image && !dry_run {
                    let _ = unmount_disk(&target_path.to_string_lossy());
                }
                let (start_lba, len_bytes, ss, p_idx) =
                    locate_partition(target_path, is_image, partition_id)?.ok_or_else(|| {
                        DiskExpertError::InvalidOperation(format!(
                            "Partition '{}' not found during resize",
                            partition_id
                        ))
                    })?;
                let eng = engine_for(*filesystem).ok_or_else(|| {
                    DiskExpertError::UnsupportedFilesystem(filesystem.display_name().to_string())
                })?;
                let needs_node = matches!(
                    filesystem,
                    FilesystemKind::Ext2
                        | FilesystemKind::Ext3
                        | FilesystemKind::Ext4
                        | FilesystemKind::Ntfs
                );
                let rep = with_optional_attach(
                    target_path,
                    is_image && needs_node,
                    p_idx,
                    |node| {
                        let tgt = FsTarget {
                            container_path: target_path.to_path_buf(),
                            os_device_node: resolve_step_node(target_path, is_image, p_idx, node),
                            partition_start_lba: start_lba,
                            partition_len_bytes: len_bytes.max(*target_bytes),
                            sector_size: ss,
                        };
                        let mut bridge = StepProgressBridge {
                            job_id: &job_id,
                            step_index: idx,
                            total_steps,
                            cb: &mut on_event,
                        };
                        eng.resize(&tgt, *target_bytes, dry_run, &mut bridge)
                    },
                )?;
                logs.push(format!("  -> {}", rep.message));
            }

            PlanStep::UpdatePartitionBounds {
                partition_id,
                new_start_lba,
                new_end_lba,
            } => {
                if !dry_run {
                    let mut dev = open_device_rw(target_path, is_image)?;
                    let mut table = PartitionTable::read_from(&mut dev)?;
                    let p_idx = find_table_index(&table, partition_id)?;
                    table.set_partition_bounds(p_idx, *new_start_lba, *new_end_lba)?;
                    table.write_to(&mut dev)?;
                    drop(dev);
                    if !is_image {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    logs.push(format!(
                        "  -> Partition table updated to {}..={}",
                        new_start_lba, new_end_lba
                    ));
                }
            }

            PlanStep::MovePartitionData {
                partition_id,
                filesystem,
                old_start_lba,
                new_start_lba,
                len_bytes,
            } => {
                if !dry_run {
                    let mut dev = open_device_rw(target_path, is_image)?;
                    let table = PartitionTable::read_from(&mut dev)?;
                    let p_idx = find_table_index(&table, partition_id)?;
                    let disk_guid = match &table {
                        PartitionTable::Gpt(g) => Some(gpt::format_guid(&g.disk_guid)),
                        PartitionTable::Mbr(_) => None,
                    };
                    let spec = MoveSpec {
                        target_path: target_path.to_string_lossy().to_string(),
                        disk_guid,
                        partition_index: p_idx,
                        partition_guid: Some(partition_id.clone()),
                        filesystem: *filesystem,
                        old_start_lba: *old_start_lba,
                        new_start_lba: *new_start_lba,
                        len_bytes: *len_bytes,
                        chunk_size: DEFAULT_MOVE_CHUNK_BYTES,
                    };
                    let mut bridge = StepProgressBridge {
                        job_id: &job_id,
                        step_index: idx,
                        total_steps,
                        cb: &mut on_event,
                    };
                    let journal = move_partition_data(&mut dev, &journal_dir, &spec, None, &mut bridge)?;
                    mark_journal_state(&journal_dir, &journal.id, JournalState::Completed)?;
                    logs.push(format!(
                        "  -> Moved {} chunks safely (WAL journal {} completed)",
                        journal.total_chunks, journal.id
                    ));
                }
            }

            PlanStep::FixupAfterMove {
                partition_id,
                filesystem,
                new_start_lba,
            } => {
                if !dry_run {
                    if !is_image {
                        let _ = unmount_disk(&target_path.to_string_lossy());
                    }
                    let (_, len_bytes, ss, _) =
                        locate_partition(target_path, is_image, partition_id)?.ok_or_else(|| {
                            DiskExpertError::InvalidOperation("Partition missing during fixup".into())
                        })?;
                    if let Some(eng) = engine_for(*filesystem) {
                        let tgt = FsTarget {
                            container_path: target_path.to_path_buf(),
                            os_device_node: None,
                            partition_start_lba: *new_start_lba,
                            partition_len_bytes: len_bytes,
                            sector_size: ss,
                        };
                        eng.fixup_after_move(&tgt, *new_start_lba)?;
                        logs.push("  -> Patched partition offset & checksums".into());
                    }
                }
            }

            PlanStep::CreatePartition {
                partition_id,
                start_lba,
                end_lba,
                filesystem,
                label,
            } => {
                if !dry_run {
                    let mut dev = open_device_rw(target_path, is_image)?;
                    let mut table = PartitionTable::read_from(&mut dev)?;
                    let parsed_guid = gpt::parse_guid(partition_id).ok();
                    // Stage Microsoft Basic Data on macOS before `diskutil apfs create`; macOS rejects
                    // slices already typed Apple_APFS with -69614 ("already in use by APFS").
                    let table_fs = if cfg!(target_os = "macos") && *filesystem == FilesystemKind::Apfs {
                        FilesystemKind::ExFat
                    } else {
                        *filesystem
                    };
                    let new_idx =
                        table.add_partition_with_id(table_fs, parsed_guid, *start_lba, *end_lba, label)?;
                    let ss = dev.sector_size();
                    let part_len = (end_lba.saturating_sub(*start_lba) + 1) * ss as u64;
                    wipe_partition_edges(&mut dev, *start_lba, part_len, ss)?;
                    table.write_to(&mut dev)?;
                    drop(dev);
                    if !is_image {
                        wait_for_partition_node(target_path, new_idx);
                    }
                    logs.push(format!(
                        "  -> Added {} partition '{}' (LBA {}..={})",
                        filesystem.display_name(),
                        label,
                        start_lba,
                        end_lba
                    ));
                }
            }

            PlanStep::DeletePartition {
                partition_id,
                label: _,
            } => {
                if !dry_run {
                    let mut dev = open_device_rw(target_path, is_image)?;
                    let mut table = PartitionTable::read_from(&mut dev)?;
                    let p_idx = find_table_index(&table, partition_id)?;
                    table.delete_partition(p_idx)?;
                    table.write_to(&mut dev)?;
                    drop(dev);
                    if !is_image {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    logs.push("  -> Deleted partition entry".into());
                }
            }

            PlanStep::FormatPartition {
                partition_id,
                filesystem,
                label,
                start_lba,
            } => {
                if !dry_run {
                    let located = locate_partition(target_path, is_image, partition_id)?
                        .or_else(|| {
                            start_lba.and_then(|s| locate_partition_by_start_lba(target_path, s).ok().flatten())
                        })
                        .ok_or_else(|| {
                            DiskExpertError::InvalidOperation(format!(
                                "Partition '{}' to format not found on disk",
                                partition_id
                            ))
                        })?;
                    let (p_start, p_len, p_ss, p_idx) = located;
                    let eng = engine_for(*filesystem).ok_or_else(|| {
                        DiskExpertError::UnsupportedFilesystem(filesystem.display_name().to_string())
                    })?;

                    #[cfg(target_os = "macos")]
                    if !is_image {
                        if let Some(node) = physical_partition_node(target_path, p_idx) {
                            if let Some(cref) = crate::platform::macos::apfs_container_for_store(&node) {
                                let _ = crate::fs::tools::run_tool(
                                    "diskutil",
                                    &["apfs", "deleteContainer", &cref, "ExFAT", "DXSTAGE", "0"],
                                );
                                let _ = unmount_disk(&target_path.to_string_lossy());
                            }
                        }
                    }

                    // Wipe stale superblocks and sync GPT type GUID/name BEFORE attaching `.img`
                    let mut dev = open_device_rw(target_path, is_image)?;
                    wipe_partition_edges(&mut dev, p_start, p_len, p_ss)?;
                    if let Ok(PartitionTable::Gpt(mut g)) = PartitionTable::read_from(&mut dev) {
                        if let Some(entry) = g.entries.get_mut(p_idx) {
                            let want_guid =
                                if cfg!(target_os = "macos") && *filesystem == FilesystemKind::Apfs {
                                    gpt::MICROSOFT_BASIC_DATA
                                } else {
                                    filesystem.default_gpt_type_guid()
                                };
                            if entry.type_guid != want_guid || entry.name != *label {
                                entry.type_guid = want_guid;
                                entry.name = label.clone();
                                g.write_to(&mut dev)?;
                            }
                        }
                    }
                    drop(dev);
                    if !is_image {
                        wait_for_partition_node(target_path, p_idx);
                    }

                    with_optional_attach(target_path, is_image, p_idx, |node| {
                        let resolved_node = node.or_else(|| {
                            if !is_image {
                                physical_partition_node(target_path, p_idx)
                            } else {
                                None
                            }
                        });
                        if !is_image {
                            if let Some(ref rn) = resolved_node {
                                let _ = crate::platform::unmount_partition(rn);
                            }
                        }
                        let tgt = FsTarget {
                            container_path: target_path.to_path_buf(),
                            os_device_node: resolved_node,
                            partition_start_lba: p_start,
                            partition_len_bytes: p_len,
                            sector_size: p_ss,
                        };
                        eng.format(&tgt, label)
                    })?;
                    logs.push(format!(
                        "  -> Formatted partition #{} as {} ('{}')",
                        p_idx + 1,
                        filesystem.display_name(),
                        label
                    ));
                }
            }

            PlanStep::EraseDisk {
                scheme,
                filesystem,
                label,
                zero_headers,
            } => {
                if !dry_run {
                    let mut dev = open_device_rw(target_path, is_image)?;
                    let ss = dev.sector_size();
                    let total_bytes = dev.total_bytes();
                    let wipe_bytes = if *zero_headers {
                        (2 * 1024 * 1024u64).min(total_bytes)
                    } else {
                        (256 * 1024u64).min(total_bytes)
                    };
                    let zeros = vec![0u8; wipe_bytes as usize];
                    dev.write_all_at(0, &zeros)?;
                    if total_bytes > wipe_bytes * 2 {
                        dev.write_all_at(total_bytes - wipe_bytes, &zeros)?;
                    }
                    dev.flush()?;

                    let mut table = match scheme {
                        PartitionScheme::Mbr => {
                            PartitionTable::Mbr(MbrTable::create_new(total_bytes, ss))
                        }
                        _ => PartitionTable::Gpt(gpt::GptTable::create_new(total_bytes, ss)?),
                    };

                    let created_geom = if let Some(fs) = filesystem {
                        let start = align_up_lba(table.first_usable_lba().max(2048), ss);
                        let end = align_down_lba(table.last_usable_lba(), ss)
                            .saturating_sub(1)
                            .max(start + 2048);
                        let table_fs = if cfg!(target_os = "macos") && *fs == FilesystemKind::Apfs {
                            FilesystemKind::ExFat
                        } else {
                            *fs
                        };
                        table.add_partition(table_fs, start, end, label)?;
                        Some((*fs, start, (end - start + 1) * ss as u64))
                    } else {
                        None
                    };
                    table.write_to(&mut dev)?;
                    drop(dev);
                    if !is_image {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }

                    if let Some((fs, start, len_bytes)) = created_geom {
                        let eng = engine_for(fs).ok_or_else(|| {
                            DiskExpertError::UnsupportedFilesystem(fs.display_name().to_string())
                        })?;
                        with_optional_attach(target_path, is_image, 0, |node| {
                            let resolved = node.or_else(|| {
                                if !is_image {
                                    physical_partition_node(target_path, 0)
                                } else {
                                    None
                                }
                            });
                            let tgt = FsTarget {
                                container_path: target_path.to_path_buf(),
                                os_device_node: resolved,
                                partition_start_lba: start,
                                partition_len_bytes: len_bytes,
                                sector_size: ss,
                            };
                            eng.format(&tgt, label)
                        })?;
                        logs.push(format!(
                            "  -> Erased disk as {:?} and formatted {} ('{}')",
                            scheme,
                            fs.display_name(),
                            label
                        ));
                    } else {
                        logs.push(format!("  -> Erased disk to blank {:?}", scheme));
                    }
                }
            }

            PlanStep::RenamePartition {
                partition_id,
                filesystem,
                new_label,
            } => {
                if !dry_run {
                    let (start_lba, len_bytes, ss, p_idx) =
                        locate_partition(target_path, is_image, partition_id)?.ok_or_else(|| {
                            DiskExpertError::InvalidOperation(format!(
                                "Partition '{}' not found for rename",
                                partition_id
                            ))
                        })?;
                    // Update GPT entry name when GPT
                    let mut dev = open_device_rw(target_path, is_image)?;
                    if let Ok(PartitionTable::Gpt(mut g)) = PartitionTable::read_from(&mut dev) {
                        if let Some(entry) = g.entries.get_mut(p_idx) {
                            entry.name = new_label.clone();
                            g.write_to(&mut dev)?;
                        }
                    }
                    drop(dev);

                    if let Some(eng) = engine_for(*filesystem) {
                        let needs_node = !matches!(
                            filesystem,
                            FilesystemKind::ExFat | FilesystemKind::Fat32
                        );
                        with_optional_attach(
                            target_path,
                            is_image && needs_node,
                            p_idx,
                            |node| {
                                let resolved = node.or_else(|| {
                                    if !is_image {
                                        physical_partition_node(target_path, p_idx)
                                    } else {
                                        None
                                    }
                                });
                                let tgt = FsTarget {
                                    container_path: target_path.to_path_buf(),
                                    os_device_node: resolved,
                                    partition_start_lba: start_lba,
                                    partition_len_bytes: len_bytes,
                                    sector_size: ss,
                                };
                                eng.rename(&tgt, new_label)
                            },
                        )?;
                    }
                    logs.push(format!("  -> Renamed partition to '{}'", new_label));
                }
            }

            PlanStep::AppleResize {
                partition_id,
                filesystem,
                target_bytes,
            } => {
                if !dry_run {
                    let (start_lba, len_bytes, ss, p_idx) =
                        locate_partition(target_path, is_image, partition_id)?.ok_or_else(|| {
                            DiskExpertError::InvalidOperation("APFS/HFS+ partition not found".into())
                        })?;
                    let eng = engine_for(*filesystem).unwrap();
                    with_optional_attach(target_path, is_image, p_idx, |node| {
                        let tgt = FsTarget {
                            container_path: target_path.to_path_buf(),
                            os_device_node: resolve_step_node(target_path, is_image, p_idx, node),
                            partition_start_lba: start_lba,
                            partition_len_bytes: len_bytes,
                            sector_size: ss,
                        };
                        let mut bridge = StepProgressBridge {
                            job_id: &job_id,
                            step_index: idx,
                            total_steps,
                            cb: &mut on_event,
                        };
                        eng.resize(&tgt, *target_bytes, false, &mut bridge)
                    })?;
                }
            }

            PlanStep::AppleSplit {
                partition_id,
                filesystem,
                target_bytes,
                new_filesystem,
                new_label,
            } => {
                if !dry_run {
                    let (_, _, _, p_idx) =
                        locate_partition(target_path, is_image, partition_id)?.ok_or_else(|| {
                            DiskExpertError::InvalidOperation("APFS/HFS+ partition not found".into())
                        })?;
                    let needs_reformat = matches!(
                        new_filesystem,
                        FilesystemKind::Ntfs
                            | FilesystemKind::Ext2
                            | FilesystemKind::Ext3
                            | FilesystemKind::Ext4
                    );
                    let (fs_pers, stage_label) = match new_filesystem {
                        FilesystemKind::ExFat => ("ExFAT", new_label.as_str()),
                        FilesystemKind::Fat32 => ("MS-DOS", new_label.as_str()),
                        FilesystemKind::Apfs => ("APFS", new_label.as_str()),
                        FilesystemKind::HfsPlus => ("JHFS+", new_label.as_str()),
                        _ => ("ExFAT", "DXSTAGE"),
                    };
                    with_optional_attach(target_path, is_image, p_idx, |node| {
                        let node_str = resolve_step_node(target_path, is_image, p_idx, node)
                            .ok_or_else(|| {
                                DiskExpertError::InvalidOperation(
                                    "Missing device node for split".into(),
                                )
                            })?;
                        let sz = format!("{}B", target_bytes);
                        let args = if *filesystem == FilesystemKind::Apfs {
                            vec!["apfs", "resizeContainer", &node_str, &sz, fs_pers, stage_label, "0"]
                        } else {
                            vec!["resizeVolume", &node_str, &sz, fs_pers, stage_label, "0"]
                        };
                        let out = crate::fs::tools::run_tool("diskutil", &args)?;
                        if !out.success {
                            return Err(DiskExpertError::CommandFailed {
                                cmd: format!("diskutil {}", args.join(" ")),
                                stderr: out.combined(),
                            });
                        }
                        if needs_reformat {
                            std::thread::sleep(std::time::Duration::from_millis(500));
                            let new_slice_idx = p_idx + 1;
                            if let Some(new_node) = physical_partition_node(target_path, new_slice_idx) {
                                let _ = crate::platform::unmount_partition(&new_node);
                                let new_eng = engine_for(*new_filesystem).ok_or_else(|| {
                                    DiskExpertError::UnsupportedFilesystem(
                                        new_filesystem.display_name().into(),
                                    )
                                })?;
                                let fmt_tgt = FsTarget {
                                    container_path: target_path.to_path_buf(),
                                    os_device_node: Some(new_node),
                                    partition_start_lba: 0,
                                    partition_len_bytes: 0,
                                    sector_size: 512,
                                };
                                new_eng.format(&fmt_tgt, new_label)?;
                                if new_filesystem.is_ext() {
                                    if let Ok(mut dev) = FileBlockDevice::open_image(target_path, false) {
                                        if let Ok(PartitionTable::Gpt(mut g)) = PartitionTable::read_from(&mut dev) {
                                            if let Some(entry) = g.entries.get_mut(new_slice_idx) {
                                                entry.type_guid = gpt::LINUX_FILESYSTEM;
                                                entry.name = new_label.clone();
                                                let _ = g.write_to(&mut dev);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        Ok(())
                    })?;
                }
            }

            PlanStep::VerifyFs {
                partition_id,
                filesystem,
            } => {
                if let Some((start_lba, len_bytes, ss, p_idx)) =
                    locate_partition(target_path, is_image, partition_id)?
                {
                    if let Some(eng) = engine_for(*filesystem) {
                        let res = with_optional_attach(target_path, is_image, p_idx, |node| {
                            let tgt = FsTarget {
                                container_path: target_path.to_path_buf(),
                                os_device_node: resolve_step_node(target_path, is_image, p_idx, node),
                                partition_start_lba: start_lba,
                                partition_len_bytes: len_bytes,
                                sector_size: ss,
                            };
                            eng.check(&tgt, false)
                        })?;
                        logs.push(format!("  -> Verify clean={}", res.clean));
                        if !res.clean {
                            return Err(DiskExpertError::VerificationFailed(res.details));
                        }
                    }
                }
            }

            PlanStep::VerifyPartitionTable => {
                if !dry_run {
                    match FileBlockDevice::open_image(target_path, true) {
                        Ok(mut dev) => {
                            let table = PartitionTable::read_from(&mut dev)?;
                            if let PartitionTable::Gpt(g) = table {
                                g.validate()?;
                            }
                            logs.push("  -> Partition table CRC32 and bounds verified".into());
                        }
                        Err(DiskExpertError::Io(ref e))
                            if !is_image && e.kind() == std::io::ErrorKind::PermissionDenied =>
                        {
                            #[cfg(target_os = "macos")]
                            {
                                let dev_id = target_path
                                    .to_string_lossy()
                                    .trim_start_matches("/dev/")
                                    .to_string();
                                let norm = dev_id
                                    .strip_prefix("rdisk")
                                    .map(|r| format!("disk{}", r))
                                    .unwrap_or(dev_id);
                                let info = crate::platform::macos::diskutil_info(&norm)?;
                                if info.get("Content").and_then(|v| v.as_string()).is_some() {
                                    logs.push("  -> Partition scheme verified via diskutil".into());
                                } else {
                                    return Err(DiskExpertError::VerificationFailed(
                                        "diskutil returned no partition scheme".into(),
                                    ));
                                }
                            }
                            #[cfg(not(target_os = "macos"))]
                            {
                                return Err(DiskExpertError::Io(std::io::Error::new(
                                    e.kind(),
                                    e.to_string(),
                                )));
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
            }

            PlanStep::ExpandVirtualDisk { new_total_bytes } => {
                if !is_image {
                    return Err(DiskExpertError::InvalidOperation(
                        "Cannot expand a physical disk device".into(),
                    ));
                }
                if !dry_run {
                    let mut dev = FileBlockDevice::open_image(target_path, false)?;
                    let ss = dev.sector_size();
                    let old_total_bytes = dev.total_bytes();
                    let old_total_sectors = dev.total_sectors();
                    if *new_total_bytes <= old_total_bytes {
                        return Err(DiskExpertError::InvalidOperation(format!(
                            "Expanded size ({}) must exceed current image size ({})",
                            new_total_bytes, old_total_bytes
                        )));
                    }
                    let mut table = PartitionTable::read_from(&mut dev)?;
                    // Zero out the old backup GPT entry array + header so no stale header remains in free space
                    if let PartitionTable::Gpt(ref g) = table {
                        let arr_secs = gpt::GptTable::entry_array_sectors(
                            g.num_entries,
                            g.entry_size,
                            g.sector_size,
                        );
                        let wipe_start = old_total_sectors.saturating_sub(1 + arr_secs) * ss as u64;
                        let wipe_len = ((1 + arr_secs) * ss as u64) as usize;
                        let zeros = vec![0u8; wipe_len];
                        dev.write_all_at(wipe_start, &zeros)?;
                        dev.flush()?;
                    }
                    drop(dev);

                    std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(target_path)?
                        .set_len(*new_total_bytes)?;

                    let mut dev = FileBlockDevice::open_image(target_path, false)?;
                    table.expand_to_sectors(dev.total_sectors())?;
                    table.write_to(&mut dev)?;
                    logs.push(format!(
                        "  -> Expanded virtual disk image to {} and relocated partition table",
                        crate::types::human_bytes(*new_total_bytes)
                    ));
                }
            }
        }
    }
    Ok(())
    })();

    if !is_image && !dry_run && raw_access {
        let _ = crate::platform::mount_disk(&target_path.to_string_lossy());
    }
    exec_res?;

    on_event(ProgressEvent {
        job_id: job_id.clone(),
        step_index: total_steps,
        total_steps,
        percent: 100.0,
        phase: "Done".to_string(),
        message: if dry_run {
            "Dry-run completed cleanly".to_string()
        } else {
            "All operations completed and verified".to_string()
        },
        throughput_bps: None,
        wal_checkpoint: None,
    });

    Ok(ExecutionSummary {
        job_id,
        dry_run,
        success: true,
        steps_completed: total_steps,
        total_steps,
        logs,
        verification_passed,
    })
}

fn with_optional_attach<T, F: FnOnce(Option<String>) -> Result<T>>(
    target_path: &Path,
    should_attach: bool,
    partition_index: usize,
    f: F,
) -> Result<T> {
    if !should_attach {
        return f(None);
    }
    let attached = attach_raw_image(target_path)?;
    let node = attached
        .partition_nodes
        .iter()
        .find(|(idx, _)| *idx == partition_index)
        .map(|(_, n)| n.clone());
    let res = f(node);
    let _ = detach_image(&attached.whole_disk_node);
    res
}

fn parse_bsd_slice_index(partition_id: &str) -> Option<usize> {
    let trimmed = partition_id.trim_start_matches("/dev/");
    let rest = trimmed
        .strip_prefix("rdisk")
        .or_else(|| trimmed.strip_prefix("disk"))?;
    let (_, slice_part) = rest.split_once('s')?;
    let num: usize = slice_part.parse().ok()?;
    num.checked_sub(1)
}

fn locate_partition(
    target_path: &Path,
    is_image: bool,
    partition_id: &str,
) -> Result<Option<(u64, u64, u32, usize)>> {
    let slice_idx = parse_bsd_slice_index(partition_id);
    match FileBlockDevice::open_image(target_path, true) {
        Ok(mut dev) => {
            let table = PartitionTable::read_from(&mut dev)?;
            let ss = dev.sector_size();
            match table {
                PartitionTable::Gpt(g) => {
                    for (idx, e) in g.entries.iter().enumerate() {
                        if gpt::format_guid(&e.unique_guid).eq_ignore_ascii_case(partition_id)
                            || e.name == partition_id
                            || slice_idx == Some(idx)
                        {
                            return Ok(Some((e.starting_lba, e.size_bytes(ss), ss, idx)));
                        }
                    }
                    Ok(None)
                }
                PartitionTable::Mbr(m) => {
                    for (idx, e) in m.entries.iter().enumerate() {
                        if format!("MBR-SLOT-{}", e.slot) == partition_id || slice_idx == Some(idx)
                        {
                            return Ok(Some((e.starting_lba, e.size_bytes(ss), ss, idx)));
                        }
                    }
                    Ok(None)
                }
            }
        }
        Err(DiskExpertError::Io(ref e))
            if !is_image && e.kind() == std::io::ErrorKind::PermissionDenied =>
        {
            #[cfg(target_os = "macos")]
            {
                let dev_id = partition_id.trim_start_matches("/dev/");
                if let Ok(info) = crate::platform::macos::diskutil_info(dev_id) {
                    let ss = info
                        .get("DeviceBlockSize")
                        .and_then(|v| v.as_unsigned_integer())
                        .unwrap_or(512) as u32;
                    let off = info
                        .get("PartitionMapPartitionOffset")
                        .and_then(|v| v.as_unsigned_integer())
                        .unwrap_or(0);
                    let sz = info
                        .get("Size")
                        .or_else(|| info.get("TotalSize"))
                        .and_then(|v| v.as_unsigned_integer())
                        .unwrap_or(0);
                    let idx = slice_idx.unwrap_or(0);
                    return Ok(Some((off / ss.max(512) as u64, sz, ss.max(512), idx)));
                }
                Ok(None)
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(DiskExpertError::Io(std::io::Error::new(
                    e.kind(),
                    e.to_string(),
                )))
            }
        }
        Err(e) => Err(e),
    }
}

fn locate_partition_by_start_lba(
    target_path: &Path,
    start_lba: u64,
) -> Result<Option<(u64, u64, u32, usize)>> {
    let mut dev = FileBlockDevice::open_image(target_path, true)?;
    let table = PartitionTable::read_from(&mut dev)?;
    let ss = dev.sector_size();
    match table {
        PartitionTable::Gpt(g) => {
            for (idx, e) in g.entries.iter().enumerate() {
                if e.starting_lba == start_lba {
                    return Ok(Some((e.starting_lba, e.size_bytes(ss), ss, idx)));
                }
            }
            Ok(None)
        }
        PartitionTable::Mbr(m) => {
            for (idx, e) in m.entries.iter().enumerate() {
                if e.starting_lba == start_lba {
                    return Ok(Some((e.starting_lba, e.size_bytes(ss), ss, idx)));
                }
            }
            Ok(None)
        }
    }
}

fn physical_partition_node(disk_path: &Path, partition_index: usize) -> Option<String> {
    let s = disk_path.to_string_lossy();
    if cfg!(target_os = "macos") {
        let base = s.replace("/dev/rdisk", "/dev/disk");
        Some(format!("{}s{}", base, partition_index + 1))
    } else if cfg!(target_os = "linux") {
        if s.contains("nvme") || s.contains("loop") || s.contains("mmcblk") {
            Some(format!("{}p{}", s, partition_index + 1))
        } else {
            Some(format!("{}{}", s, partition_index + 1))
        }
    } else {
        None
    }
}

pub fn run_first_aid(
    target_path: &Path,
    is_image: bool,
    partition_id: Option<&str>,
    repair: bool,
) -> Result<FirstAidReport> {
    if repair && !is_image {
        crate::platform::assert_device_writable(target_path)?;
    }
    if is_image {
        let _ = detach_if_attached(target_path);
    }

    let mut dev = FileBlockDevice::open_image(target_path, true)?;
    let ss = dev.sector_size();
    let (table_ok, table_details, entries) = match PartitionTable::read_from(&mut dev) {
        Ok(PartitionTable::Gpt(g)) => {
            let valid = g.validate();
            let list: Vec<(usize, String, String, u64, u64)> = g
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    (
                        i,
                        gpt::format_guid(&e.unique_guid),
                        e.name.clone(),
                        e.starting_lba,
                        e.size_bytes(ss),
                    )
                })
                .collect();
            match valid {
                Ok(()) => (
                    true,
                    format!(
                        "GPT headers, backup table, and CRC32 checksums valid ({} partition(s))",
                        list.len()
                    ),
                    list,
                ),
                Err(e) => (false, format!("GPT validation failed: {}", e), list),
            }
        }
        Ok(PartitionTable::Mbr(m)) => {
            let valid = m.validate();
            let list: Vec<(usize, String, String, u64, u64)> = m
                .entries
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    (
                        i,
                        format!("MBR-SLOT-{}", e.slot),
                        format!("Partition {}", i + 1),
                        e.starting_lba,
                        e.size_bytes(ss),
                    )
                })
                .collect();
            match valid {
                Ok(()) => (
                    true,
                    format!("MBR signature (0x55AA) and bounds valid ({} partition(s))", list.len()),
                    list,
                ),
                Err(e) => (false, format!("MBR validation failed: {}", e), list),
            }
        }
        Err(e) => (false, format!("No valid partition table: {}", e), Vec::new()),
    };

    let mut probed = Vec::new();
    for (idx, pid, pname, start_lba, len_bytes) in entries {
        if let Some(filter) = partition_id {
            if pid != filter && pname != filter {
                continue;
            }
        }
        let fs = SliceBlockDevice::new(&mut dev, start_lba * ss as u64, len_bytes)
            .and_then(|mut s| probe_filesystem(&mut s))
            .map(|p| p.filesystem)
            .unwrap_or(FilesystemKind::Unknown);
        probed.push((idx, pid, pname, start_lba, len_bytes, fs));
    }
    drop(dev);

    let mut part_results = Vec::new();
    let mut overall_ok = table_ok;

    for (idx, pid, pname, start_lba, len_bytes, fs) in probed {
        let Some(eng) = engine_for(fs) else {
            part_results.push(FirstAidPartitionResult {
                partition_id: pid,
                partition_index: idx,
                name: pname,
                filesystem: fs,
                clean: true,
                repaired: false,
                details: "No checker available for this filesystem type (skipped).".to_string(),
            });
            continue;
        };
        let check_res = with_optional_attach(target_path, is_image, idx, |node| {
            let resolved = node.or_else(|| {
                if !is_image {
                    physical_partition_node(target_path, idx)
                } else {
                    None
                }
            });
            let tgt = FsTarget {
                container_path: target_path.to_path_buf(),
                os_device_node: resolved,
                partition_start_lba: start_lba,
                partition_len_bytes: len_bytes,
                sector_size: ss,
            };
            eng.check(&tgt, repair)
        });
        match check_res {
            Ok(rep) => {
                if !rep.clean {
                    overall_ok = false;
                }
                part_results.push(FirstAidPartitionResult {
                    partition_id: pid,
                    partition_index: idx,
                    name: pname,
                    filesystem: fs,
                    clean: rep.clean,
                    repaired: rep.repaired,
                    details: rep.details,
                });
            }
            Err(e) => {
                overall_ok = false;
                part_results.push(FirstAidPartitionResult {
                    partition_id: pid,
                    partition_index: idx,
                    name: pname,
                    filesystem: fs,
                    clean: false,
                    repaired: false,
                    details: e.to_string(),
                });
            }
        }
    }

    Ok(FirstAidReport {
        target_name: target_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| target_path.to_string_lossy().to_string()),
        table_ok,
        table_details,
        overall_ok,
        partitions: part_results,
        checked_at: Utc::now().to_rfc3339(),
    })
}

pub fn backup_partition_to_image<F: FnMut(f64, &str)>(
    target_path: &Path,
    start_lba: u64,
    len_bytes: u64,
    sector_size: u32,
    output_path: &Path,
    mut on_progress: F,
) -> Result<ImageTransferReport> {
    let mut dev = FileBlockDevice::open_image(target_path, true)?;
    let mut slice = SliceBlockDevice::new(&mut dev, start_lba * sector_size as u64, len_bytes)?;
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = File::create(output_path)?;
    let mut hasher = Sha256::new();
    let chunk_size = (4 * 1024 * 1024usize).min(len_bytes as usize).max(512);
    let mut buf = vec![0u8; chunk_size];
    let mut offset = 0u64;

    while offset < len_bytes {
        let take = ((len_bytes - offset) as usize).min(chunk_size);
        slice.read_exact_at(offset, &mut buf[..take])?;
        out.write_all(&buf[..take])?;
        hasher.update(&buf[..take]);
        offset += take as u64;
        let pct = (offset as f64 / len_bytes.max(1) as f64) * 100.0;
        on_progress(pct, &format!("Backed up {} / {} bytes", offset, len_bytes));
    }
    out.sync_all()?;

    Ok(ImageTransferReport {
        source: target_path.to_string_lossy().to_string(),
        destination: output_path.to_string_lossy().to_string(),
        bytes_transferred: offset,
        sha256: hex::encode(hasher.finalize()),
    })
}

pub fn restore_image_to_partition<F: FnMut(f64, &str)>(
    target_path: &Path,
    is_image: bool,
    start_lba: u64,
    len_bytes: u64,
    sector_size: u32,
    source_path: &Path,
    mut on_progress: F,
) -> Result<ImageTransferReport> {
    if !is_image {
        crate::platform::assert_device_writable(target_path)?;
    }
    assert_lba_not_system_reserved(target_path, start_lba)?;
    if is_image {
        let _ = detach_if_attached(target_path);
    }
    let src_len = std::fs::metadata(source_path)?.len();
    if src_len > len_bytes {
        return Err(DiskExpertError::InsufficientFreeSpace(format!(
            "Source image ({} bytes) is larger than target partition ({} bytes)",
            src_len, len_bytes
        )));
    }
    let mut src = File::open(source_path)?;
    let mut dev = FileBlockDevice::open_image(target_path, false)?;
    let mut slice = SliceBlockDevice::new(&mut dev, start_lba * sector_size as u64, len_bytes)?;
    let mut hasher = Sha256::new();
    let chunk_size = 4 * 1024 * 1024usize;
    let mut buf = vec![0u8; chunk_size];
    let mut offset = 0u64;

    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        slice.write_all_at(offset, &buf[..n])?;
        hasher.update(&buf[..n]);
        offset += n as u64;
        let pct = (offset as f64 / src_len.max(1) as f64) * 100.0;
        on_progress(pct, &format!("Restored {} / {} bytes", offset, src_len));
    }
    slice.flush()?;

    Ok(ImageTransferReport {
        source: source_path.to_string_lossy().to_string(),
        destination: target_path.to_string_lossy().to_string(),
        bytes_transferred: offset,
        sha256: hex::encode(hasher.finalize()),
    })
}

fn assert_partition_not_system_reserved(target_path: &Path, partition_id: &str) -> Result<()> {
    if !target_path.exists() {
        return Ok(());
    }
    let slice_idx = parse_bsd_slice_index(partition_id);
    let Ok(mut dev) = FileBlockDevice::open_image(target_path, true) else {
        #[cfg(target_os = "macos")]
        {
            let dev_id = partition_id.trim_start_matches("/dev/");
            if let Ok(info) = crate::platform::macos::diskutil_info(dev_id) {
                if let Some(content) = info.get("Content").and_then(|v| v.as_string()) {
                    let lc = content.to_ascii_lowercase();
                    if lc == "efi"
                        || lc == "apple_apfs_isc"
                        || lc == "apple_apfs_recovery"
                        || lc == "apple_boot"
                        || lc == "microsoft reserved"
                        || lc == "windows recovery"
                        || lc == "bios boot"
                    {
                        return Err(DiskExpertError::BootVolumeProtected(format!(
                            "Partition '{}' is protected ({})",
                            dev_id, content
                        )));
                    }
                }
            }
        }
        return Ok(());
    };
    let Ok(PartitionTable::Gpt(g)) = PartitionTable::read_from(&mut dev) else {
        return Ok(());
    };
    for (idx, e) in g.entries.iter().enumerate() {
        if gpt::format_guid(&e.unique_guid).eq_ignore_ascii_case(partition_id)
            || e.name == partition_id
            || slice_idx == Some(idx)
        {
            if let Some(reason) = gpt::system_reserved_guid_reason(&e.type_guid) {
                return Err(DiskExpertError::BootVolumeProtected(format!(
                    "Partition '{}' is protected: {}",
                    e.name, reason
                )));
            }
        }
    }
    Ok(())
}

fn assert_lba_not_system_reserved(target_path: &Path, start_lba: u64) -> Result<()> {
    if !target_path.exists() {
        return Ok(());
    }
    let Ok(mut dev) = FileBlockDevice::open_image(target_path, true) else {
        return Ok(());
    };
    let Ok(PartitionTable::Gpt(g)) = PartitionTable::read_from(&mut dev) else {
        return Ok(());
    };
    for e in &g.entries {
        if e.starting_lba == start_lba {
            if let Some(reason) = gpt::system_reserved_guid_reason(&e.type_guid) {
                return Err(DiskExpertError::BootVolumeProtected(format!(
                    "Partition '{}' is protected: {}",
                    e.name, reason
                )));
            }
        }
    }
    Ok(())
}

fn find_table_index(table: &PartitionTable, partition_id: &str) -> Result<usize> {
    let slice_idx = parse_bsd_slice_index(partition_id);
    match table {
        PartitionTable::Gpt(g) => g
            .entries
            .iter()
            .enumerate()
            .find_map(|(idx, e)| {
                if gpt::format_guid(&e.unique_guid).eq_ignore_ascii_case(partition_id)
                    || e.name == partition_id
                    || slice_idx == Some(idx)
                {
                    Some(idx)
                } else {
                    None
                }
            })
            .ok_or_else(|| DiskExpertError::InvalidOperation(format!("GPT partition '{}' not found", partition_id))),
        PartitionTable::Mbr(m) => m
            .entries
            .iter()
            .enumerate()
            .find_map(|(idx, e)| {
                if format!("MBR-SLOT-{}", e.slot) == partition_id || slice_idx == Some(idx) {
                    Some(idx)
                } else {
                    None
                }
            })
            .ok_or_else(|| DiskExpertError::InvalidOperation(format!("MBR partition '{}' not found", partition_id))),
    }
}
