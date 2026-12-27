use crate::error::{DiskExpertError, Result};
use crate::fs::tools::{find_tool, run_tool};
use crate::fs::{CheckReport, FilesystemEngine, FsInspect, FsTarget, ProgressSink, ResizeReport};
use crate::types::{FilesystemKind, FsCapabilities, ResizeLimits};

pub struct HfsPlusEngine;

impl FilesystemEngine for HfsPlusEngine {
    fn kind(&self) -> FilesystemKind {
        FilesystemKind::HfsPlus
    }

    fn capabilities(&self) -> FsCapabilities {
        let available = cfg!(target_os = "macos") && find_tool("diskutil").is_some();
        FsCapabilities {
            filesystem: FilesystemKind::HfsPlus,
            engine_name: "macOS diskutil (Journaled HFS+)".to_string(),
            can_detect: true,
            can_shrink: available,
            can_grow: available,
            can_move: false,
            can_format: available,
            can_check: available,
            handles_partition_table: true,
            available,
            notes: if cfg!(target_os = "macos") {
                "Atomic shrink/grow/split via diskutil resizeVolume. Moving HFS+ start LBA is unsupported.".to_string()
            } else {
                "HFS+ resizing requires macOS; read-only detection supported here.".to_string()
            },
        }
    }

    fn inspect(&self, target: &FsTarget) -> Result<FsInspect> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = target;
            return Err(DiskExpertError::RequiresMacOS("HFS+ inspection".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("HFS+ inspect requires macOS device node".into())
            })?;
            let out = run_tool("diskutil", &["info", "-plist", node])?;
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil info -plist {}", node),
                    stderr: out.combined(),
                });
            }
            let val = plist::Value::from_reader(std::io::Cursor::new(out.stdout.as_bytes()))?;
            let dict = val.as_dictionary().ok_or_else(|| DiskExpertError::Plist("Expected dict".into()))?;
            let total = dict
                .get("TotalSize")
                .or_else(|| dict.get("Size"))
                .and_then(|v| v.as_unsigned_integer())
                .unwrap_or(target.partition_len_bytes);
            let free = dict
                .get("FreeSpace")
                .and_then(|v| v.as_unsigned_integer())
                .unwrap_or(0);
            let label = dict
                .get("VolumeName")
                .and_then(|v| v.as_string())
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty());
            let uuid = dict
                .get("VolumeUUID")
                .and_then(|v| v.as_string())
                .map(|s| s.to_string());
            Ok(FsInspect {
                filesystem: FilesystemKind::HfsPlus,
                label,
                uuid,
                total_bytes: total,
                used_bytes: total.saturating_sub(free),
                free_bytes: free,
                cluster_size: 4096,
                is_dirty: false,
            })
        }
    }

    fn limits(&self, target: &FsTarget, max_available_bytes: u64) -> Result<ResizeLimits> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target, max_available_bytes);
            return Err(DiskExpertError::RequiresMacOS("HFS+ limits".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("HFS+ limits requires macOS device node".into())
            })?;
            let out = run_tool("diskutil", &["resizeVolume", node, "limits", "-plist"])?;
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil resizeVolume {} limits -plist", node),
                    stderr: out.combined(),
                });
            }
            let val = plist::Value::from_reader(std::io::Cursor::new(out.stdout.as_bytes()))?;
            let dict = val.as_dictionary().ok_or_else(|| DiskExpertError::Plist("Expected dict".into()))?;
            let cur = dict
                .get("CurrentSize")
                .and_then(|v| v.as_unsigned_integer())
                .unwrap_or(target.partition_len_bytes);
            let min_b = dict
                .get("MinimumSize")
                .or_else(|| dict.get("MinimumSizeNoOverhead"))
                .and_then(|v| v.as_unsigned_integer())
                .unwrap_or(cur);
            let max_b = dict
                .get("MaximumSize")
                .and_then(|v| v.as_unsigned_integer())
                .unwrap_or(cur);
            Ok(ResizeLimits {
                min_bytes: min_b,
                max_bytes: max_b.max(max_available_bytes).max(cur),
                current_bytes: cur,
                used_bytes: min_b,
                cluster_size: 4096,
                note: Some("Reported by diskutil resizeVolume limits -plist.".into()),
            })
        }
    }

    fn check(&self, target: &FsTarget, repair: bool) -> Result<CheckReport> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target, repair);
            return Err(DiskExpertError::RequiresMacOS("HFS+ check".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("HFS+ check requires macOS device node".into())
            })?;
            let args = if repair {
                vec!["-y", node]
            } else {
                vec!["-n", node]
            };
            let out = run_tool("fsck_hfs", &args)?;
            Ok(CheckReport {
                clean: out.success,
                repaired: repair && out.success,
                details: out.combined(),
            })
        }
    }

    fn resize(
        &self,
        target: &FsTarget,
        new_size_bytes: u64,
        dry_run: bool,
        progress: &mut dyn ProgressSink,
    ) -> Result<ResizeReport> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target, new_size_bytes, dry_run, progress);
            return Err(DiskExpertError::RequiresMacOS("HFS+ resize".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("HFS+ resize requires macOS device node".into())
            })?;
            let limits = self.limits(target, new_size_bytes)?;
            if dry_run {
                return Ok(ResizeReport {
                    dry_run: true,
                    old_size_bytes: limits.current_bytes,
                    new_size_bytes,
                    clusters_relocated: 0,
                    heap_shifted_clusters: 0,
                    message: format!("Dry-run: diskutil resizeVolume {} {}B", node, new_size_bytes),
                });
            }
            progress.on_progress(40.0, "Resizing HFS+", &format!("diskutil resizeVolume {} {}B", node, new_size_bytes));
            let size_arg = format!("{}B", new_size_bytes);
            let out = run_tool("diskutil", &["resizeVolume", node, &size_arg])?;
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil resizeVolume {} {}", node, size_arg),
                    stderr: out.combined(),
                });
            }
            progress.on_progress(100.0, "Complete", "HFS+ resize complete");
            Ok(ResizeReport {
                dry_run: false,
                old_size_bytes: limits.current_bytes,
                new_size_bytes,
                clusters_relocated: 0,
                heap_shifted_clusters: 0,
                message: out.combined(),
            })
        }
    }

    fn fixup_after_move(&self, _target: &FsTarget, _new_start_lba: u64) -> Result<()> {
        Err(DiskExpertError::UnsupportedFilesystem(
            "HFS+ start LBA cannot be moved".into(),
        ))
    }

    fn format(&self, target: &FsTarget, label: &str) -> Result<()> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target, label);
            return Err(DiskExpertError::RequiresMacOS("HFS+ format".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("HFS+ format requires macOS device node".into())
            })?;
            let out = run_tool("diskutil", &["eraseVolume", "JHFS+", label, node])?;
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil eraseVolume JHFS+ {} {}", label, node),
                    stderr: out.combined(),
                });
            }
            Ok(())
        }
    }

    fn rename(&self, target: &FsTarget, new_label: &str) -> Result<()> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target, new_label);
            return Err(DiskExpertError::RequiresMacOS("HFS+ rename".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("HFS+ rename requires macOS device node".into())
            })?;
            let out = run_tool("diskutil", &["rename", node, new_label])?;
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil rename {} {}", node, new_label),
                    stderr: out.combined(),
                });
            }
            Ok(())
        }
    }
}
