pub const MIB: u64 = 1024 * 1024;

/// Number of sectors per 1 MiB alignment boundary.
pub fn sectors_per_mib(sector_size: u32) -> u64 {
    (MIB / sector_size as u64).max(1)
}

/// Round an LBA up to the nearest 1 MiB boundary.
pub fn align_up_lba(lba: u64, sector_size: u32) -> u64 {
    let unit = sectors_per_mib(sector_size);
    lba.div_ceil(unit) * unit
}

/// Round an LBA down to the nearest 1 MiB boundary.
pub fn align_down_lba(lba: u64, sector_size: u32) -> u64 {
    let unit = sectors_per_mib(sector_size);
    (lba / unit) * unit
}

/// Round a byte size up to whole sectors.
pub fn bytes_to_sectors_ceil(bytes: u64, sector_size: u32) -> u64 {
    bytes.div_ceil(sector_size as u64)
}

/// Round a byte size down to whole sectors.
pub fn bytes_to_sectors_floor(bytes: u64, sector_size: u32) -> u64 {
    bytes / sector_size as u64
}

/// Round a byte size up to whole 1 MiB units.
pub fn align_up_bytes(bytes: u64) -> u64 {
    bytes.div_ceil(MIB) * MIB
}

/// Round a byte size down to whole 1 MiB units.
pub fn align_down_bytes(bytes: u64) -> u64 {
    (bytes / MIB) * MIB
}
