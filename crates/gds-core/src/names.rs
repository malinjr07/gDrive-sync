//! File-name rules: which names are safe on each OS, which files are ignored,
//! and how relative paths are matched between the local disk and Drive.

/// Suffix of the shortcut files written for Google Docs, Sheets and Slides.
pub const LINK_SUFFIX: &str = ".gdlink.html";
/// Suffix of an unfinished download.
pub const PART_SUFFIX: &str = ".gdsync-part";
/// Largest file-name length, in bytes, accepted on any supported file system.
pub const MAX_NAME_BYTES: usize = 255;

/// The operating system whose file-name rules apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// Windows (NTFS rules, case-insensitive).
    Windows,
    /// Linux (case-sensitive).
    Linux,
    /// macOS (APFS, usually case-insensitive).
    MacOs,
}

impl Os {
    /// The OS this program is running on.
    #[must_use]
    pub fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }

    /// Whether the usual file system ignores letter case.
    #[must_use]
    pub fn case_insensitive(self) -> bool {
        matches!(self, Self::Windows | Self::MacOs)
    }
}

/// Key used to match a relative path on both sides (lower-cased where the OS ignores case).
#[must_use]
pub fn key_of(rel: &str, os: Os) -> String {
    if os.case_insensitive() {
        rel.to_lowercase()
    } else {
        rel.to_string()
    }
}

/// Joins a parent relative path and a name with `/`.
#[must_use]
pub fn join_rel(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}/{name}")
    }
}

/// The parent of a relative path (`""` for top-level items).
#[must_use]
pub fn parent_rel(rel: &str) -> &str {
    rel.rfind('/').map_or("", |i| &rel[..i])
}

/// The last component of a relative path.
#[must_use]
pub fn base_name(rel: &str) -> &str {
    rel.rfind('/').map_or(rel, |i| &rel[i + 1..])
}

/// Files that are never synced: OS clutter, editor lock files, and our own temp files.
#[must_use]
pub fn is_ignored(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        "desktop.ini" | "thumbs.db" | ".ds_store" | ".directory"
    ) || lower.ends_with(PART_SUFFIX)
        || lower.ends_with(LINK_SUFFIX)
        || name.starts_with("~$")
        || name.starts_with(".~lock.")
        || name.starts_with(".Trash-")
        || (name.starts_with('.') && lower.ends_with(".swp"))
        || is_mac_metadata(name)
}

/// macOS bookkeeping files that mean nothing on other systems: AppleDouble
/// `._name` resource forks, the `Icon\r` custom-folder-icon file and volume folders.
fn is_mac_metadata(name: &str) -> bool {
    (name.starts_with("._") && name.len() > 2)
        || name == "Icon\r"
        || matches!(
            name,
            ".Spotlight-V100" | ".fseventsd" | ".TemporaryItems" | ".Trashes" | ".DocumentRevisions-V100"
        )
}

const WINDOWS_RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
    "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Whether a Drive item name can be used as a file name on `os`.
/// Rejects path traversal (`.`, `..`, separators) everywhere.
#[must_use]
pub fn valid_name(name: &str, os: Os) -> bool {
    if name.is_empty() || name == "." || name == ".." || name.len() > MAX_NAME_BYTES {
        return false;
    }
    if name.contains('/') || name.contains('\0') {
        return false;
    }
    // Control characters (e.g. the `\r` in macOS `Icon\r`) are refused by NTFS,
    // exFAT and FAT, which Linux also uses on external disks, so skip them everywhere.
    if name.chars().any(|c| (c as u32) < 32 || c as u32 == 127) {
        return false;
    }
    if os == Os::Windows {
        if name.chars().any(|c| (c as u32) < 32 || "<>:\"\\|?*".contains(c)) {
            return false;
        }
        if name.ends_with('.') || name.ends_with(' ') {
            return false;
        }
        let stem = name.split('.').next().unwrap_or("").to_lowercase();
        if WINDOWS_RESERVED.contains(&stem.as_str()) {
            return false;
        }
    }
    true
}

/// Makes any text safe to use as a single folder-name component
/// (used for device and pair names in recovery paths).
#[must_use]
pub fn safe_component(name: &str) -> String {
    let replaced: String = name
        .trim()
        .chars()
        .map(|c| {
            if (c as u32) < 32 || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced.trim_matches(|c| c == '.' || c == ' ');
    if trimmed.is_empty() {
        return "unknown-device".to_string();
    }
    let mut out = trimmed.to_string();
    // Leave room for the "-YYYY-MM-DD" suffix within the name length limit.
    while out.len() > 200 {
        out.pop();
    }
    if WINDOWS_RESERVED.contains(&out.to_lowercase().as_str()) {
        out.push('_');
    }
    out
}
