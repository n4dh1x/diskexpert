use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::exfat::layout::ExFatBootRegion;

#[derive(Debug, Clone)]
pub struct AllocationBitmap {
    pub data: Vec<u8>,
    pub cluster_count: u32,
}

impl AllocationBitmap {
    pub fn read_from_chain(
        dev: &mut dyn BlockDevice,
        boot: &ExFatBootRegion,
        chain: &[u32],
        data_length: u64,
        cluster_count: u32,
    ) -> Result<Self> {
        let bpc = boot.bytes_per_cluster() as usize;
        let mut data = Vec::with_capacity(data_length as usize);
        let mut remaining = data_length as usize;
        for &c in chain {
            if remaining == 0 {
                break;
            }
            let take = remaining.min(bpc);
            let chunk = dev.read_vec_at(boot.cluster_byte_offset(c), take)?;
            data.extend_from_slice(&chunk);
            remaining -= take;
        }
        let required = (cluster_count as usize).div_ceil(8);
        if data.len() < required {
            data.resize(required, 0);
        }
        Ok(Self { data, cluster_count })
    }

    pub fn new_empty(cluster_count: u32) -> Self {
        let bytes = (cluster_count as usize).div_ceil(8);
        Self {
            data: vec![0u8; bytes],
            cluster_count,
        }
    }

    pub fn is_allocated(&self, cluster: u32) -> bool {
        if cluster < 2 || cluster >= self.cluster_count + 2 {
            return false;
        }
        let idx = (cluster - 2) as usize;
        let byte = idx / 8;
        let bit = idx % 8;
        self.data.get(byte).map(|b| (b >> bit) & 1 == 1).unwrap_or(false)
    }

    pub fn set_allocated(&mut self, cluster: u32, allocated: bool) {
        if cluster < 2 || cluster >= self.cluster_count + 2 {
            return;
        }
        let idx = (cluster - 2) as usize;
        let byte = idx / 8;
        let bit = idx % 8;
        if byte >= self.data.len() {
            self.data.resize(byte + 1, 0);
        }
        if allocated {
            self.data[byte] |= 1 << bit;
        } else {
            self.data[byte] &= !(1 << bit);
        }
    }

    pub fn count_allocated(&self) -> u64 {
        let mut total = 0u64;
        for c in 2..(self.cluster_count + 2) {
            if self.is_allocated(c) {
                total += 1;
            }
        }
        total
    }

    pub fn count_allocated_in_range(&self, start_cluster: u32, end_exclusive: u32) -> u64 {
        let end = end_exclusive.min(self.cluster_count + 2);
        let mut total = 0u64;
        for c in start_cluster.max(2)..end {
            if self.is_allocated(c) {
                total += 1;
            }
        }
        total
    }

    pub fn resize_and_zero_tail(&mut self, new_cluster_count: u32) {
        let new_bytes = (new_cluster_count as usize).div_ceil(8);
        self.data.resize(new_bytes, 0);
        let rem_bits = (new_cluster_count % 8) as u8;
        if rem_bits != 0 && new_bytes > 0 {
            let mask = (1u8 << rem_bits) - 1;
            self.data[new_bytes - 1] &= mask;
        }
        self.cluster_count = new_cluster_count;
    }

    pub fn percent_in_use(&self) -> u8 {
        if self.cluster_count == 0 {
            return 0;
        }
        let used = self.count_allocated();
        ((used * 100) / self.cluster_count as u64).min(100) as u8
    }

    pub fn find_free_in_range(
        &self,
        start_inclusive: u32,
        end_exclusive: u32,
        exclude: &[bool],
    ) -> Option<u32> {
        let end = end_exclusive.min(self.cluster_count + 2);
        for c in start_inclusive.max(2)..end {
            let idx = (c - 2) as usize;
            let excluded = exclude.get(idx).copied().unwrap_or(false);
            if !excluded && !self.is_allocated(c) {
                return Some(c);
            }
        }
        None
    }

    pub fn find_contiguous_free(
        &self,
        len: usize,
        start_inclusive: u32,
        end_exclusive: u32,
    ) -> Option<u32> {
        if len == 0 {
            return None;
        }
        let end = end_exclusive.min(self.cluster_count + 2);
        let mut run_start = start_inclusive.max(2);
        let mut run_len = 0usize;
        for c in run_start..end {
            if !self.is_allocated(c) {
                if run_len == 0 {
                    run_start = c;
                }
                run_len += 1;
                if run_len == len {
                    return Some(run_start);
                }
            } else {
                run_len = 0;
            }
        }
        None
    }

    pub fn write_to_chain(
        &self,
        dev: &mut dyn BlockDevice,
        boot: &ExFatBootRegion,
        chain: &[u32],
    ) -> Result<()> {
        let bpc = boot.bytes_per_cluster() as usize;
        let needed_clusters = self.data.len().div_ceil(bpc);
        if chain.len() < needed_clusters {
            return Err(DiskExpertError::InsufficientFreeSpace(format!(
                "Allocation bitmap chain has {} clusters, needs {}",
                chain.len(),
                needed_clusters
            )));
        }
        let mut zero_buf = vec![0u8; bpc];
        for (i, &c) in chain.iter().enumerate() {
            let start = i * bpc;
            zero_buf.fill(0);
            if start < self.data.len() {
                let end = (start + bpc).min(self.data.len());
                zero_buf[..end - start].copy_from_slice(&self.data[start..end]);
            }
            dev.write_all_at(boot.cluster_byte_offset(c), &zero_buf)?;
        }
        Ok(())
    }
}
