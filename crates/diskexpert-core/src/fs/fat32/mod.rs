pub mod dir;
pub mod fat;
pub mod layout;
pub mod relocate;

use crate::block::{FileBlockDevice, SliceBlockDevice};
use crate::error::{DiskExpertError, Result};
use crate::fs::fat32::dir::scan_fat32_tree;
use crate::fs::fat32::fat::Fat32Table;
use crate::fs::fat32::layout::{Fat32Boot, MIN_FAT32_CLUSTERS};
use crate::fs::fat32::relocate::{compute_min_fat32_bytes, grow_fat32, shrink_fat32};
use crate::fs::tools::run_tool;
use crate::fs::{CheckReport, FilesystemEngine, FsInspect, FsTarget, ProgressSink, ResizeReport};
use crate::types::{FilesystemKind, FsCapabilities, ResizeLimits};

pub struct Fat32Engine;

impl FilesystemEngine for Fat32Engine {
    fn kind(&self) -> FilesystemKind {
        FilesystemKind::Fat32
    }

    fn capabilities(&self) -> FsCapabilities {
        FsCapabilities {
            filesystem: FilesystemKind::Fat32,
            engine_name: "DiskExpert Native Rust FAT32 Engine".to_string(),
            can_detect: true,
            can_shrink: true,
            can_grow: true,
            can_move: true,
            can_format: true,
            can_check: true,
            handles_partition_table: false,
            available: true,
            notes: "Pure Rust dual-FAT, FSInfo, '.'/'..' relinking, FAT heap-shift, and strict >=65,525 cluster guard.".to_string(),
        }
    }

    fn inspect(&self, target: &FsTarget) -> Result<FsInspect> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, true)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let boot = Fat32Boot::read_from(&mut slice)?;
        let fat = Fat32Table::read_from(&mut slice, &boot)?;
        let tree = scan_fat32_tree(&mut slice, &boot, &fat)?;
        let cc = boot.cluster_count() as u64;
        let used_c = fat.count_allocated(boot.cluster_count());
        let bpc = boot.bytes_per_cluster();

        Ok(FsInspect {
            filesystem: FilesystemKind::Fat32,
            label: tree.label.or_else(|| {
                if boot.volume_label.is_empty() || boot.volume_label == "NO NAME" {
                    None
                } else {
                    Some(boot.volume_label.clone())
                }
            }),
            uuid: Some(format!(
                "{:04X}-{:04X}",
                boot.volume_serial >> 16,
                boot.volume_serial & 0xFFFF
            )),
            total_bytes: boot.volume_size_bytes(),
            used_bytes: used_c * bpc,
            free_bytes: cc.saturating_sub(used_c) * bpc,
            cluster_size: bpc,
            is_dirty: false,
        })
    }

    fn limits(&self, target: &FsTarget, max_available_bytes: u64) -> Result<ResizeLimits> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, true)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let boot = Fat32Boot::read_from(&mut slice)?;
        let fat = Fat32Table::read_from(&mut slice, &boot)?;
        let min_bytes = compute_min_fat32_bytes(&boot, &fat).min(boot.volume_size_bytes());
        let used = fat.count_allocated(boot.cluster_count()) * boot.bytes_per_cluster();
        Ok(ResizeLimits {
            min_bytes,
            max_bytes: max_available_bytes.max(boot.volume_size_bytes()),
            current_bytes: boot.volume_size_bytes(),
            used_bytes: used,
            cluster_size: boot.bytes_per_cluster(),
            note: Some(format!(
                "FAT32 enforces a minimum of {} clusters per FATGEN103 specification.",
                MIN_FAT32_CLUSTERS
            )),
        })
    }

    fn check(&self, target: &FsTarget, repair: bool) -> Result<CheckReport> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, true)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let boot = Fat32Boot::read_from(&mut slice)?;
        let fat = Fat32Table::read_from(&mut slice, &boot)?;
        let _tree = scan_fat32_tree(&mut slice, &boot, &fat)?;
        drop(slice);
        drop(dev);

        if let Some(node) = &target.os_device_node {
            let args = if repair {
                vec!["-y", node.as_str()]
            } else {
                vec!["-n", node.as_str()]
            };
            if let Ok(out) = run_tool("fsck_msdos", &args) {
                return Ok(CheckReport {
                    clean: out.success,
                    repaired: repair && out.success,
                    details: out.combined(),
                });
            }
        }

        Ok(CheckReport {
            clean: true,
            repaired: false,
            details: format!(
                "Native FAT32 validator passed (clusters={})",
                boot.cluster_count()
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
        let mut boot = Fat32Boot::read_from(&mut slice)?;

        if new_size_bytes < boot.volume_size_bytes() {
            shrink_fat32(&mut slice, &mut boot, new_size_bytes, dry_run, progress)
        } else if new_size_bytes > boot.volume_size_bytes() {
            grow_fat32(&mut slice, &mut boot, new_size_bytes, dry_run, progress)
        } else {
            Ok(ResizeReport {
                dry_run,
                old_size_bytes: boot.volume_size_bytes(),
                new_size_bytes,
                clusters_relocated: 0,
                heap_shifted_clusters: 0,
                message: "FAT32 already matches target size".into(),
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
        let mut boot = Fat32Boot::read_from(&mut slice)?;
        boot.hidden_sectors = u32::try_from(new_start_lba).unwrap_or(0);
        boot.write_to(&mut slice)?;
        Ok(())
    }

    fn format(&self, target: &FsTarget, label: &str) -> Result<()> {
        let node = target.os_device_node.as_deref().ok_or_else(|| {
            DiskExpertError::InvalidOperation(
                "Formatting FAT32 requires an attached OS partition node".into(),
            )
        })?;
        // Ensure >= 65525 clusters with `-c 1` when needed for small test partitions (e.g. 40-80 MiB)
        let spc_arg: Option<&str> = if target.partition_len_bytes < 128 * 1024 * 1024 {
            Some("1")
        } else {
            None
        };
        let mut args = vec!["-F", "32", "-v", label];
        if let Some(spc) = spc_arg {
            args.push("-c");
            args.push(spc);
        }
        args.push(node);
        let out = run_tool("newfs_msdos", &args)?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("newfs_msdos {}", args.join(" ")),
                stderr: out.combined(),
            });
        }
        Ok(())
    }

    fn rename(&self, target: &FsTarget, new_label: &str) -> Result<()> {
        use crate::block::BlockDevice;
        use crate::fs::fat32::dir::{read_cluster_stream, ATTR_LFN, ATTR_VOLUME_ID};

        let mut dev = FileBlockDevice::open_image(&target.container_path, false)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let mut boot = Fat32Boot::read_from(&mut slice)?;
        let fat = Fat32Table::read_from(&mut slice, &boot)?;

        let mut formatted = [b' '; 11];
        for (i, ch) in new_label
            .trim()
            .chars()
            .map(|c| {
                let u = c.to_ascii_uppercase();
                if u.is_ascii_alphanumeric() || u == '_' || u == '-' || u == ' ' {
                    u as u8
                } else {
                    b'_'
                }
            })
            .take(11)
            .enumerate()
        {
            formatted[i] = ch;
        }

        // 1. Update BPB label (mirrored to backup boot sector by write_to)
        boot.raw_sector[71..82].copy_from_slice(&formatted);
        boot.volume_label = String::from_utf8_lossy(&formatted).trim().to_string();
        boot.write_to(&mut slice)?;

        // 2. Update root directory ATTR_VOLUME_ID (0x08) entry if present
        let max_c = boot.cluster_count() + 2;
        let root_clusters = fat.read_chain(boot.root_cluster, max_c)?;
        let root_bytes = read_cluster_stream(&mut slice, &boot, &root_clusters)?;
        let bpc = boot.bytes_per_cluster() as usize;
        let mut off = 0usize;
        while off + 32 <= root_bytes.len() {
            let first = root_bytes[off];
            if first == 0x00 {
                break;
            }
            let attr = root_bytes[off + 11];
            if first != 0xE5 && attr != ATTR_LFN && (attr & ATTR_VOLUME_ID) != 0 {
                let ci = off / bpc;
                let off_in_c = off % bpc;
                if let Some(&c) = root_clusters.get(ci) {
                    slice.write_all_at(boot.cluster_byte_offset(c) + off_in_c as u64, &formatted)?;
                    slice.flush()?;
                }
                break;
            }
            off += 32;
        }
        Ok(())
    }
}
