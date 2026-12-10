//! Tauri build script. Also embeds the Google OAuth client from the repository's
//! `.env` (or the build environment) so installed builds sign in without any setup
//! screen. Desktop OAuth client secrets are not confidential (Google treats them as
//! public for installed apps); `.env` itself is git-ignored and never committed.

use std::path::Path;

fn read_dotenv(path: &Path) -> Vec<(String, String)> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.strip_prefix("export ").unwrap_or(l).split_once('='))
        .map(|(k, v)| {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
                .unwrap_or(v);
            (k.trim().to_string(), v.trim().to_string())
        })
        .collect()
}

fn main() {
    let dotenv = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".env");
    println!("cargo:rerun-if-changed={}", dotenv.display());
    for key in [
        "GOOGLE_CLIENT_ID",
        "GOOGLE_CLIENT_SECRET",
        "GDS_EMBEDDED_CLIENT_ID",
        "GDS_EMBEDDED_CLIENT_SECRET",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let pairs = read_dotenv(&dotenv);
    let get_one = |k: &str| {
        std::env::var(k)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| {
                pairs
                    .iter()
                    .rev()
                    .find(|(n, _)| n == k)
                    .map(|(_, v)| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            })
    };
    let get_any = |keys: &[&str]| keys.iter().find_map(|k| get_one(k)).unwrap_or_default();
    println!(
        "cargo:rustc-env=GDS_EMBEDDED_CLIENT_ID={}",
        get_any(&["GOOGLE_CLIENT_ID", "GDS_EMBEDDED_CLIENT_ID"])
    );
    println!(
        "cargo:rustc-env=GDS_EMBEDDED_CLIENT_SECRET={}",
        get_any(&["GOOGLE_CLIENT_SECRET", "GDS_EMBEDDED_CLIENT_SECRET"])
    );
    tauri_build::build();
}
