use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::types::FreeRegion;
use crc32fast::Hasher;
use uuid::Uuid;

pub const GPT_SIGNATURE: &[u8; 8] = b"EFI PART";
pub const GPT_REVISION_1_0: u32 = 0x0001_0000;
pub const GPT_HEADER_SIZE: u32 = 92;
pub const GPT_ENTRY_SIZE: u32 = 128;
pub const GPT_NUM_ENTRIES: u32 = 128;

// Standard GPT Partition Type GUIDs stored in standard RFC 4122 big-endian canonical byte order
// (converted to/from GPT mixed-endian on-disk layout by `uuid_to_gpt_bytes` / `gpt_bytes_to_uuid`).
pub const MICROSOFT_BASIC_DATA: [u8; 16] = [
    0xEB, 0xD0, 0xA0, 0xA2, 0xB9, 0xE5, 0x44, 0x33, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7,
];
pub const LINUX_FILESYSTEM: [u8; 16] = [
    0x0F, 0xC6, 0x3D, 0xAF, 0x84, 0x83, 0x47, 0x72, 0x8E, 0x79, 0x3D, 0x69, 0xD8, 0x47, 0x7D, 0xE4,
];
pub const APPLE_APFS: [u8; 16] = [
    0x7C, 0x34, 0x57, 0xEF, 0x00, 0x00, 0x11, 0xAA, 0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC,
];
pub const APPLE_HFS_PLUS: [u8; 16] = [
    0x48, 0x46, 0x53, 0x00, 0x00, 0x00, 0x11, 0xAA, 0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC,
];
pub const EFI_SYSTEM: [u8; 16] = [
    0xC1, 0x2A, 0x73, 0x28, 0xF8, 0x1F, 0x11, 0xD2, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B,
];
pub const APPLE_APFS_ISC: [u8; 16] = [
    0x69, 0x64, 0x69, 0x61, 0x67, 0x00, 0x11, 0xAA, 0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC,
];
pub const APPLE_APFS_RECOVERY: [u8; 16] = [
    0x52, 0x63, 0x76, 0x72, 0x79, 0x00, 0x11, 0xAA, 0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC,
];
pub const APPLE_BOOT: [u8; 16] = [
    0x42, 0x6F, 0x6F, 0x74, 0x00, 0x00, 0x11, 0xAA, 0xAA, 0x11, 0x00, 0x30, 0x65, 0x43, 0xEC, 0xAC,
];
pub const MICROSOFT_RESERVED: [u8; 16] = [
    0xE3, 0xC9, 0xE3, 0x16, 0x0B, 0x5C, 0x4D, 0xB8, 0x81, 0x7D, 0xF9, 0x2D, 0xF0, 0x02, 0x15, 0xAE,
];
pub const WINDOWS_RECOVERY: [u8; 16] = [
    0xDE, 0x94, 0xBB, 0xA4, 0x06, 0xD1, 0x4D, 0x40, 0xA1, 0x6A, 0xBF, 0xD5, 0x01, 0x79, 0xD6, 0xAC,
];
pub const BIOS_BOOT: [u8; 16] = [
    0x21, 0x68, 0x61, 0x48, 0x64, 0x49, 0x6E, 0x6F, 0x74, 0x4E, 0x65, 0x65, 0x64, 0x45, 0x46, 0x49,
];
pub const ZERO_GUID: [u8; 16] = [0u8; 16];

/// Returns a human-readable protection reason when a GPT partition type GUID represents
/// firmware, bootloader, recovery, or OS-reserved metadata that must never be modified.
pub fn system_reserved_guid_reason(type_guid: &[u8; 16]) -> Option<&'static str> {
    if *type_guid == EFI_SYSTEM {
        Some("EFI System Partition (firmware bootloader)")
    } else if *type_guid == APPLE_APFS_ISC {
        Some("Apple Silicon iBoot System Container (firmware-critical)")
    } else if *type_guid == APPLE_APFS_RECOVERY {
        Some("Apple Silicon RecoveryOS Container")
    } else if *type_guid == APPLE_BOOT {
        Some("macOS Recovery / Boot Partition")
    } else if *type_guid == MICROSOFT_RESERVED {
        Some("Microsoft Reserved Partition (MSR)")
    } else if *type_guid == WINDOWS_RECOVERY {
        Some("Windows Recovery Environment (WinRE)")
    } else if *type_guid == BIOS_BOOT {
        Some("BIOS Boot Partition (GRUB)")
    } else {
        None
    }
}

/// Convert RFC 4122 GUID bytes to GPT mixed-endian on-disk bytes.
/// Fields 1 (u32), 2 (u16), 3 (u16) are little-endian; fields 4 & 5 remain big-endian.
pub fn guid_to_gpt_bytes(guid: &[u8; 16]) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0] = guid[3];
    out[1] = guid[2];
    out[2] = guid[1];
    out[3] = guid[0];
    out[4] = guid[5];
    out[5] = guid[4];
    out[6] = guid[7];
    out[7] = guid[6];
    out[8..16].copy_from_slice(&guid[8..16]);
    out
}

/// Convert GPT mixed-endian on-disk bytes back to RFC 4122 GUID bytes.
pub fn gpt_bytes_to_guid(bytes: &[u8; 16]) -> [u8; 16] {
    guid_to_gpt_bytes(bytes)
}

pub fn format_guid(guid: &[u8; 16]) -> String {
    Uuid::from_bytes(*guid).to_string().to_uppercase()
}

pub fn parse_guid(s: &str) -> Result<[u8; 16]> {
    let u = Uuid::parse_str(s)
        .map_err(|e| DiskExpertError::InvalidPartitionTable(format!("Invalid GUID '{}': {}", s, e)))?;
    Ok(*u.as_bytes())
}

#[derive(Debug, Clone)]
pub struct GptPartitionEntry {
    pub type_guid: [u8; 16],
    pub unique_guid: [u8; 16],
    pub starting_lba: u64,
    /// GPT `ending_lba` is INCLUSIVE!
    pub ending_lba: u64,
    pub attributes: u64,
    pub name: String,
}

impl GptPartitionEntry {
    pub fn is_unused(&self) -> bool {
        self.type_guid == ZERO_GUID
    }

    pub fn sector_count(&self) -> u64 {
        if self.ending_lba >= self.starting_lba {
            self.ending_lba - self.starting_lba + 1
        } else {
            0
        }
    }

    pub fn size_bytes(&self, sector_size: u32) -> u64 {
        self.sector_count() * sector_size as u64
    }

    pub fn encode(&self) -> [u8; 128] {
        let mut buf = [0u8; 128];
        buf[0..16].copy_from_slice(&guid_to_gpt_bytes(&self.type_guid));
        buf[16..32].copy_from_slice(&guid_to_gpt_bytes(&self.unique_guid));
        buf[32..40].copy_from_slice(&self.starting_lba.to_le_bytes());
        buf[40..48].copy_from_slice(&self.ending_lba.to_le_bytes());
        buf[48..56].copy_from_slice(&self.attributes.to_le_bytes());

        let utf16: Vec<u16> = self.name.encode_utf16().take(36).collect();
        for (i, ch) in utf16.iter().enumerate() {
            let b = ch.to_le_bytes();
            buf[56 + i * 2] = b[0];
            buf[56 + i * 2 + 1] = b[1];
        }
        buf
    }

    pub fn decode(buf: &[u8]) -> Self {
        let mut type_raw = [0u8; 16];
        let mut uniq_raw = [0u8; 16];
        type_raw.copy_from_slice(&buf[0..16]);
        uniq_raw.copy_from_slice(&buf[16..32]);
        let starting_lba = u64::from_le_bytes(buf[32..40].try_into().unwrap());
        let ending_lba = u64::from_le_bytes(buf[40..48].try_into().unwrap());
        let attributes = u64::from_le_bytes(buf[48..56].try_into().unwrap());

        let mut u16s = Vec::with_capacity(36);
        for i in 0..36 {
            let code = u16::from_le_bytes([buf[56 + i * 2], buf[56 + i * 2 + 1]]);
            if code == 0 {
                break;
            }
            u16s.push(code);
        }
        let name = String::from_utf16_lossy(&u16s);

        Self {
            type_guid: gpt_bytes_to_guid(&type_raw),
            unique_guid: gpt_bytes_to_guid(&uniq_raw),
            starting_lba,
            ending_lba,
            attributes,
            name,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GptTable {
    pub sector_size: u32,
    pub total_sectors: u64,
    pub disk_guid: [u8; 16],
    pub first_usable_lba: u64,
    pub last_usable_lba: u64,
    pub num_entries: u32,
    pub entry_size: u32,
    pub entries: Vec<GptPartitionEntry>,
}

fn crc32(data: &[u8]) -> u32 {
    let mut h = Hasher::new();
    h.update(data);
    h.finalize()
}

impl GptTable {
    pub fn entry_array_sectors(num_entries: u32, entry_size: u32, sector_size: u32) -> u64 {
        let total_bytes = num_entries as u64 * entry_size as u64;
        total_bytes.div_ceil(sector_size as u64)
    }

    pub fn create_new(total_bytes: u64, sector_size: u32) -> Result<Self> {
        let total_sectors = total_bytes / sector_size as u64;
        let arr_secs = Self::entry_array_sectors(GPT_NUM_ENTRIES, GPT_ENTRY_SIZE, sector_size);
        let first_usable_lba = 2 + arr_secs;
        let last_usable_lba = total_sectors
            .checked_sub(2 + arr_secs)
            .ok_or_else(|| DiskExpertError::InvalidPartitionTable("Disk too small for GPT".into()))?;
        if last_usable_lba <= first_usable_lba {
            return Err(DiskExpertError::InvalidPartitionTable(
                "Disk too small for usable GPT region".into(),
            ));
        }

        let disk_guid = *Uuid::new_v4().as_bytes();
        Ok(Self {
            sector_size,
            total_sectors,
            disk_guid,
            first_usable_lba,
            last_usable_lba,
            num_entries: GPT_NUM_ENTRIES,
            entry_size: GPT_ENTRY_SIZE,
            entries: Vec::new(),
        })
    }

    pub fn read_from(dev: &mut dyn BlockDevice) -> Result<Self> {
        let ss = dev.sector_size();
        let total_sectors = dev.total_sectors();
        if total_sectors < 6 {
            return Err(DiskExpertError::InvalidPartitionTable(
                "Device too small to contain GPT".into(),
            ));
        }

        let primary = dev.read_vec_at(ss as u64, ss as usize)?;
        if &primary[0..8] != GPT_SIGNATURE {
            // Try backup header at last sector
            let backup = dev.read_vec_at((total_sectors - 1) * ss as u64, ss as usize)?;
            if &backup[0..8] != GPT_SIGNATURE {
                return Err(DiskExpertError::InvalidPartitionTable(
                    "Missing GPT signature in primary and backup headers".into(),
                ));
            }
            return Self::parse_header_and_entries(dev, &backup, total_sectors, ss);
        }

        match Self::parse_header_and_entries(dev, &primary, total_sectors, ss) {
            Ok(table) => Ok(table),
            Err(primary_err) => {
                let backup = dev.read_vec_at((total_sectors - 1) * ss as u64, ss as usize)?;
                if &backup[0..8] == GPT_SIGNATURE {
                    Self::parse_header_and_entries(dev, &backup, total_sectors, ss)
                } else {
                    Err(primary_err)
                }
            }
        }
    }

    fn parse_header_and_entries(
        dev: &mut dyn BlockDevice,
        hdr: &[u8],
        total_sectors: u64,
        ss: u32,
    ) -> Result<Self> {
        let header_size = u32::from_le_bytes(hdr[12..16].try_into().unwrap());
        if header_size < GPT_HEADER_SIZE || header_size as usize > hdr.len() {
            return Err(DiskExpertError::InvalidPartitionTable(format!(
                "Invalid GPT header size: {}",
                header_size
            )));
        }

        let stored_hdr_crc = u32::from_le_bytes(hdr[16..20].try_into().unwrap());
        let mut hdr_copy = hdr[..header_size as usize].to_vec();
        hdr_copy[16..20].fill(0);
        let calc_hdr_crc = crc32(&hdr_copy);
        if calc_hdr_crc != stored_hdr_crc {
            return Err(DiskExpertError::InvalidPartitionTable(format!(
                "GPT header CRC32 mismatch: expected {:#010x}, got {:#010x}",
                stored_hdr_crc, calc_hdr_crc
            )));
        }

        let first_usable_lba = u64::from_le_bytes(hdr[40..48].try_into().unwrap());
        let last_usable_lba = u64::from_le_bytes(hdr[48..56].try_into().unwrap());
        let mut disk_guid_raw = [0u8; 16];
        disk_guid_raw.copy_from_slice(&hdr[56..72]);
        let disk_guid = gpt_bytes_to_guid(&disk_guid_raw);
        let entry_lba = u64::from_le_bytes(hdr[72..80].try_into().unwrap());
        let num_entries = u32::from_le_bytes(hdr[80..84].try_into().unwrap());
        let entry_size = u32::from_le_bytes(hdr[84..88].try_into().unwrap());
        let stored_arr_crc = u32::from_le_bytes(hdr[88..92].try_into().unwrap());

        if entry_size < 128 || num_entries == 0 || num_entries > 4096 {
            return Err(DiskExpertError::InvalidPartitionTable(format!(
                "Invalid GPT entry array geometry: count={}, size={}",
                num_entries, entry_size
            )));
        }

        let arr_len = num_entries as usize * entry_size as usize;
        let arr_buf = dev.read_vec_at(entry_lba * ss as u64, arr_len)?;
        let calc_arr_crc = crc32(&arr_buf);
        if calc_arr_crc != stored_arr_crc {
            return Err(DiskExpertError::InvalidPartitionTable(format!(
                "GPT partition array CRC32 mismatch: expected {:#010x}, got {:#010x}",
                stored_arr_crc, calc_arr_crc
            )));
        }

        let mut entries = Vec::new();
        for i in 0..num_entries as usize {
            let chunk = &arr_buf[i * entry_size as usize..(i + 1) * entry_size as usize];
            let entry = GptPartitionEntry::decode(chunk);
            if !entry.is_unused() {
                entries.push(entry);
            }
        }
        entries.sort_by_key(|e| e.starting_lba);

        Ok(Self {
            sector_size: ss,
            total_sectors,
            disk_guid,
            first_usable_lba,
            last_usable_lba,
            num_entries,
            entry_size,
            entries,
        })
    }

    pub fn build_protective_mbr(&self) -> Vec<u8> {
        let ss = self.sector_size as usize;
        let mut mbr = vec![0u8; ss];
        let p = 446;
        mbr[p] = 0x00; // non-bootable
        // Starting CHS (0, 0, 2)
        mbr[p + 1] = 0x00;
        mbr[p + 2] = 0x02;
        mbr[p + 3] = 0x00;
        // Partition type 0xEE (GPT protective)
        mbr[p + 4] = 0xEE;
        // Ending CHS (0xFF, 0xFF, 0xFF)
        mbr[p + 5] = 0xFF;
        mbr[p + 6] = 0xFF;
        mbr[p + 7] = 0xFF;
        // First LBA = 1
        mbr[p + 8..p + 12].copy_from_slice(&1u32.to_le_bytes());
        // Size in sectors = min(total_sectors - 1, u32::MAX)
        let size_secs = self.total_sectors.saturating_sub(1).min(u32::MAX as u64) as u32;
        mbr[p + 12..p + 16].copy_from_slice(&size_secs.to_le_bytes());
        // Signature 0x55AA
        mbr[510] = 0x55;
        mbr[511] = 0xAA;
        mbr
    }

    pub fn write_to(&self, dev: &mut dyn BlockDevice) -> Result<()> {
        let ss = self.sector_size;
        let total_sectors = dev.total_sectors();
        if total_sectors < 6 {
            return Err(DiskExpertError::InvalidPartitionTable(
                "Target device too small for GPT".into(),
            ));
        }

        // Validate no overlaps and all within usable LBAs
        self.validate()?;

        let arr_secs = Self::entry_array_sectors(self.num_entries, self.entry_size, ss);
        let backup_arr_lba = total_sectors - 1 - arr_secs;
        let backup_hdr_lba = total_sectors - 1;

        let arr_bytes_len = (arr_secs * ss as u64) as usize;
        let mut entry_array = vec![0u8; arr_bytes_len];
        for (i, entry) in self.entries.iter().enumerate() {
            if i as u32 >= self.num_entries {
                return Err(DiskExpertError::InvalidPartitionTable(
                    "Too many GPT partition entries".into(),
                ));
            }
            let encoded = entry.encode();
            let off = i * self.entry_size as usize;
            entry_array[off..off + 128].copy_from_slice(&encoded);
        }
        let arr_slice = &entry_array[..(self.num_entries as usize * self.entry_size as usize)];
        let arr_crc = crc32(arr_slice);

        let build_header = |my_lba: u64, alt_lba: u64, part_lba: u64| -> Vec<u8> {
            let mut h = vec![0u8; ss as usize];
            h[0..8].copy_from_slice(GPT_SIGNATURE);
            h[8..12].copy_from_slice(&GPT_REVISION_1_0.to_le_bytes());
            h[12..16].copy_from_slice(&GPT_HEADER_SIZE.to_le_bytes());
            // h[16..20] = header CRC32 (filled below)
            h[24..32].copy_from_slice(&my_lba.to_le_bytes());
            h[32..40].copy_from_slice(&alt_lba.to_le_bytes());
            h[40..48].copy_from_slice(&self.first_usable_lba.to_le_bytes());
            h[48..56].copy_from_slice(&self.last_usable_lba.to_le_bytes());
            h[56..72].copy_from_slice(&guid_to_gpt_bytes(&self.disk_guid));
            h[72..80].copy_from_slice(&part_lba.to_le_bytes());
            h[80..84].copy_from_slice(&self.num_entries.to_le_bytes());
            h[84..88].copy_from_slice(&self.entry_size.to_le_bytes());
            h[88..92].copy_from_slice(&arr_crc.to_le_bytes());
            let hc = crc32(&h[..GPT_HEADER_SIZE as usize]);
            h[16..20].copy_from_slice(&hc.to_le_bytes());
            h
        };

        let mbr = self.build_protective_mbr();
        let primary_hdr = build_header(1, backup_hdr_lba, 2);
        let backup_hdr = build_header(backup_hdr_lba, 1, backup_arr_lba);

        // Write backup first (safer against mid-write crash), then protective MBR, primary array, primary header.
        dev.write_all_at(backup_arr_lba * ss as u64, &entry_array)?;
        dev.write_all_at(backup_hdr_lba * ss as u64, &backup_hdr)?;
        dev.flush()?;

        dev.write_all_at(0, &mbr)?;
        dev.write_all_at(2 * ss as u64, &entry_array)?;
        dev.write_all_at(ss as u64, &primary_hdr)?;
        dev.flush()?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let mut sorted: Vec<&GptPartitionEntry> = self.entries.iter().collect();
        sorted.sort_by_key(|e| e.starting_lba);

        for (idx, e) in sorted.iter().enumerate() {
            if e.starting_lba < self.first_usable_lba || e.ending_lba > self.last_usable_lba {
                return Err(DiskExpertError::InvalidPartitionTable(format!(
                    "Partition '{}' (LBA {}..={}) outside usable range {}..={}",
                    e.name, e.starting_lba, e.ending_lba, self.first_usable_lba, self.last_usable_lba
                )));
            }
            if e.ending_lba < e.starting_lba {
                return Err(DiskExpertError::InvalidPartitionTable(format!(
                    "Partition '{}' has ending_lba < starting_lba",
                    e.name
                )));
            }
            if idx > 0 && e.starting_lba <= sorted[idx - 1].ending_lba {
                return Err(DiskExpertError::InvalidPartitionTable(format!(
                    "Partitions '{}' and '{}' overlap ({} <= {})",
                    sorted[idx - 1].name,
                    e.name,
                    e.starting_lba,
                    sorted[idx - 1].ending_lba
                )));
            }
        }
        Ok(())
    }

    pub fn add_partition(
        &mut self,
        type_guid: [u8; 16],
        starting_lba: u64,
        ending_lba: u64,
        name: impl Into<String>,
    ) -> Result<usize> {
        self.add_partition_with_guid(type_guid, *Uuid::new_v4().as_bytes(), starting_lba, ending_lba, name)
    }

    pub fn add_partition_with_guid(
        &mut self,
        type_guid: [u8; 16],
        unique_guid: [u8; 16],
        starting_lba: u64,
        ending_lba: u64,
        name: impl Into<String>,
    ) -> Result<usize> {
        let entry = GptPartitionEntry {
            type_guid,
            unique_guid,
            starting_lba,
            ending_lba,
            attributes: 0,
            name: name.into(),
        };
        self.entries.push(entry);
        self.entries.sort_by_key(|e| e.starting_lba);
        if let Err(err) = self.validate() {
            self.entries
                .retain(|e| !(e.starting_lba == starting_lba && e.ending_lba == ending_lba));
            return Err(err);
        }
        let pos = self
            .entries
            .iter()
            .position(|e| e.starting_lba == starting_lba && e.ending_lba == ending_lba)
            .unwrap();
        Ok(pos)
    }

    pub fn set_partition_bounds(
        &mut self,
        index: usize,
        new_start_lba: u64,
        new_end_lba: u64,
    ) -> Result<()> {
        if index >= self.entries.len() {
            return Err(DiskExpertError::InvalidPartitionTable(format!(
                "Partition index {} out of range",
                index
            )));
        }
        let old = self.entries[index].clone();
        self.entries[index].starting_lba = new_start_lba;
        self.entries[index].ending_lba = new_end_lba;
        if let Err(err) = self.validate() {
            self.entries[index] = old;
            return Err(err);
        }
        self.entries.sort_by_key(|e| e.starting_lba);
        Ok(())
    }

    pub fn delete_partition(&mut self, index: usize) -> Result<GptPartitionEntry> {
        if index >= self.entries.len() {
            return Err(DiskExpertError::InvalidPartitionTable(format!(
                "Partition index {} out of range",
                index
            )));
        }
        Ok(self.entries.remove(index))
    }

    pub fn expand_to_sectors(&mut self, new_total_sectors: u64) -> Result<()> {
        if new_total_sectors < self.total_sectors {
            return Err(DiskExpertError::InvalidPartitionTable(format!(
                "Cannot shrink GPT table from {} to {} sectors",
                self.total_sectors, new_total_sectors
            )));
        }
        let arr_secs = Self::entry_array_sectors(self.num_entries, self.entry_size, self.sector_size);
        let new_last_usable = new_total_sectors
            .checked_sub(2 + arr_secs)
            .ok_or_else(|| DiskExpertError::InvalidPartitionTable("Expanded disk too small for GPT".into()))?;
        if new_last_usable <= self.first_usable_lba {
            return Err(DiskExpertError::InvalidPartitionTable(
                "Expanded disk too small for usable GPT region".into(),
            ));
        }
        self.total_sectors = new_total_sectors;
        self.last_usable_lba = new_last_usable;
        Ok(())
    }

    pub fn free_regions(&self) -> Vec<FreeRegion> {
        let mut sorted: Vec<&GptPartitionEntry> = self.entries.iter().collect();
        sorted.sort_by_key(|e| e.starting_lba);

        let mut regions = Vec::new();
        let mut cursor = self.first_usable_lba;
        let ss = self.sector_size as u64;

        for e in sorted {
            if e.starting_lba > cursor {
                let end = e.starting_lba - 1;
                let sectors = end - cursor + 1;
                if sectors * ss >= 1024 * 1024 {
                    regions.push(FreeRegion {
                        id: format!("free-{}", cursor),
                        start_lba: cursor,
                        end_lba: end,
                        size_bytes: sectors * ss,
                    });
                }
            }
            cursor = cursor.max(e.ending_lba + 1);
        }

        if cursor <= self.last_usable_lba {
            let sectors = self.last_usable_lba - cursor + 1;
            if sectors * ss >= 1024 * 1024 {
                regions.push(FreeRegion {
                    id: format!("free-{}", cursor),
                    start_lba: cursor,
                    end_lba: self.last_usable_lba,
                    size_bytes: sectors * ss,
                });
            }
        }
        regions
    }
}
