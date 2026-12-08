//! Conflict review (UI-019).
//!
//! When both sides changed a file, the newer version stays in the mirrored folder
//! and the older one is saved to the recovery folder. Each such conflict is kept
//! here until the user decides: keep the newer one (the older copy is deleted),
//! keep the older one (it replaces the newer one everywhere), or keep both (the
//! older copy goes next to the file under a new name and syncs too).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use gds_core::clock;
use gds_core::config::{random_id, PairConfig};
use gds_core::engine::{Action, Event};
use gds_core::fsutil::write_private_atomic;
use gds_core::names::PART_SUFFIX;
use gds_core::recovery::move_file;
use serde::{Deserialize, Serialize};

/// Most conflicts remembered (the oldest are dropped first).
const MAX_CONFLICTS: usize = 5000;

/// One conflict waiting for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictRecord {
    /// Stable ID for the UI.
    pub id: String,
    /// When it happened (Unix ms).
    pub time_ms: i64,
    /// Pair ID.
    pub pair_id: String,
    /// Pair (Drive folder) name.
    pub pair: String,
    /// Path inside the mirrored folder.
    pub path: String,
    /// Device whose (newer) version was kept.
    #[serde(default)]
    pub kept_from: Option<String>,
    /// Device whose (older) version was saved.
    pub other_from: String,
    /// The saved older version, in the recovery folder.
    pub other_copy: PathBuf,
}

impl ConflictRecord {
    /// The record for a conflict event from the engine, if it is one.
    #[must_use]
    pub fn from_event(e: &Event) -> Option<Self> {
        let c = e.conflict.as_ref()?;
        (e.action == Action::Conflict).then(|| Self {
            id: random_id(8),
            time_ms: e.time_ms,
            pair_id: c.pair_id.clone(),
            pair: e.pair.clone(),
            path: e.path.clone(),
            kept_from: e.device.clone(),
            other_from: c.other_from.clone(),
            other_copy: c.other_copy.clone(),
        })
    }
}

/// What to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// Keep the newer version (already in place); delete the saved older copy.
    KeepNewer,
    /// Put the older version back in place of the newer one; it then syncs everywhere.
    KeepOlder,
    /// Keep both: the older copy moves next to the file under a new name.
    KeepBoth,
}

/// Open conflicts, saved in `conflicts.json`.
pub struct ConflictStore {
    path: PathBuf,
    items: Mutex<Vec<ConflictRecord>>,
}

impl ConflictStore {
    /// Loads the store. The first time (no file yet) it is filled from the activity
    /// log, so conflicts from before this feature can be reviewed too.
    #[must_use]
    pub fn open(data_dir: &Path, pairs: &[PairConfig]) -> Self {
        let path = data_dir.join("conflicts.json");
        let items = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => {
                let mut text = String::new();
                for name in ["activity.log.1", "activity.log"] {
                    if let Ok(t) = fs::read_to_string(data_dir.join(name)) {
                        text.push_str(&t);
                        text.push('\n');
                    }
                }
                backfill(text.lines(), pairs)
            }
        };
        let store = Self {
            path,
            items: Mutex::new(items),
        };
        store.save();
        store
    }

    /// Adds a conflict (a newer one for the same saved copy replaces the old one).
    pub fn add(&self, r: ConflictRecord) {
        if let Ok(mut g) = self.items.lock() {
            g.retain(|x| x.other_copy != r.other_copy);
            g.push(r);
            let over = g.len().saturating_sub(MAX_CONFLICTS);
            g.drain(..over);
        }
        self.save();
    }

    /// Open conflicts, newest first. Ones whose saved copy is gone (cleaned up by
    /// the retention setting, or removed by hand) are dropped.
    #[must_use]
    pub fn list(&self) -> Vec<ConflictRecord> {
        let mut changed = false;
        let out = self
            .items
            .lock()
            .map(|mut g| {
                let before = g.len();
                g.retain(|r| r.other_copy.is_file());
                changed = g.len() != before;
                g.iter().rev().cloned().collect()
            })
            .unwrap_or_default();
        if changed {
            self.save();
        }
        out
    }

    /// One conflict.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<ConflictRecord> {
        self.items.lock().ok()?.iter().find(|r| r.id == id).cloned()
    }

    /// Forgets a conflict (after it was resolved).
    pub fn remove(&self, id: &str) {
        if let Ok(mut g) = self.items.lock() {
            g.retain(|r| r.id != id);
        }
        self.save();
    }

    fn save(&self) {
        let Ok(g) = self.items.lock() else { return };
        if let Ok(bytes) = serde_json::to_vec(&*g) {
            let _ = write_private_atomic(&self.path, &bytes);
        }
    }
}

/// Rebuilds conflict records from activity-log lines: a conflict event follows the
/// "saved to …" recovery event for the same file.
pub fn backfill<'a>(lines: impl Iterator<Item = &'a str>, pairs: &[PairConfig]) -> Vec<ConflictRecord> {
    let mut saved: HashMap<(String, String), (PathBuf, String)> = HashMap::new();
    let mut out: Vec<ConflictRecord> = Vec::new();
    for line in lines {
        let Ok(e) = serde_json::from_str::<Event>(line) else {
            continue;
        };
        let key = (e.pair.clone(), e.path.clone());
        match e.action {
            Action::Recover => {
                if let Some(p) = e
                    .detail
                    .as_deref()
                    .and_then(|d| d.rsplit_once("saved to "))
                    .map(|x| x.1)
                {
                    saved.insert(
                        key,
                        (PathBuf::from(p.trim()), e.device.clone().unwrap_or_default()),
                    );
                }
            }
            Action::Conflict => {
                if let Some(r) = ConflictRecord::from_event(&e) {
                    out.push(r);
                    continue;
                }
                let Some((copy, from)) = saved.remove(&key) else {
                    continue;
                };
                let Some(pair) = pairs.iter().find(|p| p.remote_name == e.pair) else {
                    continue;
                };
                if !copy.is_file() {
                    continue;
                }
                out.push(ConflictRecord {
                    id: random_id(8),
                    time_ms: e.time_ms,
                    pair_id: pair.id.clone(),
                    pair: e.pair.clone(),
                    path: e.path.clone(),
                    kept_from: e.device.clone(),
                    other_from: from,
                    other_copy: copy,
                });
            }
            _ => {}
        }
    }
    out.retain(|r| r.other_copy.is_file());
    let mut seen = std::collections::HashSet::new();
    out.retain(|r| seen.insert(r.other_copy.clone()));
    let over = out.len().saturating_sub(MAX_CONFLICTS);
    out.drain(..over);
    out
}

/// The mirrored file for `rel` under `root`; `rel` must be a plain relative path.
pub fn current_path(root: &Path, rel: &str) -> Result<PathBuf, String> {
    let ok = !rel.is_empty()
        && rel
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\\') && !c.contains(':'));
    if !ok {
        return Err("This conflict has an invalid file path.".into());
    }
    Ok(rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c)))
}

fn inside(path: &Path, root: &Path) -> bool {
    match (path.canonicalize(), root.canonicalize()) {
        (Ok(p), Ok(r)) => p.starts_with(r),
        _ => false,
    }
}

/// Carries out the user's choice. Returns where the kept file now is (for
/// [`Choice::KeepBoth`], the older copy's new place).
pub fn resolve(
    rec: &ConflictRecord,
    local_root: &Path,
    recovery_root: &Path,
    choice: Choice,
    now: SystemTime,
) -> Result<PathBuf, String> {
    let current = current_path(local_root, &rec.path)?;
    let other = &rec.other_copy;
    if !other.is_file() {
        return Err("The older copy is no longer in the recovery folder.".into());
    }
    // The record came from this app, but never touch files outside the recovery folder.
    if !inside(other, recovery_root) {
        return Err("The older copy is not in the recovery folder.".into());
    }
    match choice {
        Choice::KeepNewer => {
            fs::remove_file(other).map_err(|e| format!("Could not delete the older copy: {e}"))?;
            Ok(current)
        }
        Choice::KeepOlder => {
            if let Some(dir) = current.parent() {
                fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let mut tmp = current.clone().into_os_string();
            tmp.push(PART_SUFFIX);
            let tmp = PathBuf::from(tmp);
            fs::copy(other, &tmp).map_err(|e| format!("Could not copy the older version: {e}"))?;
            // Newest now, so it replaces the other version on Drive and every computer.
            let stamped = fs::OpenOptions::new()
                .write(true)
                .open(&tmp)
                .and_then(|f| f.set_modified(now));
            if let Err(e) = stamped.and_then(|()| fs::rename(&tmp, &current)) {
                let _ = fs::remove_file(&tmp);
                return Err(format!("Could not put the older version back: {e}"));
            }
            fs::remove_file(other).map_err(|e| format!("Could not delete the saved copy: {e}"))?;
            Ok(current)
        }
        Choice::KeepBoth => {
            let dest = both_name(&current, &rec.other_from);
            move_file(other, &dest).map_err(|e| format!("Could not move the older copy: {e}"))?;
            Ok(dest)
        }
    }
}

/// `report.pdf` → `report (from My Mac).pdf`, then `report (from My Mac 2).pdf`, …
fn both_name(current: &Path, device: &str) -> PathBuf {
    let dir = current.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = current
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name.as_str(), ""),
    };
    let dev: String = device
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let dev = if dev.trim().is_empty() {
        "another computer".to_string()
    } else {
        dev.trim().to_string()
    };
    (1..)
        .map(|n| {
            let tag = if n == 1 {
                format!("from {dev}")
            } else {
                format!("from {dev} {n}")
            };
            dir.join(format!("{stem} ({tag}){ext}"))
        })
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(format!("{stem} (from {dev}){ext}")))
}

/// Size and modification time of a file, for the review screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileFacts {
    /// Bytes.
    pub size: u64,
    /// Last change (Unix ms).
    pub modified_ms: i64,
}

/// Facts about `p`, if it is a file.
#[must_use]
pub fn facts(p: &Path) -> Option<FileFacts> {
    let md = fs::metadata(p).ok().filter(fs::Metadata::is_file)?;
    Some(FileFacts {
        size: md.len(),
        modified_ms: md.modified().map(clock::to_ms).unwrap_or(0),
    })
}
