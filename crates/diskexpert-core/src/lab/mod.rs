use crate::block::FileBlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::tools::find_tool;
use crate::fs::{engine_for, FsTarget};
use crate::partition::alignment::{align_up_lba, MIB};
use crate::partition::gpt::GptTable;
use crate::platform::{attach_raw_image, detach_image, mount_partition, unmount_partition};
use crate::types::{
    FilesystemKind, IntegrityReport, LabDiskSummary, LabPreset, ManifestEntry,
    PartitionIntegrityResult, PartitionManifest,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LabMetadata {
    summary: LabDiskSummary,
    manifests: Vec<PartitionManifest>,
}

pub fn default_lab_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".diskexpert")
        .join("lab")
}

pub fn list_lab_disks(lab_dir: &Path) -> Result<Vec<LabDiskSummary>> {
    if !lab_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(lab_dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Ok(bytes) = fs::read(&p) {
                if let Ok(meta) = serde_json::from_slice::<LabMetadata>(&bytes) {
                    if Path::new(&meta.summary.image_path).is_file() {
                        out.push(meta.summary);
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(out)
}

pub fn delete_lab_disk(lab_dir: &Path, lab_id: &str) -> Result<()> {
    let meta_path = lab_dir.join(format!("{}.json", lab_id));
    if meta_path.is_file() {
        if let Ok(bytes) = fs::read(&meta_path) {
            if let Ok(meta) = serde_json::from_slice::<LabMetadata>(&bytes) {
                let img = PathBuf::from(&meta.summary.image_path);
                if img.is_file() {
                    let _ = fs::remove_file(img);
                }
            }
        }
        let _ = fs::remove_file(meta_path);
    }
    Ok(())
}

/// Create a real GPT `.img` virtual disk populated with real files + recorded SHA-256 manifest.
pub fn create_lab_disk(
    lab_dir: &Path,
    preset: LabPreset,
    name: &str,
    requested_size_mib: u64,
) -> Result<LabDiskSummary> {
    fs::create_dir_all(lab_dir)?;
    let id = Uuid::new_v4().simple().to_string();
    let img_path = lab_dir.join(format!("{}.img", id));

    let specs: Vec<(FilesystemKind, &str, u64)> = match preset {
        LabPreset::BlankGpt => Vec::new(),
        LabPreset::CrossPlatformMix => {
            let mut v = vec![
                (FilesystemKind::ExFat, "SHARED", 128),
                (FilesystemKind::Fat32, "LEGACY", 96),
            ];
            if find_tool("mke2fs").is_some() {
                v.push((FilesystemKind::Ext4, "LINUX", 96));
            }
            v
        }
        LabPreset::ExfatNtfsDual => {
            let mut v = vec![(FilesystemKind::ExFat, "DATA_EX", 128)];
            if find_tool("mkntfs").is_some() {
                v.push((FilesystemKind::Ntfs, "WIN_NTFS", 128));
            } else {
                v.push((FilesystemKind::Fat32, "DATA_FAT", 96));
            }
            v
        }
        LabPreset::AppleCrossPlatform => {
            let mut v = vec![(FilesystemKind::ExFat, "SHARED", 128), (FilesystemKind::Fat32, "BOOTFAT", 80)];
            if cfg!(target_os = "macos") {
                v.insert(0, (FilesystemKind::Apfs, "MACVOL", 160));
            }
            v
        }
        LabPreset::ExfatStress => vec![(FilesystemKind::ExFat, "EXSTRESS", requested_size_mib.max(160))],
        LabPreset::Fat32Stress => vec![(FilesystemKind::Fat32, "FATSTRESS", requested_size_mib.max(96))],
    };

    let total_parts_mib: u64 = specs.iter().map(|s| s.2).sum();
    let total_mib = (total_parts_mib + 64).max(requested_size_mib); // leave trailing unallocated space
    let total_bytes = total_mib * MIB;
    let ss = 512u32;

    // 1. Build GPT image purely in Rust
    let mut dev = FileBlockDevice::create_image(&img_path, total_bytes, ss)?;
    let mut gpt = GptTable::create_new(total_bytes, ss)?;
    let mut cursor = align_up_lba(gpt.first_usable_lba, ss);
    let mut planned = Vec::new();
    for (idx, (fs, label, mib)) in specs.iter().enumerate() {
        let len_secs = (*mib * MIB) / ss as u64;
        let end = cursor + len_secs - 1;
        gpt.add_partition(fs.default_gpt_type_guid(), cursor, end, *label)?;
        planned.push((idx, *fs, (*label).to_string(), cursor, *mib * MIB));
        cursor = end + 1;
    }
    gpt.write_to(&mut dev)?;
    drop(dev);

    // 2. Attach image via OS (`hdiutil` on macOS) to format & populate real files (skip for blank GPT!)
    let mut manifests = Vec::new();
    if !planned.is_empty() {
        let attached = attach_raw_image(&img_path)?;
        let populate_res: Result<()> = (|| {
            for (idx, fs, label, start_lba, len_bytes) in &planned {
                let Some((_, node)) = attached.partition_nodes.iter().find(|(i, _)| i == idx) else {
                    continue;
                };
                let eng = engine_for(*fs).ok_or_else(|| {
                    DiskExpertError::UnsupportedFilesystem(fs.display_name().into())
                })?;
                let tgt = FsTarget {
                    container_path: img_path.clone(),
                    os_device_node: Some(node.clone()),
                    partition_start_lba: *start_lba,
                    partition_len_bytes: *len_bytes,
                    sector_size: ss,
                };
                eng.format(&tgt, label)?;

                let mut entries = Vec::new();
                // Mount & populate files for OS-mountable filesystems (exFAT, FAT32, APFS, HFS+)
                if matches!(
                    fs,
                    FilesystemKind::ExFat | FilesystemKind::Fat32 | FilesystemKind::Apfs | FilesystemKind::HfsPlus
                ) {
                    if let Ok(mp) = mount_partition(node) {
                        let mp_path = Path::new(&mp);
                        let written = populate_sample_files(mp_path, *fs)?;
                        entries = written;
                        let _ = unmount_partition(node);
                    }
                }

                manifests.push(PartitionManifest {
                    partition_index: *idx,
                    label: label.clone(),
                    filesystem: *fs,
                    files: entries,
                });
            }
            Ok(())
        })();
        let _ = detach_image(&attached.whole_disk_node);
        populate_res?;
    }

    let file_count = manifests.iter().map(|m| m.files.len()).sum();
    let summary = LabDiskSummary {
        id: id.clone(),
        name: name.to_string(),
        preset,
        image_path: img_path.to_string_lossy().to_string(),
        size_bytes: total_bytes,
        created_at: Utc::now().to_rfc3339(),
        partitions: specs
            .iter()
            .map(|(fs, lbl, mib)| format!("{} '{}' ({} MiB)", fs.display_name(), lbl, mib))
            .collect(),
        file_count,
    };

    let meta = LabMetadata {
        summary: summary.clone(),
        manifests,
    };
    fs::write(
        lab_dir.join(format!("{}.json", id)),
        serde_json::to_vec_pretty(&meta)?,
    )?;

    Ok(summary)
}

pub fn verify_lab_disk(lab_dir: &Path, lab_id: &str) -> Result<IntegrityReport> {
    let meta_path = lab_dir.join(format!("{}.json", lab_id));
    let meta: LabMetadata = serde_json::from_slice(&fs::read(&meta_path)?)?;
    let img_path = PathBuf::from(&meta.summary.image_path);

    if meta.manifests.is_empty() {
        let mut dev = FileBlockDevice::open_image(&img_path, true)?;
        let gpt = GptTable::read_from(&mut dev)?;
        let ok = gpt.validate().is_ok();
        return Ok(IntegrityReport {
            lab_id: lab_id.to_string(),
            all_passed: ok,
            partitions: Vec::new(),
            checked_at: Utc::now().to_rfc3339(),
        });
    }

    let attached = attach_raw_image(&img_path)?;
    let mut results = Vec::new();
    let mut all_passed = true;

    let res: Result<()> = (|| {
        let mut dev = FileBlockDevice::open_image(&img_path, true)?;
        let gpt = GptTable::read_from(&mut dev)?;
        drop(dev);

        for pm in &meta.manifests {
            let Some(entry) = gpt.entries.get(pm.partition_index) else {
                all_passed = false;
                results.push(PartitionIntegrityResult {
                    partition_index: pm.partition_index,
                    label: pm.label.clone(),
                    filesystem: pm.filesystem,
                    fsck_passed: false,
                    fsck_output: "Partition no longer present in GPT (deleted or altered)".to_string(),
                    files_checked: pm.files.len(),
                    files_matched: 0,
                    mismatches: vec!["Partition missing from GPT".to_string()],
                    verified_mount: false,
                });
                continue;
            };
            let Some((_, node)) = attached
                .partition_nodes
                .iter()
                .find(|(i, _)| *i == pm.partition_index)
            else {
                all_passed = false;
                results.push(PartitionIntegrityResult {
                    partition_index: pm.partition_index,
                    label: pm.label.clone(),
                    filesystem: pm.filesystem,
                    fsck_passed: false,
                    fsck_output: "OS did not expose a device node for this partition".to_string(),
                    files_checked: pm.files.len(),
                    files_matched: 0,
                    mismatches: vec!["Device node missing".to_string()],
                    verified_mount: false,
                });
                continue;
            };
            let eng = engine_for(pm.filesystem).ok_or_else(|| {
                DiskExpertError::UnsupportedFilesystem(pm.filesystem.display_name().into())
            })?;
            let tgt = FsTarget {
                container_path: img_path.clone(),
                os_device_node: Some(node.clone()),
                partition_start_lba: entry.starting_lba,
                partition_len_bytes: entry.size_bytes(gpt.sector_size),
                sector_size: gpt.sector_size,
            };

            let check = eng.check(&tgt, false)?;
            let mut matched = 0usize;
            let mut mismatches = Vec::new();
            let mut verified_mount = false;

            if !pm.files.is_empty() {
                if let Ok(mp) = mount_partition(node) {
                    verified_mount = true;
                    let mp_path = Path::new(&mp);
                    for f in &pm.files {
                        let full = mp_path.join(&f.relative_path);
                        match sha256_file(&full) {
                            Ok(hash) if hash == f.sha256 => matched += 1,
                            Ok(hash) => mismatches.push(format!(
                                "{}: hash mismatch (expected {}, got {})",
                                f.relative_path, f.sha256, hash
                            )),
                            Err(e) => mismatches.push(format!("{}: {}", f.relative_path, e)),
                        }
                    }
                    let _ = unmount_partition(node);
                }
            }

            let part_ok = check.clean && mismatches.is_empty();
            if !part_ok {
                all_passed = false;
            }
            results.push(PartitionIntegrityResult {
                partition_index: pm.partition_index,
                label: pm.label.clone(),
                filesystem: pm.filesystem,
                fsck_passed: check.clean,
                fsck_output: check.details,
                files_checked: pm.files.len(),
                files_matched: matched,
                mismatches,
                verified_mount,
            });
        }
        Ok(())
    })();
    let _ = detach_image(&attached.whole_disk_node);
    res?;

    Ok(IntegrityReport {
        lab_id: lab_id.to_string(),
        all_passed,
        partitions: results,
        checked_at: Utc::now().to_rfc3339(),
    })
}

fn populate_sample_files(mount_root: &Path, fs: FilesystemKind) -> Result<Vec<ManifestEntry>> {
    let mut entries = Vec::new();
    let docs = mount_root.join("Documents");
    let nested = docs.join("Projects").join("Nested");
    fs::create_dir_all(&nested)?;

    let payloads: Vec<(&str, Vec<u8>)> = vec![
        (
            "Documents/readme.txt",
            format!("DiskExpert Virtual Disk Lab payload ({})\n", fs.display_name()).into_bytes(),
        ),
        (
            "Documents/Projects/Nested/config.json",
            br#"{"engine":"diskexpert","integrity":"sha256","ok":true}"#.to_vec(),
        ),
        (
            "large_contiguous.bin",
            deterministic_bytes(6 * 1024 * 1024, 0xA5),
        ),
        (
            "media_sample.dat",
            deterministic_bytes(2 * 1024 * 1024, 0x5A),
        ),
    ];

    for (rel, data) in payloads {
        let full = mount_root.join(rel);
        fs::write(&full, &data)?;
        entries.push(ManifestEntry {
            relative_path: rel.to_string(),
            size_bytes: data.len() as u64,
            sha256: sha256_bytes(&data),
        });
    }
    Ok(entries)
}

pub fn deterministic_bytes(len: usize, seed: u8) -> Vec<u8> {
    let mut out = vec![0u8; len];
    let mut x = seed as u32 | 1;
    for b in &mut out {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        *b = (x >> 24) as u8;
    }
    out
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex::encode(h.finalize())
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let data = fs::read(path)?;
    Ok(sha256_bytes(&data))
}
