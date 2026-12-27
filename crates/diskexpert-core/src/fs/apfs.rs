use crate::error::{DiskExpertError, Result};
use crate::fs::tools::{find_tool, run_tool};
use crate::fs::{CheckReport, FilesystemEngine, FsInspect, FsTarget, ProgressSink, ResizeReport};
use crate::types::{FilesystemKind, FsCapabilities, ResizeLimits};

pub struct ApfsEngine;

impl ApfsEngine {
    #[cfg(target_os = "macos")]
    fn parse_limits_plist(xml: &str) -> Result<(u64, u64, u64)> {
        let val = plist::Value::from_reader(std::io::Cursor::new(xml.as_bytes()))?;
        let dict = val
            .as_dictionary()
            .ok_or_else(|| DiskExpertError::Plist("Expected dictionary from diskutil apfs resizeContainer limits".into()))?;
        let current = dict
            .get("ContainerCurrentSize")
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(0);
        let min_preferred = dict
            .get("MinimumSizeNoGuard")
            .or_else(|| dict.get("MinimumSizeNoOverhead"))
            .or_else(|| dict.get("MinimumSizePreferred"))
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(current);
        let max_size = dict
            .get("MaximumSize")
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(current);
        Ok((min_preferred, max_size, current))
    }
}

impl FilesystemEngine for ApfsEngine {
    fn kind(&self) -> FilesystemKind {
        FilesystemKind::Apfs
    }

    fn capabilities(&self) -> FsCapabilities {
        let available = cfg!(target_os = "macos") && find_tool("diskutil").is_some();
        FsCapabilities {
            filesystem: FilesystemKind::Apfs,
            engine_name: "macOS diskutil (APFS Container)".to_string(),
            can_detect: true,
            can_shrink: available,
            can_grow: available,
            can_move: false,
            can_format: available,
            can_check: available,
            handles_partition_table: true,
            available,
            notes: if cfg!(target_os = "macos") {
                "Atomic shrink/grow/split via diskutil. Moving APFS container start LBA is unsupported by Apple's APFS spec.".to_string()
            } else {
                "APFS resizing requires macOS; read-only detection supported here.".to_string()
            },
        }
    }

    fn inspect(&self, target: &FsTarget) -> Result<FsInspect> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = target;
            return Err(DiskExpertError::RequiresMacOS("APFS inspection".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("APFS inspect requires attached macOS device node".into())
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
                .or_else(|| dict.get("APFSContainerFree"))
                .and_then(|v| v.as_unsigned_integer())
                .unwrap_or(0);
            let label = dict
                .get("VolumeName")
                .and_then(|v| v.as_string())
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty());
            let uuid = dict
                .get("VolumeUUID")
                .or_else(|| dict.get("DiskUUID"))
                .and_then(|v| v.as_string())
                .map(|s| s.to_string());
            Ok(FsInspect {
                filesystem: FilesystemKind::Apfs,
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
            return Err(DiskExpertError::RequiresMacOS("APFS limits".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("APFS limits requires macOS device node".into())
            })?;
            let out = run_tool("diskutil", &["apfs", "resizeContainer", node, "limits", "-plist"])?;
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil apfs resizeContainer {} limits -plist", node),
                    stderr: out.combined(),
                });
            }
            let (min_b, max_b, cur_b) = Self::parse_limits_plist(&out.stdout)?;
            let info = self.inspect(target).ok();
            let used = info.map(|i| i.used_bytes).unwrap_or(min_b);
            Ok(ResizeLimits {
                min_bytes: min_b,
                max_bytes: max_b.max(max_available_bytes).max(cur_b),
                current_bytes: cur_b,
                used_bytes: used,
                cluster_size: 4096,
                note: Some("Reported by diskutil apfs resizeContainer limits -plist.".into()),
            })
        }
    }

    fn check(&self, target: &FsTarget, _repair: bool) -> Result<CheckReport> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = target;
            return Err(DiskExpertError::RequiresMacOS("APFS verify".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("APFS check requires macOS device node".into())
            })?;
            let out = run_tool("fsck_apfs", &["-n", "-q", node])
                .or_else(|_| run_tool("diskutil", &["verifyVolume", node]))?;
            Ok(CheckReport {
                clean: out.success,
                repaired: false,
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
            return Err(DiskExpertError::RequiresMacOS("APFS resize".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("APFS resize requires macOS device node".into())
            })?;
            let limits = self.limits(target, new_size_bytes)?;
            if new_size_bytes != 0 && new_size_bytes < limits.min_bytes {
                return Err(DiskExpertError::InsufficientFreeSpace(format!(
                    "APFS cannot shrink below {} bytes",
                    limits.min_bytes
                )));
            }
            if dry_run {
                return Ok(ResizeReport {
                    dry_run: true,
                    old_size_bytes: limits.current_bytes,
                    new_size_bytes,
                    clusters_relocated: 0,
                    heap_shifted_clusters: 0,
                    message: format!("Dry-run: diskutil apfs resizeContainer {} {}", node, new_size_bytes),
                });
            }
            progress.on_progress(40.0, "Resizing APFS", &format!("diskutil apfs resizeContainer {} {}", node, new_size_bytes));
            let size_arg = if new_size_bytes == 0 {
                "0".to_string()
            } else {
                new_size_bytes.to_string()
            };
            let mut out = run_tool("diskutil", &["apfs", "resizeContainer", node, &size_arg])?;
            // Retry with Apple's grow-to-fit specifier "0" when growing near container max fails due to block-guard rounding
            if !out.success
                && new_size_bytes > limits.current_bytes
                && new_size_bytes >= limits.max_bytes.saturating_sub(1024 * 1024)
                && size_arg != "0"
            {
                out = run_tool("diskutil", &["apfs", "resizeContainer", node, "0"])?;
            }
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil apfs resizeContainer {} {}", node, size_arg),
                    stderr: out.combined(),
                });
            }
            progress.on_progress(100.0, "Complete", "APFS container resized");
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
            "APFS container start LBA cannot be moved".into(),
        ))
    }

    fn format(&self, target: &FsTarget, label: &str) -> Result<()> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (target, label);
            return Err(DiskExpertError::RequiresMacOS("APFS format".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("APFS format requires macOS device node".into())
            })?;
            if let Some(cref) = crate::platform::macos::apfs_container_for_store(node) {
                let out = run_tool("diskutil", &["apfs", "deleteContainer", &cref, "APFS", label, "0"])?;
                if !out.success {
                    return Err(DiskExpertError::CommandFailed {
                        cmd: format!("diskutil apfs deleteContainer {} APFS {} 0", cref, label),
                        stderr: out.combined(),
                    });
                }
                return Ok(());
            }
            let out = run_tool("diskutil", &["apfs", "create", node, label])?;
            if !out.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil apfs create {} {}", node, label),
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
            return Err(DiskExpertError::RequiresMacOS("APFS rename".into()));
        }
        #[cfg(target_os = "macos")]
        {
            let node = target.os_device_node.as_deref().ok_or_else(|| {
                DiskExpertError::InvalidOperation("APFS rename requires macOS device node".into())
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
