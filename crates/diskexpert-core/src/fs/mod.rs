pub mod apfs;
pub mod exfat;
pub mod ext;
pub mod fat32;
pub mod hfs;
pub mod ntfs;
pub mod tools;

use crate::error::Result;
use crate::types::{FilesystemKind, FsCapabilities, ResizeLimits};
use std::path::PathBuf;

pub trait ProgressSink {
    fn on_progress(&mut self, percent: f64, phase: &str, message: &str);
}

pub struct NoopProgress;
impl ProgressSink for NoopProgress {
    fn on_progress(&mut self, _percent: f64, _phase: &str, _message: &str) {}
}

#[derive(Debug, Clone)]
pub struct FsTarget {
    /// Path to raw disk image `.img` or physical disk `/dev/diskX` / `/dev/rdiskX`.
    pub container_path: PathBuf,
    /// Optional OS partition device node (e.g. `/dev/disk5s2`) when attached or physical.
    pub os_device_node: Option<String>,
    /// Partition start LBA relative to `container_path` (0 when operating directly on a slice image).
    pub partition_start_lba: u64,
    /// Partition byte length.
    pub partition_len_bytes: u64,
    /// Logical sector size of the container.
    pub sector_size: u32,
}

impl FsTarget {
    pub fn partition_byte_offset(&self) -> u64 {
        self.partition_start_lba * self.sector_size as u64
    }
}

#[derive(Debug, Clone)]
pub struct FsInspect {
    pub filesystem: FilesystemKind,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub free_bytes: u64,
    pub cluster_size: u64,
    pub is_dirty: bool,
}

#[derive(Debug, Clone)]
pub struct CheckReport {
    pub clean: bool,
    pub repaired: bool,
    pub details: String,
}

#[derive(Debug, Clone)]
pub struct ResizeReport {
    pub dry_run: bool,
    pub old_size_bytes: u64,
    pub new_size_bytes: u64,
    pub clusters_relocated: u64,
    pub heap_shifted_clusters: u64,
    pub message: String,
}

pub trait FilesystemEngine: Send + Sync {
    fn kind(&self) -> FilesystemKind;
    fn capabilities(&self) -> FsCapabilities;
    fn inspect(&self, target: &FsTarget) -> Result<FsInspect>;
    fn limits(&self, target: &FsTarget, max_available_bytes: u64) -> Result<ResizeLimits>;
    fn check(&self, target: &FsTarget, repair: bool) -> Result<CheckReport>;
    fn resize(
        &self,
        target: &FsTarget,
        new_size_bytes: u64,
        dry_run: bool,
        progress: &mut dyn ProgressSink,
    ) -> Result<ResizeReport>;
    fn fixup_after_move(&self, target: &FsTarget, new_start_lba: u64) -> Result<()>;
    fn format(&self, target: &FsTarget, label: &str) -> Result<()>;
    fn rename(&self, target: &FsTarget, _new_label: &str) -> Result<()> {
        let _ = target;
        Err(crate::error::DiskExpertError::UnsupportedFilesystem(format!(
            "Renaming {} volumes is not implemented",
            self.kind().display_name()
        )))
    }
}

pub fn engine_for(kind: FilesystemKind) -> Option<Box<dyn FilesystemEngine>> {
    match kind {
        FilesystemKind::ExFat => Some(Box::new(exfat::ExFatEngine)),
        FilesystemKind::Fat32 => Some(Box::new(fat32::Fat32Engine)),
        FilesystemKind::Ntfs => Some(Box::new(ntfs::NtfsEngine)),
        FilesystemKind::Ext2 | FilesystemKind::Ext3 | FilesystemKind::Ext4 => {
            Some(Box::new(ext::ExtEngine::new(kind)))
        }
        FilesystemKind::Apfs => Some(Box::new(apfs::ApfsEngine)),
        FilesystemKind::HfsPlus => Some(Box::new(hfs::HfsPlusEngine)),
        _ => None,
    }
}
