#[cfg(target_os = "macos")]
use crate::error::{DiskExpertError, Result};
#[cfg(target_os = "macos")]
use crate::fs::tools::run_tool;
#[cfg(target_os = "macos")]
use crate::platform::{is_boot_mount, AttachedImage};
#[cfg(target_os = "macos")]
use crate::types::{
    ApfsContainerInfo, ApfsVolumeInfo, DiskInfo, DiskKind, FilesystemKind, FreeRegion,
    PartitionInfo, PartitionScheme,
};
#[cfg(target_os = "macos")]
use plist::Value;
#[cfg(target_os = "macos")]
use std::collections::HashSet;
#[cfg(target_os = "macos")]
use std::io::Cursor;
#[cfg(target_os = "macos")]
use std::path::Path;

#[cfg(target_os = "macos")]
fn whole_disk_id(dev_id: &str) -> String {
    let trimmed = dev_id.trim().trim_start_matches("/dev/");
    let base = trimmed
        .strip_prefix("rdisk")
        .map(|rest| format!("disk{}", rest))
        .unwrap_or_else(|| trimmed.to_string());
    if let Some(rest) = base.strip_prefix("disk") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return format!("disk{}", digits);
        }
    }
    base
}

#[cfg(target_os = "macos")]
fn normalize_dev_id(dev_id: &str) -> String {
    let trimmed = dev_id.trim().trim_start_matches("/dev/");
    trimmed
        .strip_prefix("rdisk")
        .map(|rest| format!("disk{}", rest))
        .unwrap_or_else(|| trimmed.to_string())
}

#[cfg(target_os = "macos")]
fn system_content_reason(content: &str) -> Option<&'static str> {
    let c = content.trim().to_ascii_lowercase();
    match c.as_str() {
        "efi" | "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" => {
            Some("EFI System Partition (firmware bootloader)")
        }
        "apple_apfs_isc" | "69646961-6700-11aa-aa11-00306543ecac" => {
            Some("Apple Silicon iBoot System Container (firmware-critical)")
        }
        "apple_apfs_recovery" | "52637672-7900-11aa-aa11-00306543ecac" => {
            Some("Apple Silicon RecoveryOS Container")
        }
        "apple_boot" | "426f6f74-0000-11aa-aa11-00306543ecac" => {
            Some("macOS Recovery / Boot Partition")
        }
        "apple_corestorage" | "apple_kernelcoredump" | "apple_loader" => {
            Some("Apple System / Firmware Partition")
        }
        "microsoft reserved" | "e3c9e316-0b5c-4db8-817d-f92df00215ae" => {
            Some("Microsoft Reserved Partition (MSR)")
        }
        "windows recovery" | "de94bba4-06d1-4d40-a16a-bfd50179d6ac" => {
            Some("Windows Recovery Environment (WinRE)")
        }
        "bios boot" | "21686148-6449-6e6f-744e-656564454649" => {
            Some("BIOS Boot Partition (GRUB)")
        }
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn collect_apfs_stores(dict: &plist::Dictionary, out: &mut HashSet<String>) {
    if let Some(stores) = dict.get("APFSPhysicalStores").and_then(|v| v.as_array()) {
        for s in stores {
            if let Some(store_id) = s
                .as_dictionary()
                .and_then(|sd| sd.get("APFSPhysicalStore"))
                .and_then(|v| v.as_string())
            {
                let norm = normalize_dev_id(store_id);
                out.insert(whole_disk_id(&norm));
                out.insert(norm);
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub fn detect_boot_disk_identifiers() -> HashSet<String> {
    let mut ids = HashSet::new();
    for mount in ["/", "/System/Volumes/Data"] {
        let Ok(info) = diskutil_info(mount) else {
            continue;
        };
        for key in ["DeviceIdentifier", "ParentWholeDisk", "APFSContainerReference"] {
            if let Some(val) = info.get(key).and_then(|v| v.as_string()) {
                let norm = normalize_dev_id(val);
                ids.insert(whole_disk_id(&norm));
                ids.insert(norm);
            }
        }
        collect_apfs_stores(&info, &mut ids);
        if let Some(container_ref) = info.get("APFSContainerReference").and_then(|v| v.as_string())
        {
            if let Ok(c_info) = diskutil_info(container_ref) {
                collect_apfs_stores(&c_info, &mut ids);
            }
        }
    }
    if ids.is_empty() {
        ids.insert("disk0".to_string());
    }
    ids
}

#[cfg(target_os = "macos")]
pub fn check_device_protection(target_path: &Path) -> Result<Option<String>> {
    if target_path.is_file() {
        return Ok(None);
    }
    let path_str = target_path.to_string_lossy();
    let raw_id = normalize_dev_id(&path_str);
    let whole_id = whole_disk_id(&raw_id);

    let boot_ids = detect_boot_disk_identifiers();
    if boot_ids.contains(&whole_id) || boot_ids.contains(&raw_id) {
        return Ok(Some(format!(
            "Active macOS boot disk (/dev/{}) is write-protected",
            whole_id
        )));
    }

    for candidate in [&raw_id, &whole_id] {
        let Ok(info) = diskutil_info(candidate) else {
            continue;
        };
        let is_internal = info
            .get("Internal")
            .and_then(|v| v.as_boolean())
            .unwrap_or(false);
        let is_virtual = info
            .get("VirtualOrPhysical")
            .and_then(|v| v.as_string())
            .map(|s| s.eq_ignore_ascii_case("Virtual"))
            .unwrap_or(false);
        if is_internal && !is_virtual {
            return Ok(Some(format!(
                "Internal SSD (/dev/{}) is write-protected against modification",
                whole_id
            )));
        }
        if info
            .get("OSInternalMedia")
            .and_then(|v| v.as_boolean())
            .unwrap_or(false)
        {
            return Ok(Some(format!(
                "OS-internal system media (/dev/{}) is write-protected",
                raw_id
            )));
        }
        if let Some(content) = info.get("Content").and_then(|v| v.as_string()) {
            if let Some(reason) = system_content_reason(content) {
                return Ok(Some(reason.to_string()));
            }
        }
        let mp = info.get("MountPoint").and_then(|v| v.as_string());
        if is_boot_mount(mp) {
            return Ok(Some("Mounted system boot volume is write-protected".to_string()));
        }
    }

    Ok(None)
}

#[cfg(target_os = "macos")]
pub fn list_physical_disks() -> Result<Vec<DiskInfo>> {
    let out = run_tool("diskutil", &["list", "-plist"])?;
    if !out.success {
        return Err(DiskExpertError::CommandFailed {
            cmd: "diskutil list -plist".into(),
            stderr: out.combined(),
        });
    }
    let root = Value::from_reader(Cursor::new(out.stdout.as_bytes()))?;
    let dict = root
        .as_dictionary()
        .ok_or_else(|| DiskExpertError::Plist("Expected root dictionary".into()))?;
    let all = dict
        .get("AllDisksAndPartitions")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let boot_ids = detect_boot_disk_identifiers();
    let apfs_stores = load_apfs_store_summaries(&all);
    let mut disks = Vec::new();
    for item in all {
        let Some(d) = item.as_dictionary() else {
            continue;
        };
        let Some(dev_id) = d.get("DeviceIdentifier").and_then(|v| v.as_string()) else {
            continue;
        };
        let is_os_internal = d
            .get("OSInternal")
            .and_then(|v| v.as_boolean())
            .unwrap_or(false);
        if is_os_internal {
            continue;
        }
        let info = diskutil_info(dev_id).ok();
        let is_synthesized_apfs = d.get("APFSPhysicalStores").is_some()
            || info
                .as_ref()
                .and_then(|i| i.get("APFSContainerReference"))
                .and_then(|v| v.as_string())
                .map(|r| r == dev_id)
                .unwrap_or(false)
            || info
                .as_ref()
                .and_then(|i| i.get("Content"))
                .and_then(|v| v.as_string())
                .map(|c| c == "EF57347C-0000-11AA-AA11-00306543ECAC")
                .unwrap_or(false);
        if is_synthesized_apfs {
            continue;
        }
        let total_bytes = d
            .get("Size")
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(0);
        let content = d
            .get("Content")
            .and_then(|v| v.as_string())
            .unwrap_or("");
        let scheme = if content.contains("GUID") {
            PartitionScheme::Gpt
        } else if content.contains("FDisk") || content.contains("MBR") {
            PartitionScheme::Mbr
        } else {
            PartitionScheme::Raw
        };

        let is_internal = info
            .as_ref()
            .and_then(|i| i.get("Internal"))
            .and_then(|v| v.as_boolean())
            .unwrap_or(false);
        let is_virtual = info
            .as_ref()
            .and_then(|i| i.get("VirtualOrPhysical"))
            .and_then(|v| v.as_string())
            .map(|s| s.eq_ignore_ascii_case("Virtual"))
            .unwrap_or(false);
        let kind = if is_virtual {
            DiskKind::VirtualImage
        } else if is_internal {
            DiskKind::Internal
        } else {
            DiskKind::External
        };

        let sector_size = info
            .as_ref()
            .and_then(|i| i.get("DeviceBlockSize"))
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(512) as u32;
        let media_name = info
            .as_ref()
            .and_then(|i| i.get("MediaName"))
            .and_then(|v| v.as_string())
            .unwrap_or(dev_id)
            .to_string();
        let is_ro = info
            .as_ref()
            .and_then(|i| i.get("WritableMedia"))
            .and_then(|v| v.as_boolean())
            .map(|w| !w)
            .unwrap_or(false);

        let parts_arr = d
            .get("Partitions")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut partitions = Vec::new();
        let mut cursor_lba = 40u64;
        let mut is_boot_disk = boot_ids.contains(dev_id);
        let mut is_mounted = false;

        // First scan partition mount points/boot membership so whole-disk boot status is known upfront.
        for pv in &parts_arr {
            let Some(pd) = pv.as_dictionary() else {
                continue;
            };
            let p_id = pd
                .get("DeviceIdentifier")
                .and_then(|v| v.as_string())
                .unwrap_or("");
            let mp = pd.get("MountPoint").and_then(|v| v.as_string());
            if is_boot_mount(mp) || boot_ids.contains(p_id) {
                is_boot_disk = true;
            }
        }

        let disk_protection_reason: Option<String> = if is_boot_disk {
            Some(if kind == DiskKind::Internal {
                "Active macOS boot drive (Internal SSD) — protected against modification"
                    .to_string()
            } else {
                "Active macOS boot drive — protected against modification".to_string()
            })
        } else if kind == DiskKind::Internal {
            Some("Internal SSD — protected against accidental modification".to_string())
        } else if is_ro {
            Some("Read-only media".to_string())
        } else {
            None
        };

        for (idx, pv) in parts_arr.iter().enumerate() {
            let Some(pd) = pv.as_dictionary() else {
                continue;
            };
            let p_id = pd
                .get("DeviceIdentifier")
                .and_then(|v| v.as_string())
                .unwrap_or("")
                .to_string();
            let p_size = pd
                .get("Size")
                .and_then(|v| v.as_unsigned_integer())
                .unwrap_or(0);
            let p_content = pd.get("Content").and_then(|v| v.as_string()).unwrap_or("");
            let p_info = diskutil_info(&p_id).ok();

            let fs_type_str = p_info
                .as_ref()
                .and_then(|i| i.get("FilesystemType").or_else(|| i.get("FilesystemName")))
                .and_then(|v| v.as_string())
                .unwrap_or("");
            let fs = map_macos_fs(p_content, fs_type_str);

            let mount_point = pd
                .get("MountPoint")
                .and_then(|v| v.as_string())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| {
                    p_info
                        .as_ref()
                        .and_then(|i| i.get("MountPoint"))
                        .and_then(|v| v.as_string())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                })
                .or_else(|| apfs_stores.get(&p_id).and_then(|a| a.mount_point.clone()));
            if mount_point.is_some() {
                is_mounted = true;
            }
            let p_info_content = p_info
                .as_ref()
                .and_then(|i| i.get("Content"))
                .and_then(|v| v.as_string())
                .unwrap_or("");
            let sys_reason =
                system_content_reason(p_content).or_else(|| system_content_reason(p_info_content));
            let is_sys = fs == FilesystemKind::Efi || sys_reason.is_some();

            let p_is_boot = is_boot_mount(mount_point.as_deref())
                || boot_ids.contains(&p_id)
                || is_boot_disk
                || (fs == FilesystemKind::Apfs && is_internal && content.contains("GUID"));
            if is_boot_mount(mount_point.as_deref()) || boot_ids.contains(&p_id) {
                is_boot_disk = true;
            }

            let part_protection_reason = if let Some(sr) = sys_reason {
                Some(sr.to_string())
            } else if boot_ids.contains(&p_id) {
                Some("Active macOS boot container (backs /)".to_string())
            } else if p_is_boot {
                Some("Partition on active boot disk".to_string())
            } else {
                disk_protection_reason.clone()
            };
            let part_protected = p_is_boot || is_sys || part_protection_reason.is_some();

            let mut fs = fs;
            if !part_protected && matches!(fs, FilesystemKind::Unknown | FilesystemKind::Fat32) {
                if let Ok(mut slice_dev) =
                    crate::block::FileBlockDevice::open_image(format!("/dev/r{}", p_id), true)
                {
                    if let Ok(probed) = crate::probe::probe_filesystem(&mut slice_dev) {
                        if probed.filesystem != FilesystemKind::Unknown {
                            fs = probed.filesystem;
                        }
                    }
                }
            }

            let offset_bytes = p_info
                .as_ref()
                .and_then(|i| i.get("PartitionMapPartitionOffset"))
                .and_then(|v| v.as_unsigned_integer());
            let start_lba = offset_bytes
                .map(|b| b / sector_size.max(512) as u64)
                .unwrap_or(cursor_lba);
            let len_secs = p_size / sector_size.max(512) as u64;
            let end_lba = start_lba.saturating_add(len_secs.saturating_sub(1));
            cursor_lba = end_lba + 1;

            let label = pd
                .get("VolumeName")
                .and_then(|v| v.as_string())
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| apfs_stores.get(&p_id).and_then(|a| a.volume_name.clone()));

            let (used_bytes, free_bytes) = if let Some(apfs) = apfs_stores.get(&p_id) {
                (
                    Some(apfs.capacity_ceiling.saturating_sub(apfs.capacity_free)),
                    Some(apfs.capacity_free),
                )
            } else {
                let vol_size = p_info
                    .as_ref()
                    .and_then(|i| i.get("VolumeSize"))
                    .and_then(|v| v.as_unsigned_integer())
                    .unwrap_or(0);
                if mount_point.is_some() || vol_size > 0 {
                    let fb = p_info
                        .as_ref()
                        .and_then(|i| i.get("FreeSpace").or_else(|| i.get("APFSContainerFree")))
                        .and_then(|v| v.as_unsigned_integer());
                    let base = if vol_size > 0 { vol_size } else { p_size };
                    (fb.map(|f| base.saturating_sub(f)), fb)
                } else {
                    (None, None)
                }
            };

            partitions.push(PartitionInfo {
                id: p_id.clone(),
                index: idx,
                name: label.clone().unwrap_or_else(|| p_id.clone()),
                label,
                uuid: pd
                    .get("DiskUUID")
                    .or_else(|| pd.get("VolumeUUID"))
                    .and_then(|v| v.as_string())
                    .unwrap_or(&p_id)
                    .to_string(),
                type_guid: None,
                start_lba,
                end_lba,
                size_bytes: p_size,
                used_bytes,
                free_bytes,
                filesystem: fs,
                device_node: Some(format!("/dev/{}", p_id)),
                mount_point,
                is_boot_volume: p_is_boot,
                is_system_reserved: is_sys,
                is_dirty: false,
                can_shrink: !part_protected && fs != FilesystemKind::Unknown,
                can_grow: !part_protected && fs != FilesystemKind::Unknown,
                can_move: !part_protected && fs.is_movable_start_lba(),
                min_size_bytes: None,
                protection_reason: part_protection_reason,
            });
        }

        // Skip synthesized APFS-only container disks that duplicate physical partitions
        if content == "EF57347C-0000-11AA-AA11-00306543ECAC" && parts_arr.is_empty() {
            continue;
        }

        let total_sectors = total_bytes / sector_size.max(512) as u64;
        // Derive approximate free gaps if partition map offsets exist
        let mut free_regions = Vec::new();
        let mut cur = 2048u64.min(total_sectors);
        for p in &partitions {
            if p.start_lba > cur && (p.start_lba - cur) * sector_size as u64 >= 1024 * 1024 {
                free_regions.push(FreeRegion {
                    id: format!("free-{}", cur),
                    start_lba: cur,
                    end_lba: p.start_lba - 1,
                    size_bytes: (p.start_lba - cur) * sector_size as u64,
                });
            }
            cur = cur.max(p.end_lba + 1);
        }
        let last_usable = total_sectors.saturating_sub(34);
        if cur < last_usable && (last_usable - cur) * sector_size as u64 >= 1024 * 1024 {
            free_regions.push(FreeRegion {
                id: format!("free-{}", cur),
                start_lba: cur,
                end_lba: last_usable,
                size_bytes: (last_usable - cur + 1) * sector_size as u64,
            });
        }

        disks.push(DiskInfo {
            id: dev_id.to_string(),
            name: format!("{} ({})", media_name, dev_id),
            device_path: format!("/dev/{}", dev_id),
            image_path: None,
            kind,
            scheme,
            sector_size,
            total_bytes,
            total_sectors,
            first_usable_lba: 34,
            last_usable_lba: last_usable,
            disk_guid: None,
            is_boot_disk,
            is_read_only: is_ro,
            is_mounted,
            partitions,
            free_regions,
            lab_id: None,
            protection_reason: disk_protection_reason,
        });
    }

    Ok(disks)
}

#[cfg(target_os = "macos")]
struct ApfsStoreSummary {
    volume_name: Option<String>,
    mount_point: Option<String>,
    capacity_ceiling: u64,
    capacity_free: u64,
}

#[cfg(target_os = "macos")]
fn load_apfs_store_summaries(all_disks: &[Value]) -> std::collections::HashMap<String, ApfsStoreSummary> {
    let mut vol_mounts: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for item in all_disks {
        let Some(d) = item.as_dictionary() else {
            continue;
        };
        if let Some(vols) = d.get("APFSVolumes").and_then(|v| v.as_array()) {
            for v in vols {
                let Some(vd) = v.as_dictionary() else {
                    continue;
                };
                if let (Some(id), Some(mp)) = (
                    vd.get("DeviceIdentifier").and_then(|x| x.as_string()),
                    vd.get("MountPoint")
                        .and_then(|x| x.as_string())
                        .filter(|s| !s.is_empty()),
                ) {
                    vol_mounts.insert(normalize_dev_id(id), mp.to_string());
                }
            }
        }
    }

    let mut out = std::collections::HashMap::new();
    let Ok(cmd) = run_tool("diskutil", &["apfs", "list", "-plist"]) else {
        return out;
    };
    if !cmd.success {
        return out;
    }
    let Ok(val) = Value::from_reader(Cursor::new(cmd.stdout.as_bytes())) else {
        return out;
    };
    let Some(containers) = val
        .as_dictionary()
        .and_then(|d| d.get("Containers"))
        .and_then(|v| v.as_array())
    else {
        return out;
    };

    for c in containers {
        let Some(cd) = c.as_dictionary() else {
            continue;
        };
        let ceiling = cd
            .get("CapacityCeiling")
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(0);
        let free = cd
            .get("CapacityFree")
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(0);

        let vols = cd
            .get("Volumes")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let is_aux_role = |roles: &[Value]| -> bool {
            roles.iter().any(|r| {
                matches!(
                    r.as_string(),
                    Some("Preboot")
                        | Some("Recovery")
                        | Some("VM")
                        | Some("Update")
                        | Some("xART")
                        | Some("Hardware")
                )
            })
        };
        let primary = vols
            .iter()
            .find(|v| {
                let Some(vd) = v.as_dictionary() else {
                    return false;
                };
                let roles = vd
                    .get("Roles")
                    .and_then(|r| r.as_array())
                    .map(|a| a.as_slice())
                    .unwrap_or(&[]);
                roles.iter().any(|r| r.as_string() == Some("Data"))
            })
            .or_else(|| {
                vols.iter().find(|v| {
                    let Some(vd) = v.as_dictionary() else {
                        return false;
                    };
                    let roles = vd
                        .get("Roles")
                        .and_then(|r| r.as_array())
                        .map(|a| a.as_slice())
                        .unwrap_or(&[]);
                    !is_aux_role(roles)
                })
            })
            .or_else(|| vols.first());

        let (vol_name, mount_point) = match primary.and_then(|v| v.as_dictionary()) {
            Some(vd) => {
                let name = vd
                    .get("Name")
                    .and_then(|x| x.as_string())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string());
                let dev_id = vd
                    .get("DeviceIdentifier")
                    .and_then(|x| x.as_string())
                    .map(normalize_dev_id);
                let mp = dev_id.and_then(|id| vol_mounts.get(&id).cloned());
                (name, mp)
            }
            None => (None, None),
        };

        if let Some(stores) = cd.get("PhysicalStores").and_then(|v| v.as_array()) {
            for st in stores {
                if let Some(sid) = st
                    .as_dictionary()
                    .and_then(|sd| sd.get("DeviceIdentifier"))
                    .and_then(|v| v.as_string())
                {
                    out.insert(
                        normalize_dev_id(sid),
                        ApfsStoreSummary {
                            volume_name: vol_name.clone(),
                            mount_point: mount_point.clone(),
                            capacity_ceiling: ceiling,
                            capacity_free: free,
                        },
                    );
                }
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
pub(crate) fn diskutil_info(dev_id: &str) -> Result<plist::Dictionary> {
    let out = run_tool("diskutil", &["info", "-plist", dev_id])?;
    if !out.success {
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("diskutil info -plist {}", dev_id),
            stderr: out.combined(),
        });
    }
    let val = Value::from_reader(Cursor::new(out.stdout.as_bytes()))?;
    val.into_dictionary()
        .ok_or_else(|| DiskExpertError::Plist("Expected dictionary".into()))
}

#[cfg(target_os = "macos")]
fn map_macos_fs(content: &str, fs_type: &str) -> FilesystemKind {
    let ft = fs_type.to_ascii_lowercase();
    let ct = content.to_ascii_lowercase();
    if ct == "efi" || ct == "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" {
        FilesystemKind::Efi
    } else if ft.contains("apfs") || ct.contains("apple_apfs") {
        FilesystemKind::Apfs
    } else if ft.contains("hfs") || ct.contains("apple_hfs") {
        FilesystemKind::HfsPlus
    } else if ft.contains("exfat") {
        FilesystemKind::ExFat
    } else if ft.contains("ntfs") {
        FilesystemKind::Ntfs
    } else if ft.contains("ext4") {
        FilesystemKind::Ext4
    } else if ft.contains("ext3") {
        FilesystemKind::Ext3
    } else if ft.contains("ext2") {
        FilesystemKind::Ext2
    } else if ft.contains("msdos") || ft.contains("fat") || ct.contains("dos_fat_32") {
        FilesystemKind::Fat32
    } else {
        FilesystemKind::Unknown
    }
}

#[cfg(target_os = "macos")]
fn apfs_containers_for_disk(device_path: &str) -> Vec<String> {
    let target_whole = whole_disk_id(device_path);
    let mut containers = Vec::new();
    let Ok(cmd) = run_tool("diskutil", &["apfs", "list", "-plist"]) else {
        return containers;
    };
    if !cmd.success {
        return containers;
    }
    let Ok(val) = Value::from_reader(Cursor::new(cmd.stdout.as_bytes())) else {
        return containers;
    };
    let Some(list) = val
        .as_dictionary()
        .and_then(|d| d.get("Containers"))
        .and_then(|v| v.as_array())
    else {
        return containers;
    };
    for c in list {
        let Some(cd) = c.as_dictionary() else {
            continue;
        };
        let Some(cref) = cd.get("ContainerReference").and_then(|v| v.as_string()) else {
            continue;
        };
        let matches = cd
            .get("PhysicalStores")
            .and_then(|v| v.as_array())
            .map(|stores| {
                stores.iter().any(|s| {
                    s.as_dictionary()
                        .and_then(|sd| sd.get("DeviceIdentifier"))
                        .and_then(|v| v.as_string())
                        .map(|sid| whole_disk_id(sid) == target_whole)
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        if matches {
            containers.push(normalize_dev_id(cref));
        }
    }
    containers
}

#[cfg(target_os = "macos")]
pub(crate) fn apfs_container_for_store(store_node: &str) -> Option<String> {
    let norm = normalize_dev_id(store_node);
    let cmd = run_tool("diskutil", &["apfs", "list", "-plist"]).ok()?;
    if !cmd.success {
        return None;
    }
    let val = Value::from_reader(Cursor::new(cmd.stdout.as_bytes())).ok()?;
    let list = val
        .as_dictionary()
        .and_then(|d| d.get("Containers"))
        .and_then(|v| v.as_array())?;
    for c in list {
        let Some(cd) = c.as_dictionary() else {
            continue;
        };
        let Some(cref) = cd.get("ContainerReference").and_then(|v| v.as_string()) else {
            continue;
        };
        let matches = cd
            .get("PhysicalStores")
            .and_then(|v| v.as_array())
            .map(|stores| {
                stores.iter().any(|s| {
                    s.as_dictionary()
                        .and_then(|sd| sd.get("DeviceIdentifier"))
                        .and_then(|v| v.as_string())
                        .map(|sid| normalize_dev_id(sid) == norm)
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        if matches {
            return Some(normalize_dev_id(cref));
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn load_apfs_volume_mount_points() -> std::collections::HashMap<String, String> {
    let mut vol_mounts = std::collections::HashMap::new();
    let Ok(out) = run_tool("diskutil", &["list", "-plist"]) else {
        return vol_mounts;
    };
    if !out.success {
        return vol_mounts;
    }
    let Ok(root) = Value::from_reader(Cursor::new(out.stdout.as_bytes())) else {
        return vol_mounts;
    };
    let Some(all) = root
        .as_dictionary()
        .and_then(|d| d.get("AllDisksAndPartitions"))
        .and_then(|v| v.as_array())
    else {
        return vol_mounts;
    };
    for item in all {
        let Some(d) = item.as_dictionary() else {
            continue;
        };
        if let Some(vols) = d.get("APFSVolumes").and_then(|v| v.as_array()) {
            for v in vols {
                let Some(vd) = v.as_dictionary() else {
                    continue;
                };
                if let (Some(id), Some(mp)) = (
                    vd.get("DeviceIdentifier").and_then(|x| x.as_string()),
                    vd.get("MountPoint")
                        .and_then(|x| x.as_string())
                        .filter(|s| !s.is_empty()),
                ) {
                    vol_mounts.insert(normalize_dev_id(id), mp.to_string());
                }
            }
        }
    }
    vol_mounts
}

#[cfg(target_os = "macos")]
pub fn list_apfs_container_volumes(store_node: &str) -> Result<ApfsContainerInfo> {
    let norm = normalize_dev_id(store_node);
    let vol_mounts = load_apfs_volume_mount_points();
    let cmd = run_tool("diskutil", &["apfs", "list", "-plist"])?;
    if !cmd.success {
        return Err(DiskExpertError::CommandFailed {
            cmd: "diskutil apfs list -plist".into(),
            stderr: cmd.combined(),
        });
    }
    let val = Value::from_reader(Cursor::new(cmd.stdout.as_bytes()))?;
    let containers = val
        .as_dictionary()
        .and_then(|d| d.get("Containers"))
        .and_then(|v| v.as_array())
        .ok_or_else(|| DiskExpertError::Plist("Missing Containers array in diskutil apfs list".into()))?;

    for c in containers {
        let Some(cd) = c.as_dictionary() else {
            continue;
        };
        let Some(cref) = cd.get("ContainerReference").and_then(|v| v.as_string()) else {
            continue;
        };
        let cref_norm = normalize_dev_id(cref);
        let stores = cd
            .get("PhysicalStores")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let matched_store = stores.iter().find_map(|s| {
            s.as_dictionary()
                .and_then(|sd| sd.get("DeviceIdentifier"))
                .and_then(|v| v.as_string())
                .map(normalize_dev_id)
                .filter(|sid| *sid == norm)
        });
        if matched_store.is_none() && cref_norm != norm {
            continue;
        }
        let physical_store = matched_store.unwrap_or_else(|| {
            stores
                .first()
                .and_then(|s| s.as_dictionary())
                .and_then(|sd| sd.get("DeviceIdentifier"))
                .and_then(|v| v.as_string())
                .map(normalize_dev_id)
                .unwrap_or_else(|| norm.clone())
        });

        let capacity_ceiling = cd
            .get("CapacityCeiling")
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(0);
        let capacity_free = cd
            .get("CapacityFree")
            .and_then(|v| v.as_unsigned_integer())
            .unwrap_or(0);

        let vols = cd
            .get("Volumes")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut volumes = Vec::with_capacity(vols.len());
        for v in vols {
            let Some(vd) = v.as_dictionary() else {
                continue;
            };
            let device_id = vd
                .get("DeviceIdentifier")
                .and_then(|x| x.as_string())
                .map(normalize_dev_id)
                .unwrap_or_default();
            let name = vd
                .get("Name")
                .and_then(|x| x.as_string())
                .unwrap_or("")
                .to_string();
            let uuid = vd
                .get("APFSVolumeUUID")
                .and_then(|x| x.as_string())
                .unwrap_or("")
                .to_string();
            let capacity_in_use = vd
                .get("CapacityInUse")
                .and_then(|x| x.as_unsigned_integer())
                .unwrap_or(0);
            let capacity_reserve = vd
                .get("CapacityReserve")
                .and_then(|x| x.as_unsigned_integer())
                .unwrap_or(0);
            let capacity_quota = vd
                .get("CapacityQuota")
                .and_then(|x| x.as_unsigned_integer())
                .unwrap_or(0);
            let roles = vd
                .get("Roles")
                .and_then(|x| x.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|r| r.as_string().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            let encrypted = vd
                .get("Encryption")
                .and_then(|x| x.as_boolean())
                .unwrap_or(false);
            let filevault = vd
                .get("FileVault")
                .and_then(|x| x.as_boolean())
                .unwrap_or(false);
            let locked = vd
                .get("Locked")
                .and_then(|x| x.as_boolean())
                .unwrap_or(false);
            let mount_point = vol_mounts.get(&device_id).cloned();

            volumes.push(ApfsVolumeInfo {
                device_id,
                name,
                uuid,
                mount_point,
                capacity_in_use,
                capacity_reserve,
                capacity_quota,
                roles,
                encrypted,
                filevault,
                locked,
            });
        }

        return Ok(ApfsContainerInfo {
            container_ref: cref_norm,
            physical_store,
            capacity_ceiling,
            capacity_free,
            volumes,
        });
    }

    Err(DiskExpertError::InvalidOperation(format!(
        "No synthesized APFS container found for '{}'",
        store_node
    )))
}

#[cfg(target_os = "macos")]
pub fn add_apfs_volume(
    store_node: &str,
    name: &str,
    case_sensitive: bool,
    reserve_bytes: Option<u64>,
    quota_bytes: Option<u64>,
) -> Result<ApfsVolumeInfo> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(DiskExpertError::InvalidOperation(
            "APFS volume name cannot be empty".into(),
        ));
    }
    crate::platform::assert_device_writable(Path::new(store_node))?;
    let cref = apfs_container_for_store(store_node).ok_or_else(|| {
        DiskExpertError::InvalidOperation(format!(
            "No synthesized APFS container found for '{}'",
            store_node
        ))
    })?;
    let cref_path = format!("/dev/{}", cref);
    crate::platform::assert_device_writable(Path::new(&cref_path))?;

    let fs_arg = if case_sensitive { "APFSX" } else { "APFS" };
    let mut args = vec![
        "apfs".to_string(),
        "addVolume".to_string(),
        cref.clone(),
        fs_arg.to_string(),
        trimmed.to_string(),
    ];
    if let Some(r) = reserve_bytes.filter(|&v| v > 0) {
        args.push("-reserve".to_string());
        args.push(format!("{}B", r));
    }
    if let Some(q) = quota_bytes.filter(|&v| v > 0) {
        args.push("-quota".to_string());
        args.push(format!("{}B", q));
    }
    let arg_refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = run_tool("diskutil", &arg_refs)?;
    if !out.success {
        let combined = out.combined();
        if combined.contains("-69493") {
            return Err(DiskExpertError::InsufficientFreeSpace(
                "APFS container reached macOS's volume limit for its current size (macOS requires roughly 512 MiB per volume). Upsize the APFS partition first to add more volumes.".into(),
            ));
        }
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("diskutil {}", args.join(" ")),
            stderr: combined,
        });
    }

    let container = list_apfs_container_volumes(store_node)?;
    container
        .volumes
        .iter()
        .rev()
        .find(|v| v.name == trimmed)
        .cloned()
        .or_else(|| container.volumes.last().cloned())
        .ok_or_else(|| {
            DiskExpertError::InvalidOperation("APFS volume created but not listed in container".into())
        })
}

#[cfg(target_os = "macos")]
pub fn delete_apfs_volume(store_node: &str, volume_device_id: &str) -> Result<()> {
    let vol_norm = normalize_dev_id(volume_device_id);
    crate::platform::assert_device_writable(Path::new(store_node))?;
    crate::platform::assert_device_writable(Path::new(&format!("/dev/{}", vol_norm)))?;

    let container = list_apfs_container_volumes(store_node)?;
    let vol = container
        .volumes
        .iter()
        .find(|v| v.device_id == vol_norm)
        .ok_or_else(|| {
            DiskExpertError::InvalidOperation(format!(
                "APFS volume '{}' not found in container '{}'",
                vol_norm, container.container_ref
            ))
        })?;
    if container.volumes.len() <= 1 {
        return Err(DiskExpertError::InvalidOperation(
            "Cannot delete the last volume in an APFS container — delete or format the partition instead."
                .into(),
        ));
    }
    let is_system_role = vol.roles.iter().any(|r| {
        matches!(
            r.as_str(),
            "System" | "Data" | "Preboot" | "Recovery" | "VM" | "Update" | "xART" | "Hardware"
        )
    });
    if is_system_role || is_boot_mount(vol.mount_point.as_deref()) {
        return Err(DiskExpertError::BootVolumeProtected(format!(
            "Cannot delete protected macOS system APFS volume '{}' ({})",
            vol.name, vol_norm
        )));
    }

    let out = run_tool("diskutil", &["apfs", "deleteVolume", &vol_norm])?;
    if !out.success {
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("diskutil apfs deleteVolume {}", vol_norm),
            stderr: out.combined(),
        });
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn unmount_disk(device_path: &str) -> Result<()> {
    // Unmount synthesized APFS containers backed by this physical disk first so macOS releases
    // kernel handles before opening /dev/rdiskX read-write.
    for cref in apfs_containers_for_disk(device_path) {
        let cdev = format!("/dev/{}", cref);
        let out = run_tool("diskutil", &["unmountDisk", &cdev])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("diskutil unmountDisk {}", cdev),
                stderr: out.combined(),
            });
        }
    }
    let out = run_tool("diskutil", &["unmountDisk", device_path])?;
    if !out.success {
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("diskutil unmountDisk {}", device_path),
            stderr: out.combined(),
        });
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn mount_disk(device_path: &str) -> Result<()> {
    let out = run_tool("diskutil", &["mountDisk", device_path])?;
    let mut last_err = if !out.success {
        Some(DiskExpertError::CommandFailed {
            cmd: format!("diskutil mountDisk {}", device_path),
            stderr: out.combined(),
        })
    } else {
        None
    };
    for cref in apfs_containers_for_disk(device_path) {
        let cdev = format!("/dev/{}", cref);
        if let Ok(cout) = run_tool("diskutil", &["mountDisk", &cdev]) {
            if !cout.success && last_err.is_none() {
                last_err = Some(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil mountDisk {}", cdev),
                    stderr: cout.combined(),
                });
            }
        }
    }
    if let Some(err) = last_err {
        return Err(err);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn attach_raw_image(image_path: &Path) -> Result<AttachedImage> {
    let path_str = image_path.to_str().ok_or_else(|| {
        DiskExpertError::InvalidOperation("Image path contains invalid UTF-8".into())
    })?;
    let out = run_tool(
        "hdiutil",
        &[
            "attach",
            "-imagekey",
            "diskimage-class=CRawDiskImage",
            "-nomount",
            "-plist",
            path_str,
        ],
    )?;
    if !out.success {
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("hdiutil attach -nomount {}", path_str),
            stderr: out.combined(),
        });
    }
    let val = Value::from_reader(Cursor::new(out.stdout.as_bytes()))?;
    let dict = val
        .as_dictionary()
        .ok_or_else(|| DiskExpertError::Plist("Expected dict from hdiutil attach".into()))?;
    let entities = dict
        .get("system-entities")
        .and_then(|v| v.as_array())
        .ok_or_else(|| DiskExpertError::Plist("Missing system-entities in hdiutil output".into()))?;

    let mut whole_disk: Option<String> = None;
    let mut fallback_whole: Option<String> = None;
    for ent in entities {
        let Some(ed) = ent.as_dictionary() else {
            continue;
        };
        let Some(dev_entry) = ed.get("dev-entry").and_then(|v| v.as_string()) else {
            continue;
        };
        let content_hint = ed
            .get("content-hint")
            .and_then(|v| v.as_string())
            .unwrap_or("");
        if content_hint == "GUID_partition_scheme" || content_hint == "FDisk_partition_scheme" {
            whole_disk = Some(dev_entry.to_string());
            break;
        }
        if fallback_whole.is_none()
            && !dev_entry.trim_start_matches("/dev/").contains('s')
            && content_hint != "EF57347C-0000-11AA-AA11-00306543ECAC"
        {
            fallback_whole = Some(dev_entry.to_string());
        }
    }

    let whole = whole_disk.or(fallback_whole).ok_or_else(|| {
        DiskExpertError::CommandFailed {
            cmd: "hdiutil attach".into(),
            stderr: "Could not determine whole disk device node".into(),
        }
    })?;

    let slice_prefix = format!("{}s", whole);
    let mut part_nodes: Vec<(usize, String)> = Vec::new();
    for ent in entities {
        let Some(ed) = ent.as_dictionary() else {
            continue;
        };
        let Some(dev_entry) = ed.get("dev-entry").and_then(|v| v.as_string()) else {
            continue;
        };
        if let Some(rest) = dev_entry.strip_prefix(&slice_prefix) {
            if let Ok(num) = rest.parse::<usize>() {
                if num >= 1 {
                    part_nodes.push((num - 1, dev_entry.to_string()));
                }
            }
        }
    }
    part_nodes.sort_by_key(|(idx, _)| *idx);

    Ok(AttachedImage {
        whole_disk_node: whole,
        partition_nodes: part_nodes,
    })
}

#[cfg(target_os = "macos")]
pub fn detach_image(whole_disk_node: &str) -> Result<()> {
    let out = run_tool("hdiutil", &["detach", whole_disk_node])?;
    if !out.success {
        // Retry with -force if Spotlight/mds briefly grabbed a handle
        let out2 = run_tool("hdiutil", &["detach", "-force", whole_disk_node])?;
        if !out2.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("hdiutil detach {}", whole_disk_node),
                stderr: out2.combined(),
            });
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn mount_partition(device_node: &str) -> Result<String> {
    if let Some(cref) = apfs_container_for_store(device_node) {
        let cdev = format!("/dev/{}", cref);
        let out = run_tool("diskutil", &["mountDisk", &cdev])?;
        if !out.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("diskutil mountDisk {}", cdev),
                stderr: out.combined(),
            });
        }
        if let Ok(info) = list_apfs_container_volumes(device_node) {
            if let Some(mp) = info.volumes.into_iter().find_map(|v| v.mount_point) {
                return Ok(mp);
            }
        }
        return Ok(cdev);
    }
    let out = run_tool("diskutil", &["mount", device_node])?;
    if !out.success {
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("diskutil mount {}", device_node),
            stderr: out.combined(),
        });
    }
    let dev_id = device_node.trim_start_matches("/dev/");
    let info = diskutil_info(dev_id)?;
    let mp = info
        .get("MountPoint")
        .and_then(|v| v.as_string())
        .ok_or_else(|| DiskExpertError::CommandFailed {
            cmd: format!("diskutil info {}", dev_id),
            stderr: "Partition mounted but no MountPoint reported".into(),
        })?;
    Ok(mp.to_string())
}

#[cfg(target_os = "macos")]
pub fn unmount_partition(device_node: &str) -> Result<()> {
    if let Some(cref) = apfs_container_for_store(device_node) {
        let cdev = format!("/dev/{}", cref);
        let out = run_tool("diskutil", &["unmountDisk", &cdev])?;
        if !out.success {
            let out2 = run_tool("diskutil", &["unmountDisk", "force", &cdev])?;
            if !out2.success {
                return Err(DiskExpertError::CommandFailed {
                    cmd: format!("diskutil unmountDisk {}", cdev),
                    stderr: out2.combined(),
                });
            }
        }
        return Ok(());
    }
    let out = run_tool("diskutil", &["unmount", device_node])?;
    if !out.success {
        let out2 = run_tool("diskutil", &["unmount", "force", device_node])?;
        if !out2.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("diskutil unmount {}", device_node),
                stderr: out2.combined(),
            });
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn eject_disk(device_path: &str) -> Result<()> {
    let out = run_tool("diskutil", &["eject", device_path])?;
    if !out.success {
        let out2 = run_tool("hdiutil", &["detach", "-force", device_path])?;
        if !out2.success {
            return Err(DiskExpertError::CommandFailed {
                cmd: format!("diskutil eject {}", device_path),
                stderr: out2.combined(),
            });
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub fn detach_if_attached(image_path: &Path) -> Result<()> {
    let canonical = std::fs::canonicalize(image_path).unwrap_or_else(|_| image_path.to_path_buf());
    let Ok(out) = run_tool("hdiutil", &["info", "-plist"]) else {
        return Ok(());
    };
    if !out.success {
        return Ok(());
    }
    let Ok(val) = Value::from_reader(Cursor::new(out.stdout.as_bytes())) else {
        return Ok(());
    };
    let Some(images) = val
        .as_dictionary()
        .and_then(|d| d.get("images"))
        .and_then(|v| v.as_array())
    else {
        return Ok(());
    };
    for img in images {
        let Some(idict) = img.as_dictionary() else {
            continue;
        };
        let Some(img_str) = idict.get("image-path").and_then(|v| v.as_string()) else {
            continue;
        };
        let cand = std::fs::canonicalize(img_str).unwrap_or_else(|_| Path::new(img_str).to_path_buf());
        if cand != canonical {
            continue;
        }
        if let Some(ents) = idict.get("system-entities").and_then(|v| v.as_array()) {
            for ent in ents {
                let Some(ed) = ent.as_dictionary() else {
                    continue;
                };
                if let Some(dev_entry) = ed.get("dev-entry").and_then(|v| v.as_string()) {
                    let hint = ed.get("content-hint").and_then(|v| v.as_string()).unwrap_or("");
                    if hint == "GUID_partition_scheme"
                        || hint == "FDisk_partition_scheme"
                        || !dev_entry.trim_start_matches("/dev/").contains('s')
                    {
                        let _ = detach_image(dev_entry);
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}
