use diskexpert_core::block::{BlockDevice, FileBlockDevice};
use diskexpert_core::fs::NoopProgress;
use diskexpert_core::lab::{deterministic_bytes, sha256_bytes};
use diskexpert_core::mover::journal::list_incomplete_journals;
use diskexpert_core::mover::{mark_journal_state, move_partition_data, resume_move_data, MoveSpec};
use diskexpert_core::types::{FilesystemKind, JournalState};
use diskexpert_core::DiskExpertError;
use tempfile::tempdir;

#[test]
fn overlapping_right_shift_crash_and_wal_resume() {
    run_crash_resume_case(10, 14, 10);
}

#[test]
fn overlapping_left_shift_crash_and_wal_resume() {
    run_crash_resume_case(14, 10, 10);
}

fn run_crash_resume_case(old_start_mib: u64, new_start_mib: u64, len_mib: u64) {
    let dir = tempdir().unwrap();
    let img = dir.path().join("wal_test.img");
    let jdir = dir.path().join("journals");
    let mib = 1024 * 1024u64;
    let ss = 512u32;

    let mut dev = FileBlockDevice::create_image(&img, 32 * mib, ss).unwrap();
    let payload = deterministic_bytes((len_mib * mib) as usize, 0x33);
    let expected_hash = sha256_bytes(&payload);
    dev.write_all_at(old_start_mib * mib, &payload).unwrap();
    dev.flush().unwrap();

    // Abort after ~45% of 1 MiB chunks (deliberately corrupts half of in-flight chunk!)
    let spec = MoveSpec {
        target_path: img.to_string_lossy().to_string(),
        disk_guid: None,
        partition_index: 0,
        partition_guid: None,
        filesystem: FilesystemKind::ExFat,
        old_start_lba: (old_start_mib * mib) / ss as u64,
        new_start_lba: (new_start_mib * mib) / ss as u64,
        len_bytes: len_mib * mib,
        chunk_size: mib,
    };
    let err = move_partition_data(&mut dev, &jdir, &spec, Some(4), &mut NoopProgress).unwrap_err();
    let DiskExpertError::JournalRecoveryRequired { journal_id } = err else {
        panic!("Expected JournalRecoveryRequired, got {:?}", err);
    };
    drop(dev);

    // Reload from disk like after process restart / power loss
    let incomplete = list_incomplete_journals(&jdir).unwrap();
    assert_eq!(incomplete.len(), 1);
    assert_eq!(incomplete[0].id, journal_id);
    assert_eq!(incomplete[0].completed_chunks, 4);

    let mut dev = FileBlockDevice::open_image(&img, false).unwrap();
    let resumed = resume_move_data(&mut dev, &jdir, &journal_id, &mut NoopProgress).unwrap();
    assert_eq!(resumed.state, JournalState::DataMoved);
    assert_eq!(resumed.completed_chunks, len_mib);
    mark_journal_state(&jdir, &journal_id, JournalState::Completed).unwrap();
    assert!(list_incomplete_journals(&jdir).unwrap().is_empty());

    let actual = dev.read_vec_at(new_start_mib * mib, (len_mib * mib) as usize).unwrap();
    assert_eq!(
        sha256_bytes(&actual),
        expected_hash,
        "WAL recovery produced mismatched bytes for {} -> {} MiB",
        old_start_mib,
        new_start_mib
    );
}
