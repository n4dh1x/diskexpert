use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};

pub const MIN_FAT32_CLUSTERS: u32 = 65_525;
pub const FSINFO_LEAD_SIG: u32 = 0x4161_5252;
pub const FSINFO_STRUC_SIG: u32 = 0x6141_7272;
pub const FSINFO_TRAIL_SIG: u32 = 0xAA55_0000;

#[derive(Debug, Clone)]
pub struct Fat32Boot {
    pub raw_sector: Vec<u8>,
    pub bytes_per_sector: u16,
    pub sectors_per_cluster: u8,
    pub reserved_sectors: u16,
    pub num_fats: u8,
    pub hidden_sectors: u32,
    pub total_sectors_32: u32,
    pub fat_size_32: u32,
    pub ext_flags: u16,
    pub root_cluster: u32,
    pub fs_info_sector: u16,
    pub backup_boot_sector: u16,
    pub volume_serial: u32,
    pub volume_label: String,
    pub fsinfo_raw: Option<Vec<u8>>,
    pub free_count: u32,
    pub next_free: u32,
}

impl Fat32Boot {
    pub fn bytes_per_cluster(&self) -> u64 {
        self.bytes_per_sector as u64 * self.sectors_per_cluster as u64
    }

    pub fn data_start_sector(&self) -> u64 {
        self.reserved_sectors as u64 + self.num_fats as u64 * self.fat_size_32 as u64
    }

    pub fn cluster_count(&self) -> u32 {
        let data_secs = (self.total_sectors_32 as u64).saturating_sub(self.data_start_sector());
        (data_secs / self.sectors_per_cluster as u64) as u32
    }

    pub fn cluster_byte_offset(&self, cluster: u32) -> u64 {
        debug_assert!(cluster >= 2);
        let bps = self.bytes_per_sector as u64;
        let spc = self.sectors_per_cluster as u64;
        (self.data_start_sector() + (cluster as u64 - 2) * spc) * bps
    }

    pub fn fat_byte_offset(&self, fat_index: u8) -> u64 {
        let bps = self.bytes_per_sector as u64;
        (self.reserved_sectors as u64 + fat_index as u64 * self.fat_size_32 as u64) * bps
    }

    pub fn volume_size_bytes(&self) -> u64 {
        self.total_sectors_32 as u64 * self.bytes_per_sector as u64
    }

    pub fn required_fat_sectors(&self, cluster_count: u32) -> u32 {
        let bytes = (cluster_count as u64 + 2) * 4;
        bytes.div_ceil(self.bytes_per_sector as u64) as u32
    }

    pub fn read_from(dev: &mut dyn BlockDevice) -> Result<Self> {
        let sec0 = dev.read_vec_at(0, 512)?;
        if sec0[510] != 0x55 || sec0[511] != 0xAA {
            return Err(DiskExpertError::FsCorrupted(
                "Invalid FAT32 boot sector signature".into(),
            ));
        }
        let bps = u16::from_le_bytes(sec0[11..13].try_into().unwrap());
        let spc = sec0[13];
        let reserved = u16::from_le_bytes(sec0[14..16].try_into().unwrap());
        let num_fats = sec0[16];
        let fat16_sz = u16::from_le_bytes(sec0[22..24].try_into().unwrap());
        let hidden = u32::from_le_bytes(sec0[28..32].try_into().unwrap());
        let tot32 = u32::from_le_bytes(sec0[32..36].try_into().unwrap());
        let fat32_sz = u32::from_le_bytes(sec0[36..40].try_into().unwrap());
        let ext_flags = u16::from_le_bytes(sec0[40..42].try_into().unwrap());
        let root_cluster = u32::from_le_bytes(sec0[44..48].try_into().unwrap());
        let fs_info_sector = u16::from_le_bytes(sec0[48..50].try_into().unwrap());
        let backup_boot_sector = u16::from_le_bytes(sec0[50..52].try_into().unwrap());
        let volume_serial = u32::from_le_bytes(sec0[67..71].try_into().unwrap());
        let volume_label = String::from_utf8_lossy(&sec0[71..82]).trim().to_string();

        if fat16_sz != 0 || fat32_sz == 0 || !bps.is_power_of_two() || !spc.is_power_of_two() {
            return Err(DiskExpertError::UnsupportedFilesystem(
                "Not a valid FAT32 BPB".into(),
            ));
        }
        if num_fats == 0 || num_fats > 2 {
            return Err(DiskExpertError::FsCorrupted(format!(
                "Invalid FAT32 NumFATs: {}",
                num_fats
            )));
        }

        let raw_sector = if bps > 512 {
            dev.read_vec_at(0, bps as usize)?
        } else {
            sec0
        };

        let mut fsinfo_raw = None;
        let mut free_count = 0xFFFF_FFFF;
        let mut next_free = 0xFFFF_FFFF;
        if fs_info_sector > 0 && fs_info_sector < reserved {
            let fi = dev.read_vec_at(fs_info_sector as u64 * bps as u64, bps as usize)?;
            let lead = u32::from_le_bytes(fi[0..4].try_into().unwrap());
            let struc = u32::from_le_bytes(fi[484..488].try_into().unwrap());
            let trail = u32::from_le_bytes(fi[508..512].try_into().unwrap());
            if lead == FSINFO_LEAD_SIG && struc == FSINFO_STRUC_SIG && trail == FSINFO_TRAIL_SIG {
                free_count = u32::from_le_bytes(fi[488..492].try_into().unwrap());
                next_free = u32::from_le_bytes(fi[492..496].try_into().unwrap());
                fsinfo_raw = Some(fi);
            }
        }

        Ok(Self {
            raw_sector,
            bytes_per_sector: bps,
            sectors_per_cluster: spc,
            reserved_sectors: reserved,
            num_fats,
            hidden_sectors: hidden,
            total_sectors_32: tot32,
            fat_size_32: fat32_sz,
            ext_flags,
            root_cluster,
            fs_info_sector,
            backup_boot_sector,
            volume_serial,
            volume_label,
            fsinfo_raw,
            free_count,
            next_free,
        })
    }

    pub fn write_to(&mut self, dev: &mut dyn BlockDevice) -> Result<()> {
        let bps = self.bytes_per_sector as u64;
        let s = &mut self.raw_sector;
        s[28..32].copy_from_slice(&self.hidden_sectors.to_le_bytes());
        s[32..36].copy_from_slice(&self.total_sectors_32.to_le_bytes());
        s[36..40].copy_from_slice(&self.fat_size_32.to_le_bytes());
        s[44..48].copy_from_slice(&self.root_cluster.to_le_bytes());

        // Write backup boot sector first if valid
        if self.backup_boot_sector > 0 && self.backup_boot_sector < self.reserved_sectors {
            dev.write_all_at(self.backup_boot_sector as u64 * bps, s)?;
        }
        dev.write_all_at(0, s)?;

        // Update FSInfo and backup FSInfo
        if let Some(fi) = &mut self.fsinfo_raw {
            fi[488..492].copy_from_slice(&self.free_count.to_le_bytes());
            fi[492..496].copy_from_slice(&self.next_free.to_le_bytes());
            if self.fs_info_sector > 0 && self.fs_info_sector < self.reserved_sectors {
                dev.write_all_at(self.fs_info_sector as u64 * bps, fi)?;
            }
            let backup_fi = self.backup_boot_sector.saturating_add(1);
            if self.backup_boot_sector > 0 && backup_fi < self.reserved_sectors {
                dev.write_all_at(backup_fi as u64 * bps, fi)?;
            }
        }
        dev.flush()?;
        Ok(())
    }
}
