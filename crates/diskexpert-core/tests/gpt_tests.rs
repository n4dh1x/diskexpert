use diskexpert_core::block::MemoryBlockDevice;
use diskexpert_core::partition::alignment::{align_up_lba, MIB};
use diskexpert_core::partition::gpt::{
    format_guid, gpt_bytes_to_guid, guid_to_gpt_bytes, GptTable, APPLE_APFS, LINUX_FILESYSTEM,
    MICROSOFT_BASIC_DATA,
};
use diskexpert_core::partition::mbr::{MbrTable, MBR_TYPE_FAT32_LBA, MBR_TYPE_NTFS_EXFAT};
use diskexpert_core::partition::PartitionTable;

#[test]
fn gpt_guid_mixed_endian_round_trip() {
    let raw = guid_to_gpt_bytes(&MICROSOFT_BASIC_DATA);
    assert_eq!(raw[0..4], [0xA2, 0xA0, 0xD0, 0xEB]);
    assert_eq!(raw[4..6], [0xE5, 0xB9]);
    assert_eq!(raw[6..8], [0x33, 0x44]);
    assert_eq!(raw[8..16], MICROSOFT_BASIC_DATA[8..16]);
    assert_eq!(gpt_bytes_to_guid(&raw), MICROSOFT_BASIC_DATA);
    assert_eq!(
        format_guid(&MICROSOFT_BASIC_DATA),
        "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"
    );
}

#[test]
fn gpt_create_write_read_resize_free_regions() {
    let total = 512 * MIB;
    let ss = 512u32;
    let mut dev = MemoryBlockDevice::new(total as usize, ss);
    let mut gpt = GptTable::create_new(total, ss).unwrap();

    let s1 = align_up_lba(gpt.first_usable_lba, ss);
    let e1 = s1 + (100 * MIB / ss as u64) - 1;
    let s2 = e1 + 1 + (32 * MIB / ss as u64); // 32 MiB gap in between
    let e2 = s2 + (120 * MIB / ss as u64) - 1;

    gpt.add_partition(MICROSOFT_BASIC_DATA, s1, e1, "EXFAT_VOL").unwrap();
    gpt.add_partition(LINUX_FILESYSTEM, s2, e2, "EXT4_VOL").unwrap();
    gpt.add_partition(APPLE_APFS, e2 + 1, e2 + (64 * MIB / ss as u64), "APFS_VOL").unwrap();
    gpt.write_to(&mut dev).unwrap();

    // Auto-detect via PartitionTable::read_from
    let table = PartitionTable::read_from(&mut dev).unwrap();
    let PartitionTable::Gpt(mut loaded) = table else {
        panic!("Expected GPT");
    };
    assert_eq!(loaded.entries.len(), 3);
    assert_eq!(loaded.entries[0].name, "EXFAT_VOL");
    assert_eq!(loaded.entries[0].size_bytes(ss), 100 * MIB);
    assert_eq!(loaded.entries[1].size_bytes(ss), 120 * MIB);

    // Free regions should include the 32 MiB gap and trailing space
    let free = loaded.free_regions();
    assert!(free.iter().any(|r| r.size_bytes == 32 * MIB));
    assert!(free.last().unwrap().size_bytes > 100 * MIB);

    // Shrink partition 0 to 80 MiB and verify overlap rejection
    assert!(loaded.set_partition_bounds(0, s1, s2 + 10).is_err());
    loaded
        .set_partition_bounds(0, s1, s1 + (80 * MIB / ss as u64) - 1)
        .unwrap();
    loaded.write_to(&mut dev).unwrap();

    let reloaded = GptTable::read_from(&mut dev).unwrap();
    assert_eq!(reloaded.entries[0].size_bytes(ss), 80 * MIB);
}

#[test]
fn mbr_create_round_trip() {
    let total = 256 * MIB;
    let ss = 512u32;
    let mut dev = MemoryBlockDevice::new(total as usize, ss);
    let mut mbr = MbrTable::create_new(total, ss);
    mbr.add_partition(MBR_TYPE_FAT32_LBA, 2048, 2048 + 131072 - 1).unwrap();
    mbr.add_partition(MBR_TYPE_NTFS_EXFAT, 2048 + 131072, 2048 + 262144 - 1).unwrap();
    mbr.write_to(&mut dev).unwrap();

    let loaded = MbrTable::read_from(&mut dev).unwrap();
    assert_eq!(loaded.entries.len(), 2);
    assert_eq!(loaded.entries[0].size_bytes(ss), 64 * MIB);
    assert_eq!(loaded.entries[1].size_bytes(ss), 64 * MIB);
}
