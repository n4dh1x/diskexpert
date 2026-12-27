use crate::error::{DiskExpertError, Result};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::io::{Read, Seek, SeekFrom, Write};

pub trait BlockDevice: Send {
    fn sector_size(&self) -> u32;
    fn total_bytes(&self) -> u64;
    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()>;
    fn write_all_at(&mut self, offset: u64, buf: &[u8]) -> Result<()>;
    fn flush(&mut self) -> Result<()>;

    fn total_sectors(&self) -> u64 {
        self.total_bytes() / self.sector_size() as u64
    }

    fn read_vec_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; len];
        self.read_exact_at(offset, &mut buf)?;
        Ok(buf)
    }
}

/// File-backed or raw-block-device-backed `BlockDevice` with transparent
/// sector-aligned bounce buffering for unaligned reads and writes.
/// Required for macOS `/dev/rdiskX` and Windows raw physical drives.
pub struct FileBlockDevice {
    file: File,
    path: PathBuf,
    sector_size: u32,
    total_bytes: u64,
    read_only: bool,
    bounce_unaligned: bool,
}

#[cfg(target_os = "macos")]
extern "C" {
    fn ioctl(fd: std::os::raw::c_int, request: std::os::raw::c_ulong, ...) -> std::os::raw::c_int;
}

#[cfg(target_os = "macos")]
const DKIOCSYNCHRONIZECACHE: std::os::raw::c_ulong = 0x2000_6416;
#[cfg(target_os = "macos")]
const DKIOCGETBLOCKSIZE: std::os::raw::c_ulong = 0x4004_6418;
#[cfg(target_os = "macos")]
const DKIOCGETBLOCKCOUNT: std::os::raw::c_ulong = 0x4008_6419;

#[cfg(target_os = "macos")]
fn query_macos_device_geometry(file: &File, dev_path: &Path) -> Option<(u32, u64)> {
    use std::os::fd::AsRawFd;
    let fd = file.as_raw_fd();
    let mut block_size: u32 = 0;
    let mut block_count: u64 = 0;
    let r1 = unsafe { ioctl(fd, DKIOCGETBLOCKSIZE, &mut block_size) };
    let r2 = unsafe { ioctl(fd, DKIOCGETBLOCKCOUNT, &mut block_count) };
    if r1 == 0 && r2 == 0 && block_size >= 512 && block_count > 0 {
        return Some((block_size, block_size as u64 * block_count));
    }
    // Fallback via diskutil info -plist when ioctl fails
    let dev_id = dev_path
        .to_string_lossy()
        .trim_start_matches("/dev/")
        .to_string();
    let norm = dev_id
        .strip_prefix("rdisk")
        .map(|r| format!("disk{}", r))
        .unwrap_or(dev_id);
    if let Ok(out) = crate::fs::tools::run_tool("diskutil", &["info", "-plist", &norm]) {
        if out.success {
            if let Ok(val) = plist::Value::from_reader(std::io::Cursor::new(out.stdout.as_bytes())) {
                if let Some(d) = val.as_dictionary() {
                    let bs = d
                        .get("DeviceBlockSize")
                        .and_then(|v| v.as_unsigned_integer())
                        .unwrap_or(512) as u32;
                    let sz = d
                        .get("TotalSize")
                        .or_else(|| d.get("Size"))
                        .and_then(|v| v.as_unsigned_integer())
                        .unwrap_or(0);
                    if sz > 0 {
                        return Some((bs.max(512), sz));
                    }
                }
            }
        }
    }
    None
}

impl FileBlockDevice {
    pub fn open_image(path: impl AsRef<Path>, read_only: bool) -> Result<Self> {
        Self::open_with_geometry(path, 512, None, read_only, false)
    }

    pub fn open_with_geometry(
        path: impl AsRef<Path>,
        sector_size: u32,
        explicit_total_bytes: Option<u64>,
        read_only: bool,
        bounce_unaligned: bool,
    ) -> Result<Self> {
        let mut path_buf = path.as_ref().to_path_buf();
        #[cfg(target_os = "macos")]
        {
            let s = path_buf.to_string_lossy().to_string();
            if let Some(rest) = s.strip_prefix("/dev/disk") {
                path_buf = PathBuf::from(format!("/dev/rdisk{}", rest));
            }
        }
        let path_str = path_buf.to_string_lossy().to_string();
        let is_dev = path_str.starts_with("/dev/") || path_str.starts_with(r"\\.\");

        let file = OpenOptions::new()
            .read(true)
            .write(!read_only)
            .open(&path_buf)
            .map_err(|e| {
                #[cfg(target_os = "macos")]
                if is_dev && e.raw_os_error() == Some(1) {
                    return DiskExpertError::InvalidOperation(format!(
                        "macOS blocked raw disk access to {} (Operation not permitted). Grant Full Disk Access to DiskExpert (or your terminal in dev mode) in System Settings → Privacy & Security → Full Disk Access, then relaunch and retry.",
                        path_buf.display()
                    ));
                }
                DiskExpertError::Io(e)
            })?;

        let meta_len = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut resolved_sector_size = sector_size.max(512);
        let total_bytes = match explicit_total_bytes {
            Some(sz) => sz,
            None if is_dev || meta_len == 0 => {
                #[cfg(target_os = "macos")]
                {
                    if let Some((bs, sz)) = query_macos_device_geometry(&file, &path_buf) {
                        resolved_sector_size = bs.max(512);
                        sz
                    } else {
                        meta_len
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    meta_len
                }
            }
            None => meta_len,
        };

        Ok(Self {
            file,
            path: path_buf,
            sector_size: resolved_sector_size,
            total_bytes,
            read_only,
            bounce_unaligned: bounce_unaligned || is_dev,
        })
    }

    pub fn create_image(path: impl AsRef<Path>, total_bytes: u64, sector_size: u32) -> Result<Self> {
        let path_buf = path.as_ref().to_path_buf();
        if let Some(parent) = path_buf.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path_buf)?;
        file.set_len(total_bytes)?;
        file.sync_all()?;

        Ok(Self {
            file,
            path: path_buf,
            sector_size: sector_size.max(512),
            total_bytes,
            read_only: false,
            bounce_unaligned: false,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn raw_read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        #[cfg(unix)]
        {
            self.file.read_exact_at(buf, offset)?;
            Ok(())
        }
        #[cfg(windows)]
        {
            self.file.seek(SeekFrom::Start(offset))?;
            self.file.read_exact(buf)?;
            Ok(())
        }
    }

    fn raw_write_at(&mut self, offset: u64, buf: &[u8]) -> Result<()> {
        #[cfg(unix)]
        {
            self.file.write_all_at(buf, offset)?;
            Ok(())
        }
        #[cfg(windows)]
        {
            self.file.seek(SeekFrom::Start(offset))?;
            self.file.write_all(buf)?;
            Ok(())
        }
    }

    fn check_bounds(&self, offset: u64, len: usize) -> Result<()> {
        let end = offset
            .checked_add(len as u64)
            .ok_or(DiskExpertError::OutOfBounds {
                offset,
                len: len as u64,
                limit: self.total_bytes,
            })?;
        if end > self.total_bytes {
            return Err(DiskExpertError::OutOfBounds {
                offset,
                len: len as u64,
                limit: self.total_bytes,
            });
        }
        Ok(())
    }
}

impl BlockDevice for FileBlockDevice {
    fn sector_size(&self) -> u32 {
        self.sector_size
    }

    fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        if buf.is_empty() {
            return Ok(());
        }
        self.check_bounds(offset, buf.len())?;

        let ss = self.sector_size as u64;
        if !self.bounce_unaligned || (offset % ss == 0 && (buf.len() as u64) % ss == 0) {
            return self.raw_read_at(offset, buf);
        }

        let aligned_start = (offset / ss) * ss;
        let end = offset + buf.len() as u64;
        let aligned_end = end.div_ceil(ss) * ss;
        let aligned_len = (aligned_end - aligned_start) as usize;
        let mut bounce = vec![0u8; aligned_len];
        self.raw_read_at(aligned_start, &mut bounce)?;
        let inner_start = (offset - aligned_start) as usize;
        buf.copy_from_slice(&bounce[inner_start..inner_start + buf.len()]);
        Ok(())
    }

    fn write_all_at(&mut self, offset: u64, buf: &[u8]) -> Result<()> {
        if self.read_only {
            return Err(DiskExpertError::InvalidOperation(
                "BlockDevice opened read-only".to_string(),
            ));
        }
        if buf.is_empty() {
            return Ok(());
        }
        self.check_bounds(offset, buf.len())?;

        let ss = self.sector_size as u64;
        if !self.bounce_unaligned || (offset % ss == 0 && (buf.len() as u64) % ss == 0) {
            return self.raw_write_at(offset, buf);
        }

        let aligned_start = (offset / ss) * ss;
        let end = offset + buf.len() as u64;
        let aligned_end = end.div_ceil(ss) * ss;
        let aligned_len = (aligned_end - aligned_start) as usize;
        let mut bounce = vec![0u8; aligned_len];
        self.raw_read_at(aligned_start, &mut bounce)?;
        let inner_start = (offset - aligned_start) as usize;
        bounce[inner_start..inner_start + buf.len()].copy_from_slice(buf);
        self.raw_write_at(aligned_start, &bounce)?;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        match self.file.sync_all() {
            Ok(()) => Ok(()),
            #[cfg(target_os = "macos")]
            Err(e) if matches!(e.raw_os_error(), Some(25) | Some(22) | Some(45)) => {
                // macOS raw character devices (/dev/rdiskX) return ENOTTY on F_FULLFSYNC;
                // flush hardware write cache via DKIOCSYNCHRONIZECACHE instead.
                use std::os::fd::AsRawFd;
                let fd = self.file.as_raw_fd();
                let rc = unsafe { ioctl(fd, DKIOCSYNCHRONIZECACHE) };
                if rc == 0 {
                    return Ok(());
                }
                let err = std::io::Error::last_os_error();
                if matches!(err.raw_os_error(), Some(25) | Some(22) | Some(45) | Some(19)) {
                    Ok(())
                } else {
                    Err(DiskExpertError::Io(err))
                }
            }
            Err(e) => Err(e.into()),
        }
    }
}

/// Strictly bounded view over `[base_offset .. base_offset + len]` inside an inner `BlockDevice`.
/// Prevents any filesystem engine from accidentally touching adjacent partitions or GPT headers.
pub struct SliceBlockDevice<'a, D: BlockDevice + ?Sized> {
    inner: &'a mut D,
    base_offset: u64,
    len: u64,
}

impl<'a, D: BlockDevice + ?Sized> SliceBlockDevice<'a, D> {
    pub fn new(inner: &'a mut D, base_offset: u64, len: u64) -> Result<Self> {
        let end = base_offset
            .checked_add(len)
            .ok_or(DiskExpertError::OutOfBounds {
                offset: base_offset,
                len,
                limit: inner.total_bytes(),
            })?;
        if end > inner.total_bytes() {
            return Err(DiskExpertError::OutOfBounds {
                offset: base_offset,
                len,
                limit: inner.total_bytes(),
            });
        }
        Ok(Self {
            inner,
            base_offset,
            len,
        })
    }

    pub fn base_offset(&self) -> u64 {
        self.base_offset
    }

    fn map_offset(&self, offset: u64, access_len: usize) -> Result<u64> {
        let end = offset
            .checked_add(access_len as u64)
            .ok_or(DiskExpertError::OutOfBounds {
                offset,
                len: access_len as u64,
                limit: self.len,
            })?;
        if end > self.len {
            return Err(DiskExpertError::OutOfBounds {
                offset,
                len: access_len as u64,
                limit: self.len,
            });
        }
        Ok(self.base_offset + offset)
    }
}

impl<'a, D: BlockDevice + ?Sized> BlockDevice for SliceBlockDevice<'a, D> {
    fn sector_size(&self) -> u32 {
        self.inner.sector_size()
    }

    fn total_bytes(&self) -> u64 {
        self.len
    }

    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let mapped = self.map_offset(offset, buf.len())?;
        self.inner.read_exact_at(mapped, buf)
    }

    fn write_all_at(&mut self, offset: u64, buf: &[u8]) -> Result<()> {
        let mapped = self.map_offset(offset, buf.len())?;
        self.inner.write_all_at(mapped, buf)
    }

    fn flush(&mut self) -> Result<()> {
        self.inner.flush()
    }
}

/// In-memory `BlockDevice` for unit tests.
pub struct MemoryBlockDevice {
    data: Vec<u8>,
    sector_size: u32,
}

impl MemoryBlockDevice {
    pub fn new(total_bytes: usize, sector_size: u32) -> Self {
        Self {
            data: vec![0u8; total_bytes],
            sector_size,
        }
    }

    pub fn from_vec(data: Vec<u8>, sector_size: u32) -> Self {
        Self { data, sector_size }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }
}

impl BlockDevice for MemoryBlockDevice {
    fn sector_size(&self) -> u32 {
        self.sector_size
    }

    fn total_bytes(&self) -> u64 {
        self.data.len() as u64
    }

    fn read_exact_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let end = offset
            .checked_add(buf.len() as u64)
            .ok_or(DiskExpertError::OutOfBounds {
                offset,
                len: buf.len() as u64,
                limit: self.total_bytes(),
            })?;
        if end > self.total_bytes() {
            return Err(DiskExpertError::OutOfBounds {
                offset,
                len: buf.len() as u64,
                limit: self.total_bytes(),
            });
        }
        buf.copy_from_slice(&self.data[offset as usize..end as usize]);
        Ok(())
    }

    fn write_all_at(&mut self, offset: u64, buf: &[u8]) -> Result<()> {
        let end = offset
            .checked_add(buf.len() as u64)
            .ok_or(DiskExpertError::OutOfBounds {
                offset,
                len: buf.len() as u64,
                limit: self.total_bytes(),
            })?;
        if end > self.total_bytes() {
            return Err(DiskExpertError::OutOfBounds {
                offset,
                len: buf.len() as u64,
                limit: self.total_bytes(),
            });
        }
        self.data[offset as usize..end as usize].copy_from_slice(buf);
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}
