//! Parsing pasted Google Drive folder links (PAIR-008).

use std::sync::LazyLock;

use regex::Regex;

static IN_URL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?:folders/|[?&]id=)([A-Za-z0-9_-]{10,})").ok());
static BARE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{10,}$").ok());

/// Extracts a folder ID from a Drive link (`/folders/<id>`, `?id=<id>`) or a bare ID.
#[must_use]
pub fn parse_folder_link(input: &str) -> Option<String> {
    let s = input.trim();
    if s.len() > 2048 {
        return None;
    }
    if let Some(caps) = IN_URL.as_ref().and_then(|re| re.captures(s)) {
        return caps.get(1).map(|m| m.as_str().to_string());
    }
    if BARE.as_ref().is_some_and(|re| re.is_match(s)) {
        return Some(s.to_string());
    }
    None
}
