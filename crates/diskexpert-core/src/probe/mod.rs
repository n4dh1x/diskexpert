use crate::block::BlockDevice;
use crate::error::Result;
use crate::types::FilesystemKind;

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub filesystem: FilesystemKind,
    pub label: Option<String>,
    pub uuid: Option<String>,
    pub sector_size: Option<u32>,
    pub volume_size_bytes: Option<u64>,
}

impl ProbeResult {
    fn unknown() -> Self {
        Self {
            filesystem: FilesystemKind::Unknown,
            label: None,
            uuid: None,
            sector_size: None,
            volume_size_bytes: None,
        }
    }
}

/// Pure-Rust magic-signature filesystem prober reading strictly inside the partition slice.
pub fn probe_filesystem(slice: &mut dyn BlockDevice) -> Result<ProbeResult> {
    let total = slice.total_bytes();
    if total < 512 {
        return Ok(ProbeResult::unknown());
    }

    let sec0 = slice.read_vec_at(0, 512)?;

    // exFAT: "EXFAT   " at offset 3 + boot sig 0x55AA
    if &sec0[3..11] == b"EXFAT   " && sec0[510] == 0x55 && sec0[511] == 0xAA {
        let bps_shift = sec0[108];
        let bps = if (9..=12).contains(&bps_shift) {
            1u32 << bps_shift
        } else {
            512
        };
        let vol_secs = u64::from_le_bytes(sec0[72..80].try_into().unwrap());
        let serial = u32::from_le_bytes(sec0[100..104].try_into().unwrap());
        return Ok(ProbeResult {
            filesystem: FilesystemKind::ExFat,
            label: None,
            uuid: Some(format!("{:04X}-{:04X}", serial >> 16, serial & 0xFFFF)),
            sector_size: Some(bps),
            volume_size_bytes: Some(vol_secs.saturating_mul(bps as u64)),
        });
    }

    // NTFS: "NTFS    " at offset 3
    if &sec0[3..11] == b"NTFS    " {
        let bps = u16::from_le_bytes(sec0[11..13].try_into().unwrap()) as u32;
        let tot_secs = u64::from_le_bytes(sec0[40..48].try_into().unwrap());
        let serial = u64::from_le_bytes(sec0[72..80].try_into().unwrap());
        return Ok(ProbeResult {
            filesystem: FilesystemKind::Ntfs,
            label: None,
            uuid: Some(format!("{:016X}", serial)),
            sector_size: if bps >= 512 { Some(bps) } else { Some(512) },
            volume_size_bytes: Some(tot_secs.saturating_mul(bps.max(512) as u64)),
        });
    }

    // FAT32: BPB_FATSz16 == 0, BPB_FATSz32 > 0, boot signature 0x55AA
    if sec0[510] == 0x55 && sec0[511] == 0xAA {
        let bps = u16::from_le_bytes(sec0[11..13].try_into().unwrap()) as u32;
        let fat16_sz = u16::from_le_bytes(sec0[22..24].try_into().unwrap());
        let fat32_sz = u32::from_le_bytes(sec0[36..40].try_into().unwrap());
        let spc = sec0[13];
        if (512..=4096).contains(&bps)
            && bps.is_power_of_two()
            && spc.is_power_of_two()
            && fat16_sz == 0
            && fat32_sz > 0
            && (&sec0[82..90] == b"FAT32   " || sec0[66] == 0x29 || sec0[66] == 0x28)
        {
            let tot_secs = u32::from_le_bytes(sec0[32..36].try_into().unwrap()) as u64;
            let serial = u32::from_le_bytes(sec0[67..71].try_into().unwrap());
            let label = String::from_utf8_lossy(&sec0[71..82]).trim().to_string();
            return Ok(ProbeResult {
                filesystem: FilesystemKind::Fat32,
                label: if label.is_empty() || label == "NO NAME" {
                    None
                } else {
                    Some(label)
                },
                uuid: Some(format!("{:04X}-{:04X}", serial >> 16, serial & 0xFFFF)),
                sector_size: Some(bps),
                volume_size_bytes: Some(tot_secs.saturating_mul(bps as u64)),
            });
        }
    }

    // APFS: "NXSB" container superblock magic at offset 32
    if &sec0[32..36] == b"NXSB" {
        let block_size = u32::from_le_bytes(sec0[36..40].try_into().unwrap());
        let block_count = u64::from_le_bytes(sec0[40..48].try_into().unwrap());
        let uuid = hex::encode_upper(&sec0[72..88]);
        return Ok(ProbeResult {
            filesystem: FilesystemKind::Apfs,
            label: None,
            uuid: Some(uuid),
            sector_size: if block_size > 0 { Some(block_size) } else { None },
            volume_size_bytes: Some(block_count.saturating_mul(block_size as u64)),
        });
    }

    // ext2/3/4 and HFS+ live at offset 1024
    if total >= 2048 {
        let sb = slice.read_vec_at(1024, 1024)?;

        // ext2/3/4 magic 0xEF53 at sb[56..58]
        if sb[56] == 0x53 && sb[57] == 0xEF {
            let incompat = u32::from_le_bytes(sb[96..100].try_into().unwrap());
            let compat = u32::from_le_bytes(sb[92..96].try_into().unwrap());
            let has_journal = (compat & 0x0004) != 0;
            let has_extents_or_64bit = (incompat & (0x0040 | 0x0080 | 0x0200)) != 0;
            let fs = if has_extents_or_64bit {
                FilesystemKind::Ext4
            } else if has_journal {
                FilesystemKind::Ext3
            } else {
                FilesystemKind::Ext2
            };

            let log_block_size = u32::from_le_bytes(sb[24..28].try_into().unwrap());
            let block_size = 1024u64 << log_block_size.min(6);
            let blocks_lo = u32::from_le_bytes(sb[4..8].try_into().unwrap()) as u64;
            let blocks_hi = if (incompat & 0x0080) != 0 {
                u32::from_le_bytes(sb[336..340].try_into().unwrap()) as u64
            } else {
                0
            };
            let total_blocks = (blocks_hi << 32) | blocks_lo;
            let label_bytes = &sb[120..136];
            let label_end = label_bytes.iter().position(|&b| b == 0).unwrap_or(16);
            let label = String::from_utf8_lossy(&label_bytes[..label_end]).trim().to_string();
            let uuid = uuid::Uuid::from_slice(&sb[104..120])
                .ok()
                .map(|u| u.to_string().to_uppercase());

            return Ok(ProbeResult {
                filesystem: fs,
                label: if label.is_empty() { None } else { Some(label) },
                uuid,
                sector_size: Some(block_size as u32),
                volume_size_bytes: Some(total_blocks.saturating_mul(block_size)),
            });
        }

        // HFS+ / HFSX signature "H+" (0x482B) or "HX" (0x4858) at offset 1024
        if &sb[0..2] == b"H+" || &sb[0..2] == b"HX" {
            let block_size = u32::from_be_bytes(sb[40..44].try_into().unwrap());
            let total_blocks = u32::from_be_bytes(sb[44..48].try_into().unwrap()) as u64;
            return Ok(ProbeResult {
                filesystem: FilesystemKind::HfsPlus,
                label: None,
                uuid: None,
                sector_size: Some(block_size),
                volume_size_bytes: Some(total_blocks.saturating_mul(block_size as u64)),
            });
        }
    }

    Ok(ProbeResult::unknown())
}
