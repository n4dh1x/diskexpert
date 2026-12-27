use crate::block::{BlockDevice, FileBlockDevice, SliceBlockDevice};
use crate::error::{DiskExpertError, Result};
use crate::fs::tools::{find_tool, install_hint_for, run_tool};
use crate::fs::{CheckReport, FilesystemEngine, FsInspect, FsTarget, ProgressSink, ResizeReport};
use crate::types::{FilesystemKind, FsCapabilities, ResizeLimits};

pub struct NtfsEngine;

impl NtfsEngine {
    fn device_arg<'a>(&self, target: &'a FsTarget) -> &'a str {
        target
            .os_device_node
            .as_deref()
            .unwrap_or_else(|| target.container_path.to_str().unwrap_or(""))
    }

    fn parse_ntfs_info(text: &str) -> (u64, u64, u64, bool) {
        let mut vol_size = 0u64;
        let mut min_size = 0u64;
        let mut cluster_size = 4096u64;
        let mut dirty = false;

        for line in text.lines() {
            let l = line.trim();
            if l.contains("Current volume size:") {
                vol_size = extract_first_u64_after(l, "Current volume size:").unwrap_or(vol_size);
            } else if l.contains("Cluster size") {
                cluster_size = extract_first_u64_after(l, "Cluster size").unwrap_or(cluster_size);
            } else if l.contains("You might resize at") {
                min_size = extract_first_u64_after(l, "You might resize at").unwrap_or(min_size);
            } else if l.contains("is scheduled for check")
                || l.contains("hibernation")
                || l.contains("Windows is hibernated")
                || l.contains("Volume is dirty")
            {
                dirty = true;
            }
        }
        (vol_size, min_size, cluster_size, dirty)
    }
}

fn extract_first_u64_after(line: &str, needle: &str) -> Option<u64> {
    let rest = line.split(needle).nth(1)?;
    let num_str: String = rest
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    num_str.parse::<u64>().ok()
}

impl FilesystemEngine for NtfsEngine {
    fn kind(&self) -> FilesystemKind {
        FilesystemKind::Ntfs
    }

    fn capabilities(&self) -> FsCapabilities {
        let available = find_tool("ntfsresize").is_some();
        FsCapabilities {
            filesystem: FilesystemKind::Ntfs,
            engine_name: "Userspace ntfsprogs (ntfsresize / ntfsfix — no FUSE)".to_string(),
            can_detect: true,
            can_shrink: available,
            can_grow: available,
            can_move: true,
            can_format: find_tool("mkntfs").is_some(),
            can_check: find_tool("ntfsfix").is_some() || available,
            handles_partition_table: false,
            available,
            notes: if available {
                "Pure userspace ntfsprogs — zero macFUSE or kernel extensions required.".to_string()
            } else {
                install_hint_for("ntfsresize").to_string()
            },
        }
    }

    fn inspect(&self, target: &FsTarget) -> Result<FsInspect> {
        let dev = self.device_arg(target);
        let out = run_tool("ntfsresize", &["--info", "--no-action", dev])?;
        let combined = out.combined();
        let (vol_size, min_size, cluster_size, dirty) = Self::parse_ntfs_info(&combined);
        let total = if vol_size > 0 {
            vol_size
        } else {
            target.partition_len_bytes
        };
        let used = min_size.min(total);
        Ok(FsInspect {
            filesystem: FilesystemKind::Ntfs,
            label: None,
            uuid: None,
            total_bytes: total,
            used_bytes: used,
            free_bytes: total.saturating_sub(used),
            cluster_size,
            is_dirty: dirty,
        })
    }

    fn limits(&self, target: &FsTarget, max_available_bytes: u64) -> Result<ResizeLimits> {
        let dev = self.device_arg(target);
        let out = run_tool("ntfsresize", &["--info", "--no-action", dev])?;
        let combined = out.combined();
        let (vol_size, min_size, cluster_size, dirty) = Self::parse_ntfs_info(&combined);
        let current = if vol_size > 0 {
            vol_size
        } else {
            target.partition_len_bytes
        };
        if dirty {
            return Err(DiskExpertError::VolumeDirty(
                "NTFS volume is marked dirty or hibernated. Run chkdsk in Windows or ntfsfix before resizing.".into(),
            ));
        }
        let safe_min = if min_size > 0 {
            min_size.saturating_add(min_size / 50).min(current)
        } else {
            current
        };
        Ok(ResizeLimits {
            min_bytes: safe_min,
            max_bytes: max_available_bytes.max(current),
            current_bytes: current,
            used_bytes: min_size,
            cluster_size,
            note: Some("Computed by userspace ntfsresize --info --no-action (+2% buffer).".into()),
        })
    }

    fn check(&self, target: &FsTarget, repair: bool) -> Result<CheckReport> {
        let dev = self.device_arg(target);
        if repair && find_tool("ntfsfix").is_some() {
            let out = run_tool("ntfsfix", &["-d", dev])?;
            return Ok(CheckReport {
                clean: out.success,
                repaired: out.success,
                details: out.combined(),
            });
        }
        let out = run_tool("ntfsresize", &["--info", "--no-action", dev])?;
        let combined = out.combined();
        let (_vol, _min, _cs, dirty) = Self::parse_ntfs_info(&combined);
        Ok(CheckReport {
            clean: out.success && !dirty,
            repaired: false,
            details: combined,
        })
    }

    fn resize(
        &self,
        target: &FsTarget,
        new_size_bytes: u64,
        dry_run: bool,
        progress: &mut dyn ProgressSink,
    ) -> Result<ResizeReport> {
        let dev = self.device_arg(target);
        let info = self.inspect(target)?;
        if info.is_dirty {
            return Err(DiskExpertError::VolumeDirty(
                "NTFS volume is dirty or hibernated; refusing resize without clean shutdown.".into(),
            ));
        }
        let max_ntfs_bytes = target.partition_len_bytes.saturating_sub(target.sector_size as u64);
        let grow_to_fill = new_size_bytes >= max_ntfs_bytes && new_size_bytes > info.total_bytes;
        let effective_size = new_size_bytes.min(max_ntfs_bytes);
        let size_arg = effective_size.to_string();

        progress.on_progress(15.0, "NTFS dry-run", "Validating resize via ntfsresize --no-action");
        let sim = if grow_to_fill {
            run_tool("ntfsresize", &["--no-action", dev])?
        } else {
            run_tool("ntfsresize", &["--no-action", "--size", &size_arg, dev])?
        };
        if !sim.success {
            let cmd = if grow_to_fill {
                format!("ntfsresize --no-action {}", dev)
            } else {
                format!("ntfsresize --no-action --size {} {}", size_arg, dev)
            };
            return Err(DiskExpertError::CommandFailed {
                cmd,
                stderr: sim.combined(),
            });
        }

        if dry_run {
            return Ok(ResizeReport {
                dry_run: true,
                old_size_bytes: info.total_bytes,
                new_size_bytes: effective_size,
                clusters_relocated: 0,
                heap_shifted_clusters: 0,
                message: sim.combined(),
            });
        }

        let phase_msg = if grow_to_fill {
            "Expanding NTFS to fill partition".to_string()
        } else {
            format!("Running ntfsresize --size {}", size_arg)
        };
        progress.on_progress(45.0, "Resizing NTFS", &phase_msg);
        let out = if grow_to_fill {
            let o = run_tool("ntfsresize", &["--no-progress-bar", "--batch", dev]);
            match o {
                Ok(r) if !r.success && r.stderr.contains("unrecognized") => {
                    run_tool("ntfsresize", &[dev])?
                }
                Ok(r) => r,
                Err(e) => return Err(e),
            }
        } else {
            let o = run_tool(
                "ntfsresize",
                &["--size", &size_arg, "--no-progress-bar", "--batch", dev],
            );
            // Fallback if ntfsresize doesn't accept --batch
            match o {
                Ok(r) if !r.success && r.stderr.contains("unrecognized") => {
                    run_tool("ntfsresize", &["--size", &size_arg, dev])?
                }
                Ok(r) => r,
                Err(e) => return Err(e),
            }
        };
        if !out.success {
            let cmd = if grow_to_fill {
                format!("ntfsresize {}", dev)
            } else {
                format!("ntfsresize --size {} {}", size_arg, dev)
            };
            return Err(DiskExpertError::CommandFailed {
                cmd,
                stderr: out.combined(),
            });
        }

        // Clear the resize-scheduled consistency check flag so subsequent VerifyFs / resizes see a clean volume.
        if find_tool("ntfsfix").is_some() {
            progress.on_progress(85.0, "Finalizing NTFS", "Clearing resize check flag via ntfsfix -d");
            let fx = run_tool("ntfsfix", &["-d", dev])?;
            if !fx.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("ntfsfix -d {}", dev),
                    stderr: fx.combined(),
                });
            }
        }

        progress.on_progress(100.0, "Complete", "NTFS resize complete");
        Ok(ResizeReport {
            dry_run: false,
            old_size_bytes: info.total_bytes,
            new_size_bytes: effective_size,
            clusters_relocated: 0,
            heap_shifted_clusters: 0,
            message: out.combined(),
        })
    }

    /// Critical NTFS move fixup: patch `HiddenSectors` (u32 LE at offset 0x1C)
    /// in BOTH the Primary Boot Sector (offset 0) AND the Backup Boot Sector (final sector of the partition).
    fn fixup_after_move(&self, target: &FsTarget, new_start_lba: u64) -> Result<()> {
        let mut dev = FileBlockDevice::open_image(&target.container_path, false)?;
        let mut slice = SliceBlockDevice::new(
            &mut dev,
            target.partition_byte_offset(),
            target.partition_len_bytes,
        )?;
        let sec0 = slice.read_vec_at(0, 512)?;
        if &sec0[3..11] != b"NTFS    " {
            return Err(DiskExpertError::FsCorrupted(
                "Missing NTFS signature during post-move HiddenSectors fixup".into(),
            ));
        }
        let bps = u16::from_le_bytes(sec0[11..13].try_into().unwrap()) as u64;
        let hidden = u32::try_from(new_start_lba).unwrap_or(0).to_le_bytes();

        // Patch Primary Boot Sector offset 0x1C
        slice.write_all_at(0x1C, &hidden)?;

        // Patch Backup Boot Sector (final sector of partition)
        let last_sec_off = target.partition_len_bytes.saturating_sub(bps.max(512));
        if last_sec_off >= bps.max(512) {
            let backup_sig = slice.read_vec_at(last_sec_off + 3, 8)?;
            if backup_sig == *b"NTFS    " {
                slice.write_all_at(last_sec_off + 0x1C, &hidden)?;
            }
        }
        slice.flush()?;
        Ok(())
    }

    fn format(&self, target: &FsTarget, label: &str) -> Result<()> {
        let dev = self.device_arg(target);
        let out = run_tool("mkntfs", &["-f", "-Q", "-L", label, dev])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("mkntfs -f -Q -L {} {}", label, dev),
                stderr: out.combined(),
            });
        }
        Ok(())
    }

    fn rename(&self, target: &FsTarget, new_label: &str) -> Result<()> {
        let dev = self.device_arg(target);
        let out = run_tool("ntfslabel", &[dev, new_label])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("ntfslabel {} {}", dev, new_label),
                stderr: out.combined(),
            });
        }
        Ok(())
    }
}
