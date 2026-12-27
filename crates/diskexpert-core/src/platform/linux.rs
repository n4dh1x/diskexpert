#[cfg(target_os = "linux")]
use crate::error::{DiskExpertError, Result};
#[cfg(target_os = "linux")]
use crate::platform::AttachedImage;
#[cfg(target_os = "linux")]
use crate::types::DiskInfo;
#[cfg(target_os = "linux")]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::Command;

#[cfg(target_os = "linux")]
pub fn list_physical_disks() -> Result<Vec<DiskInfo>> {
    // Full lsblk JSON enumeration stubbed cleanly for Linux builds
    let out = Command::new("lsblk")
        .args(["--json", "-b", "-o", "NAME,SIZE,TYPE,FSTYPE,MOUNTPOINT,MODEL,RO,RM"])
        .output()?;
    if !out.status.success() {
        return Err(DiskExpertError::CommandFailed {
            cmd: "lsblk --json".into(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        });
    }
    Ok(Vec::new())
}

#[cfg(target_os = "linux")]
pub fn unmount_disk(device_path: &str) -> Result<()> {
    let out = Command::new("umount").arg(device_path).output()?;
    if !out.status.success() {
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("umount {}", device_path),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        });
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn mount_disk(_device_path: &str) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn attach_raw_image(image_path: &Path) -> Result<AttachedImage> {
    let out = Command::new("losetup")
        .args(["--find", "--show", "--partscan"])
        .arg(image_path)
        .output()?;
    if !out.status.success() {
        return Err(DiskExpertError::CommandFailed {
            cmd: "losetup --partscan".into(),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        });
    }
    let loop_dev = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut parts = Vec::new();
    for i in 1..=16 {
        let p = format!("{}p{}", loop_dev, i);
        if Path::new(&p).exists() {
            parts.push((i - 1, p));
        }
    }
    Ok(AttachedImage {
        whole_disk_node: loop_dev,
        partition_nodes: parts,
    })
}

#[cfg(target_os = "linux")]
pub fn detach_image(whole_disk_node: &str) -> Result<()> {
    let _ = Command::new("losetup").args(["-d", whole_disk_node]).output()?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn mount_partition(device_node: &str) -> Result<String> {
    let dir = std::env::temp_dir().join(format!("diskexpert-mnt-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir)?;
    let out = Command::new("mount").arg(device_node).arg(&dir).output()?;
    if !out.status.success() {
        return Err(DiskExpertError::CommandFailed {
            cmd: format!("mount {}", device_node),
            stderr: String::from_utf8_lossy(&out.stderr).to_string(),
        });
    }
    Ok(dir.to_string_lossy().to_string())
}

#[cfg(target_os = "linux")]
pub fn unmount_partition(device_node: &str) -> Result<()> {
    let _ = Command::new("umount").arg(device_node).output()?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn eject_disk(device_path: &str) -> Result<()> {
    let _ = Command::new("eject").arg(device_path).output()?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn check_device_protection(target_path: &Path) -> Result<Option<String>> {
    if target_path.is_file() {
        return Ok(None);
    }
    let target = target_path.to_string_lossy();
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    for line in mounts.lines() {
        let mut parts = line.split_whitespace();
        let (Some(dev), Some(mp)) = (parts.next(), parts.next()) else {
            continue;
        };
        if matches!(mp, "/" | "/boot" | "/boot/efi" | "/efi")
            && (dev == target.as_ref() || dev.starts_with(target.as_ref()))
        {
            return Ok(Some(format!(
                "Device {} backs protected mount '{}'",
                target, mp
            )));
        }
    }
    Ok(None)
}
