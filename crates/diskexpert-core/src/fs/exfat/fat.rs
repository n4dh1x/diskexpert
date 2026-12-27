use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::exfat::layout::ExFatBootRegion;

pub const FAT_FREE: u32 = 0x0000_0000;
pub const FAT_BAD: u32 = 0xFFFF_FFF7;
pub const FAT_MEDIA: u32 = 0xFFFF_FFF8;
pub const FAT_EOC: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone)]
pub struct ExFatTable {
    entries: Vec<u32>,
}

impl ExFatTable {
    pub fn read_from(dev: &mut dyn BlockDevice, boot: &ExFatBootRegion) -> Result<Self> {
        let active = boot.active_fat_index();
        let fat_off = boot.fat_byte_offset(active);
        let fat_bytes = boot.fat_length as usize * boot.bytes_per_sector() as usize;
        let raw = dev.read_vec_at(fat_off, fat_bytes)?;

        let count = raw.len() / 4;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            entries.push(u32::from_le_bytes(raw[i * 4..i * 4 + 4].try_into().unwrap()));
        }
        Ok(Self { entries })
    }

    pub fn new_sized(cluster_count: u32, fat_length_sectors: u32, bps: u32) -> Self {
        let capacity = (fat_length_sectors as usize * bps as usize) / 4;
        let mut entries = vec![FAT_FREE; capacity.max(cluster_count as usize + 2)];
        entries[0] = FAT_MEDIA;
        entries[1] = FAT_EOC;
        Self { entries }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn get(&self, cluster: u32) -> u32 {
        self.entries.get(cluster as usize).copied().unwrap_or(FAT_EOC)
    }

    pub fn set(&mut self, cluster: u32, val: u32) {
        if let Some(slot) = self.entries.get_mut(cluster as usize) {
            *slot = val;
        }
    }

    pub fn resize_entries(&mut self, fat_length_sectors: u32, bps: u32) {
        let new_cap = (fat_length_sectors as usize * bps as usize) / 4;
        self.entries.resize(new_cap, FAT_FREE);
        if self.entries.len() >= 2 {
            self.entries[0] = FAT_MEDIA;
            self.entries[1] = FAT_EOC;
        }
    }

    pub fn write_to(&self, dev: &mut dyn BlockDevice, boot: &ExFatBootRegion) -> Result<()> {
        let fat_bytes_len = boot.fat_length as usize * boot.bytes_per_sector() as usize;
        let mut raw = vec![0u8; fat_bytes_len];
        let count = (fat_bytes_len / 4).min(self.entries.len());
        for i in 0..count {
            raw[i * 4..i * 4 + 4].copy_from_slice(&self.entries[i].to_le_bytes());
        }
        for fat_idx in 0..boot.number_of_fats {
            let off = boot.fat_byte_offset(fat_idx);
            dev.write_all_at(off, &raw)?;
        }
        dev.flush()?;
        Ok(())
    }

    /// Follow a cluster chain for either `NoFatChain == true` (contiguous),
    /// `NoFatChain == false` (explicit FAT chain), or a system entry (`0x81`/`0x82`).
    pub fn read_chain(
        &self,
        first_cluster: u32,
        data_length: u64,
        cluster_size: u64,
        no_fat_chain: bool,
        max_cluster_exclusive: u32,
    ) -> Result<Vec<u32>> {
        if first_cluster == 0 || data_length == 0 {
            return Ok(Vec::new());
        }
        let expected_clusters = data_length.div_ceil(cluster_size) as usize;
        if no_fat_chain {
            let mut out = Vec::with_capacity(expected_clusters);
            for i in 0..expected_clusters {
                let c = first_cluster + i as u32;
                if c < 2 || c >= max_cluster_exclusive {
                    return Err(DiskExpertError::FsCorrupted(format!(
                        "Contiguous exFAT cluster {} out of bounds (max {})",
                        c, max_cluster_exclusive
                    )));
                }
                out.push(c);
            }
            return Ok(out);
        }

        let mut chain = Vec::new();
        let mut cur = first_cluster;
        let limit = expected_clusters.max(1).saturating_add(4096);
        loop {
            if cur < 2 || cur >= max_cluster_exclusive {
                return Err(DiskExpertError::FsCorrupted(format!(
                    "exFAT FAT chain cluster {} out of bounds (max {})",
                    cur, max_cluster_exclusive
                )));
            }
            if chain.len() >= limit {
                return Err(DiskExpertError::FsCorrupted(
                    "exFAT FAT chain cycle or runaway detected".into(),
                ));
            }
            chain.push(cur);
            let next = self.get(cur);
            if next == FAT_EOC || next == 0xFFFF_FFF8 {
                break;
            }
            if next == FAT_FREE || next == FAT_BAD {
                return Err(DiskExpertError::FsCorrupted(format!(
                    "Broken exFAT FAT chain at cluster {}: next={:#x}",
                    cur, next
                )));
            }
            cur = next;
        }
        Ok(chain)
    }

    /// Read chain for a system entry (`0x81` Allocation Bitmap or `0x82` Up-case Table).
    /// Per Microsoft exFAT spec, system entries have no `NoFatChain` flag: if `expected > 1`
    /// and `fat[first] == 0`, the stream is contiguous; otherwise follow FAT chain.
    pub fn read_system_chain(
        &self,
        first_cluster: u32,
        data_length: u64,
        cluster_size: u64,
        max_cluster_exclusive: u32,
    ) -> Result<(Vec<u32>, bool)> {
        if first_cluster == 0 || data_length == 0 {
            return Ok((Vec::new(), true));
        }
        let expected = data_length.div_ceil(cluster_size) as usize;
        if expected == 1 {
            // Single cluster can have FAT_EOC or FAT_FREE
            let val = self.get(first_cluster);
            let is_contig = val == FAT_FREE;
            return Ok((vec![first_cluster], is_contig));
        }
        if self.get(first_cluster) == FAT_FREE {
            let chain = self.read_chain(
                first_cluster,
                data_length,
                cluster_size,
                true,
                max_cluster_exclusive,
            )?;
            Ok((chain, true))
        } else {
            let chain = self.read_chain(
                first_cluster,
                data_length,
                cluster_size,
                false,
                max_cluster_exclusive,
            )?;
            Ok((chain, false))
        }
    }

    /// Write an explicit FAT chain for `clusters`, terminating with `FAT_EOC`.
    pub fn write_chain(&mut self, clusters: &[u32]) {
        if clusters.is_empty() {
            return;
        }
        for w in clusters.windows(2) {
            self.set(w[0], w[1]);
        }
        self.set(*clusters.last().unwrap(), FAT_EOC);
    }

    /// Clear FAT entries for `clusters`.
    pub fn clear_chain(&mut self, clusters: &[u32]) {
        for &c in clusters {
            self.set(c, FAT_FREE);
        }
    }
}

pub fn is_contiguous(clusters: &[u32]) -> bool {
    clusters.windows(2).all(|w| w[1] == w[0] + 1)
}
