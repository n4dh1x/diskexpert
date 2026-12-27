#[cfg(target_os = "windows")]
use crate::error::{DiskExpertError, Result};
#[cfg(target_os = "windows")]
use crate::platform::AttachedImage;
#[cfg(target_os = "windows")]
use crate::types::DiskInfo;
#[cfg(target_os = "windows")]
use std::path::Path;

#[cfg(target_os = "windows")]
pub fn list_physical_disks() -> Result<Vec<DiskInfo>> {
    Ok(Vec::new())
}

#[cfg(target_os = "windows")]
pub fn unmount_disk(_device_path: &str) -> Result<()> {
    Err(DiskExpertError::InvalidOperation(
        "Physical disk dismount requires Windows Volume Lock APIs".into(),
    ))
}

#[cfg(target_os = "windows")]
pub fn mount_disk(_device_path: &str) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn attach_raw_image(_image_path: &Path) -> Result<AttachedImage> {
    Err(DiskExpertError::InvalidOperation(
        "Raw image attach not implemented on Windows yet".into(),
    ))
}

#[cfg(target_os = "windows")]
pub fn detach_image(_whole_disk_node: &str) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn mount_partition(_device_node: &str) -> Result<String> {
    Err(DiskExpertError::InvalidOperation(
        "Mount not implemented on Windows".into(),
    ))
}

#[cfg(target_os = "windows")]
pub fn unmount_partition(_device_node: &str) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn eject_disk(_device_path: &str) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn check_device_protection(target_path: &Path) -> Result<Option<String>> {
    if target_path.is_file() {
        return Ok(None);
    }
    let upper = target_path.to_string_lossy().to_ascii_uppercase();
    if upper.contains("PHYSICALDRIVE0") || upper.starts_with("C:") || upper.contains("\\C:") {
        return Ok(Some(
            "Windows system / boot drive is write-protected".to_string(),
        ));
    }
    Ok(None)
}
