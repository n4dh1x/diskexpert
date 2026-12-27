use diskexpert_core::block::FileBlockDevice;
use diskexpert_core::fs::tools::run_tool;
use diskexpert_core::fs::{engine_for, FsTarget, NoopProgress};
use diskexpert_core::lab::{deterministic_bytes, sha256_file};
use diskexpert_core::mover::{mark_journal_state, move_partition_data, MoveSpec};
use diskexpert_core::partition::alignment::{align_up_lba, MIB};
use diskexpert_core::partition::gpt::{GptTable, MICROSOFT_BASIC_DATA};
use diskexpert_core::platform::{attach_raw_image, detach_image, mount_partition, unmount_partition};
use diskexpert_core::types::{FilesystemKind, JournalState};
use diskexpert_core::DiskExpertError;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

#[cfg(target_os = "macos")]
#[test]
fn fat32_real_shrink_grow_cluster_guard_and_move() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("fat32_test.img");
    let total_bytes = 256 * MIB;
    let ss = 512u32;

    // 100 MiB FAT32 partition starting at 32 MiB (with 1-sector clusters -> ~200,000 clusters!)
    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let start_lba = align_up_lba((32 * MIB) / ss as u64, ss);
    let initial_size = 100 * MIB;
    let end_lba = start_lba + (initial_size / ss as u64) - 1;
    gpt.add_partition(MICROSOFT_BASIC_DATA, start_lba, end_lba, "FATTEST").unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let attached = attach_raw_image(&img).unwrap();
    let pnode = attached.partition_nodes[0].1.clone();
    let fmt = run_tool("newfs_msdos", &["-F", "32", "-c", "1", "-v", "FATTEST", &pnode]).unwrap();
    assert!(fmt.success, "newfs_msdos failed: {}", fmt.combined());

    let mp = mount_partition(&pnode).unwrap();
    let mp_path = Path::new(&mp);

    let mut hashes: BTreeMap<String, String> = BTreeMap::new();
    // Create nested subdirectories to force '.' and '..' relinking!
    let sub1 = mp_path.join("alpha").join("beta").join("gamma");
    fs::create_dir_all(&sub1).unwrap();
    let nested_file = "alpha/beta/gamma/deep.txt";
    fs::write(mp_path.join(nested_file), b"deep nested FAT32 directory check").unwrap();
    hashes.insert(nested_file.to_string(), sha256_file(&mp_path.join(nested_file)).unwrap());

    // Write files and delete alternating ones to spread clusters past 60 MiB!
    for i in 0..32 {
        let fname = format!("file_{:02}.bin", i);
        let p = mp_path.join(&fname);
        fs::write(&p, deterministic_bytes(2 * MIB as usize, (i + 11) as u8)).unwrap();
        if i >= 24 || i % 3 == 0 {
            hashes.insert(fname, sha256_file(&p).unwrap());
        }
    }
    for i in 0..32 {
        if !(i >= 24 || i % 3 == 0) {
            let _ = fs::remove_file(mp_path.join(format!("file_{:02}.bin", i)));
        }
    }

    unmount_partition(&pnode).unwrap();
    detach_image(&attached.whole_disk_node).unwrap();

    let eng = engine_for(FilesystemKind::Fat32).unwrap();

    // 1. Verify strict 65,525 cluster floor rejects shrinking to 16 MiB
    let tiny_tgt = FsTarget {
        container_path: img.clone(),
        os_device_node: None,
        partition_start_lba: start_lba,
        partition_len_bytes: initial_size,
        sector_size: ss,
    };
    let err = eng.resize(&tiny_tgt, 16 * MIB, false, &mut NoopProgress).unwrap_err();
    assert!(
        matches!(err, DiskExpertError::MinimumClusterLimit { .. }),
        "Expected MinimumClusterLimit, got {:?}",
        err
    );

    // 2. SHRINK: 100 MiB -> 60 MiB
    let shrunk_bytes = 60 * MIB;
    let shrink_rep = eng.resize(&tiny_tgt, shrunk_bytes, false, &mut NoopProgress).unwrap();
    println!("FAT32 SHRINK REPORT: {:?}", shrink_rep);

    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let mut gpt = GptTable::read_from(&mut dev).unwrap();
    gpt.set_partition_bounds(0, start_lba, start_lba + (shrunk_bytes / ss as u64) - 1)
        .unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    verify_fat32_image(&img, &hashes, "post-shrink");

    // 3. GROW: 60 MiB -> 180 MiB (forces FAT32 FAT expansion + heap-shift!)
    let grown_bytes = 180 * MIB;
    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let mut gpt = GptTable::read_from(&mut dev).unwrap();
    gpt.set_partition_bounds(0, start_lba, start_lba + (grown_bytes / ss as u64) - 1)
        .unwrap();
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
    println!("FAT32 GROW REPORT: {:?}", grow_rep);
    verify_fat32_image(&img, &hashes, "post-grow");

    // 4. MOVE LEFT (-16 MiB)
    let new_start = start_lba - (16 * MIB / ss as u64);
    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let jdir = dir.path().join("journals");
    let spec = MoveSpec {
        target_path: img.to_string_lossy().to_string(),
        disk_guid: None,
        partition_index: 0,
        partition_guid: None,
        filesystem: FilesystemKind::Fat32,
        old_start_lba: start_lba,
        new_start_lba: new_start,
        len_bytes: grown_bytes,
        chunk_size: 4 * MIB,
    };
    let j = move_partition_data(&mut dev, &jdir, &spec, None, &mut NoopProgress).unwrap();
    mark_journal_state(&jdir, &j.id, JournalState::Completed).unwrap();
    let mut gpt = GptTable::read_from(&mut dev).unwrap();
    gpt.set_partition_bounds(0, new_start, new_start + (grown_bytes / ss as u64) - 1)
        .unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let moved_tgt = FsTarget {
        container_path: img.clone(),
        os_device_node: None,
        partition_start_lba: new_start,
        partition_len_bytes: grown_bytes,
        sector_size: ss,
    };
    eng.fixup_after_move(&moved_tgt, new_start).unwrap();
    verify_fat32_image(&img, &hashes, "post-move-left");
}

#[cfg(target_os = "macos")]
fn verify_fat32_image(img: &Path, hashes: &BTreeMap<String, String>, stage: &str) {
    let attached = attach_raw_image(img).unwrap();
    let pnode = attached.partition_nodes[0].1.clone();
    let fsck = run_tool("fsck_msdos", &["-n", &pnode]).unwrap();
    if !fsck.success {
        let _ = detach_image(&attached.whole_disk_node);
        panic!("fsck_msdos FAILED at stage {}: {}", stage, fsck.combined());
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
    println!("VERIFIED FAT32 [{}]: fsck_msdos PASS, {}/{} SHA-256 MATCH", stage, hashes.len(), hashes.len());
}
