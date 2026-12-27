pub mod journal;

use crate::block::BlockDevice;
use crate::error::{DiskExpertError, Result};
use crate::fs::ProgressSink;
use crate::mover::journal::{
    clear_inflight_shadow, delete_journal, read_inflight_shadow, read_journal,
    write_inflight_shadow, write_journal,
};
use crate::types::{FilesystemKind, JournalState, MoveDirection, MoveJournal};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use chrono::Utc;
use std::path::Path;
use uuid::Uuid;

pub const DEFAULT_MOVE_CHUNK_BYTES: u64 = 8 * 1024 * 1024; // 8 MiB

#[derive(Debug, Clone)]
pub struct MoveSpec {
    pub target_path: String,
    pub disk_guid: Option<String>,
    pub partition_index: usize,
    pub partition_guid: Option<String>,
    pub filesystem: FilesystemKind,
    pub old_start_lba: u64,
    pub new_start_lba: u64,
    pub len_bytes: u64,
    pub chunk_size: u64,
}

/// Computes `(src_offset, dst_offset, len)` for logical chunk step `step` (0..total_chunks).
/// - Moving RIGHT: strictly back-to-front (highest byte range first).
/// - Moving LEFT: strictly front-to-back (lowest byte range first).
fn chunk_range(journal: &MoveJournal, step: u64) -> (u64, u64, u64) {
    let ss = journal.sector_size as u64;
    let src_base = journal.old_start_lba * ss;
    let dst_base = journal.new_start_lba * ss;
    let cs = journal.chunk_size;
    let total = journal.total_chunks;

    match journal.direction {
        MoveDirection::Right => {
            let rev_idx = total - 1 - step;
            let rel = rev_idx * cs;
            let len = cs.min(journal.len_bytes - rel);
            (src_base + rel, dst_base + rel, len)
        }
        MoveDirection::Left => {
            let rel = step * cs;
            let len = cs.min(journal.len_bytes - rel);
            (src_base + rel, dst_base + rel, len)
        }
    }
}

/// Overlap-safe, crash-recoverable partition data mover using an out-of-band WAL journal.
/// `abort_after_chunks` is exposed strictly for deterministic crash-recovery tests.
pub fn move_partition_data(
    dev: &mut dyn BlockDevice,
    journal_dir: &Path,
    spec: &MoveSpec,
    abort_after_chunks: Option<usize>,
    progress: &mut dyn ProgressSink,
) -> Result<MoveJournal> {
    if spec.old_start_lba == spec.new_start_lba {
        return Err(DiskExpertError::InvalidOperation(
            "Source and destination start LBAs are identical".into(),
        ));
    }
    let ss = dev.sector_size();
    let chunk_size = spec.chunk_size.max(ss as u64);
    let total_chunks = spec.len_bytes.div_ceil(chunk_size);
    let direction = if spec.new_start_lba > spec.old_start_lba {
        MoveDirection::Right
    } else {
        MoveDirection::Left
    };

    // Snapshot original boot sector + primary GPT (if large enough) into the out-of-band journal
    let boot_sec = dev.read_vec_at(spec.old_start_lba * ss as u64, ss as usize)?;
    let gpt_backup = if dev.total_bytes() >= 34 * ss as u64 {
        Some(B64.encode(dev.read_vec_at(0, 34 * ss as usize)?))
    } else {
        None
    };

    let now = Utc::now().to_rfc3339();
    let mut journal = MoveJournal {
        id: Uuid::new_v4().to_string(),
        created_at: now.clone(),
        updated_at: now,
        target_path: spec.target_path.clone(),
        disk_guid: spec.disk_guid.clone(),
        partition_index: spec.partition_index,
        partition_guid: spec.partition_guid.clone(),
        filesystem: spec.filesystem,
        sector_size: ss,
        old_start_lba: spec.old_start_lba,
        new_start_lba: spec.new_start_lba,
        len_bytes: spec.len_bytes,
        chunk_size,
        total_chunks,
        completed_chunks: 0,
        direction,
        state: JournalState::InProgress,
        inflight_chunk_index: None,
        inflight_src_offset: None,
        inflight_dst_offset: None,
        inflight_len: None,
        backup_boot_sector_b64: B64.encode(&boot_sec),
        backup_primary_gpt_b64: gpt_backup,
    };
    write_journal(journal_dir, &journal)?;

    run_move_loop(dev, journal_dir, &mut journal, abort_after_chunks, progress)?;
    Ok(journal)
}

/// Resume an interrupted WAL-journaled partition move from its last durable checkpoint.
pub fn resume_move_data(
    dev: &mut dyn BlockDevice,
    journal_dir: &Path,
    journal_id: &str,
    progress: &mut dyn ProgressSink,
) -> Result<MoveJournal> {
    let mut journal = read_journal(journal_dir, journal_id)?;
    if journal.state == JournalState::Completed {
        return Ok(journal);
    }

    // If a chunk was mid-flight when power/process failed, replay its shadow buffer FIRST!
    if let (Some(step), Some(dst_off), Some(expected_len)) = (
        journal.inflight_chunk_index,
        journal.inflight_dst_offset,
        journal.inflight_len,
    ) {
        if let Some(shadow) = read_inflight_shadow(journal_dir, &journal.id)? {
            if shadow.len() as u64 == expected_len {
                progress.on_progress(
                    (step as f64 / journal.total_chunks.max(1) as f64) * 100.0,
                    "Replaying WAL shadow chunk",
                    &format!("Restoring interrupted chunk {} ({} bytes)", step, expected_len),
                );
                dev.write_all_at(dst_off, &shadow)?;
                dev.flush()?;
                journal.completed_chunks = journal.completed_chunks.max(step + 1);
            }
        }
        journal.inflight_chunk_index = None;
        journal.inflight_src_offset = None;
        journal.inflight_dst_offset = None;
        journal.inflight_len = None;
        journal.updated_at = Utc::now().to_rfc3339();
        clear_inflight_shadow(journal_dir, &journal.id)?;
        write_journal(journal_dir, &journal)?;
    }

    run_move_loop(dev, journal_dir, &mut journal, None, progress)?;
    Ok(journal)
}

fn run_move_loop(
    dev: &mut dyn BlockDevice,
    journal_dir: &Path,
    journal: &mut MoveJournal,
    abort_after_chunks: Option<usize>,
    progress: &mut dyn ProgressSink,
) -> Result<()> {
    let mut buf = vec![0u8; journal.chunk_size as usize];
    let start_step = journal.completed_chunks;
    let mut executed_this_call = 0usize;

    for step in start_step..journal.total_chunks {
        let (src_off, dst_off, len) = chunk_range(journal, step);
        let chunk_slice = &mut buf[..len as usize];
        dev.read_exact_at(src_off, chunk_slice)?;

        // Write out-of-band shadow copy of this chunk BEFORE touching destination!
        journal.inflight_chunk_index = Some(step);
        journal.inflight_src_offset = Some(src_off);
        journal.inflight_dst_offset = Some(dst_off);
        journal.inflight_len = Some(len);
        journal.updated_at = Utc::now().to_rfc3339();
        write_inflight_shadow(journal_dir, &journal.id, chunk_slice)?;
        write_journal(journal_dir, journal)?;

        // Simulated crash point right before finishing / committing this chunk (for recovery testing)
        if let Some(limit) = abort_after_chunks {
            if executed_this_call >= limit {
                // Deliberately write partial garbage into dst to prove replay heals it!
                let half = (len as usize) / 2;
                if half > 0 {
                    let corrupted = vec![0xDEu8; half];
                    dev.write_all_at(dst_off, &corrupted)?;
                    dev.flush()?;
                }
                return Err(DiskExpertError::JournalRecoveryRequired {
                    journal_id: journal.id.clone(),
                });
            }
        }

        dev.write_all_at(dst_off, chunk_slice)?;
        dev.flush()?;

        journal.completed_chunks = step + 1;
        journal.inflight_chunk_index = None;
        journal.inflight_src_offset = None;
        journal.inflight_dst_offset = None;
        journal.inflight_len = None;
        journal.updated_at = Utc::now().to_rfc3339();
        write_journal(journal_dir, journal)?;
        clear_inflight_shadow(journal_dir, &journal.id)?;

        executed_this_call += 1;
        let pct = ((step + 1) as f64 / journal.total_chunks.max(1) as f64) * 100.0;
        progress.on_progress(
            pct,
            "Moving partition data",
            &format!(
                "Chunk {}/{} ({:?})",
                step + 1,
                journal.total_chunks,
                journal.direction
            ),
        );
    }

    journal.state = JournalState::DataMoved;
    journal.updated_at = Utc::now().to_rfc3339();
    write_journal(journal_dir, journal)?;
    Ok(())
}

pub fn mark_journal_state(
    journal_dir: &Path,
    journal_id: &str,
    state: JournalState,
) -> Result<()> {
    let mut j = read_journal(journal_dir, journal_id)?;
    j.state = state;
    j.updated_at = Utc::now().to_rfc3339();
    write_journal(journal_dir, &j)?;
    if state == JournalState::Completed {
        let _ = delete_journal(journal_dir, journal_id);
    }
    Ok(())
}
