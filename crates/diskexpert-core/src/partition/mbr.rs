use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::types::FreeRegion;

pub const MBR_TYPE_EMPTY: u8 = 0x00;
pub const MBR_TYPE_FAT32_LBA: u8 = 0x0C;
pub const MBR_TYPE_NTFS_EXFAT: u8 = 0x07;
pub const MBR_TYPE_LINUX: u8 = 0x83;
pub const MBR_TYPE_GPT_PROTECTIVE: u8 = 0xEE;

#[derive(Debug, Clone)]
pub struct MbrPartitionEntry {
    pub slot: usize,
    pub status: u8,
    pub part_type: u8,
    pub starting_lba: u64,
    pub sector_count: u64,
}

impl MbrPartitionEntry {
    pub fn ending_lba(&self) -> u64 {
        self.starting_lba + self.sector_count.saturating_sub(1)
    }

    pub fn size_bytes(&self, sector_size: u32) -> u64 {
        self.sector_count * sector_size as u64
    }
}

#[derive(Debug, Clone)]
pub struct MbrTable {
    pub sector_size: u32,
    pub total_sectors: u64,
    pub boot_code: Vec<u8>,
    pub disk_signature: u32,
    pub entries: Vec<MbrPartitionEntry>,
}

impl MbrTable {
    pub fn create_new(total_bytes: u64, sector_size: u32) -> Self {
        Self {
            sector_size,
            total_sectors: total_bytes / sector_size as u64,
            boot_code: vec![0u8; 440],
            disk_signature: rand_signature(),
            entries: Vec::new(),
        }
    }

    pub fn read_from(dev: &mut dyn BlockDevice) -> Result<Self> {
        let ss = dev.sector_size();
        let buf = dev.read_vec_at(0, 512)?;
        if buf[510] != 0x55 || buf[511] != 0xAA {
            return Err(DiskExpertError::InvalidPartitionTable(
                "Missing MBR 0x55AA signature".into(),
            ));
        }

        let disk_signature = u32::from_le_bytes(buf[440..444].try_into().unwrap());
        let mut entries = Vec::new();
        for slot in 0..4 {
            let off = 446 + slot * 16;
            let part_type = buf[off + 4];
            if part_type == MBR_TYPE_EMPTY {
                continue;
            }
            let start = u32::from_le_bytes(buf[off + 8..off + 12].try_into().unwrap()) as u64;
            let count = u32::from_le_bytes(buf[off + 12..off + 16].try_into().unwrap()) as u64;
            if count == 0 {
                continue;
            }
            entries.push(MbrPartitionEntry {
                slot,
                status: buf[off],
                part_type,
                starting_lba: start,
                sector_count: count,
            });
        }
        entries.sort_by_key(|e| e.starting_lba);

        Ok(Self {
            sector_size: ss,
            total_sectors: dev.total_sectors(),
            boot_code: buf[0..440].to_vec(),
            disk_signature,
            entries,
        })
    }

    pub fn write_to(&self, dev: &mut dyn BlockDevice) -> Result<()> {
        self.validate()?;
        let mut sector = vec![0u8; self.sector_size as usize];
        let copy_len = self.boot_code.len().min(440);
        sector[0..copy_len].copy_from_slice(&self.boot_code[..copy_len]);
        sector[440..444].copy_from_slice(&self.disk_signature.to_le_bytes());

        for (i, e) in self.entries.iter().enumerate() {
            if i >= 4 {
                return Err(DiskExpertError::InvalidPartitionTable(
                    "MBR supports at most 4 primary partitions".into(),
                ));
            }
            let slot = e.slot.min(3);
            let off = 446 + slot * 16;
            sector[off] = e.status;
            sector[off + 1] = 0xFE;
            sector[off + 2] = 0xFF;
            sector[off + 3] = 0xFF;
            sector[off + 4] = e.part_type;
            sector[off + 5] = 0xFE;
            sector[off + 6] = 0xFF;
            sector[off + 7] = 0xFF;
            let start = u32::try_from(e.starting_lba).map_err(|_| {
                DiskExpertError::InvalidPartitionTable("MBR starting LBA exceeds 32-bit limit".into())
            })?;
            let count = u32::try_from(e.sector_count).map_err(|_| {
                DiskExpertError::InvalidPartitionTable("MBR sector count exceeds 32-bit limit".into())
            })?;
            sector[off + 8..off + 12].copy_from_slice(&start.to_le_bytes());
            sector[off + 12..off + 16].copy_from_slice(&count.to_le_bytes());
        }
        sector[510] = 0x55;
        sector[511] = 0xAA;
        dev.write_all_at(0, &sector)?;
        dev.flush()?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let mut sorted: Vec<&MbrPartitionEntry> = self.entries.iter().collect();
        sorted.sort_by_key(|e| e.starting_lba);
        for (i, e) in sorted.iter().enumerate() {
            if e.starting_lba < 1 || e.ending_lba() >= self.total_sectors {
                return Err(DiskExpertError::InvalidPartitionTable(format!(
                    "MBR partition slot {} outside disk bounds",
                    e.slot
                )));
            }
            if i > 0 && e.starting_lba <= sorted[i - 1].ending_lba() {
                return Err(DiskExpertError::InvalidPartitionTable(
                    "Overlapping MBR partitions".into(),
                ));
            }
        }
        Ok(())
    }

    pub fn set_partition_bounds(
        &mut self,
        index: usize,
        new_start_lba: u64,
        new_end_lba: u64,
    ) -> Result<()> {
        if index >= self.entries.len() || new_end_lba < new_start_lba {
            return Err(DiskExpertError::InvalidPartitionTable(
                "Invalid MBR partition resize bounds".into(),
            ));
        }
        let old = self.entries[index].clone();
        self.entries[index].starting_lba = new_start_lba;
        self.entries[index].sector_count = new_end_lba - new_start_lba + 1;
        if let Err(err) = self.validate() {
            self.entries[index] = old;
            return Err(err);
        }
        self.entries.sort_by_key(|e| e.starting_lba);
        Ok(())
    }

    pub fn add_partition(
        &mut self,
        part_type: u8,
        starting_lba: u64,
        ending_lba: u64,
    ) -> Result<usize> {
        if self.entries.len() >= 4 {
            return Err(DiskExpertError::InvalidPartitionTable(
                "MBR supports at most 4 primary partitions".into(),
            ));
        }
        let used_slots: Vec<usize> = self.entries.iter().map(|e| e.slot).collect();
        let slot = (0..4).find(|s| !used_slots.contains(s)).unwrap();
        self.entries.push(MbrPartitionEntry {
            slot,
            status: 0,
            part_type,
            starting_lba,
            sector_count: ending_lba - starting_lba + 1,
        });
        self.entries.sort_by_key(|e| e.starting_lba);
        self.validate()?;
        Ok(self
            .entries
            .iter()
            .position(|e| e.starting_lba == starting_lba)
            .unwrap())
    }

    pub fn delete_partition(&mut self, index: usize) -> Result<MbrPartitionEntry> {
        if index >= self.entries.len() {
            return Err(DiskExpertError::InvalidPartitionTable(
                "MBR partition index out of range".into(),
            ));
        }
        Ok(self.entries.remove(index))
    }

    pub fn free_regions(&self) -> Vec<FreeRegion> {
        let mut sorted: Vec<&MbrPartitionEntry> = self.entries.iter().collect();
        sorted.sort_by_key(|e| e.starting_lba);
        let first_usable = 2048u64.min(self.total_sectors.saturating_sub(1));
        let last_usable = self.total_sectors.saturating_sub(1);
        let ss = self.sector_size as u64;
        let mut cursor = first_usable;
        let mut out = Vec::new();
        for e in sorted {
            if e.starting_lba > cursor {
                let end = e.starting_lba - 1;
                let bytes = (end - cursor + 1) * ss;
                if bytes >= 1024 * 1024 {
                    out.push(FreeRegion {
                        id: format!("free-{}", cursor),
                        start_lba: cursor,
                        end_lba: end,
                        size_bytes: bytes,
                    });
                }
            }
            cursor = cursor.max(e.ending_lba() + 1);
        }
        if cursor <= last_usable {
            let bytes = (last_usable - cursor + 1) * ss;
            if bytes >= 1024 * 1024 {
                out.push(FreeRegion {
                    id: format!("free-{}", cursor),
                    start_lba: cursor,
                    end_lba: last_usable,
                    size_bytes: bytes,
                });
            }
        }
        out
    }
}

fn rand_signature() -> u32 {
    let u = uuid::Uuid::new_v4();
    let b = u.as_bytes();
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
