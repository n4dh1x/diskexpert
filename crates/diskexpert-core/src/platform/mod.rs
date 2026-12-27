pub mod linux;
pub mod macos;
pub mod windows;

use crate::error::Result;
use crate::types::{ApfsContainerInfo, ApfsVolumeInfo, DiskInfo};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct AttachedImage {
    pub whole_disk_node: String,
    pub partition_nodes: Vec<(usize, String)>,
}

pub fn list_physical_disks() -> Result<Vec<DiskInfo>> {
    #[cfg(target_os = "macos")]
    {
        macos::list_physical_disks()
    }
    #[cfg(target_os = "linux")]
    {
        linux::list_physical_disks()
    }
    #[cfg(target_os = "windows")]
    {
        windows::list_physical_disks()
    }
}

pub fn unmount_disk(device_path: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::unmount_disk(device_path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::unmount_disk(device_path)
    }
    #[cfg(target_os = "windows")]
    {
        windows::unmount_disk(device_path)
    }
}

pub fn mount_disk(device_path: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::mount_disk(device_path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::mount_disk(device_path)
    }
    #[cfg(target_os = "windows")]
    {
        windows::mount_disk(device_path)
    }
}

pub fn attach_raw_image(image_path: &Path) -> Result<AttachedImage> {
    #[cfg(target_os = "macos")]
    {
        macos::attach_raw_image(image_path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::attach_raw_image(image_path)
    }
    #[cfg(target_os = "windows")]
    {
        windows::attach_raw_image(image_path)
    }
}

pub fn detach_image(whole_disk_node: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::detach_image(whole_disk_node)
    }
    #[cfg(target_os = "linux")]
    {
        linux::detach_image(whole_disk_node)
    }
    #[cfg(target_os = "windows")]
    {
        windows::detach_image(whole_disk_node)
    }
}

pub fn mount_partition(device_node: &str) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        macos::mount_partition(device_node)
    }
    #[cfg(target_os = "linux")]
    {
        linux::mount_partition(device_node)
    }
    #[cfg(target_os = "windows")]
    {
        windows::mount_partition(device_node)
    }
}

pub fn unmount_partition(device_node: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::unmount_partition(device_node)
    }
    #[cfg(target_os = "linux")]
    {
        linux::unmount_partition(device_node)
    }
    #[cfg(target_os = "windows")]
    {
        windows::unmount_partition(device_node)
    }
}

pub fn eject_disk(device_path: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::eject_disk(device_path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::eject_disk(device_path)
    }
    #[cfg(target_os = "windows")]
    {
        windows::eject_disk(device_path)
    }
}

pub fn detach_if_attached(image_path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::detach_if_attached(image_path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = image_path;
        Ok(())
    }
}

pub fn list_apfs_container_volumes(store_node: &str) -> Result<ApfsContainerInfo> {
    #[cfg(target_os = "macos")]
    {
        macos::list_apfs_container_volumes(store_node)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = store_node;
        Err(crate::error::DiskExpertError::RequiresMacOS(
            "APFS container volume management".into(),
        ))
    }
}

pub fn add_apfs_volume(
    store_node: &str,
    name: &str,
    case_sensitive: bool,
    reserve_bytes: Option<u64>,
    quota_bytes: Option<u64>,
) -> Result<ApfsVolumeInfo> {
    #[cfg(target_os = "macos")]
    {
        macos::add_apfs_volume(store_node, name, case_sensitive, reserve_bytes, quota_bytes)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (store_node, name, case_sensitive, reserve_bytes, quota_bytes);
        Err(crate::error::DiskExpertError::RequiresMacOS(
            "APFS container volume management".into(),
        ))
    }
}

pub fn delete_apfs_volume(store_node: &str, volume_device_id: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::delete_apfs_volume(store_node, volume_device_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (store_node, volume_device_id);
        Err(crate::error::DiskExpertError::RequiresMacOS(
            "APFS container volume management".into(),
        ))
    }
}

pub fn reveal_in_file_manager(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer").arg(path).spawn()?;
        Ok(())
    }
}

pub fn check_device_protection(target_path: &Path) -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    {
        macos::check_device_protection(target_path)
    }
    #[cfg(target_os = "linux")]
    {
        linux::check_device_protection(target_path)
    }
    #[cfg(target_os = "windows")]
    {
        windows::check_device_protection(target_path)
    }
}

pub fn assert_device_writable(target_path: &Path) -> Result<()> {
    if let Some(reason) = check_device_protection(target_path)? {
        return Err(crate::error::DiskExpertError::BootVolumeProtected(reason));
    }
    Ok(())
}

pub fn is_boot_mount(mount_point: Option<&str>) -> bool {
    match mount_point {
        Some("/") | Some("/boot") | Some("/boot/efi") | Some("/efi") => true,
        Some(mp) if cfg!(target_os = "macos") => {
            matches!(
                mp,
                "/System/Volumes/Data"
                    | "/System/Volumes/Preboot"
                    | "/System/Volumes/VM"
                    | "/System/Volumes/Update"
                    | "/System/Volumes/Recovery"
                    | "/System/Volumes/Hardware"
                    | "/System/Volumes/iSCPreboot"
                    | "/System/Volumes/xarts"
            )
        }
        Some(mp) if cfg!(target_os = "windows") => {
            let upper = mp.to_ascii_uppercase();
            upper == "C:\\" || upper == "C:"
        }
        _ => false,
    }
}
