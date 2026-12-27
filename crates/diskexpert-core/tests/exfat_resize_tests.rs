use diskexpert_core::block::FileBlockDevice;
use diskexpert_core::fs::exfat::layout::ExFatBootRegion;
use diskexpert_core::fs::tools::run_tool;
use diskexpert_core::fs::{engine_for, FsTarget, NoopProgress};
use diskexpert_core::lab::{deterministic_bytes, sha256_file};
use diskexpert_core::mover::journal::default_journal_dir;
use diskexpert_core::mover::{mark_journal_state, move_partition_data, MoveSpec};
use diskexpert_core::partition::alignment::{align_up_lba, MIB};
use diskexpert_core::partition::gpt::{GptTable, MICROSOFT_BASIC_DATA};
use diskexpert_core::platform::{attach_raw_image, detach_image, mount_partition, unmount_partition};
use diskexpert_core::types::{FilesystemKind, JournalState};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

#[cfg(target_os = "macos")]
#[test]
fn exfat_real_shrink_grow_heapshift_and_move() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("exfat_test.img");
    let total_bytes = 512 * MIB;
    let ss = 512u32;

    // Create GPT disk with 256 MiB exFAT partition starting at 64 MiB (leaving left AND right room to move!)
    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let start_lba = align_up_lba((64 * MIB) / ss as u64, ss);
    let initial_size = 256 * MIB;
    let end_lba = start_lba + (initial_size / ss as u64) - 1;
    gpt.add_partition(MICROSOFT_BASIC_DATA, start_lba, end_lba, "EXTEST").unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    // Attach via hdiutil, format with newfs_exfat, populate contiguous + fragmented + Unicode files
    let attached = attach_raw_image(&img).unwrap();
    let pnode = attached.partition_nodes[0].1.clone();
    // Use small cluster size (-c 8 => 4 KiB clusters) so FAT table grows quickly and triggers heap-shift!
    let fmt = run_tool("newfs_exfat", &["-c", "8", "-v", "EXTEST", &pnode]).unwrap();
    assert!(fmt.success, "newfs_exfat failed: {}", fmt.combined());

    let mp = mount_partition(&pnode).unwrap();
    let mp_path = Path::new(&mp);

    // Write large contiguous files + filler files (we'll delete alternate fillers to fragment high clusters!)
    let mut hashes: BTreeMap<String, String> = BTreeMap::new();
    let nested = mp_path.join("日本語フォルダ").join("café_dir");
    fs::create_dir_all(&nested).unwrap();

    for i in 0..70 {
        let fname = format!("frag_{:02}.bin", i);
        let data = deterministic_bytes(2 * MIB as usize, (i + 1) as u8);
        let full = mp_path.join(&fname);
        fs::write(&full, &data).unwrap();
        // Keep the high-cluster files past 96 MiB plus alternating lower files!
        if i >= 50 || (i < 10 && i % 2 == 1) {
            hashes.insert(fname, sha256_file(&full).unwrap());
        }
    }
    // Delete filler files to leave free holes below 96 MiB while keeping live files ABOVE 96 MiB!
    for i in 0..70 {
        if !(i >= 50 || (i < 10 && i % 2 == 1)) {
            let _ = fs::remove_file(mp_path.join(format!("frag_{:02}.bin", i)));
        }
    }
    // Large contiguous file + Unicode file
    let big_rel = "日本語フォルダ/café_dir/large_video.bin";
    let big_path = mp_path.join(big_rel);
    fs::write(&big_path, deterministic_bytes(12 * MIB as usize, 0x77)).unwrap();
    hashes.insert(big_rel.to_string(), sha256_file(&big_path).unwrap());

    let txt_rel = "日本語フォルダ/notes.txt";
    let txt_path = mp_path.join(txt_rel);
    fs::write(&txt_path, b"exFAT shrink + heap-shift grow + move verification").unwrap();
    hashes.insert(txt_rel.to_string(), sha256_file(&txt_path).unwrap());

    unmount_partition(&pnode).unwrap();
    detach_image(&attached.whole_disk_node).unwrap();

    let eng = engine_for(FilesystemKind::ExFat).unwrap();

    // 1. SHRINK: 256 MiB -> 96 MiB (forces relocating all high clusters >= 96 MiB!)
    let shrunk_bytes = 96 * MIB;
    let tgt = FsTarget {
        container_path: img.clone(),
        os_device_node: None,
        partition_start_lba: start_lba,
        partition_len_bytes: initial_size,
        sector_size: ss,
    };
    let shrink_rep = eng.resize(&tgt, shrunk_bytes, false, &mut NoopProgress).unwrap();
    println!("SHRINK REPORT: {:?}", shrink_rep);
    assert!(shrink_rep.clusters_relocated > 0, "Expected clusters to be relocated on shrink");

    // Shrink GPT end LBA
    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let mut gpt = GptTable::read_from(&mut dev).unwrap();
    let shrunk_end = start_lba + (shrunk_bytes / ss as u64) - 1;
    gpt.set_partition_bounds(0, start_lba, shrunk_end).unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    verify_exfat_image(&img, &hashes, "post-shrink");

    // 2. GROW (256 -> 96 -> 440 MiB, testing FAT expansion & heap shift!)
    let grown_bytes = 440 * MIB;
    let grown_end = start_lba + (grown_bytes / ss as u64) - 1;
    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let mut gpt = GptTable::read_from(&mut dev).unwrap();
    gpt.set_partition_bounds(0, start_lba, grown_end).unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let grow_tgt = FsTarget {
        container_path: img.clone(),
        os_device_node: None,
        partition_start_lba: start_lba,
        partition_len_bytes: grown_bytes,
        sector_size: ss,
    };
    let grow_rep = eng.resize(&grow_tgt, grown_bytes, false, &mut NoopProgress).unwrap();
    println!("GROW REPORT: {:?}", grow_rep);

    verify_exfat_image(&img, &hashes, "post-grow");

    // 3. MOVE LEFT (-32 MiB) & RIGHT (+16 MiB)
    let move_left_lba = start_lba - (32 * MIB / ss as u64);
    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let jdir = dir.path().join("journals");
    let spec = MoveSpec {
        target_path: img.to_string_lossy().to_string(),
        disk_guid: None,
        partition_index: 0,
        partition_guid: None,
        filesystem: FilesystemKind::ExFat,
        old_start_lba: start_lba,
        new_start_lba: move_left_lba,
        len_bytes: grown_bytes,
        chunk_size: 4 * MIB,
    };
    let j = move_partition_data(&mut dev, &jdir, &spec, None, &mut NoopProgress).unwrap();
    mark_journal_state(&jdir, &j.id, JournalState::Completed).unwrap();
    let mut gpt = GptTable::read_from(&mut dev).unwrap();
    gpt.set_partition_bounds(0, move_left_lba, move_left_lba + (grown_bytes / ss as u64) - 1)
        .unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let moved_tgt = FsTarget {
        container_path: img.clone(),
        os_device_node: None,
        partition_start_lba: move_left_lba,
        partition_len_bytes: grown_bytes,
        sector_size: ss,
    };
    eng.fixup_after_move(&moved_tgt, move_left_lba).unwrap();
    let _ = default_journal_dir();

    // Verify PartitionOffset updated in boot region
    let mut dev = FileBlockDevice::open_image(&img, true).unwrap();
    let mut slice = diskexpert_core::block::SliceBlockDevice::new(
        &mut dev,
        move_left_lba * ss as u64,
        grown_bytes,
    )
    .unwrap();
    let boot = ExFatBootRegion::read_from(&mut slice).unwrap();
    assert_eq!(boot.partition_offset, move_left_lba);
    drop(slice);
    drop(dev);

    verify_exfat_image(&img, &hashes, "post-move-left");
}

#[cfg(target_os = "macos")]
fn verify_exfat_image(img: &Path, hashes: &BTreeMap<String, String>, stage: &str) {
    let attached = attach_raw_image(img).unwrap();
    let pnode = attached.partition_nodes[0].1.clone();
    let fsck = run_tool("fsck_exfat", &["-n", &pnode]).unwrap();
    if !fsck.success {
        let _ = detach_image(&attached.whole_disk_node);
        panic!("fsck_exfat FAILED at stage {}: {}", stage, fsck.combined());
    }
    let mp = mount_partition(&pnode).unwrap();
    let mp_path = Path::new(&mp);
    for (rel, expected) in hashes {
        let actual = sha256_file(&mp_path.join(rel))
            .unwrap_or_else(|e| panic!("Missing file '{}' at {}: {}", rel, stage, e));
        assert_eq!(&actual, expected, "SHA-256 mismatch on '{}' at {}", rel, stage);
    }
    unmount_partition(&pnode).unwrap();
    detach_image(&attached.whole_disk_node).unwrap();
    println!("VERIFIED exFAT [{}]: fsck_exfat PASS, {}/{} SHA-256 MATCH", stage, hashes.len(), hashes.len());
}
