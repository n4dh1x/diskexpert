pub mod alignment;
pub mod gpt;
pub mod mbr;

use crate::block::BlockDevice;
use crate::error::Result;
use crate::types::{FilesystemKind, FreeRegion, PartitionScheme};

pub use gpt::GptTable;
pub use mbr::MbrTable;

#[derive(Debug, Clone)]
pub enum PartitionTable {
    Gpt(GptTable),
    Mbr(MbrTable),
}

impl PartitionTable {
    pub fn read_from(dev: &mut dyn BlockDevice) -> Result<Self> {
        let ss = dev.sector_size();
        if dev.total_sectors() >= 6 {
            let sig = dev.read_vec_at(ss as u64, 8)?;
            if sig == *gpt::GPT_SIGNATURE {
                return Ok(Self::Gpt(GptTable::read_from(dev)?));
            }
        }
        // Check backup GPT before falling back to MBR
        if let Ok(g) = GptTable::read_from(dev) {
            return Ok(Self::Gpt(g));
        }
        Ok(Self::Mbr(MbrTable::read_from(dev)?))
    }

    pub fn scheme(&self) -> PartitionScheme {
        match self {
            Self::Gpt(_) => PartitionScheme::Gpt,
            Self::Mbr(_) => PartitionScheme::Mbr,
        }
    }

    pub fn write_to(&self, dev: &mut dyn BlockDevice) -> Result<()> {
        match self {
            Self::Gpt(g) => g.write_to(dev),
            Self::Mbr(m) => m.write_to(dev),
        }
    }

    pub fn set_partition_bounds(
        &mut self,
        index: usize,
        new_start_lba: u64,
        new_end_lba: u64,
    ) -> Result<()> {
        match self {
            Self::Gpt(g) => g.set_partition_bounds(index, new_start_lba, new_end_lba),
            Self::Mbr(m) => m.set_partition_bounds(index, new_start_lba, new_end_lba),
        }
    }

    pub fn add_partition(
        &mut self,
        fs: FilesystemKind,
        start_lba: u64,
        end_lba: u64,
        name: &str,
    ) -> Result<usize> {
        self.add_partition_with_id(fs, None, start_lba, end_lba, name)
    }

    pub fn add_partition_with_id(
        &mut self,
        fs: FilesystemKind,
        unique_guid: Option<[u8; 16]>,
        start_lba: u64,
        end_lba: u64,
        name: &str,
    ) -> Result<usize> {
        match self {
            Self::Gpt(g) => {
                if let Some(guid) = unique_guid {
                    g.add_partition_with_guid(fs.default_gpt_type_guid(), guid, start_lba, end_lba, name)
                } else {
                    g.add_partition(fs.default_gpt_type_guid(), start_lba, end_lba, name)
                }
            }
            Self::Mbr(m) => {
                let pt = match fs {
                    FilesystemKind::Fat32 => mbr::MBR_TYPE_FAT32_LBA,
                    FilesystemKind::ExFat | FilesystemKind::Ntfs => mbr::MBR_TYPE_NTFS_EXFAT,
                    _ => mbr::MBR_TYPE_LINUX,
                };
                m.add_partition(pt, start_lba, end_lba)
            }
        }
    }

    pub fn delete_partition(&mut self, index: usize) -> Result<()> {
        match self {
            Self::Gpt(g) => {
                g.delete_partition(index)?;
            }
            Self::Mbr(m) => {
                m.delete_partition(index)?;
            }
        }
        Ok(())
    }

    pub fn free_regions(&self) -> Vec<FreeRegion> {
        match self {
            Self::Gpt(g) => g.free_regions(),
            Self::Mbr(m) => m.free_regions(),
        }
    }

    pub fn first_usable_lba(&self) -> u64 {
        match self {
            Self::Gpt(g) => g.first_usable_lba,
            Self::Mbr(m) => 2048u64.min(m.total_sectors.saturating_sub(1)),
        }
    }

    pub fn last_usable_lba(&self) -> u64 {
        match self {
            Self::Gpt(g) => g.last_usable_lba,
            Self::Mbr(m) => m.total_sectors.saturating_sub(1),
        }
    }

    pub fn expand_to_sectors(&mut self, new_total_sectors: u64) -> Result<()> {
        match self {
            Self::Gpt(g) => g.expand_to_sectors(new_total_sectors),
            Self::Mbr(m) => {
                if new_total_sectors < m.total_sectors {
                    return Err(crate::error::DiskExpertError::InvalidPartitionTable(format!(
                        "Cannot shrink MBR table from {} to {} sectors",
                        m.total_sectors, new_total_sectors
                    )));
                }
                if new_total_sectors > u32::MAX as u64 {
                    return Err(crate::error::DiskExpertError::InvalidPartitionTable(
                        "Expanded MBR disk exceeds 32-bit sector limit (2 TiB at 512B sectors)".into(),
                    ));
                }
                m.total_sectors = new_total_sectors;
                Ok(())
            }
        }
    }
}
