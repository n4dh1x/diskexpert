pub mod bitmap;
pub mod dir;
pub mod fat;
pub mod layout;
pub mod relocate;

use crate::block::{FileBlockDevice, SliceBlockDevice};
use crate::error::{DiskExpertError, Result};
use crate::fs::exfat::dir::scan_tree;
use crate::fs::exfat::fat::ExFatTable;
use crate::fs::exfat::layout::ExFatBootRegion;
use crate::fs::exfat::relocate::{compute_min_volume_bytes, grow_exfat, shrink_exfat};
use crate::fs::tools::run_tool;
use crate::fs::{CheckReport, FilesystemEngine, FsInspect, FsTarget, ProgressSink, ResizeReport};
use crate::types::{FilesystemKind, FsCapabilities, ResizeLimits};

pub struct ExFatEngine;

impl FilesystemEngine for ExFatEngine {
    fn kind(&self) -> FilesystemKind {
        FilesystemKind::ExFat
    }

    fn capabilities(&self) -> FsCapabilities {
        FsCapabilities {
            filesystem: FilesystemKind::ExFat,
            engine_name: "DiskExpert Native Rust exFAT Engine".to_string(),
            can_detect: true,
            can_shrink: true,
            can_grow: true,
            can_move: true,
            can_format: true,
            can_check: true,
            handles_partition_table: false,
            available: true,
            notes: "Pure Rust in-place shrink & grow (NoFatChain materialization + O(K) FAT heap-shift). Zero external dependencies.".to_string(),
        }
    }

    fn inspect(&self, target: &FsTarget) -> Result<FsInspect> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, true)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let boot = ExFatBootRegion::read_from(&mut slice)?;
        let fat = ExFatTable::read_from(&mut slice, &boot)?;
        let (tree, bitmap) = scan_tree(&mut slice, &boot, &fat)?;
        let used_clusters = bitmap.count_allocated();
        let bpc = boot.bytes_per_cluster();
        let total = boot.volume_size_bytes();
        let used = used_clusters * bpc;
        let free = (boot.cluster_count as u64).saturating_sub(used_clusters) * bpc;

        Ok(FsInspect {
            filesystem: FilesystemKind::ExFat,
            label: tree.label,
            uuid: Some(format!(
                "{:04X}-{:04X}",
                boot.volume_serial_number >> 16,
                boot.volume_serial_number & 0xFFFF
            )),
            total_bytes: total,
            used_bytes: used,
            free_bytes: free,
            cluster_size: bpc,
            is_dirty: boot.is_dirty(),
        })
    }

    fn limits(&self, target: &FsTarget, max_available_bytes: u64) -> Result<ResizeLimits> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, true)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let boot = ExFatBootRegion::read_from(&mut slice)?;
        let fat = ExFatTable::read_from(&mut slice, &boot)?;
        let (_tree, bitmap) = scan_tree(&mut slice, &boot, &fat)?;
        let min_bytes = compute_min_volume_bytes(&boot, &bitmap).min(boot.volume_size_bytes());
        let used = bitmap.count_allocated() * boot.bytes_per_cluster();
        Ok(ResizeLimits {
            min_bytes,
            max_bytes: max_available_bytes.max(boot.volume_size_bytes()),
            current_bytes: boot.volume_size_bytes(),
            used_bytes: used,
            cluster_size: boot.bytes_per_cluster(),
            note: if boot.is_dirty() {
                Some("Volume is flagged dirty — run fsck repair before resizing.".into())
            } else {
                None
            },
        })
    }

    fn check(&self, target: &FsTarget, repair: bool) -> Result<CheckReport> {
        // Always perform pure-Rust structural validation first
        let mut dev = FileBlockDevice::open_image(&target.container_path, true)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let boot = ExFatBootRegion::read_from(&mut slice)?;
        let fat = ExFatTable::read_from(&mut slice, &boot)?;
        let (_tree, _bitmap) = scan_tree(&mut slice, &boot, &fat)?;
        drop(slice);
        drop(dev);

        // If an OS device node is attached and fsck_exfat exists, run it too
        if let Some(node) = &target.os_device_node {
            let args = if repair {
                vec!["-y", node.as_str()]
            } else {
                vec!["-n", node.as_str()]
            };
            if let Ok(out) = run_tool("fsck_exfat", &args) {
                return Ok(CheckReport {
                    clean: out.success,
                    repaired: repair && out.success,
                    details: out.combined(),
                });
            }
        }

        Ok(CheckReport {
            clean: !boot.is_dirty(),
            repaired: false,
            details: format!(
                "Native exFAT validator passed (clusters={}, dirty={})",
                boot.cluster_count,
                boot.is_dirty()
            ),
        })
    }

    fn resize(
        &self,
        target: &FsTarget,
        new_size_bytes: u64,
        dry_run: bool,
        progress: &mut dyn ProgressSink,
    ) -> Result<ResizeReport> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, dry_run)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes.max(new_size_bytes),
        )?;
        let mut boot = ExFatBootRegion::read_from(&mut slice)?;
        if boot.is_dirty() {
            return Err(DiskExpertError::VolumeDirty(
                "exFAT VolumeDirty flag is set; repair with fsck_exfat before resizing".into(),
            ));
        }

        if new_size_bytes < boot.volume_size_bytes() {
            shrink_exfat(&mut slice, &mut boot, new_size_bytes, dry_run, progress)
        } else if new_size_bytes > boot.volume_size_bytes() {
            grow_exfat(&mut slice, &mut boot, new_size_bytes, dry_run, progress)
        } else {
            Ok(ResizeReport {
                dry_run,
                old_size_bytes: boot.volume_size_bytes(),
                new_size_bytes,
                clusters_relocated: 0,
                heap_shifted_clusters: 0,
                message: "exFAT already matches target size".into(),
            })
        }
    }

    fn fixup_after_move(&self, target: &FsTarget, new_start_lba: u64) -> Result<()> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, false)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let mut boot = ExFatBootRegion::read_from(&mut slice)?;
        boot.partition_offset = new_start_lba;
        boot.write_to(&mut slice)?;
        Ok(())
    }

    fn format(&self, target: &FsTarget, label: &str) -> Result<()> {
        let node = target.os_device_node.as_deref().ok_or_else(|| {
            DiskExpertError::InvalidOperation(
                "Formatting exFAT requires an attached OS partition node".into(),
            )
        })?;
        let out = run_tool("newfs_exfat", &["-v", label, node])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("newfs_exfat -v {} {}", label, node),
                stderr: out.combined(),
            });
        }
        Ok(())
    }

    fn rename(&self, target: &FsTarget, new_label: &str) -> Result<()> {
        use crate::block::BlockDevice;
        use crate::fs::exfat::dir::{read_stream_bytes, ENTRY_EOD, ENTRY_LABEL};

        let mut dev = FileBlockDevice::open_image(&target.container_path, false)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let boot = ExFatBootRegion::read_from(&mut slice)?;
        let fat = ExFatTable::read_from(&mut slice, &boot)?;
        let (tree, _bitmap) = scan_tree(&mut slice, &boot, &fat)?;
        let root_clusters = &tree.nodes[tree.root_id].clusters;
        let root_bytes = read_stream_bytes(&mut slice, &boot, root_clusters, None)?;

        let mut target_off: Option<usize> = None;
        let mut inactive_off: Option<usize> = None;
        let mut eod_off: Option<usize> = None;
        let mut off = 0usize;
        while off + 32 <= root_bytes.len() {
            let et = root_bytes[off];
            if et == ENTRY_LABEL {
                target_off = Some(off);
                break;
            } else if et == 0x03 && inactive_off.is_none() {
                inactive_off = Some(off);
            } else if et == ENTRY_EOD {
                eod_off = Some(off);
                break;
            }
            off += 32;
        }

        let write_off = target_off.or(inactive_off).or(eod_off).ok_or_else(|| {
            DiskExpertError::InsufficientFreeSpace(
                "Root directory has no free slot for exFAT volume label entry".into(),
            )
        })?;
        let bpc = boot.bytes_per_cluster() as usize;
        let ci = write_off / bpc;
        let off_in_c = write_off % bpc;
        let cluster = *root_clusters.get(ci).ok_or_else(|| {
            DiskExpertError::FsCorrupted("exFAT root label offset out of bounds".into())
        })?;

        let trimmed = new_label.trim();
        let utf16: Vec<u16> = trimmed.encode_utf16().take(11).collect();
        let mut entry = [0u8; 32];
        entry[0] = if utf16.is_empty() { 0x03 } else { ENTRY_LABEL };
        entry[1] = utf16.len() as u8;
        for (i, code) in utf16.iter().enumerate() {
            let b = code.to_le_bytes();
            entry[2 + i * 2] = b[0];
            entry[3 + i * 2] = b[1];
        }
        slice.write_all_at(boot.cluster_byte_offset(cluster) + off_in_c as u64, &entry)?;
        slice.flush()?;
        Ok(())
    }
}
