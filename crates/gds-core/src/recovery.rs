//! The recovery folder: versions that lost a conflict or were deleted on the
//! other side are moved here instead of being destroyed.
//!
//! Layout: `<root>/<PCNAME>-<YYYY-MM-DD>/<pair>/<sub folders>/<name> (synced <YYYY-MM-DD HH-MM-SS>).<ext>`

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, NaiveDate};

use crate::names::safe_component;

/// Builds a unique destination path in the recovery folder.
///
/// * `origin` — device (or person) the saved version came from.
/// * `day` — the day it is moved to recovery (folder date).
/// * `synced` — when that version was synced from its origin (file-name stamp).
/// * `rel` — the file's path inside the mirrored folder (`/` separators, already validated).
#[must_use]
pub fn recovery_dest(
    root: &Path,
    origin: &str,
    day: NaiveDate,
    synced: SystemTime,
    pair_name: &str,
    rel: &str,
) -> PathBuf {
    let mut dir = root
        .join(format!("{}-{}", safe_component(origin), day.format("%Y-%m-%d")))
        .join(safe_component(pair_name));
    let parts: Vec<&str> = rel.split('/').filter(|p| !p.is_empty()).collect();
    let (base, subdirs) = parts.split_last().map_or(("file", &[][..]), |(b, s)| (*b, s));
    for d in subdirs {
        // Components were validated by the engine; sanitize again as defence in depth.
        dir = dir.join(safe_component(d));
    }
    let base = if crate::names::valid_name(base, crate::names::Os::current()) {
        base.to_string()
    } else {
        safe_component(base)
    };
    let (stem, ext) = split_ext(&base);
    let stamp = DateTime::<Local>::from(synced)
        .format("%Y-%m-%d %H-%M-%S")
        .to_string();
    let mut cand = dir.join(format!("{stem} (synced {stamp}){ext}"));
    let mut i = 2;
    while cand.symlink_metadata().is_ok() {
        cand = dir.join(format!("{stem} (synced {stamp}) ({i}){ext}"));
        i += 1;
    }
    cand
}

/// Splits `name.ext` into (`name`, `.ext`). Dot-files and names without a dot have no extension.
fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(0) | None => (name, ""),
        Some(i) => (&name[..i], &name[i..]),
    }
}

/// Moves a file, copying across disks when a rename is impossible. Keeps the modification time.
pub fn move_file(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(dir) = dst.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    let modified = fs::metadata(src)?.modified()?;
    fs::copy(src, dst)?;
    if let Ok(f) = fs::File::options().write(true).open(dst) {
        let _ = f.set_modified(modified);
    }
    fs::remove_file(src)
}

/// Deletes recovery folders (`<name>-YYYY-MM-DD`) older than `days` days before `today`.
/// `days == 0` keeps everything. Other files and folders are never touched.
pub fn clean_recovery(root: &Path, days: u32, today: NaiveDate) -> io::Result<usize> {
    if days == 0 {
        return Ok(0);
    }
    let rd = match fs::read_dir(root) {
        Ok(rd) => rd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let Some(cutoff) = today.checked_sub_days(chrono::Days::new(u64::from(days))) else {
        return Ok(0);
    };
    let mut removed = 0;
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(date) = folder_date(&name) else { continue };
        if date < cutoff && fs::remove_dir_all(entry.path()).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Parses the trailing `-YYYY-MM-DD` of a recovery folder name.
fn folder_date(name: &str) -> Option<NaiveDate> {
    if name.len() < 12 || !name.is_char_boundary(name.len() - 11) {
        return None;
    }
    let (head, tail) = name.split_at(name.len() - 11);
    if head.is_empty() || !tail.starts_with('-') {
        return None;
    }
    let date = &tail[1..];
    if date.len() != 10
        || !date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return None;
    }
    NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()
}
