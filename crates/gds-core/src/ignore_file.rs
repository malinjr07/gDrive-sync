//! `.gdsignore`: patterns of things a mirrored folder leaves alone, written like
//! a `.gitignore` file (IGN-001..008).
//!
//! The file sits in the mirrored folder itself and syncs like any other file, so
//! every computer that mirrors the folder uses the same patterns. Supported, as in
//! Git: comments (`#`), blank lines, `!` to bring back something a pattern left
//! out, a trailing `/` for folders only, a leading or inner `/` to match from the
//! mirrored folder's top, `*`, `?`, `[a-z]`, `[!a-z]`, `**` for any number of
//! folders, and `\` before a special character to match it literally.
//!
//! As in Git, nothing inside a left-out folder can be brought back with `!`.

use std::collections::BTreeMap;

use crate::names::{key_of, Os};

/// Name of the patterns file, at the top of a mirrored folder.
pub const IGNORE_FILE: &str = ".gdsignore";
/// Largest `.gdsignore` read; anything after this is not used.
pub const MAX_IGNORE_BYTES: usize = 64 * 1024;
/// Most patterns used from one file.
pub const MAX_PATTERNS: usize = 1000;

/// One character test inside a path part.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    /// This exact character.
    Lit(char),
    /// `?`: any one character.
    One,
    /// `*`: any run of characters.
    Star,
    /// `[...]`: one character from (or, negated, not from) these ranges.
    Class { neg: bool, ranges: Vec<(char, char)> },
}

/// One part of a pattern between slashes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// `**`: any number of folders.
    Any,
    /// A name pattern.
    Glob(Vec<Tok>),
}

/// One line of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pattern {
    /// `!`: brings back what an earlier pattern left out.
    negated: bool,
    /// Trailing `/`: matches folders only.
    dir_only: bool,
    parts: Vec<Part>,
}

/// The patterns of one `.gdsignore` file, ready for matching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IgnorePatterns {
    patterns: Vec<Pattern>,
    case_insensitive: bool,
}

impl IgnorePatterns {
    /// Reads the patterns in `text`, the way Git reads a `.gitignore`. Lines that
    /// cannot match anything are skipped. Matching ignores letter case where the
    /// file system does (Windows, macOS).
    #[must_use]
    pub fn parse(text: &str, os: Os) -> Self {
        let ci = os.case_insensitive();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let end = floor_char_boundary(text, MAX_IGNORE_BYTES);
        let patterns = text[..end]
            .lines()
            .filter_map(|l| parse_line(l, ci))
            .take(MAX_PATTERNS)
            .collect();
        Self {
            patterns,
            case_insensitive: ci,
        }
    }

    /// Number of patterns in use.
    #[must_use]
    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    /// Whether there are no patterns.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// The last pattern that matches the item at `rel` (a path inside the mirrored
    /// folder, with `/`) decides: `Some(true)` left out, `Some(false)` brought back
    /// with `!`, `None` no pattern matches. Folders above the item are not looked at;
    /// see [`Self::is_ignored`].
    #[must_use]
    pub fn decide(&self, rel: &str, is_dir: bool) -> Option<bool> {
        let folded;
        let rel = if self.case_insensitive {
            folded = rel.to_lowercase();
            folded.as_str()
        } else {
            rel
        };
        let segs: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
        if segs.is_empty() {
            return None;
        }
        self.patterns
            .iter()
            .rev()
            .find(|p| (!p.dir_only || is_dir) && match_parts(&p.parts, &segs))
            .map(|p| !p.negated)
    }

    /// Whether the item at `rel` is left out: a folder above it is, or the
    /// patterns say so for the item itself.
    #[must_use]
    pub fn is_ignored(&self, rel: &str, is_dir: bool) -> bool {
        if self.is_empty() {
            return false;
        }
        let mut end = 0;
        while let Some(i) = rel[end..].find('/') {
            end += i;
            if self.decide(&rel[..end], true) == Some(true) {
                return true;
            }
            end += 1;
        }
        self.decide(rel, is_dir) == Some(true)
    }
}

/// `.gdsignore` patterns keyed by the folder they live in (`""` for the
/// mirrored folder's top, `"sub"` or `"a/b"` for subfolders).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IgnoreSet {
    os: Option<Os>,
    by_dir: BTreeMap<String, IgnorePatterns>,
}

impl IgnoreSet {
    /// Creates an empty set of `.gdsignore` files for `os`.
    #[must_use]
    pub fn new(os: Os) -> Self {
        Self {
            os: Some(os),
            by_dir: BTreeMap::new(),
        }
    }

    /// Registers `patterns` for the `.gdsignore` inside `dir_rel` (`""` for the
    /// mirrored folder's top).
    pub fn insert(&mut self, dir_rel: &str, patterns: IgnorePatterns) {
        let os = self.os.unwrap_or(Os::Linux);
        self.by_dir.insert(key_of(dir_rel, os), patterns);
    }

    /// Whether a `.gdsignore` has already been registered for `dir_rel`.
    #[must_use]
    pub fn contains_dir(&self, dir_rel: &str) -> bool {
        let os = self.os.unwrap_or(Os::Linux);
        self.by_dir.contains_key(&key_of(dir_rel, os))
    }

    /// Whether no active patterns exist in any `.gdsignore` file.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_dir.values().all(IgnorePatterns::is_empty)
    }

    /// Evaluates applicable `.gdsignore` files from top (`""`) down to the item's
    /// immediate parent folder. Deeper `.gdsignore` files override shallower ones
    /// when they match; non-matching files leave the shallower decision intact.
    #[must_use]
    pub fn decide(&self, rel: &str, is_dir: bool) -> Option<bool> {
        if rel.is_empty() || self.by_dir.is_empty() {
            return None;
        }
        let os = self.os.unwrap_or(Os::Linux);
        let mut decision = self.by_dir.get("").and_then(|p| p.decide(rel, is_dir));
        let mut start = 0;
        while let Some(i) = rel[start..].find('/') {
            let end = start + i;
            let dir = &rel[..end];
            let sub = &rel[end + 1..];
            if let Some(p) = self.by_dir.get(&key_of(dir, os)) {
                if let Some(d) = p.decide(sub, is_dir) {
                    decision = Some(d);
                }
            }
            start = end + 1;
        }
        decision
    }

    /// Whether the item at `rel` is left out: a folder above it is, or the
    /// applicable `.gdsignore` files say so for the item itself.
    #[must_use]
    pub fn is_ignored(&self, rel: &str, is_dir: bool) -> bool {
        if self.is_empty() {
            return false;
        }
        let mut end = 0;
        while let Some(i) = rel[end..].find('/') {
            end += i;
            if self.decide(&rel[..end], true) == Some(true) {
                return true;
            }
            end += 1;
        }
        self.decide(rel, is_dir) == Some(true)
    }
}

fn floor_char_boundary(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Removes trailing spaces that are not escaped with `\`.
fn trim_trailing_spaces(line: &str) -> &str {
    let mut end = line.len();
    while line[..end].ends_with(' ') {
        let before = &line[..end - 1];
        let slashes = before.len() - before.trim_end_matches('\\').len();
        if slashes % 2 == 1 {
            break;
        }
        end -= 1;
    }
    &line[..end]
}

fn parse_line(line: &str, ci: bool) -> Option<Pattern> {
    let line = line.strip_suffix('\r').unwrap_or(line);
    let mut s = trim_trailing_spaces(line);
    if s.is_empty() || s.starts_with('#') {
        return None;
    }
    let negated = s.starts_with('!');
    if negated {
        s = &s[1..];
    }
    let mut dir_only = false;
    while let Some(rest) = s.strip_suffix('/') {
        dir_only = true;
        s = rest;
    }
    if s.is_empty() {
        return None;
    }
    // A slash at the start or in the middle ties the pattern to the top folder;
    // otherwise it matches a name at any depth.
    let anchored = s.contains('/');
    let s = s.trim_start_matches('/');
    if s.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if !anchored {
        parts.push(Part::Any);
    }
    for seg in s.split('/').filter(|x| !x.is_empty()) {
        if seg == "**" {
            if parts.last() != Some(&Part::Any) {
                parts.push(Part::Any);
            }
        } else {
            let seg = if ci { seg.to_lowercase() } else { seg.to_string() };
            parts.push(Part::Glob(parse_glob(&seg)));
        }
    }
    // `dir/**` matches everything inside `dir`, not `dir` itself.
    if parts.last() == Some(&Part::Any) && parts.len() > 1 {
        parts.push(Part::Glob(vec![Tok::Star]));
    }
    Some(Pattern {
        negated,
        dir_only,
        parts,
    })
}

fn parse_glob(seg: &str) -> Vec<Tok> {
    let chars: Vec<char> = seg.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' if i + 1 < chars.len() => {
                out.push(Tok::Lit(chars[i + 1]));
                i += 2;
            }
            '*' => {
                if out.last() != Some(&Tok::Star) {
                    out.push(Tok::Star);
                }
                i += 1;
            }
            '?' => {
                out.push(Tok::One);
                i += 1;
            }
            '[' => match parse_class(&chars, i) {
                Some((tok, next)) => {
                    out.push(tok);
                    i = next;
                }
                None => {
                    out.push(Tok::Lit('['));
                    i += 1;
                }
            },
            c => {
                out.push(Tok::Lit(c));
                i += 1;
            }
        }
    }
    out
}

/// `[...]` starting at `start`; `None` when it is not closed (then `[` is literal).
fn parse_class(chars: &[char], start: usize) -> Option<(Tok, usize)> {
    let mut i = start + 1;
    let neg = matches!(chars.get(i), Some('!' | '^'));
    if neg {
        i += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    while i < chars.len() {
        let mut c = chars[i];
        if c == ']' && !first {
            return Some((Tok::Class { neg, ranges }, i + 1));
        }
        first = false;
        if c == '\\' && i + 1 < chars.len() {
            i += 1;
            c = chars[i];
        }
        if chars.get(i + 1) == Some(&'-') && chars.get(i + 2).is_some_and(|&e| e != ']') {
            let mut end = chars[i + 2];
            let mut skip = 3;
            if end == '\\' && i + 3 < chars.len() {
                end = chars[i + 3];
                skip = 4;
            }
            ranges.push((c, end));
            i += skip;
        } else {
            ranges.push((c, c));
            i += 1;
        }
    }
    None
}

fn tok_matches(t: &Tok, c: char) -> bool {
    match t {
        Tok::Lit(l) => *l == c,
        Tok::One | Tok::Star => true,
        Tok::Class { neg, ranges } => ranges.iter().any(|(a, b)| (*a..=*b).contains(&c)) != *neg,
    }
}

/// Matches one path part against one name pattern.
fn match_glob(toks: &[Tok], name: &str) -> bool {
    let s: Vec<char> = name.chars().collect();
    let (mut t, mut i) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while i < s.len() {
        if t < toks.len() && toks[t] == Tok::Star {
            back = Some((t, i));
            t += 1;
        } else if t < toks.len() && tok_matches(&toks[t], s[i]) {
            t += 1;
            i += 1;
        } else if let Some((bt, bi)) = back {
            t = bt + 1;
            i = bi + 1;
            back = Some((bt, bi + 1));
        } else {
            return false;
        }
    }
    toks[t..].iter().all(|x| *x == Tok::Star)
}

/// Matches pattern parts against path parts, `**` taking any number of them.
fn match_parts(parts: &[Part], segs: &[&str]) -> bool {
    match parts.split_first() {
        None => segs.is_empty(),
        Some((Part::Any, rest)) => (0..=segs.len()).any(|k| match_parts(rest, &segs[k..])),
        Some((Part::Glob(g), rest)) => {
            !segs.is_empty() && match_glob(g, segs[0]) && match_parts(rest, &segs[1..])
        }
    }
}

/// A starting `.gdsignore` with the usual clutter of each system, offered when a
/// folder has none yet.
pub const TEMPLATE: &str = "\
# Things this mirrored folder leaves alone, on this computer and on Google Drive.
# Written like a .gitignore file:
#   name         a file or folder with this name, in any folder
#   folder/      folders only
#   /path        from the top of the mirrored folder
#   *.tmp        * is any characters, ? one character, ** any number of folders
#   !keep.tmp    bring back something a line above left out

# macOS metadata
.DS_Store
._*
.AppleDouble
.LSOverride
.Spotlight-V100
.Trashes

# Windows
Thumbs.db
desktop.ini
$RECYCLE.BIN/

# Linux
.directory
.Trash-*
";
