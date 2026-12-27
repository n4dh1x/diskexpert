use diskexpert_core::block::{BlockDevice, FileBlockDevice};
use diskexpert_core::fs::tools::{find_tool, run_tool};
use diskexpert_core::fs::{engine_for, FsTarget, NoopProgress};
use diskexpert_core::partition::alignment::{align_up_lba, MIB};
use diskexpert_core::partition::gpt::{GptTable, LINUX_FILESYSTEM, MICROSOFT_BASIC_DATA};
use diskexpert_core::planner::{build_plan, execute_plan, inspect_disk_image};
use diskexpert_core::platform::{attach_raw_image, detach_image};
use diskexpert_core::types::{FilesystemKind, StagedOperation};
use tempfile::tempdir;

#[cfg(target_os = "macos")]
#[test]
fn e2e_multi_fs_divider_drag_ext4_ntfs_and_apfs() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("multi_fs.img");
    let total_bytes = 640 * MIB;
    let ss = 512u32;

    let has_ext = find_tool("mke2fs").is_some() && find_tool("resize2fs").is_some();
    let has_ntfs = find_tool("mkntfs").is_some() && find_tool("ntfsresize").is_some();

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let mut cursor = align_up_lba(gpt.first_usable_lba, ss);

    // Part 0: exFAT (128 MiB)
    let p0_start = cursor;
    let p0_end = p0_start + (128 * MIB / ss as u64) - 1;
    gpt.add_partition(MICROSOFT_BASIC_DATA, p0_start, p0_end, "EX_SHARED").unwrap();
    cursor = p0_end + 1;

    // Part 1: FAT32 (128 MiB) — adjacent to exFAT for shared divider drag!
    let p1_start = cursor;
    let p1_end = p1_start + (128 * MIB / ss as u64) - 1;
    gpt.add_partition(MICROSOFT_BASIC_DATA, p1_start, p1_end, "FAT_PART").unwrap();
    cursor = p1_end + 1;

    // Part 2: ext4 (128 MiB) if e2fsprogs installed
    let p2_idx = if has_ext {
        let s = cursor;
        let e = s + (128 * MIB / ss as u64) - 1;
        let idx = gpt.add_partition(LINUX_FILESYSTEM, s, e, "EXT4_PART").unwrap();
        cursor = e + 1;
        Some((idx, s, e))
    } else {
        None
    };

    // Part 3: NTFS (128 MiB) if ntfsprogs built
    let p3_idx = if has_ntfs {
        let s = cursor;
        let e = s + (128 * MIB / ss as u64) - 1;
        let idx = gpt.add_partition(MICROSOFT_BASIC_DATA, s, e, "NTFS_PART").unwrap();
        Some((idx, s, e))
    } else {
        None
    };

    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    // Format all partitions via hdiutil attach -nomount
    let attached = attach_raw_image(&img).unwrap();
    assert!(run_tool("newfs_exfat", &["-v", "EX_SHARED", &attached.partition_nodes[0].1]).unwrap().success);
    assert!(run_tool("newfs_msdos", &["-F", "32", "-c", "1", "-v", "FAT_PART", &attached.partition_nodes[1].1]).unwrap().success);

    if let Some((idx, start, end)) = p2_idx {
        let node = attached.partition_nodes[idx].1.clone();
        let eng = engine_for(FilesystemKind::Ext4).unwrap();
        let tgt = FsTarget {
            container_path: img.clone(),
            os_device_node: Some(node),
            partition_start_lba: start,
            partition_len_bytes: (end - start + 1) * ss as u64,
            sector_size: ss,
        };
        eng.format(&tgt, "EXT4_PART").unwrap();
        // Shrink ext4 128 -> 80 MiB, then grow back 80 -> 120 MiB!
        let sr = eng.resize(&tgt, 80 * MIB, false, &mut NoopProgress).unwrap();
        println!("EXT4 SHRINK: {:?}", sr);
        let gr = eng.resize(&tgt, 120 * MIB, false, &mut NoopProgress).unwrap();
        println!("EXT4 GROW: {:?}", gr);
    }

    if let Some((idx, start, end)) = p3_idx {
        let node = attached.partition_nodes[idx].1.clone();
        let eng = engine_for(FilesystemKind::Ntfs).unwrap();
        let tgt = FsTarget {
            container_path: img.clone(),
            os_device_node: Some(node),
            partition_start_lba: start,
            partition_len_bytes: (end - start + 1) * ss as u64,
            sector_size: ss,
        };
        eng.format(&tgt, "NTFS_PART").unwrap();
        // Shrink NTFS 128 -> 80 MiB, clear resize-scheduled check flag via ntfsfix -d, then grow back 80 -> 120 MiB!
        let sr = eng.resize(&tgt, 80 * MIB, false, &mut NoopProgress).unwrap();
        println!("NTFS SHRINK: {:?}", sr);
        let fx = eng.check(&tgt, true).unwrap();
        assert!(fx.clean, "ntfsfix -d failed: {}", fx.details);
        let gr = eng.resize(&tgt, 120 * MIB, false, &mut NoopProgress).unwrap();
        println!("NTFS GROW: {:?}", gr);
    }

    detach_image(&attached.whole_disk_node).unwrap();

    // Test NTFS HiddenSectors patch in primary + backup boot sectors
    if let Some((_, start, end)) = p3_idx {
        let eng = engine_for(FilesystemKind::Ntfs).unwrap();
        let len = (end - start + 1) * ss as u64;
        let tgt = FsTarget {
            container_path: img.clone(),
            os_device_node: None,
            partition_start_lba: start,
            partition_len_bytes: len,
            sector_size: ss,
        };
        eng.fixup_after_move(&tgt, start).unwrap();
        let mut dev = FileBlockDevice::open_image(&img, true).unwrap();
        let prim_h = u32::from_le_bytes(dev.read_vec_at(start * ss as u64 + 0x1C, 4).unwrap().try_into().unwrap());
        let back_h = u32::from_le_bytes(dev.read_vec_at(start * ss as u64 + len - 512 + 0x1C, 4).unwrap().try_into().unwrap());
        assert_eq!(prim_h, start as u32);
        assert_eq!(back_h, start as u32);
    }

    // SEAMLESS CROSS-FS DIVIDER DRAG: drag exFAT|FAT32 boundary RIGHT by +32 MiB!
    // Auto-synthesizes: Check -> Shrink FAT32 -> Move FAT32 right -> Grow exFAT -> Verify!
    let disk = inspect_disk_image(&img, None, None).unwrap();
    let left_id = disk.partitions[0].id.clone();
    let right_id = disk.partitions[1].id.clone();
    let new_div = disk.partitions[1].start_lba + (32 * MIB / ss as u64);

    let plan = build_plan(
        &disk,
        &[StagedOperation::DragDivider {
            left_partition_id: left_id,
            right_partition_id: right_id,
            new_divider_lba: new_div,
        }],
    )
    .unwrap();
    println!("SYNTHESIZED DIVIDER DRAG PLAN ({} steps):", plan.steps.len());
    for s in &plan.steps {
        println!("  - {}", s.description());
    }

    let summary = execute_plan(&img, true, &plan, false, |_| {}).unwrap();
    assert!(summary.success && summary.verification_passed);

    let after = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(after.partitions[0].size_bytes, 160 * MIB);
    assert_eq!(after.partitions[1].size_bytes, 96 * MIB);
    assert_eq!(after.partitions[1].start_lba, new_div);
    println!("E2E MULTI-FS DIVIDER DRAG PASSED: exFAT=160MiB, FAT32=96MiB");
}

#[cfg(target_os = "macos")]
#[test]
fn apfs_container_shrink_and_grow_via_diskutil() {
    let dir = tempdir().unwrap();
    let dmg = dir.path().join("apfs_test.dmg");
    let dmg_s = dmg.to_str().unwrap();

    // Create a 300 MiB GPT APFS disk image via hdiutil
    let create = run_tool(
        "hdiutil",
        &["create", "-size", "300m", "-fs", "APFS", "-volname", "APFSTEST", "-layout", "GPTSPUD", dmg_s],
    )
    .unwrap();
    assert!(create.success, "hdiutil create failed: {}", create.combined());

    let attach = run_tool("hdiutil", &["attach", "-nomount", "-plist", dmg_s]).unwrap();
    assert!(attach.success);
    let plist_val = plist::Value::from_reader(std::io::Cursor::new(attach.stdout.as_bytes())).unwrap();
    let ents = plist_val.as_dictionary().unwrap().get("system-entities").unwrap().as_array().unwrap();
    let whole = ents.iter().find_map(|e| {
        let d = e.as_dictionary()?;
        let hint = d.get("content-hint")?.as_string()?;
        if hint == "GUID_partition_scheme" {
            d.get("dev-entry")?.as_string().map(|s| s.to_string())
        } else {
            None
        }
    }).unwrap();
    let container_node = ents.iter().find_map(|e| {
        let d = e.as_dictionary()?;
        let hint = d.get("content-hint")?.as_string()?;
        if hint == "Apple_APFS" {
            d.get("dev-entry")?.as_string().map(|s| s.to_string())
        } else {
            None
        }
    }).unwrap();

    let eng = engine_for(FilesystemKind::Apfs).unwrap();
    let tgt = FsTarget {
        container_path: dmg.clone(),
        os_device_node: Some(container_node.clone()),
        partition_start_lba: 0,
        partition_len_bytes: 300 * MIB,
        sector_size: 512,
    };

    let lim = eng.limits(&tgt, 300 * MIB).unwrap();
    println!("APFS LIMITS: {:?}", lim);
    let shrink_res = eng.resize(&tgt, 180 * MIB, false, &mut NoopProgress);
    let grow_res = eng.resize(&tgt, 0, false, &mut NoopProgress);
    let _ = detach_image(&whole);

    shrink_res.expect("APFS shrink failed");
    grow_res.expect("APFS grow-to-fit failed");
    println!("VERIFIED APFS shrink -> grow-to-fit via diskutil!");
}

#[cfg(target_os = "macos")]
#[test]
fn create_multiple_partitions_on_blank_gpt_disk() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("blank_create.img");
    let total_bytes = 512 * MIB;
    let ss = 512u32;

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let gpt = GptTable::create_new(total_bytes, ss).unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let disk = inspect_disk_image(&img, None, Some("Blank Test".to_string())).unwrap();
    assert!(disk.partitions.is_empty());
    assert_eq!(disk.name, "Blank Test");

    let start0 = align_up_lba(disk.first_usable_lba, ss);
    let size0 = 128 * MIB;
    let start1 = start0 + (size0 / ss as u64);
    let size1 = 96 * MIB;

    let mut ops = vec![
        StagedOperation::Create {
            start_lba: start0,
            size_bytes: size0,
            filesystem: FilesystemKind::ExFat,
            label: "EXNEW".to_string(),
        },
        StagedOperation::Create {
            start_lba: start1,
            size_bytes: size1,
            filesystem: FilesystemKind::Fat32,
            label: "FATNEW".to_string(),
        },
    ];

    let has_ext = find_tool("mke2fs").is_some();
    let start2 = start1 + (size1 / ss as u64);
    if has_ext {
        ops.push(StagedOperation::Create {
            start_lba: start2,
            size_bytes: 96 * MIB,
            filesystem: FilesystemKind::Ext4,
            label: "EXTNEW".to_string(),
        });
    }

    let plan = build_plan(&disk, &ops).unwrap();
    let summary = execute_plan(&img, true, &plan, false, |_| {}).unwrap();
    assert!(summary.success && summary.verification_passed);

    let after = inspect_disk_image(&img, None, Some("Blank Test".to_string())).unwrap();
    let expected_count = if has_ext { 3 } else { 2 };
    assert_eq!(after.partitions.len(), expected_count);
    assert_eq!(after.partitions[0].filesystem, FilesystemKind::ExFat);
    assert_eq!(after.partitions[0].start_lba, start0);
    assert_eq!(after.partitions[0].size_bytes, size0);
    assert_eq!(after.partitions[1].filesystem, FilesystemKind::Fat32);
    assert_eq!(after.partitions[1].start_lba, start1);
    assert_eq!(after.partitions[1].size_bytes, size1);
    if has_ext {
        assert_eq!(after.partitions[2].filesystem, FilesystemKind::Ext4);
        assert_eq!(after.partitions[2].start_lba, start2);
    }

    // Verify real fsck on exFAT & FAT32!
    let attached = attach_raw_image(&img).unwrap();
    let fsck_ex = run_tool("fsck_exfat", &["-n", &attached.partition_nodes[0].1]).unwrap();
    let fsck_fat = run_tool("fsck_msdos", &["-n", &attached.partition_nodes[1].1]).unwrap();
    let _ = detach_image(&attached.whole_disk_node);
    assert!(fsck_ex.success, "fsck_exfat failed: {}", fsck_ex.combined());
    assert!(fsck_fat.success, "fsck_msdos failed: {}", fsck_fat.combined());
    println!("VERIFIED MULTI-PARTITION CREATE ON BLANK GPT: {} partitions clean!", after.partitions.len());
}

#[cfg(target_os = "macos")]
#[test]
fn erase_disk_gpt_mbr_rename_and_first_aid() {
    use diskexpert_core::planner::run_first_aid;
    use diskexpert_core::types::PartitionScheme;

    let dir = tempdir().unwrap();
    let img = dir.path().join("erase_test.img");
    let total_bytes = 256 * MIB;
    let ss = 512u32;

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let s0 = align_up_lba(gpt.first_usable_lba, ss);
    gpt.add_partition(MICROSOFT_BASIC_DATA, s0, s0 + (128 * MIB / ss as u64) - 1, "OLD_PART")
        .unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    // 1. Erase disk to fresh GPT + exFAT 'FRESH_EX'
    let disk = inspect_disk_image(&img, None, None).unwrap();
    let erase_plan = build_plan(
        &disk,
        &[StagedOperation::EraseDisk {
            scheme: PartitionScheme::Gpt,
            filesystem: Some(FilesystemKind::ExFat),
            label: "FRESH_EX".to_string(),
            zero_headers: true,
        }],
    )
    .unwrap();
    let s = execute_plan(&img, true, &erase_plan, false, |_| {}).unwrap();
    assert!(s.success);

    // 2. First Aid verify entire disk (GPT CRC32 + fsck_exfat -n)
    let fa = run_first_aid(&img, true, None, false).unwrap();
    assert!(fa.table_ok && fa.overall_ok, "First Aid failed: {:?}", fa);

    // 3. Rename exFAT volume label in-place to 'RENAMED_EX'
    let after_erase = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(after_erase.partitions.len(), 1);
    assert_eq!(after_erase.partitions[0].filesystem, FilesystemKind::ExFat);
    let rename_plan = build_plan(
        &after_erase,
        &[StagedOperation::Rename {
            partition_id: after_erase.partitions[0].id.clone(),
            new_label: "RENAMED_EX".to_string(),
        }],
    )
    .unwrap();
    let rs = execute_plan(&img, true, &rename_plan, false, |_| {}).unwrap();
    assert!(rs.success);

    let after_rename = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(after_rename.partitions[0].label.as_deref(), Some("RENAMED_EX"));
    let fa2 = run_first_aid(&img, true, None, false).unwrap();
    assert!(fa2.table_ok && fa2.overall_ok, "Post-rename First Aid failed: {:?}", fa2);

    // 4. Erase disk to blank MBR
    let mbr_plan = build_plan(
        &after_rename,
        &[StagedOperation::EraseDisk {
            scheme: PartitionScheme::Mbr,
            filesystem: None,
            label: String::new(),
            zero_headers: true,
        }],
    )
    .unwrap();
    let ms = execute_plan(&img, true, &mbr_plan, false, |_| {}).unwrap();
    assert!(ms.success);

    let after_mbr = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(after_mbr.scheme, PartitionScheme::Mbr);
    assert!(after_mbr.partitions.is_empty());
    println!("VERIFIED ERASE (GPT+exFAT, blank MBR), RENAME ('RENAMED_EX'), AND FIRST AID!");
}

#[cfg(target_os = "macos")]
#[test]
fn backup_and_restore_partition_sha256() {
    use diskexpert_core::planner::{backup_partition_to_image, restore_image_to_partition};

    let dir = tempdir().unwrap();
    let img = dir.path().join("backup_src.img");
    let bak = dir.path().join("part0_backup.img");
    let total_bytes = 128 * MIB;
    let ss = 512u32;

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let s0 = align_up_lba(gpt.first_usable_lba, ss);
    let len0 = 64 * MIB;
    gpt.add_partition(MICROSOFT_BASIC_DATA, s0, s0 + (len0 / ss as u64) - 1, "BAKTEST")
        .unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let attached = attach_raw_image(&img).unwrap();
    assert!(run_tool("newfs_exfat", &["-v", "BAKTEST", &attached.partition_nodes[0].1]).unwrap().success);
    let _ = detach_image(&attached.whole_disk_node);

    let bak_rep = backup_partition_to_image(&img, s0, len0, ss, &bak, |_, _| {}).unwrap();
    assert_eq!(bak_rep.bytes_transferred, len0);

    // Wipe partition bytes completely
    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let zeros = vec![0u8; (len0) as usize];
    dev.write_all_at(s0 * ss as u64, &zeros).unwrap();
    dev.flush().unwrap();
    drop(dev);

    // Restore from backup and assert identical SHA-256 + clean fsck!
    let res_rep = restore_image_to_partition(&img, true, s0, len0, ss, &bak, |_, _| {}).unwrap();
    assert_eq!(res_rep.sha256, bak_rep.sha256);

    let attached = attach_raw_image(&img).unwrap();
    let fsck = run_tool("fsck_exfat", &["-n", &attached.partition_nodes[0].1]).unwrap();
    let _ = detach_image(&attached.whole_disk_node);
    assert!(fsck.success, "Post-restore fsck_exfat failed: {}", fsck.combined());
    println!("VERIFIED BACKUP & RESTORE SHA-256 MATCH: {}", res_rep.sha256);
}

#[cfg(target_os = "macos")]
#[test]
fn upsize_partition_by_auto_shifting_downstream_partition() {
    use diskexpert_core::planner::compute_resize_limits;
    use diskexpert_core::types::PlanStep;

    let dir = tempdir().unwrap();
    let img = dir.path().join("auto_shift_upsize.img");
    let total_bytes = 512 * MIB;
    let ss = 512u32;

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let s0 = align_up_lba(gpt.first_usable_lba, ss);
    let e0 = s0 + (128 * MIB / ss as u64) - 1;
    let s1 = e0 + 1;
    let e1 = s1 + (128 * MIB / ss as u64) - 1;
    gpt.add_partition(MICROSOFT_BASIC_DATA, s0, e0, "EX_LEFT").unwrap();
    gpt.add_partition(MICROSOFT_BASIC_DATA, s1, e1, "FAT_RIGHT").unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let attached = attach_raw_image(&img).unwrap();
    assert!(run_tool("newfs_exfat", &["-v", "EX_LEFT", &attached.partition_nodes[0].1]).unwrap().success);
    assert!(run_tool("newfs_msdos", &["-F", "32", "-c", "1", "-v", "FAT_RIGHT", &attached.partition_nodes[1].1]).unwrap().success);
    detach_image(&attached.whole_disk_node).unwrap();

    let disk = inspect_disk_image(&img, None, None).unwrap();
    let p0_id = disk.partitions[0].id.clone();
    let p1_id = disk.partitions[1].id.clone();

    let limits = compute_resize_limits(&disk, &p0_id).unwrap();
    println!("AUTO-SHIFT LIMITS FOR P0: {:?}", limits);
    assert!(
        limits.max_bytes >= 380 * MIB,
        "Expected P0 max_bytes >= 380 MiB via auto-shifting P1, got {}",
        limits.max_bytes
    );

    let plan = build_plan(
        &disk,
        &[StagedOperation::Resize {
            partition_id: p0_id.clone(),
            new_size_bytes: 256 * MIB,
        }],
    )
    .unwrap();
    println!("SYNTHESIZED AUTO-SHIFT UPSIZE PLAN ({} steps):", plan.steps.len());
    for s in &plan.steps {
        println!("  - {}", s.description());
    }

    let move_pos = plan.steps.iter().position(|s| {
        matches!(s, PlanStep::MovePartitionData { partition_id, .. } if partition_id == &p1_id)
    }).expect("Expected MovePartitionData for downstream partition P1");
    let fixup_pos = plan.steps.iter().position(|s| {
        matches!(s, PlanStep::FixupAfterMove { partition_id, .. } if partition_id == &p1_id)
    }).expect("Expected FixupAfterMove for downstream partition P1");
    let grow_bounds_pos = plan.steps.iter().position(|s| {
        matches!(s, PlanStep::UpdatePartitionBounds { partition_id, .. } if partition_id == &p0_id)
    }).expect("Expected UpdatePartitionBounds for P0");
    let grow_fs_pos = plan.steps.iter().position(|s| {
        matches!(s, PlanStep::GrowFs { partition_id, .. } if partition_id == &p0_id)
    }).expect("Expected GrowFs for P0");
    assert!(move_pos < fixup_pos && fixup_pos < grow_bounds_pos && grow_bounds_pos < grow_fs_pos);

    let summary = execute_plan(&img, true, &plan, false, |_| {}).unwrap();
    assert!(summary.success && summary.verification_passed);

    let after = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(after.partitions[0].size_bytes, 256 * MIB);
    assert_eq!(after.partitions[1].size_bytes, 128 * MIB);
    assert_eq!(after.partitions[1].start_lba, after.partitions[0].end_lba + 1);

    let attached = attach_raw_image(&img).unwrap();
    let fsck_ex = run_tool("fsck_exfat", &["-n", &attached.partition_nodes[0].1]).unwrap();
    let fsck_fat = run_tool("fsck_msdos", &["-n", &attached.partition_nodes[1].1]).unwrap();
    let _ = detach_image(&attached.whole_disk_node);
    assert!(fsck_ex.success, "fsck_exfat failed: {}", fsck_ex.combined());
    assert!(fsck_fat.success, "fsck_msdos failed: {}", fsck_fat.combined());
    println!("VERIFIED AUTO-SHIFT UPSIZE: exFAT=256MiB, FAT32=128MiB (shifted right, both clean)!");
}

#[cfg(target_os = "macos")]
#[test]
fn expand_virtual_disk_and_upsize_ntfs_and_exfat() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("expand_upsize.img");
    let total_bytes = 192 * MIB;
    let ss = 512u32;
    let has_ntfs = find_tool("mkntfs").is_some() && find_tool("ntfsresize").is_some();

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let s0 = align_up_lba(gpt.first_usable_lba, ss);
    let e0 = s0 + (96 * MIB / ss as u64) - 1;
    let s1 = e0 + 1;
    let e1 = s1 + (94 * MIB / ss as u64) - 1;
    gpt.add_partition(MICROSOFT_BASIC_DATA, s0, e0, "EX_FULL").unwrap();
    if has_ntfs {
        gpt.add_partition(MICROSOFT_BASIC_DATA, s1, e1, "NTFS_FULL").unwrap();
    }
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let attached = attach_raw_image(&img).unwrap();
    assert!(run_tool("newfs_exfat", &["-v", "EX_FULL", &attached.partition_nodes[0].1]).unwrap().success);
    if has_ntfs {
        let eng = engine_for(FilesystemKind::Ntfs).unwrap();
        let tgt = FsTarget {
            container_path: img.clone(),
            os_device_node: Some(attached.partition_nodes[1].1.clone()),
            partition_start_lba: s1,
            partition_len_bytes: (e1 - s1 + 1) * ss as u64,
            sector_size: ss,
        };
        eng.format(&tgt, "NTFS_FULL").unwrap();
    }
    detach_image(&attached.whole_disk_node).unwrap();

    let disk = inspect_disk_image(&img, None, None).unwrap();
    let p0_id = disk.partitions[0].id.clone();
    let mut ops = vec![StagedOperation::ExpandVirtualDisk {
        new_total_bytes: 512 * MIB,
    }];
    if has_ntfs {
        ops.push(StagedOperation::Resize {
            partition_id: disk.partitions[1].id.clone(),
            new_size_bytes: 192 * MIB,
        });
    }
    ops.push(StagedOperation::Resize {
        partition_id: p0_id,
        new_size_bytes: 192 * MIB,
    });

    let plan = build_plan(&disk, &ops).unwrap();
    println!("EXPAND + UPSIZE PLAN ({} steps):", plan.steps.len());
    for s in &plan.steps {
        println!("  - {}", s.description());
    }
    let summary = execute_plan(&img, true, &plan, false, |_| {}).unwrap();
    assert!(summary.success && summary.verification_passed);

    let after = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(after.total_bytes, 512 * MIB);
    assert_eq!(after.partitions[0].size_bytes, 192 * MIB);
    if has_ntfs {
        assert_eq!(after.partitions[1].size_bytes, 192 * MIB);
    }

    // Verify GPT validity and that old backup GPT signature at old final sector is zeroed
    let mut dev = FileBlockDevice::open_image(&img, true).unwrap();
    let gpt_after = GptTable::read_from(&mut dev).unwrap();
    gpt_after.validate().unwrap();
    let old_last_sector_off = total_bytes - ss as u64;
    let old_backup_sig = dev.read_vec_at(old_last_sector_off, 8).unwrap();
    assert_eq!(old_backup_sig, vec![0u8; 8], "Old backup GPT header was not zeroed");
    drop(dev);

    // Verify real fsck on exFAT and NTFS
    let attached = attach_raw_image(&img).unwrap();
    let fsck_ex = run_tool("fsck_exfat", &["-n", &attached.partition_nodes[0].1]).unwrap();
    let ntfs_check = if has_ntfs {
        let eng = engine_for(FilesystemKind::Ntfs).unwrap();
        let tgt = FsTarget {
            container_path: img.clone(),
            os_device_node: Some(attached.partition_nodes[1].1.clone()),
            partition_start_lba: after.partitions[1].start_lba,
            partition_len_bytes: after.partitions[1].size_bytes,
            sector_size: ss,
        };
        Some(eng.check(&tgt, false).unwrap())
    } else {
        None
    };
    let _ = detach_image(&attached.whole_disk_node);
    assert!(fsck_ex.success, "Post-expand fsck_exfat failed: {}", fsck_ex.combined());
    if let Some(nc) = ntfs_check {
        assert!(nc.clean, "Post-expand NTFS check failed: {}", nc.details);
    }
    println!("VERIFIED EXPAND VIRTUAL DISK (192->512MiB) + UPSIZE exFAT (192MiB){}", if has_ntfs { " & NTFS (192MiB)" } else { "" });
}

#[cfg(target_os = "macos")]
#[test]
fn protection_blocks_internal_boot_disk_and_efi_isc_partitions() {
    use diskexpert_core::error::DiskExpertError;
    use diskexpert_core::partition::gpt::{APPLE_APFS_ISC, EFI_SYSTEM};
    use diskexpert_core::planner::restore_image_to_partition;
    use diskexpert_core::planner::simulator::simulate_and_plan;
    use diskexpert_core::platform::{assert_device_writable, list_physical_disks};
    use diskexpert_core::types::{DiskKind, ExecutionPlan, PartitionScheme, PlanStep};
    use std::path::Path;

    // 1. Live macOS boot / internal SSD device paths MUST be blocked (strictly read-only checks)
    for dev_path in ["/dev/disk0", "/dev/rdisk0", "/dev/disk0s1"] {
        let res = assert_device_writable(Path::new(dev_path));
        assert!(
            matches!(res, Err(DiskExpertError::BootVolumeProtected(_))),
            "Expected BootVolumeProtected for {}, got {:?}",
            dev_path,
            res
        );
    }

    // 2. list_physical_disks must identify the internal boot disk and lock EVERY partition on it
    let disks = list_physical_disks().unwrap();
    let boot_disk = disks
        .iter()
        .find(|d| d.id == "disk0" || d.is_boot_disk)
        .expect("Expected internal boot disk in list_physical_disks");
    assert!(boot_disk.is_boot_disk, "disk0 must have is_boot_disk == true");
    assert!(boot_disk.is_protected(), "disk0 must have is_protected() == true");
    assert!(!boot_disk.partitions.is_empty());
    for p in &boot_disk.partitions {
        assert!(p.is_protected(), "Partition {} on boot disk must be protected", p.id);
        assert!(!p.can_shrink && !p.can_grow && !p.can_move);
    }

    // 3. GPT virtual image with [EFI | Apple_APFS_ISC | USER_EX (exFAT) | Free space]
    let dir = tempdir().unwrap();
    let img = dir.path().join("protected_parts.img");
    let bak = dir.path().join("dummy.img");
    std::fs::write(&bak, vec![0u8; 4096]).unwrap();

    let total_bytes = 384 * MIB;
    let ss = 512u32;
    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let mut gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let s_efi = align_up_lba(gpt.first_usable_lba, ss);
    let e_efi = s_efi + (40 * MIB / ss as u64) - 1;
    let s_isc = e_efi + 1;
    let e_isc = s_isc + (32 * MIB / ss as u64) - 1;
    let s_usr = e_isc + 1;
    let e_usr = s_usr + (96 * MIB / ss as u64) - 1;
    gpt.add_partition(EFI_SYSTEM, s_efi, e_efi, "EFI").unwrap();
    gpt.add_partition(APPLE_APFS_ISC, s_isc, e_isc, "iSCPreboot").unwrap();
    gpt.add_partition(MICROSOFT_BASIC_DATA, s_usr, e_usr, "USER_EX").unwrap();
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let attached = attach_raw_image(&img).unwrap();
    let efi_fmt = run_tool("newfs_msdos", &["-F", "32", "-c", "1", "-v", "EFI", &attached.partition_nodes[0].1]);
    let usr_fmt = run_tool("newfs_exfat", &["-v", "USER_EX", &attached.partition_nodes[2].1]);
    let _ = detach_image(&attached.whole_disk_node);
    assert!(efi_fmt.unwrap().success);
    assert!(usr_fmt.unwrap().success);

    // Virtual image itself IS writable
    assert!(assert_device_writable(&img).is_ok());

    let disk = inspect_disk_image(&img, None, None).unwrap();
    let efi = &disk.partitions[0];
    let isc = &disk.partitions[1];
    let usr = &disk.partitions[2];

    // Even though EFI is formatted FAT32, type GUID forces FilesystemKind::Efi + protected
    assert_eq!(efi.filesystem, FilesystemKind::Efi);
    assert!(efi.is_system_reserved && efi.protection_reason.is_some());
    assert!(!efi.can_shrink && !efi.can_grow && !efi.can_move);

    assert!(isc.is_system_reserved && isc.protection_reason.is_some());
    assert!(!isc.can_shrink && !isc.can_grow && !isc.can_move);

    assert!(!usr.is_protected() && usr.can_grow);

    // 4. Simulator rejects ALL mutating operations on EFI and Apple_APFS_ISC
    for target in [efi, isc] {
        for op in [
            StagedOperation::Resize {
                partition_id: target.id.clone(),
                new_size_bytes: 64 * MIB,
            },
            StagedOperation::Move {
                partition_id: target.id.clone(),
                new_start_lba: target.start_lba,
            },
            StagedOperation::Delete {
                partition_id: target.id.clone(),
            },
            StagedOperation::Format {
                partition_id: target.id.clone(),
                filesystem: FilesystemKind::ExFat,
                label: "NOPE".to_string(),
            },
            StagedOperation::Rename {
                partition_id: target.id.clone(),
                new_label: "NOPE".to_string(),
            },
            StagedOperation::Split {
                partition_id: target.id.clone(),
                new_size_bytes: 16 * MIB,
                new_filesystem: FilesystemKind::ExFat,
                new_label: "NOPE".to_string(),
            },
        ] {
            let sim = simulate_and_plan(&disk, &[op]);
            assert!(!sim.errors.is_empty(), "Expected rejection on protected partition {}", target.name);
        }
    }

    // 5. Simulator rejects ALL mutating operations on simulated Internal SSD & Boot Disk
    for (kind, is_boot) in [(DiskKind::Internal, false), (DiskKind::External, true)] {
        let mut fake = disk.clone();
        fake.kind = kind;
        fake.is_boot_disk = is_boot;
        for op in [
            StagedOperation::Create {
                start_lba: e_usr + 1,
                size_bytes: 64 * MIB,
                filesystem: FilesystemKind::ExFat,
                label: "BAD".to_string(),
            },
            StagedOperation::EraseDisk {
                scheme: PartitionScheme::Gpt,
                filesystem: None,
                label: String::new(),
                zero_headers: false,
            },
            StagedOperation::Resize {
                partition_id: usr.id.clone(),
                new_size_bytes: 128 * MIB,
            },
            StagedOperation::Rename {
                partition_id: usr.id.clone(),
                new_label: "BAD".to_string(),
            },
            StagedOperation::Delete {
                partition_id: usr.id.clone(),
            },
        ] {
            let sim = simulate_and_plan(&fake, &[op]);
            assert!(!sim.errors.is_empty(), "Expected rejection on kind={:?} is_boot={}", kind, is_boot);
        }
    }

    // 6. execute_plan rejects hand-crafted ExecutionPlans targeting EFI or Apple_APFS_ISC
    for (target, step) in [
        (
            efi,
            PlanStep::DeletePartition {
                partition_id: efi.id.clone(),
                label: "EFI".to_string(),
            },
        ),
        (
            efi,
            PlanStep::FormatPartition {
                partition_id: efi.id.clone(),
                filesystem: FilesystemKind::ExFat,
                label: "BAD".to_string(),
                start_lba: Some(efi.start_lba),
            },
        ),
        (
            isc,
            PlanStep::RenamePartition {
                partition_id: isc.id.clone(),
                filesystem: FilesystemKind::Apfs,
                new_label: "BAD".to_string(),
            },
        ),
    ] {
        let crafted = ExecutionPlan {
            plan_id: "crafted".to_string(),
            target_disk: img.to_string_lossy().to_string(),
            operations: vec![],
            steps: vec![step],
            estimated_bytes_moved: 0,
            estimated_seconds: 1,
            requires_elevation: false,
            warnings: vec![],
            destructive: true,
        };
        let res = execute_plan(&img, true, &crafted, false, |_| {});
        assert!(
            matches!(res, Err(DiskExpertError::BootVolumeProtected(_))),
            "Expected BootVolumeProtected for crafted plan on {}, got {:?}",
            target.name,
            res
        );
    }

    // 7. restore_image_to_partition rejects overwriting EFI
    let restore_res = restore_image_to_partition(&img, true, efi.start_lba, efi.size_bytes, ss, &bak, |_, _| {});
    assert!(matches!(restore_res, Err(DiskExpertError::BootVolumeProtected(_))));

    // 8. User exFAT partition on the SAME virtual disk image still upsizes cleanly!
    let plan = build_plan(
        &disk,
        &[StagedOperation::Resize {
            partition_id: usr.id.clone(),
            new_size_bytes: 160 * MIB,
        }],
    )
    .unwrap();
    let summary = execute_plan(&img, true, &plan, false, |_| {}).unwrap();
    assert!(summary.success && summary.verification_passed);
    let after = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(after.partitions[2].size_bytes, 160 * MIB);
    println!("VERIFIED DEFENSE-IN-DEPTH PROTECTION: boot disk, internal SSD, EFI, Apple_APFS_ISC locked; user exFAT grew cleanly!");
}

#[test]
fn drag_divider_left_with_unaligned_left_partition_plan() {
    use diskexpert_core::planner::simulator::simulate_and_plan;
    use diskexpert_core::types::{DiskInfo, DiskKind, PartitionInfo, PartitionScheme, PlanStep};

    let ss = 512u32;
    let left_start = 914_273_128u64; // non-1MiB-aligned like real disk7s3!
    let left_end = 968_799_079u64;
    let right_start = 968_800_256u64;
    let right_end = 976_773_119u64;
    let disk = DiskInfo {
        id: "sim".into(),
        name: "Sim".into(),
        device_path: "/dev/disk99".into(),
        image_path: Some("/tmp/sim.img".into()),
        kind: DiskKind::VirtualImage,
        scheme: PartitionScheme::Gpt,
        sector_size: ss,
        total_bytes: 500_107_862_016,
        total_sectors: 976_773_168,
        first_usable_lba: 34,
        last_usable_lba: 976_773_134,
        disk_guid: None,
        is_boot_disk: false,
        is_read_only: false,
        is_mounted: false,
        partitions: vec![
            PartitionInfo {
                id: "left".into(),
                index: 0,
                name: "bootstuff".into(),
                label: Some("bootstuff".into()),
                uuid: "L".into(),
                type_guid: None,
                start_lba: left_start,
                end_lba: left_end,
                size_bytes: (left_end - left_start + 1) * ss as u64,
                used_bytes: Some(67 * MIB),
                free_bytes: Some(25 * 1024 * MIB),
                filesystem: FilesystemKind::Apfs,
                device_node: None,
                mount_point: None,
                is_boot_volume: false,
                is_system_reserved: false,
                is_dirty: false,
                can_shrink: true,
                can_grow: true,
                can_move: false,
                min_size_bytes: None,
                protection_reason: None,
            },
            PartitionInfo {
                id: "right".into(),
                index: 1,
                name: "DXTEST".into(),
                label: Some("DXTEST".into()),
                uuid: "R".into(),
                type_guid: None,
                start_lba: right_start,
                end_lba: right_end,
                size_bytes: (right_end - right_start + 1) * ss as u64,
                used_bytes: Some(20 * MIB),
                free_bytes: Some(3800 * MIB),
                filesystem: FilesystemKind::ExFat,
                device_node: None,
                mount_point: None,
                is_boot_volume: false,
                is_system_reserved: false,
                is_dirty: false,
                can_shrink: true,
                can_grow: true,
                can_move: true,
                min_size_bytes: None,
                protection_reason: None,
            },
        ],
        free_regions: vec![],
        lab_id: None,
        protection_reason: None,
    };

    let new_div = right_start - (2048 * MIB / ss as u64); // shift divider left by 2 GiB
    let sim = simulate_and_plan(
        &disk,
        &[StagedOperation::DragDivider {
            left_partition_id: "left".into(),
            right_partition_id: "right".into(),
            new_divider_lba: new_div,
        }],
    );
    assert!(sim.errors.is_empty(), "Unexpected errors: {:?}", sim.errors);
    let apfs_step = sim.plan.steps.iter().find_map(|s| match s {
        PlanStep::AppleResize { target_bytes, .. } => Some(*target_bytes),
        _ => None,
    }).expect("Expected AppleResize step");
    let left_new_end_excl = left_start + apfs_step / ss as u64;
    assert!(
        left_new_end_excl < new_div,
        "APFS left partition end {} must stay strictly below aligned divider {}",
        left_new_end_excl,
        new_div
    );
    assert!(sim.disk.partitions[1].size_bytes > disk.partitions[1].size_bytes);
}

#[cfg(target_os = "macos")]
#[test]
fn create_apfs_partition_and_reformat_transitions() {
    let dir = tempdir().unwrap();
    let img = dir.path().join("apfs_create_reformat.img");
    let total_bytes = 300 * MIB;
    let ss = 512u32;

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let start_lba = align_up_lba(gpt.first_usable_lba, ss);
    gpt.write_to(&mut dev).unwrap();
    // Simulate stale APFS superblock magic left behind by a previously deleted partition
    dev.write_all_at(start_lba * ss as u64 + 32, b"NXSB").unwrap();
    dev.flush().unwrap();
    drop(dev);

    // Helper: verify on-disk GPT type GUID flipped to APPLE_APFS, attach image, run fsck + apfs check, detach unconditionally
    let verify_apfs_slice = |expected_label: &str| {
        {
            let mut rdev = FileBlockDevice::open_image(&img, true).unwrap();
            let g = GptTable::read_from(&mut rdev).unwrap();
            assert_eq!(
                g.entries[0].type_guid,
                diskexpert_core::partition::gpt::APPLE_APFS,
                "Expected GPT type_guid to be APPLE_APFS for '{}'",
                expected_label
            );
        }
        let attached = attach_raw_image(&img).unwrap();
        let slice_node = attached
            .partition_nodes
            .first()
            .map(|(_, n)| n.clone())
            .expect("Expected physical partition slice from attach_raw_image");
        let fsck = run_tool("fsck_apfs", &["-n", "-q", &slice_node]);
        let apfs_list = run_tool("diskutil", &["apfs", "list"]);
        let _ = detach_image(&attached.whole_disk_node);

        let fsck = fsck.unwrap();
        assert!(
            fsck.success,
            "fsck_apfs failed for '{}' on {}: {}",
            expected_label,
            slice_node,
            fsck.combined()
        );
        let apfs_list = apfs_list.unwrap();
        assert!(
            fsck.combined().contains(expected_label) || apfs_list.stdout.contains(expected_label),
            "Expected APFS volume '{}' in fsck_apfs or `diskutil apfs list`:\n{}\n{}",
            expected_label,
            fsck.combined(),
            apfs_list.stdout
        );
    };

    // 1. Create APFS partition 'Bootstuff' over stale NXSB bytes
    let disk = inspect_disk_image(&img, None, None).unwrap();
    let create_plan = build_plan(
        &disk,
        &[StagedOperation::Create {
            start_lba,
            size_bytes: 200 * MIB,
            filesystem: FilesystemKind::Apfs,
            label: "Bootstuff".to_string(),
        }],
    )
    .unwrap();
    let s1 = execute_plan(&img, true, &create_plan, false, |_| {}).unwrap();
    assert!(s1.success && s1.verification_passed);
    verify_apfs_slice("Bootstuff");

    // 2. Reformat APFS -> APFS ('Bootstuff2')
    let d1 = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(d1.partitions.len(), 1);
    assert_eq!(d1.partitions[0].filesystem, FilesystemKind::Apfs);
    let pid = d1.partitions[0].id.clone();
    let fmt_apfs2 = build_plan(
        &d1,
        &[StagedOperation::Format {
            partition_id: pid.clone(),
            filesystem: FilesystemKind::Apfs,
            label: "Bootstuff2".to_string(),
        }],
    )
    .unwrap();
    let s2 = execute_plan(&img, true, &fmt_apfs2, false, |_| {}).unwrap();
    assert!(s2.success && s2.verification_passed);
    verify_apfs_slice("Bootstuff2");

    // 3. Cross-FS reformat APFS -> exFAT ('SWITCHEX'), verify GPT type GUID and fsck_exfat
    let d2 = inspect_disk_image(&img, None, None).unwrap();
    let fmt_exfat = build_plan(
        &d2,
        &[StagedOperation::Format {
            partition_id: d2.partitions[0].id.clone(),
            filesystem: FilesystemKind::ExFat,
            label: "SWITCHEX".to_string(),
        }],
    )
    .unwrap();
    let s3 = execute_plan(&img, true, &fmt_exfat, false, |_| {}).unwrap();
    assert!(s3.success && s3.verification_passed);
    {
        let mut rdev = FileBlockDevice::open_image(&img, true).unwrap();
        let g = GptTable::read_from(&mut rdev).unwrap();
        assert_eq!(g.entries[0].type_guid, MICROSOFT_BASIC_DATA);
        assert_eq!(g.entries[0].name, "SWITCHEX");
    }
    let attached = attach_raw_image(&img).unwrap();
    let ex_node = attached.partition_nodes[0].1.clone();
    let fsck_ex = run_tool("fsck_exfat", &["-n", &ex_node]);
    let _ = detach_image(&attached.whole_disk_node);
    let fsck_ex = fsck_ex.unwrap();
    assert!(fsck_ex.success, "fsck_exfat failed: {}", fsck_ex.combined());

    // 4. Cross-FS reformat exFAT -> APFS ('Bootstuff3')
    let d3 = inspect_disk_image(&img, None, None).unwrap();
    assert_eq!(d3.partitions[0].filesystem, FilesystemKind::ExFat);
    let fmt_apfs3 = build_plan(
        &d3,
        &[StagedOperation::Format {
            partition_id: d3.partitions[0].id.clone(),
            filesystem: FilesystemKind::Apfs,
            label: "Bootstuff3".to_string(),
        }],
    )
    .unwrap();
    let s4 = execute_plan(&img, true, &fmt_apfs3, false, |_| {}).unwrap();
    assert!(s4.success && s4.verification_passed);
    verify_apfs_slice("Bootstuff3");
    println!("VERIFIED APFS CREATE OVER STALE NXSB + APFS->APFS->EXFAT->APFS REFORMAT TRANSITIONS!");
}

#[cfg(target_os = "macos")]
#[test]
fn apfs_add_and_delete_space_sharing_volumes() {
    use diskexpert_core::error::DiskExpertError;
    use diskexpert_core::platform::{
        add_apfs_volume, delete_apfs_volume, list_apfs_container_volumes,
    };

    // 1. Live macOS internal/boot APFS container MUST be blocked
    let add_boot = add_apfs_volume("/dev/disk0s2", "ShouldFail", false, None, None);
    assert!(
        matches!(add_boot, Err(DiskExpertError::BootVolumeProtected(_))),
        "Expected BootVolumeProtected on add_apfs_volume, got {:?}",
        add_boot
    );
    let del_boot = delete_apfs_volume("/dev/disk0s2", "disk3s1");
    assert!(
        matches!(del_boot, Err(DiskExpertError::BootVolumeProtected(_))),
        "Expected BootVolumeProtected on delete_apfs_volume, got {:?}",
        del_boot
    );

    // 2. Create a 1280 MiB GPT `.img` with a 1024 MiB APFS container ("PrimaryVol")
    // (macOS APFS caps volume count by container size: ~512 MiB per volume)
    let dir = tempdir().unwrap();
    let img = dir.path().join("apfs_volumes.img");
    let total_bytes = 1280 * MIB;
    let ss = 512u32;

    let mut dev = FileBlockDevice::create_image(&img, total_bytes, ss).unwrap();
    let gpt = GptTable::create_new(total_bytes, ss).unwrap();
    let start_lba = align_up_lba(gpt.first_usable_lba, ss);
    gpt.write_to(&mut dev).unwrap();
    drop(dev);

    let disk = inspect_disk_image(&img, None, None).unwrap();
    let plan = build_plan(
        &disk,
        &[StagedOperation::Create {
            start_lba,
            size_bytes: 1024 * MIB,
            filesystem: FilesystemKind::Apfs,
            label: "PrimaryVol".to_string(),
        }],
    )
    .unwrap();
    let summary = execute_plan(&img, true, &plan, false, |_| {}).unwrap();
    assert!(summary.success && summary.verification_passed);

    // 3. Attach image, test list/last-volume guard/add/delete, detach unconditionally
    let attached = attach_raw_image(&img).unwrap();
    let slice = attached.partition_nodes[0].1.clone();
    let test_res = (|| -> Result<(), String> {
        let initial = list_apfs_container_volumes(&slice).map_err(|e| e.to_string())?;
        if initial.volumes.len() != 1 || initial.volumes[0].name != "PrimaryVol" {
            return Err(format!("Expected 1 volume 'PrimaryVol', got {:?}", initial.volumes));
        }

        // Deleting the last volume must be rejected
        if delete_apfs_volume(&slice, &initial.volumes[0].device_id).is_ok() {
            return Err("Expected deleting last APFS volume to fail".to_string());
        }

        // Add second space-sharing volume
        let added =
            add_apfs_volume(&slice, "SharedVol2", false, None, None).map_err(|e| e.to_string())?;
        if added.name != "SharedVol2" {
            return Err(format!("Expected added volume 'SharedVol2', got {:?}", added));
        }
        let after_add = list_apfs_container_volumes(&slice).map_err(|e| e.to_string())?;
        if after_add.volumes.len() != 2 {
            return Err(format!("Expected 2 volumes after add, got {:?}", after_add.volumes));
        }

        // Delete the newly added volume
        delete_apfs_volume(&slice, &added.device_id).map_err(|e| e.to_string())?;
        let after_del = list_apfs_container_volumes(&slice).map_err(|e| e.to_string())?;
        if after_del.volumes.len() != 1 || after_del.volumes[0].name != "PrimaryVol" {
            return Err(format!("Expected 1 volume 'PrimaryVol' after delete, got {:?}", after_del.volumes));
        }
        Ok(())
    })();
    let _ = detach_image(&attached.whole_disk_node);
    test_res.unwrap();
    println!("VERIFIED APFS SPACE-SHARING VOLUMES: list, last-volume guard, add, delete, boot-disk protection!");
}
