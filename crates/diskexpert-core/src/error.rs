use thiserror::Error;

pub type Result<T> = std::result::Result<T, DiskExpertError>;

#[derive(Debug, Error)]
pub enum DiskExpertError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Out-of-bounds block access at offset {offset} (len {len}, limit {limit})")]
    OutOfBounds { offset: u64, len: u64, limit: u64 },

    #[error("Unaligned access at offset {offset} (len {len}, sector size {sector_size})")]
    UnalignedAccess {
        offset: u64,
        len: usize,
        sector_size: u32,
    },

    #[error("Invalid partition table: {0}")]
    InvalidPartitionTable(String),

    #[error("Unsupported filesystem: {0}")]
    UnsupportedFilesystem(String),

    #[error("Volume is marked dirty or hibernated: {0}")]
    VolumeDirty(String),

    #[error("Insufficient free space: {0}")]
    InsufficientFreeSpace(String),

    #[error("FAT32 minimum cluster limit violated: target has {actual} clusters, minimum required is {minimum}")]
    MinimumClusterLimit { actual: u64, minimum: u64 },

    #[error("Filesystem integrity error: {0}")]
    FsCorrupted(String),

    #[error("Operation blocked on protected boot/system volume: {0}")]
    BootVolumeProtected(String),

    #[error("Required external tool '{tool}' not found. {install_hint}")]
    ToolNotFound { tool: String, install_hint: String },

    #[error("Command '{cmd}' failed: {stderr}")]
    CommandFailed { cmd: String, stderr: String },

    #[error("Incomplete WAL move journal found ({journal_id}); recover or abort before modifying this disk")]
    JournalRecoveryRequired { journal_id: String },

    #[error("Verification failed: {0}")]
    VerificationFailed(String),

    #[error("Operation requires macOS (diskutil): {0}")]
    RequiresMacOS(String),

    #[error("Invalid operation: {0}")]
    InvalidOperation(String),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("Plist error: {0}")]
    Plist(String),
}

impl From<plist::Error> for DiskExpertError {
    fn from(value: plist::Error) -> Self {
        Self::Plist(value.to_string())
    }
}
