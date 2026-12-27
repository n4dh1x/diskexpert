use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::fat32::layout::Fat32Boot;

pub const FAT32_MASK: u32 = 0x0FFF_FFFF;
pub const FAT32_RESERVED_MASK: u32 = 0xF000_0000;
pub const FAT32_FREE: u32 = 0x0000_0000;
pub const FAT32_BAD: u32 = 0x0FFF_FFF7;
pub const FAT32_EOC_MIN: u32 = 0x0FFF_FFF8;
pub const FAT32_EOC: u32 = 0x0FFF_FFFF;

#[derive(Debug, Clone)]
pub struct Fat32Table {
    /// Full 32-bit raw entries (top 4 reserved bits preserved on writes!)
    raw: Vec<u32>,
}

impl Fat32Table {
    pub fn read_from(dev: &mut dyn BlockDevice, boot: &Fat32Boot) -> Result<Self> {
        let active = if (boot.ext_flags & 0x0080) != 0 {
            (boot.ext_flags & 0x000F) as u8
        } else {
            0
        };
        let off = boot.fat_byte_offset(active.min(boot.num_fats - 1));
        let len = boot.fat_size_32 as usize * boot.bytes_per_sector as usize;
        let buf = dev.read_vec_at(off, len)?;
        let count = buf.len() / 4;
        let mut raw = Vec::with_capacity(count);
        for i in 0..count {
            raw.push(u32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap()));
        }
        Ok(Self { raw })
    }

    pub fn new_sized(
        fat_size_32: u32,
        bps: u16,
        entry0: u32,
        entry1: u32,
    ) -> Self {
        let cap = (fat_size_32 as usize * bps as usize) / 4;
        let mut raw = vec![0u32; cap.max(2)];
        raw[0] = entry0;
        raw[1] = entry1;
        Self { raw }
    }

    pub fn entry0(&self) -> u32 {
        self.raw.first().copied().unwrap_or(0x0FFF_FFF8)
    }

    pub fn entry1(&self) -> u32 {
        self.raw.get(1).copied().unwrap_or(0x0FFF_FFFF)
    }

    pub fn get(&self, cluster: u32) -> u32 {
        self.raw
            .get(cluster as usize)
            .map(|v| v & FAT32_MASK)
            .unwrap_or(FAT32_EOC)
    }

    /// Set the lower 28 bits while preserving the upper 4 reserved bits.
    pub fn set(&mut self, cluster: u32, val: u32) {
        if let Some(slot) = self.raw.get_mut(cluster as usize) {
            *slot = (*slot & FAT32_RESERVED_MASK) | (val & FAT32_MASK);
        }
    }

    pub fn resize_entries(&mut self, fat_size_32: u32, bps: u16) {
        let new_cap = (fat_size_32 as usize * bps as usize) / 4;
        self.raw.resize(new_cap, FAT32_FREE);
    }

    pub fn count_free(&self, cluster_count: u32) -> (u32, u32) {
        let mut free = 0u32;
        let mut first_free = 0xFFFF_FFFF;
        let end = (cluster_count + 2).min(self.raw.len() as u32);
        for c in 2..end {
            if (self.raw[c as usize] & FAT32_MASK) == FAT32_FREE {
                free += 1;
                if first_free == 0xFFFF_FFFF {
                    first_free = c;
                }
            }
        }
        (free, first_free)
    }

    pub fn count_allocated(&self, cluster_count: u32) -> u64 {
        let mut used = 0u64;
        let end = (cluster_count + 2).min(self.raw.len() as u32);
        for c in 2..end {
            let v = self.raw[c as usize] & FAT32_MASK;
            if v != FAT32_FREE && v != FAT32_BAD {
                used += 1;
            }
        }
        used
    }

    pub fn is_allocated(&self, cluster: u32) -> bool {
        let v = self.get(cluster);
        v != FAT32_FREE && v != FAT32_BAD
    }

    pub fn read_chain(&self, first_cluster: u32, max_cluster_excl: u32) -> Result<Vec<u32>> {
        if first_cluster < 2 {
            return Ok(Vec::new());
        }
        let mut chain = Vec::new();
        let mut cur = first_cluster;
        let limit = (max_cluster_excl as usize).min(2_000_000);
        loop {
            if cur < 2 || cur >= max_cluster_excl {
                return Err(DiskExpertError::FsCorrupted(format!(
                    "FAT32 cluster {} out of bounds (max {})",
                    cur, max_cluster_excl
                )));
            }
            if chain.len() >= limit {
                return Err(DiskExpertError::FsCorrupted(
                    "FAT32 cluster chain loop detected".into(),
                ));
            }
            chain.push(cur);
            let next = self.get(cur);
            if next >= FAT32_EOC_MIN {
                break;
            }
            if next == FAT32_FREE || next == FAT32_BAD {
                return Err(DiskExpertError::FsCorrupted(format!(
                    "Broken FAT32 cluster chain at {}: next={:#x}",
                    cur, next
                )));
            }
            cur = next;
        }
        Ok(chain)
    }

    pub fn write_chain(&mut self, clusters: &[u32]) {
        if clusters.is_empty() {
            return;
        }
        for w in clusters.windows(2) {
            self.set(w[0], w[1]);
        }
        self.set(*clusters.last().unwrap(), FAT32_EOC);
    }

    /// Mirror FAT table identically to ALL FAT copies (`FAT1`, `FAT2`).
    pub fn write_to(&self, dev: &mut dyn BlockDevice, boot: &Fat32Boot) -> Result<()> {
        let fat_bytes = boot.fat_size_32 as usize * boot.bytes_per_sector as usize;
        let mut buf = vec![0u8; fat_bytes];
        let count = (fat_bytes / 4).min(self.raw.len());
        for i in 0..count {
            buf[i * 4..i * 4 + 4].copy_from_slice(&self.raw[i].to_le_bytes());
        }
        for idx in 0..boot.num_fats {
            dev.write_all_at(boot.fat_byte_offset(idx), &buf)?;
        }
        dev.flush()?;
        Ok(())
    }
}
