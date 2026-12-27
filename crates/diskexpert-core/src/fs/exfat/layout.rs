use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};

pub const EXFAT_SIGNATURE: &[u8; 8] = b"EXFAT   ";
pub const FLAG_ACTIVE_FAT: u16 = 0x0001;
pub const FLAG_VOLUME_DIRTY: u16 = 0x0002;
pub const FLAG_MEDIA_FAILURE: u16 = 0x0004;

#[derive(Debug, Clone)]
pub struct ExFatBootRegion {
    pub raw_sectors_0_to_10: Vec<u8>,
    pub partition_offset: u64,
    pub volume_length: u64,
    pub fat_offset: u32,
    pub fat_length: u32,
    pub cluster_heap_offset: u32,
    pub cluster_count: u32,
    pub first_cluster_of_root_dir: u32,
    pub volume_serial_number: u32,
    pub fs_revision: u16,
    pub volume_flags: u16,
    pub bytes_per_sector_shift: u8,
    pub sectors_per_cluster_shift: u8,
    pub number_of_fats: u8,
    pub drive_select: u8,
    pub percent_in_use: u8,
}

impl ExFatBootRegion {
    pub fn bytes_per_sector(&self) -> u32 {
        1u32 << self.bytes_per_sector_shift
    }

    pub fn sectors_per_cluster(&self) -> u32 {
        1u32 << self.sectors_per_cluster_shift
    }

    pub fn bytes_per_cluster(&self) -> u64 {
        self.bytes_per_sector() as u64 * self.sectors_per_cluster() as u64
    }

    pub fn is_dirty(&self) -> bool {
        (self.volume_flags & FLAG_VOLUME_DIRTY) != 0
    }

    pub fn active_fat_index(&self) -> u8 {
        if self.number_of_fats == 2 && (self.volume_flags & FLAG_ACTIVE_FAT) != 0 {
            1
        } else {
            0
        }
    }

    pub fn cluster_byte_offset(&self, cluster: u32) -> u64 {
        debug_assert!(cluster >= 2);
        let bps = self.bytes_per_sector() as u64;
        let spc = self.sectors_per_cluster() as u64;
        (self.cluster_heap_offset as u64 + (cluster as u64 - 2) * spc) * bps
    }

    pub fn fat_byte_offset(&self, fat_index: u8) -> u64 {
        let bps = self.bytes_per_sector() as u64;
        (self.fat_offset as u64 + fat_index as u64 * self.fat_length as u64) * bps
    }

    pub fn volume_size_bytes(&self) -> u64 {
        self.volume_length * self.bytes_per_sector() as u64
    }

    pub fn required_fat_sectors(&self, cluster_count: u32) -> u32 {
        let entries = cluster_count as u64 + 2;
        let bytes = entries * 4;
        bytes.div_ceil(self.bytes_per_sector() as u64) as u32
    }

    pub fn read_from(dev: &mut dyn BlockDevice) -> Result<Self> {
        let sec0 = dev.read_vec_at(0, 512)?;
        if &sec0[3..11] != EXFAT_SIGNATURE {
            return Err(DiskExpertError::UnsupportedFilesystem(
                "Missing exFAT signature".into(),
            ));
        }
        if sec0[510] != 0x55 || sec0[511] != 0xAA {
            return Err(DiskExpertError::FsCorrupted(
                "Invalid exFAT boot sector signature".into(),
            ));
        }
        let bps_shift = sec0[108];
        let spc_shift = sec0[109];
        if !(9..=12).contains(&bps_shift) {
            return Err(DiskExpertError::FsCorrupted(format!(
                "Invalid exFAT BytesPerSectorShift: {}",
                bps_shift
            )));
        }
        if spc_shift as u32 + bps_shift as u32 > 25 {
            return Err(DiskExpertError::FsCorrupted(format!(
                "Invalid exFAT SectorsPerClusterShift: {}",
                spc_shift
            )));
        }
        let bps = 1usize << bps_shift;
        let raw = dev.read_vec_at(0, 11 * bps)?;
        let stored_chk_sec = dev.read_vec_at(11 * bps as u64, bps)?;
        let stored_chk = u32::from_le_bytes(stored_chk_sec[0..4].try_into().unwrap());
        let calc_chk = compute_boot_checksum(&raw);
        if stored_chk != calc_chk {
            return Err(DiskExpertError::FsCorrupted(format!(
                "exFAT BootChecksum mismatch: stored {:#010x}, calculated {:#010x}",
                stored_chk, calc_chk
            )));
        }

        let number_of_fats = sec0[110];
        if number_of_fats != 1 && number_of_fats != 2 {
            return Err(DiskExpertError::FsCorrupted(format!(
                "Invalid exFAT NumberOfFats: {}",
                number_of_fats
            )));
        }

        Ok(Self {
            raw_sectors_0_to_10: raw,
            partition_offset: u64::from_le_bytes(sec0[64..72].try_into().unwrap()),
            volume_length: u64::from_le_bytes(sec0[72..80].try_into().unwrap()),
            fat_offset: u32::from_le_bytes(sec0[80..84].try_into().unwrap()),
            fat_length: u32::from_le_bytes(sec0[84..88].try_into().unwrap()),
            cluster_heap_offset: u32::from_le_bytes(sec0[88..92].try_into().unwrap()),
            cluster_count: u32::from_le_bytes(sec0[92..96].try_into().unwrap()),
            first_cluster_of_root_dir: u32::from_le_bytes(sec0[96..100].try_into().unwrap()),
            volume_serial_number: u32::from_le_bytes(sec0[100..104].try_into().unwrap()),
            fs_revision: u16::from_le_bytes(sec0[104..106].try_into().unwrap()),
            volume_flags: u16::from_le_bytes(sec0[106..108].try_into().unwrap()),
            bytes_per_sector_shift: bps_shift,
            sectors_per_cluster_shift: spc_shift,
            number_of_fats,
            drive_select: sec0[111],
            percent_in_use: sec0[112],
        })
    }

    /// Sync mutable fields into `raw_sectors_0_to_10`, recompute sector 11 checksum,
    /// write Main Boot Region (0..12), and mirror identically to Backup Boot Region (12..24).
    pub fn write_to(&mut self, dev: &mut dyn BlockDevice) -> Result<()> {
        let bps = self.bytes_per_sector() as usize;
        let s = &mut self.raw_sectors_0_to_10;
        s[64..72].copy_from_slice(&self.partition_offset.to_le_bytes());
        s[72..80].copy_from_slice(&self.volume_length.to_le_bytes());
        s[80..84].copy_from_slice(&self.fat_offset.to_le_bytes());
        s[84..88].copy_from_slice(&self.fat_length.to_le_bytes());
        s[88..92].copy_from_slice(&self.cluster_heap_offset.to_le_bytes());
        s[92..96].copy_from_slice(&self.cluster_count.to_le_bytes());
        s[96..100].copy_from_slice(&self.first_cluster_of_root_dir.to_le_bytes());
        s[100..104].copy_from_slice(&self.volume_serial_number.to_le_bytes());
        s[104..106].copy_from_slice(&self.fs_revision.to_le_bytes());
        s[106..108].copy_from_slice(&self.volume_flags.to_le_bytes());
        s[108] = self.bytes_per_sector_shift;
        s[109] = self.sectors_per_cluster_shift;
        s[110] = self.number_of_fats;
        s[111] = self.drive_select;
        s[112] = self.percent_in_use;

        let chk = compute_boot_checksum(s);
        let chk_bytes = chk.to_le_bytes();
        let mut chk_sec = vec![0u8; bps];
        for chunk in chk_sec.chunks_exact_mut(4) {
            chunk.copy_from_slice(&chk_bytes);
        }

        let mut region = Vec::with_capacity(12 * bps);
        region.extend_from_slice(s);
        region.extend_from_slice(&chk_sec);

        // Write Backup Boot Region first, then Main Boot Region.
        dev.write_all_at(12 * bps as u64, &region)?;
        dev.write_all_at(0, &region)?;
        dev.flush()?;
        Ok(())
    }
}

/// Exact Microsoft exFAT BootChecksum over sectors 0..11, skipping offsets 106, 107, 112.
pub fn compute_boot_checksum(sectors_0_to_10: &[u8]) -> u32 {
    let mut sum: u32 = 0;
    for (idx, &b) in sectors_0_to_10.iter().enumerate() {
        if idx == 106 || idx == 107 || idx == 112 {
            continue;
        }
        sum = sum.rotate_right(1).wrapping_add(b as u32);
    }
    sum
}
