use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilesystemKind {
    Apfs,
    HfsPlus,
    ExFat,
    Fat32,
    Ntfs,
    Ext2,
    Ext3,
    Ext4,
    Efi,
    Unknown,
    Unallocated,
}

impl FilesystemKind {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Apfs => "APFS",
            Self::HfsPlus => "HFS+",
            Self::ExFat => "exFAT",
            Self::Fat32 => "FAT32",
            Self::Ntfs => "NTFS",
            Self::Ext2 => "ext2",
            Self::Ext3 => "ext3",
            Self::Ext4 => "ext4",
            Self::Efi => "EFI",
            Self::Unknown => "Unknown",
            Self::Unallocated => "Unallocated",
        }
    }

    pub fn is_ext(&self) -> bool {
        matches!(self, Self::Ext2 | Self::Ext3 | Self::Ext4)
    }

    pub fn default_gpt_type_guid(&self) -> [u8; 16] {
        use crate::partition::gpt;
        match self {
            Self::Apfs => gpt::APPLE_APFS,
            Self::HfsPlus => gpt::APPLE_HFS_PLUS,
            Self::ExFat | Self::Fat32 | Self::Ntfs => gpt::MICROSOFT_BASIC_DATA,
            Self::Ext2 | Self::Ext3 | Self::Ext4 => gpt::LINUX_FILESYSTEM,
            Self::Efi => gpt::EFI_SYSTEM,
            Self::Unknown | Self::Unallocated => gpt::MICROSOFT_BASIC_DATA,
        }
    }

    pub fn is_movable_start_lba(&self) -> bool {
        matches!(
            self,
            Self::ExFat | Self::Fat32 | Self::Ntfs | Self::Ext2 | Self::Ext3 | Self::Ext4
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FsCapabilities {
    pub filesystem: FilesystemKind,
    pub engine_name: String,
    pub can_detect: bool,
    pub can_shrink: bool,
    pub can_grow: bool,
    pub can_move: bool,
    pub can_format: bool,
    pub can_check: bool,
    pub handles_partition_table: bool,
    pub available: bool,
    pub notes: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiskKind {
    Internal,
    External,
    VirtualImage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PartitionScheme {
    Gpt,
    Mbr,
    Raw,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionInfo {
    pub id: String,
    pub index: usize,
    pub name: String,
    pub label: Option<String>,
    pub uuid: String,
    pub type_guid: Option<String>,
    pub start_lba: u64,
    pub end_lba: u64,
    pub size_bytes: u64,
    pub used_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub filesystem: FilesystemKind,
    pub device_node: Option<String>,
    pub mount_point: Option<String>,
    pub is_boot_volume: bool,
    pub is_system_reserved: bool,
    pub is_dirty: bool,
    pub can_shrink: bool,
    pub can_grow: bool,
    pub can_move: bool,
    pub min_size_bytes: Option<u64>,
    #[serde(default)]
    pub protection_reason: Option<String>,
}

impl PartitionInfo {
    pub fn is_protected(&self) -> bool {
        self.is_boot_volume || self.is_system_reserved || self.protection_reason.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreeRegion {
    pub id: String,
    pub start_lba: u64,
    pub end_lba: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    pub id: String,
    pub name: String,
    pub device_path: String,
    pub image_path: Option<String>,
    pub kind: DiskKind,
    pub scheme: PartitionScheme,
    pub sector_size: u32,
    pub total_bytes: u64,
    pub total_sectors: u64,
    pub first_usable_lba: u64,
    pub last_usable_lba: u64,
    pub disk_guid: Option<String>,
    pub is_boot_disk: bool,
    pub is_read_only: bool,
    pub is_mounted: bool,
    pub partitions: Vec<PartitionInfo>,
    pub free_regions: Vec<FreeRegion>,
    pub lab_id: Option<String>,
    #[serde(default)]
    pub protection_reason: Option<String>,
}

impl DiskInfo {
    pub fn is_protected(&self) -> bool {
        self.is_boot_disk
            || self.kind == DiskKind::Internal
            || self.is_read_only
            || self.protection_reason.is_some()
    }

    pub fn effective_protection_reason(&self) -> Option<String> {
        if let Some(reason) = &self.protection_reason {
            return Some(reason.clone());
        }
        if self.is_boot_disk {
            Some("Active boot disk is write-protected".to_string())
        } else if self.kind == DiskKind::Internal {
            Some("Internal SSD is write-protected against accidental modification".to_string())
        } else if self.is_read_only {
            Some("Disk is read-only".to_string())
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResizeLimits {
    pub min_bytes: u64,
    pub max_bytes: u64,
    pub current_bytes: u64,
    pub used_bytes: u64,
    pub cluster_size: u64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolStatus {
    pub name: String,
    pub path: Option<String>,
    pub version: Option<String>,
    pub installed: bool,
    pub purpose: String,
    pub install_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityReport {
    pub platform: String,
    pub filesystems: Vec<FsCapabilities>,
    pub tools: Vec<ToolStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StagedOperation {
    Resize {
        partition_id: String,
        new_size_bytes: u64,
    },
    Move {
        partition_id: String,
        new_start_lba: u64,
    },
    ResizeAndMove {
        partition_id: String,
        new_start_lba: u64,
        new_size_bytes: u64,
    },
    DragDivider {
        left_partition_id: String,
        right_partition_id: String,
        new_divider_lba: u64,
    },
    Split {
        partition_id: String,
        new_size_bytes: u64,
        new_filesystem: FilesystemKind,
        new_label: String,
    },
    Create {
        start_lba: u64,
        size_bytes: u64,
        filesystem: FilesystemKind,
        label: String,
    },
    Delete {
        partition_id: String,
    },
    Format {
        partition_id: String,
        filesystem: FilesystemKind,
        label: String,
    },
    MergeIntoLeft {
        left_partition_id: String,
        right_partition_id: String,
    },
    EraseDisk {
        scheme: PartitionScheme,
        filesystem: Option<FilesystemKind>,
        label: String,
        zero_headers: bool,
    },
    Rename {
        partition_id: String,
        new_label: String,
    },
    ExpandVirtualDisk {
        new_total_bytes: u64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlanStep {
    CheckFs {
        partition_id: String,
        filesystem: FilesystemKind,
        repair: bool,
    },
    ShrinkFs {
        partition_id: String,
        filesystem: FilesystemKind,
        target_bytes: u64,
    },
    GrowFs {
        partition_id: String,
        filesystem: FilesystemKind,
        target_bytes: u64,
    },
    UpdatePartitionBounds {
        partition_id: String,
        new_start_lba: u64,
        new_end_lba: u64,
    },
    MovePartitionData {
        partition_id: String,
        filesystem: FilesystemKind,
        old_start_lba: u64,
        new_start_lba: u64,
        len_bytes: u64,
    },
    FixupAfterMove {
        partition_id: String,
        filesystem: FilesystemKind,
        new_start_lba: u64,
    },
    CreatePartition {
        partition_id: String,
        start_lba: u64,
        end_lba: u64,
        filesystem: FilesystemKind,
        label: String,
    },
    DeletePartition {
        partition_id: String,
        label: String,
    },
    FormatPartition {
        partition_id: String,
        filesystem: FilesystemKind,
        label: String,
        #[serde(default)]
        start_lba: Option<u64>,
    },
    EraseDisk {
        scheme: PartitionScheme,
        filesystem: Option<FilesystemKind>,
        label: String,
        zero_headers: bool,
    },
    RenamePartition {
        partition_id: String,
        filesystem: FilesystemKind,
        new_label: String,
    },
    AppleResize {
        partition_id: String,
        filesystem: FilesystemKind,
        target_bytes: u64,
    },
    AppleSplit {
        partition_id: String,
        filesystem: FilesystemKind,
        target_bytes: u64,
        new_filesystem: FilesystemKind,
        new_label: String,
    },
    VerifyFs {
        partition_id: String,
        filesystem: FilesystemKind,
    },
    VerifyPartitionTable,
    ExpandVirtualDisk {
        new_total_bytes: u64,
    },
}

impl PlanStep {
    pub fn description(&self) -> String {
        match self {
            Self::CheckFs {
                partition_id,
                filesystem,
                repair,
            } => format!(
                "Pre-flight {} check on {} ({})",
                filesystem.display_name(),
                partition_id,
                if *repair { "repair" } else { "read-only" }
            ),
            Self::ShrinkFs {
                partition_id,
                filesystem,
                target_bytes,
            } => format!(
                "Shrink {} filesystem {} to {}",
                filesystem.display_name(),
                partition_id,
                human_bytes(*target_bytes)
            ),
            Self::GrowFs {
                partition_id,
                filesystem,
                target_bytes,
            } => format!(
                "Grow {} filesystem {} to {}",
                filesystem.display_name(),
                partition_id,
                human_bytes(*target_bytes)
            ),
            Self::UpdatePartitionBounds {
                partition_id,
                new_start_lba,
                new_end_lba,
            } => format!(
                "Update partition {} bounds to LBA {}..={}",
                partition_id, new_start_lba, new_end_lba
            ),
            Self::MovePartitionData {
                partition_id,
                filesystem,
                old_start_lba,
                new_start_lba,
                len_bytes,
            } => format!(
                "Move {} partition {} ({}) LBA {} -> {} (WAL-journaled)",
                filesystem.display_name(),
                partition_id,
                human_bytes(*len_bytes),
                old_start_lba,
                new_start_lba
            ),
            Self::FixupAfterMove {
                partition_id,
                filesystem,
                new_start_lba,
            } => format!(
                "Patch {} boot offset metadata on {} for LBA {}",
                filesystem.display_name(),
                partition_id,
                new_start_lba
            ),
            Self::CreatePartition {
                start_lba,
                end_lba,
                filesystem,
                label,
                ..
            } => format!(
                "Create {} partition '{}' at LBA {}..={}",
                filesystem.display_name(),
                label,
                start_lba,
                end_lba
            ),
            Self::DeletePartition {
                partition_id,
                label,
            } => format!("Delete partition '{}' ({})", label, partition_id),
            Self::FormatPartition {
                partition_id,
                filesystem,
                label,
                ..
            } => format!(
                "Format {} as {} with label '{}'",
                partition_id,
                filesystem.display_name(),
                label
            ),
            Self::EraseDisk {
                scheme,
                filesystem,
                label,
                zero_headers,
            } => format!(
                "Erase entire disk as {:?}{} ({})",
                scheme,
                filesystem
                    .map(|f| format!(" with {} '{}'", f.display_name(), label))
                    .unwrap_or_else(|| " (blank unallocated)".to_string()),
                if *zero_headers { "zero headers" } else { "quick" }
            ),
            Self::RenamePartition {
                partition_id,
                filesystem,
                new_label,
            } => format!(
                "Rename {} partition {} to '{}'",
                filesystem.display_name(),
                partition_id,
                new_label
            ),
            Self::AppleResize {
                partition_id,
                filesystem,
                target_bytes,
            } => format!(
                "Resize {} partition {} to {} via diskutil",
                filesystem.display_name(),
                partition_id,
                human_bytes(*target_bytes)
            ),
            Self::AppleSplit {
                partition_id,
                filesystem,
                target_bytes,
                new_filesystem,
                new_label,
            } => format!(
                "Split {} partition {} at {} and create {} '{}'",
                filesystem.display_name(),
                partition_id,
                human_bytes(*target_bytes),
                new_filesystem.display_name(),
                new_label
            ),
            Self::VerifyFs {
                partition_id,
                filesystem,
            } => format!(
                "Post-flight verify {} filesystem {}",
                filesystem.display_name(),
                partition_id
            ),
            Self::VerifyPartitionTable => "Verify GPT/MBR checksums and bounds".to_string(),
            Self::ExpandVirtualDisk { new_total_bytes } => format!(
                "Expand virtual disk image to {} and relocate partition table",
                human_bytes(*new_total_bytes)
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub plan_id: String,
    pub target_disk: String,
    pub operations: Vec<StagedOperation>,
    pub steps: Vec<PlanStep>,
    pub estimated_bytes_moved: u64,
    pub estimated_seconds: u64,
    pub requires_elevation: bool,
    pub warnings: Vec<String>,
    pub destructive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimulatedDiskLayout {
    pub disk: DiskInfo,
    pub plan: ExecutionPlan,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressEvent {
    pub job_id: String,
    pub step_index: usize,
    pub total_steps: usize,
    pub percent: f64,
    pub phase: String,
    pub message: String,
    pub throughput_bps: Option<u64>,
    pub wal_checkpoint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionSummary {
    pub job_id: String,
    pub dry_run: bool,
    pub success: bool,
    pub steps_completed: usize,
    pub total_steps: usize,
    pub logs: Vec<String>,
    pub verification_passed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Right,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalState {
    InProgress,
    DataMoved,
    TableUpdated,
    Completed,
    Aborted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveJournal {
    pub id: String,
    pub created_at: String,
    pub updated_at: String,
    pub target_path: String,
    pub disk_guid: Option<String>,
    pub partition_index: usize,
    pub partition_guid: Option<String>,
    pub filesystem: FilesystemKind,
    pub sector_size: u32,
    pub old_start_lba: u64,
    pub new_start_lba: u64,
    pub len_bytes: u64,
    pub chunk_size: u64,
    pub total_chunks: u64,
    pub completed_chunks: u64,
    pub direction: MoveDirection,
    pub state: JournalState,
    pub inflight_chunk_index: Option<u64>,
    pub inflight_src_offset: Option<u64>,
    pub inflight_dst_offset: Option<u64>,
    pub inflight_len: Option<u64>,
    pub backup_boot_sector_b64: String,
    pub backup_primary_gpt_b64: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabPreset {
    BlankGpt,
    CrossPlatformMix,
    ExfatNtfsDual,
    AppleCrossPlatform,
    ExfatStress,
    Fat32Stress,
}

impl LabPreset {
    pub fn display_name(&self) -> &'static str {
        match self {
            Self::BlankGpt => "Blank GPT Disk (Unallocated)",
            Self::CrossPlatformMix => "Cross-Platform Mix (exFAT + FAT32 + ext4)",
            Self::ExfatNtfsDual => "exFAT + NTFS Dual Boot",
            Self::AppleCrossPlatform => "Apple + Windows (APFS + exFAT + FAT32)",
            Self::ExfatStress => "exFAT Fragmented Stress Disk",
            Self::Fat32Stress => "FAT32 Nested Directory Stress Disk",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestEntry {
    pub relative_path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionManifest {
    pub partition_index: usize,
    pub label: String,
    pub filesystem: FilesystemKind,
    pub files: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LabDiskSummary {
    pub id: String,
    pub name: String,
    pub preset: LabPreset,
    pub image_path: String,
    pub size_bytes: u64,
    pub created_at: String,
    pub partitions: Vec<String>,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartitionIntegrityResult {
    pub partition_index: usize,
    pub label: String,
    pub filesystem: FilesystemKind,
    pub fsck_passed: bool,
    pub fsck_output: String,
    pub files_checked: usize,
    pub files_matched: usize,
    pub mismatches: Vec<String>,
    pub verified_mount: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub lab_id: String,
    pub all_passed: bool,
    pub partitions: Vec<PartitionIntegrityResult>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirstAidPartitionResult {
    pub partition_id: String,
    pub partition_index: usize,
    pub name: String,
    pub filesystem: FilesystemKind,
    pub clean: bool,
    pub repaired: bool,
    pub details: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirstAidReport {
    pub target_name: String,
    pub table_ok: bool,
    pub table_details: String,
    pub overall_ok: bool,
    pub partitions: Vec<FirstAidPartitionResult>,
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageTransferReport {
    pub source: String,
    pub destination: String,
    pub bytes_transferred: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApfsVolumeInfo {
    pub device_id: String,
    pub name: String,
    pub uuid: String,
    pub mount_point: Option<String>,
    pub capacity_in_use: u64,
    pub capacity_reserve: u64,
    pub capacity_quota: u64,
    pub roles: Vec<String>,
    pub encrypted: bool,
    pub filevault: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApfsContainerInfo {
    pub container_ref: String,
    pub physical_store: String,
    pub capacity_ceiling: u64,
    pub capacity_free: u64,
    pub volumes: Vec<ApfsVolumeInfo>,
}

pub fn human_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;
    let b = bytes as f64;
    if b >= TIB {
        format!("{:.2} TiB", b / TIB)
    } else if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{} B", bytes)
    }
}

pub fn new_id() -> String {
    Uuid::new_v4().to_string()
}
