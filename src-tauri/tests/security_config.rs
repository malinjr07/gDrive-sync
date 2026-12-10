//! Static security checks of the shipped configuration.
//! SEC-011, SEC-012, SEC-013, SEC-019, AUTH-010 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn json(p: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap()
}

fn conf() -> Value {
    json(&root().join("tauri.conf.json"))
}

#[test]
fn sec_011_csp_is_strict() {
    let c = conf();
    let csp = &c["app"]["security"]["csp"];
    assert!(!csp.is_null(), "CSP must be set (null disables it)");
    let text = match csp {
        Value::String(s) => s.clone(),
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| format!("{k} {}", v.as_str().unwrap_or("")))
            .collect::<Vec<_>>()
            .join("; "),
        _ => panic!("unexpected CSP format"),
    };
    assert!(text.contains("default-src 'self'"), "{text}");
    assert!(text.contains("object-src 'none'"), "{text}");
    assert!(!text.contains("unsafe-eval"), "{text}");
    let script = text
        .split(';')
        .find(|d| d.trim_start().starts_with("script-src"))
        .unwrap_or("");
    assert!(!script.contains("unsafe-inline"), "{text}");
    assert!(!text.contains('*'), "no wildcard sources: {text}");
}

#[test]
fn sec_013_prototype_frozen_and_no_global_tauri() {
    let c = conf();
    assert_eq!(c["app"]["security"]["freezePrototype"], Value::Bool(true));
    assert_ne!(c["app"]["withGlobalTauri"], Value::Bool(true));
    assert_eq!(
        c["app"]["security"]["pattern"]["use"],
        Value::String("isolation".into())
    );
}

#[test]
fn sec_012_capabilities_are_least_privilege() {
    let allowed = [
        "core:default",
        "core:window:allow-show",
        "core:window:allow-hide",
        "core:window:allow-set-focus",
        "dialog:allow-open",
        "autostart:allow-enable",
        "autostart:allow-disable",
        "autostart:allow-is-enabled",
    ];
    let dir = root().join("capabilities");
    let mut count = 0;
    for entry in fs::read_dir(&dir).unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        count += 1;
        let cap = json(&p);
        assert_eq!(cap["windows"], serde_json::json!(["main"]), "{}", p.display());
        assert!(
            cap.get("remote").is_none(),
            "no remote URLs may use IPC: {}",
            p.display()
        );
        for perm in cap["permissions"].as_array().unwrap() {
            let id = perm.as_str().map_or_else(
                || perm["identifier"].as_str().unwrap().to_string(),
                str::to_string,
            );
            assert!(
                allowed.contains(&id.as_str()),
                "permission {id} is not on the allow-list"
            );
            for banned in ["fs:", "shell:", "http:", "process:", "opener:"] {
                assert!(!id.starts_with(banned), "{id}");
            }
        }
    }
    assert!(count >= 1);
}

#[test]
fn sec_012_no_dangerous_plugins_linked() {
    let toml = fs::read_to_string(root().join("Cargo.toml")).unwrap();
    for banned in [
        "tauri-plugin-fs",
        "tauri-plugin-shell",
        "tauri-plugin-http",
        "tauri-plugin-process",
    ] {
        assert!(!toml.contains(banned), "{banned} must not be a dependency");
    }
    let pkg = fs::read_to_string(root().join("../package.json")).unwrap();
    for banned in [
        "@tauri-apps/plugin-fs",
        "@tauri-apps/plugin-shell",
        "@tauri-apps/plugin-http",
    ] {
        assert!(!pkg.contains(banned), "{banned}");
    }
}

#[test]
fn sec_019_tls_is_rustls_and_verified() {
    let ws = fs::read_to_string(root().join("../Cargo.toml")).unwrap();
    let line = ws.lines().find(|l| l.starts_with("reqwest")).unwrap();
    assert!(
        line.contains("default-features = false") && line.contains("\"rustls\""),
        "{line}"
    );
    assert!(!line.contains("native-tls"), "{line}");
    for dir in ["../crates/gds-drive/src", "src"] {
        for e in fs::read_dir(root().join(dir)).unwrap() {
            let p = e.unwrap().path();
            let src = fs::read_to_string(&p).unwrap_or_default();
            assert!(!src.contains("danger_accept_invalid"), "{}", p.display());
        }
    }
}

#[test]
fn auth_010_sign_in_uses_system_browser() {
    let src = fs::read_to_string(root().join("src/commands.rs")).unwrap();
    assert!(src.contains("open_url"), "login must open the system browser");
    for e in fs::read_dir(root().join("src")).unwrap() {
        let s = fs::read_to_string(e.unwrap().path()).unwrap_or_default();
        assert!(
            !s.contains("accounts.google.com"),
            "no embedded Google sign-in pages"
        );
    }
}

/// Every command the app registers must pass the isolation hook, and the hook must not
/// allow commands that do not exist. A command missing here is silently dropped, so its
/// button would wait forever.
#[test]
fn sec_014_isolation_allow_list_matches_the_registered_commands() {
    let lib = fs::read_to_string(root().join("src/lib.rs")).unwrap();
    let mut registered: Vec<String> = lib
        .lines()
        .filter_map(|l| l.trim().strip_prefix("commands::"))
        .map(|l| l.trim_end_matches(',').to_string())
        .collect();
    registered.sort();
    registered.dedup();
    assert!(registered.len() > 20, "found the handler list: {registered:?}");

    let hook = fs::read_to_string(root().join("../ui-isolation/index.js")).unwrap();
    let start = hook.find("new Set([").expect("ALLOWED list") + "new Set([".len();
    let end = start + hook[start..].find("])").unwrap();
    let mut allowed: Vec<String> = hook[start..end]
        .split('"')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s.to_string())
        .collect();
    allowed.sort();
    allowed.dedup();
    assert_eq!(registered, allowed);
}
