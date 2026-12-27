use crate::error::{DiskExpertError, Result};
use crate::fs::tools::{find_tool, install_hint_for, run_tool};
use crate::fs::{CheckReport, FilesystemEngine, FsInspect, FsTarget, ProgressSink, ResizeReport};
use crate::types::{FilesystemKind, FsCapabilities, ResizeLimits};
use std::collections::HashMap;

pub struct ExtEngine {
    kind: FilesystemKind,
}

impl ExtEngine {
    pub fn new(kind: FilesystemKind) -> Self {
        Self { kind }
    }

    fn device_arg<'a>(&self, target: &'a FsTarget) -> &'a str {
        target
            .os_device_node
            .as_deref()
            .unwrap_or_else(|| target.container_path.to_str().unwrap_or(""))
    }

    fn parse_dumpe2fs(output: &str) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for line in output.lines() {
            if let Some((k, v)) = line.split_once(':') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
        map
    }
}

impl FilesystemEngine for ExtEngine {
    fn kind(&self) -> FilesystemKind {
        self.kind
    }

    fn capabilities(&self) -> FsCapabilities {
        let available = find_tool("resize2fs").is_some()
            && find_tool("e2fsck").is_some()
            && find_tool("dumpe2fs").is_some();
        FsCapabilities {
            filesystem: self.kind,
            engine_name: "e2fsprogs (resize2fs / e2fsck / dumpe2fs)".to_string(),
            can_detect: true,
            can_shrink: available,
            can_grow: available,
            can_move: true,
            can_format: find_tool("mke2fs").is_some(),
            can_check: find_tool("e2fsck").is_some(),
            handles_partition_table: false,
            available,
            notes: if available {
                "Uses keg-only Homebrew/system e2fsprogs (zero FUSE required).".to_string()
            } else {
                install_hint_for("resize2fs").to_string()
            },
        }
    }

    fn inspect(&self, target: &FsTarget) -> Result<FsInspect> {
        let dev = self.device_arg(target);
        let out = run_tool("dumpe2fs", &["-h", dev])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("dumpe2fs -h {}", dev),
                stderr: out.combined(),
            });
        }
        let kv = Self::parse_dumpe2fs(&out.stdout);
        let block_size = kv
            .get("Block size")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(4096);
        let block_count = kv
            .get("Block count")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let free_blocks = kv
            .get("Free blocks")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        let state = kv.get("Filesystem state").cloned().unwrap_or_default();
        let label = kv.get("Filesystem volume name").cloned().and_then(|l| {
            if l == "<none>" || l.is_empty() {
                None
            } else {
                Some(l)
            }
        });
        let uuid = kv.get("Filesystem UUID").cloned();

        let total = block_count.saturating_mul(block_size);
        let free = free_blocks.saturating_mul(block_size);
        let used = total.saturating_sub(free);

        Ok(FsInspect {
            filesystem: self.kind,
            label,
            uuid,
            total_bytes: total,
            used_bytes: used,
            free_bytes: free,
            cluster_size: block_size,
            is_dirty: !state.contains("clean"),
        })
    }

    fn limits(&self, target: &FsTarget, max_available_bytes: u64) -> Result<ResizeLimits> {
        let info = self.inspect(target)?;
        let dev = self.device_arg(target);
        let out = run_tool("resize2fs", &["-P", dev])?;
        let min_blocks = out
            .combined()
            .lines()
            .find_map(|l| {
                if l.contains("minimum size") {
                    l.split(':').nth(1).and_then(|v| v.trim().parse::<u64>().ok())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| (info.used_bytes / info.cluster_size.max(1)).max(1));

        // Add +2% safety buffer for metadata/journal slack
        let raw_min = min_blocks.saturating_mul(info.cluster_size);
        let buffered_min = raw_min.saturating_add(raw_min / 50).min(info.total_bytes);

        Ok(ResizeLimits {
            min_bytes: buffered_min,
            max_bytes: max_available_bytes.max(info.total_bytes),
            current_bytes: info.total_bytes,
            used_bytes: info.used_bytes,
            cluster_size: info.cluster_size,
            note: Some("Minimum computed by resize2fs -P with +2% safety buffer.".into()),
        })
    }

    fn check(&self, target: &FsTarget, repair: bool) -> Result<CheckReport> {
        let dev = self.device_arg(target);
        let args = if repair {
            vec!["-f", "-p", dev]
        } else {
            vec!["-f", "-n", dev]
        };
        let out = run_tool("e2fsck", &args)?;
        // e2fsck exit code 0 = clean, 1 = errors corrected (when -p)
        let ok = out.exit_code == Some(0) || (repair && out.exit_code == Some(1));
        Ok(CheckReport {
            clean: ok,
            repaired: repair && out.exit_code == Some(1),
            details: out.combined(),
        })
    }

    fn resize(
        &self,
        target: &FsTarget,
        new_size_bytes: u64,
        dry_run: bool,
        progress: &mut dyn ProgressSink,
    ) -> Result<ResizeReport> {
        let info = self.inspect(target)?;
        let dev = self.device_arg(target);
        let bs = info.cluster_size.max(1024);
        let target_blocks = new_size_bytes / bs;

        if dry_run {
            let limits = self.limits(target, new_size_bytes.max(info.total_bytes))?;
            if new_size_bytes < limits.min_bytes {
                return Err(DiskExpertError::InsufficientFreeSpace(format!(
                    "Target {} bytes is below ext minimum {} bytes",
                    new_size_bytes, limits.min_bytes
                )));
            }
            return Ok(ResizeReport {
                dry_run: true,
                old_size_bytes: info.total_bytes,
                new_size_bytes: target_blocks * bs,
                clusters_relocated: 0,
                heap_shifted_clusters: 0,
                message: format!(
                    "Dry-run: resize2fs {} {} ({} byte blocks)",
                    dev, target_blocks, bs
                ),
            });
        }

        progress.on_progress(15.0, "Checking ext filesystem", "Running e2fsck -f -p");
        let check = self.check(target, true)?;
        if !check.clean {
            return Err(DiskExpertError::FsCorrupted(format!(
                "e2fsck failed prior to resize: {}",
                check.details
            )));
        }

        progress.on_progress(
            45.0,
            "Resizing ext filesystem",
            &format!("Running resize2fs {} {}", dev, target_blocks),
        );
        let size_arg = target_blocks.to_string();
        let out = run_tool("resize2fs", &[dev, &size_arg])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("resize2fs {} {}", dev, size_arg),
                stderr: out.combined(),
            });
        }

        progress.on_progress(90.0, "Verifying ext filesystem", "Running e2fsck -f -n");
        let verify = self.check(target, false)?;
        if !verify.clean {
            return Err(DiskExpertError::VerificationFailed(format!(
                "Post-resize e2fsck failed: {}",
                verify.details
            )));
        }

        progress.on_progress(100.0, "Complete", "ext resize completed and verified");
        Ok(ResizeReport {
            dry_run: false,
            old_size_bytes: info.total_bytes,
            new_size_bytes: target_blocks * bs,
            clusters_relocated: 0,
            heap_shifted_clusters: 0,
            message: out.combined(),
        })
    }

    fn fixup_after_move(&self, _target: &FsTarget, _new_start_lba: u64) -> Result<()> {
        // ext2/3/4 metadata is strictly partition-relative! No LBA offset fixup needed.
        Ok(())
    }

    fn format(&self, target: &FsTarget, label: &str) -> Result<()> {
        let dev = self.device_arg(target);
        let fs_type = match self.kind {
            FilesystemKind::Ext2 => "ext2",
            FilesystemKind::Ext3 => "ext3",
            _ => "ext4",
        };
        let out = run_tool("mke2fs", &["-t", fs_type, "-L", label, "-F", dev])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("mke2fs -t {} -L {} -F {}", fs_type, label, dev),
                stderr: out.combined(),
            });
        }
        Ok(())
    }

    fn rename(&self, target: &FsTarget, new_label: &str) -> Result<()> {
        let dev = self.device_arg(target);
        let out = run_tool("e2label", &[dev, new_label])
            .or_else(|_| run_tool("tune2fs", &["-L", new_label, dev]))?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("e2label {} {}", dev, new_label),
                stderr: out.combined(),
            });
        }
        Ok(())
    }
}
