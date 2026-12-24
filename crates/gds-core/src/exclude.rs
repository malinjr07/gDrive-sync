//! Sync exceptions (v0.4.0): things a folder pair must leave alone.
//!
//! An excluded item is invisible to the engine on both sides: it is not listed on
//! Drive, not scanned on this computer, never uploaded, downloaded, trashed or
//! recovered. Rules are kept per folder pair.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ignore_file::{IgnorePatterns, IgnoreSet};
use crate::names::{base_name, key_of, Os};

/// Most rules one folder pair may have.
pub const MAX_RULES: usize = 200;
/// Longest rule value.
pub const MAX_VALUE_LEN: usize = 300;

/// What a rule matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeKind {
    /// One folder by its path inside the mirrored folder, with everything in it.
    Folder,
    /// One file by its path inside the mirrored folder.
    File,
    /// Every file with this extension, at any depth (`tmp`, `psd`).
    Extension,
    /// Every file or folder with this exact name, at any depth (`node_modules`).
    Name,
}

/// One exception.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ExcludeRule {
    /// What it matches.
    pub kind: ExcludeKind,
    /// A relative path with `/`, an extension without the dot, or a name.
    pub value: String,
}

impl ExcludeRule {
    /// Checks and cleans what the user typed. `root` is the local folder of the pair:
    /// an absolute path inside it is turned into a path relative to it.
    pub fn parse(kind: ExcludeKind, raw: &str, root: Option<&str>) -> Result<Self, String> {
        let mut v = raw.trim().replace('\\', "/");
        if v.is_empty() {
            return Err("Type what to leave out.".into());
        }
        if v.chars().count() > MAX_VALUE_LEN {
            return Err(format!("That is too long (at most {MAX_VALUE_LEN} characters)."));
        }
        if v.chars().any(char::is_control) {
            return Err("That contains characters that cannot be used.".into());
        }
        let value = match kind {
            ExcludeKind::Folder | ExcludeKind::File => {
                if let Some(root) = root {
                    let r = root.replace('\\', "/");
                    let r = r.trim_end_matches('/');
                    if !r.is_empty() {
                        if let Some(rest) = v.strip_prefix(r) {
                            if rest.starts_with('/') {
                                v = rest.to_string();
                            }
                        }
                    }
                }
                let v = v.trim_matches('/');
                let v = v.strip_prefix("./").unwrap_or(v);
                if v.is_empty() {
                    return Err("Type a path inside the mirrored folder.".into());
                }
                if v.len() >= 2 && v.as_bytes()[1] == b':' {
                    return Err("Type a path inside the mirrored folder, such as Work/Drafts.".into());
                }
                let parts: Vec<&str> = v.split('/').collect();
                if parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") {
                    return Err("The path cannot contain empty parts, \".\" or \"..\".".into());
                }
                parts.join("/")
            }
            ExcludeKind::Extension => {
                let v = v.trim_start_matches('*').trim_start_matches('.').trim();
                if v.is_empty() {
                    return Err("Type an extension, such as tmp or psd.".into());
                }
                if v.contains(['/', '*', '?', '.']) || v.chars().any(char::is_whitespace) {
                    return Err("An extension is only letters and digits, such as tmp or psd.".into());
                }
                v.to_lowercase()
            }
            ExcludeKind::Name => {
                let v = v.trim();
                if v.contains('/') {
                    return Err("A name has no slashes. Use Folder or File for a path.".into());
                }
                if v == "." || v == ".." {
                    return Err("That is not a name.".into());
                }
                v.to_string()
            }
        };
        Ok(Self { kind, value })
    }
}

/// Adds `rule` to `rules` unless it is already there (compared the way matching works).
/// Returns whether it was added.
pub fn add_rule(rules: &mut Vec<ExcludeRule>, rule: ExcludeRule, os: Os) -> Result<bool, String> {
    let same = |a: &ExcludeRule| a.kind == rule.kind && fold(a, os) == fold(&rule, os);
    if rules.iter().any(same) {
        return Ok(false);
    }
    if rules.len() >= MAX_RULES {
        return Err(format!("A folder can have at most {MAX_RULES} exceptions."));
    }
    rules.push(rule);
    Ok(true)
}

fn fold(r: &ExcludeRule, os: Os) -> String {
    match r.kind {
        ExcludeKind::Folder | ExcludeKind::File => key_of(&r.value, os),
        ExcludeKind::Extension | ExcludeKind::Name => r.value.to_lowercase(),
    }
}

/// Rules prepared for fast matching.
#[derive(Debug, Clone, Default)]
pub struct Excludes {
    os: Option<Os>,
    folders: BTreeSet<String>,
    files: BTreeSet<String>,
    exts: BTreeSet<String>,
    names: BTreeSet<String>,
    /// Patterns from the folder's `.gdsignore` files (IGN-001).
    patterns: IgnoreSet,
}

impl Excludes {
    /// Prepares `rules` for matching on `os`.
    #[must_use]
    pub fn new(rules: &[ExcludeRule], os: Os) -> Self {
        let mut e = Self {
            os: Some(os),
            patterns: IgnoreSet::new(os),
            ..Self::default()
        };
        for r in rules {
            let set = match r.kind {
                ExcludeKind::Folder => &mut e.folders,
                ExcludeKind::File => &mut e.files,
                ExcludeKind::Extension => &mut e.exts,
                ExcludeKind::Name => &mut e.names,
            };
            set.insert(fold(r, os));
        }
        e
    }

    /// Like [`Self::new`], plus the patterns of a root `.gdsignore` (IGN-001).
    #[must_use]
    pub fn with_patterns(rules: &[ExcludeRule], patterns: IgnorePatterns, os: Os) -> Self {
        let mut e = Self::new(rules, os);
        e.patterns.insert("", patterns);
        e
    }

    /// Like [`Self::new`], plus a full [`IgnoreSet`] of root and subfolder `.gdsignore` files.
    #[must_use]
    pub fn with_ignore_set(rules: &[ExcludeRule], patterns: IgnoreSet, os: Os) -> Self {
        Self {
            patterns,
            ..Self::new(rules, os)
        }
    }

    /// Registers a `.gdsignore` file found inside `dir_rel` (`""` for the root).
    pub fn add_ignore(&mut self, dir_rel: &str, patterns: IgnorePatterns) {
        self.patterns.insert(dir_rel, patterns);
    }

    /// Whether a `.gdsignore` file has already been loaded for `dir_rel`.
    #[must_use]
    pub fn has_ignore_for(&self, dir_rel: &str) -> bool {
        self.patterns.contains_dir(dir_rel)
    }

    /// The `.gdsignore` pattern set in use.
    #[must_use]
    pub fn ignores(&self) -> &IgnoreSet {
        &self.patterns
    }

    /// Whether there are no rules.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
            && self.files.is_empty()
            && self.exts.is_empty()
            && self.names.is_empty()
            && self.patterns.is_empty()
    }

    /// Whether the item at `rel` (relative path with `/`) is left out: it matches a rule
    /// itself, or it sits inside a folder that does.
    #[must_use]
    pub fn is_excluded(&self, rel: &str, is_dir: bool) -> bool {
        if self.is_empty() {
            return false;
        }
        let os = self.os.unwrap_or(Os::Linux);
        // Every folder above the item, then the item itself.
        let mut end = 0;
        while let Some(i) = rel[end..].find('/') {
            end += i;
            if self.dir_hit(&rel[..end], os) {
                return true;
            }
            end += 1;
        }
        if is_dir {
            return self.dir_hit(rel, os);
        }
        if self.patterns.decide(rel, false) == Some(true) {
            return true;
        }
        let name = base_name(rel);
        if self.names.contains(&name.to_lowercase()) {
            return true;
        }
        if !self.exts.is_empty() {
            if let Some((stem, ext)) = name.rsplit_once('.') {
                if !stem.is_empty() && self.exts.contains(&ext.to_lowercase()) {
                    return true;
                }
            }
        }
        !self.files.is_empty() && self.files.contains(&key_of(rel, os))
    }

    fn dir_hit(&self, dir: &str, os: Os) -> bool {
        self.names.contains(&base_name(dir).to_lowercase())
            || self.folders.contains(&key_of(dir, os))
            || self.patterns.decide(dir, true) == Some(true)
    }
}
