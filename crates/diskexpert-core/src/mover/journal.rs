use crate::error::Result;
use crate::types::{JournalState, MoveJournal};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn default_journal_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".diskexpert")
        .join("journals")
}

pub fn journal_json_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{}.json", id))
}

pub fn inflight_shadow_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{}.inflight.bin", id))
}

/// Atomically persist the WAL journal outside the target disk (`.tmp` + `sync_all` + `rename`).
pub fn write_journal(dir: &Path, journal: &MoveJournal) -> Result<()> {
    fs::create_dir_all(dir)?;
    let path = journal_json_path(dir, &journal.id);
    let tmp = dir.join(format!("{}.json.tmp", journal.id));
    let data = serde_json::to_vec_pretty(journal)?;
    {
        let mut f = File::create(&tmp)?;
        f.write_all(&data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn read_journal(dir: &Path, id: &str) -> Result<MoveJournal> {
    let path = journal_json_path(dir, id);
    let data = fs::read(&path)?;
    Ok(serde_json::from_slice(&data)?)
}

pub fn write_inflight_shadow(dir: &Path, id: &str, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(dir)?;
    let path = inflight_shadow_path(dir, id);
    let tmp = dir.join(format!("{}.inflight.bin.tmp", id));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, &path)?;
    Ok(())
}

pub fn read_inflight_shadow(dir: &Path, id: &str) -> Result<Option<Vec<u8>>> {
    let path = inflight_shadow_path(dir, id);
    if !path.is_file() {
        return Ok(None);
    }
    Ok(Some(fs::read(&path)?))
}

pub fn clear_inflight_shadow(dir: &Path, id: &str) -> Result<()> {
    let path = inflight_shadow_path(dir, id);
    if path.is_file() {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

pub fn delete_journal(dir: &Path, id: &str) -> Result<()> {
    let _ = clear_inflight_shadow(dir, id);
    let path = journal_json_path(dir, id);
    if path.is_file() {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

pub fn list_incomplete_journals(dir: &Path) -> Result<Vec<MoveJournal>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("json") {
            if let Ok(bytes) = fs::read(&p) {
                if let Ok(j) = serde_json::from_slice::<MoveJournal>(&bytes) {
                    if !matches!(j.state, JournalState::Completed | JournalState::Aborted) {
                        out.push(j);
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(out)
}
