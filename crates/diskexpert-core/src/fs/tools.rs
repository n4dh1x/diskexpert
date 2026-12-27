use crate::error::{DiskExpertError, Result};
use crate::fs::engine_for;
use crate::types::{CapabilityReport, FilesystemKind, ToolStatus};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl ToolOutput {
    pub fn combined(&self) -> String {
        let mut s = self.stdout.trim().to_string();
        let e = self.stderr.trim();
        if !e.is_empty() {
            if !s.is_empty() {
                s.push('\n');
            }
            s.push_str(e);
        }
        s
    }
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("binaries"));
            dirs.push(parent.to_path_buf());
        }
    }
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".diskexpert").join("bin"));
        dirs.push(home.join(".diskexpert").join("sbin"));
    }
    // Homebrew keg-only e2fsprogs & standard system paths
    for p in [
        "/opt/homebrew/opt/e2fsprogs/sbin",
        "/opt/homebrew/opt/e2fsprogs/bin",
        "/usr/local/opt/e2fsprogs/sbin",
        "/usr/local/opt/e2fsprogs/bin",
        "/opt/homebrew/sbin",
        "/opt/homebrew/bin",
        "/usr/local/sbin",
        "/usr/local/bin",
        "/sbin",
        "/usr/sbin",
        "/bin",
        "/usr/bin",
    ] {
        dirs.push(PathBuf::from(p));
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for p in std::env::split_paths(&path_var) {
            dirs.push(p);
        }
    }
    dirs
}

pub fn find_tool(name: &str) -> Option<PathBuf> {
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let fname = format!("{}{}", name, suffix);
    for dir in search_dirs() {
        let cand = dir.join(&fname);
        if cand.is_file() && is_executable(&cand) {
            return Some(cand);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

pub fn install_hint_for(name: &str) -> &'static str {
    match name {
        "ntfsresize" | "ntfsfix" | "mkntfs" | "ntfsinfo" | "ntfslabel" => {
            if cfg!(target_os = "macos") {
                "Run ./scripts/build-ntfsprogs-macos.sh to build standalone userspace ntfsprogs (no FUSE)."
            } else if cfg!(target_os = "linux") {
                "Install ntfs-3g / ntfsprogs via your package manager (e.g. apt install ntfs-3g)."
            } else {
                "Install ntfsprogs or use Windows built-in DiskPart for NTFS."
            }
        }
        "resize2fs" | "e2fsck" | "dumpe2fs" | "mke2fs" => {
            if cfg!(target_os = "macos") {
                "Install via Homebrew: brew install e2fsprogs (keg-only, no FUSE)."
            } else {
                "Install e2fsprogs via your package manager (e.g. apt install e2fsprogs)."
            }
        }
        "diskutil" | "hdiutil" | "newfs_exfat" | "fsck_exfat" | "newfs_msdos" | "fsck_msdos" => {
            "Built-in macOS utility."
        }
        _ => "Install the required filesystem utility and ensure it is in PATH.",
    }
}

pub fn run_tool(name: &str, args: &[&str]) -> Result<ToolOutput> {
    let path = find_tool(name).ok_or_else(|| DiskExpertError::ToolNotFound {
        tool: name.to_string(),
        install_hint: install_hint_for(name).to_string(),
    })?;
    let output = Command::new(&path).args(args).output()?;
    Ok(ToolOutput {
        success: output.status.success(),
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    })
}

pub fn tool_version(name: &str) -> Option<String> {
    let path = find_tool(name)?;
    let flag = match name {
        "mke2fs" | "e2fsck" | "dumpe2fs" => "-V",
        "resize2fs" => "-V",
        "ntfsresize" | "mkntfs" | "ntfsfix" => "--version",
        _ => return None,
    };
    let out = Command::new(path).arg(flag).output().ok()?;
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    combined
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(|l| l.trim().to_string())
}

pub fn build_capability_report() -> CapabilityReport {
    let fs_kinds = [
        FilesystemKind::ExFat,
        FilesystemKind::Fat32,
        FilesystemKind::Ntfs,
        FilesystemKind::Ext4,
        FilesystemKind::Ext3,
        FilesystemKind::Ext2,
        FilesystemKind::Apfs,
        FilesystemKind::HfsPlus,
    ];
    let filesystems = fs_kinds
        .iter()
        .filter_map(|k| engine_for(*k).map(|e| e.capabilities()))
        .collect();

    let tool_specs = [
        ("ntfsresize", "Non-destructive NTFS shrink/grow & min-size probing"),
        ("ntfsfix", "NTFS dirty-flag check & metadata repair"),
        ("ntfslabel", "Rename NTFS volume labels"),
        ("mkntfs", "Create NTFS filesystems"),
        ("resize2fs", "ext2/ext3/ext4 shrink & grow"),
        ("e2fsck", "ext2/ext3/ext4 integrity check & preen"),
        ("dumpe2fs", "ext2/ext3/ext4 superblock inspection"),
        ("e2label", "Rename ext2/ext3/ext4 volume labels"),
        ("tune2fs", "ext2/ext3/ext4 parameters & fallback label rename"),
        ("mke2fs", "Create ext2/ext3/ext4 filesystems"),
        ("newfs_exfat", "Create exFAT filesystems (macOS)"),
        ("fsck_exfat", "Verify exFAT filesystems (macOS)"),
        ("newfs_msdos", "Create FAT32 filesystems (macOS)"),
        ("fsck_msdos", "Verify FAT32 filesystems (macOS)"),
        ("diskutil", "APFS/HFS+ resize, split & disk management (macOS)"),
        ("hdiutil", "Virtual disk image attach/detach (macOS)"),
    ];

    let tools = tool_specs
        .into_iter()
        .map(|(name, purpose)| {
            let path = find_tool(name);
            let installed = path.is_some();
            ToolStatus {
                name: name.to_string(),
                version: if installed { tool_version(name) } else { None },
                path: path.map(|p| p.to_string_lossy().to_string()),
                installed,
                purpose: purpose.to_string(),
                install_hint: install_hint_for(name).to_string(),
            }
        })
        .collect();

    CapabilityReport {
        platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
        filesystems,
        tools,
    }
}
