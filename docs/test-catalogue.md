# GD Sync — Test Catalogue

Version 1 (2026-12-05). Covers the desktop phase: Ubuntu (and other Linux distros) and Windows.

Every test has an ID. Automated tests carry the ID in their function name (for example
`sync_001_...` in Rust or `UI-003 ...` in JavaScript), so a failing line in a report points straight back
here. Things that cannot be automated are marked **Manual** and have a checklist in
[`manual-test-checklist.md`](manual-test-checklist.md).

## Sources this catalogue is built from

| Source | What it contributes |
|---|---|
| OWASP Top 10:2025 | Risk categories A01–A10, including the new A03 Software Supply Chain Failures and A10 Mishandling of Exceptional Conditions |
| OWASP TCASVS 5.0 (Thick Client ASVS) | Requirements for desktop apps: architecture, build hardening, data storage, code quality, cryptography, network |
| OWASP ASVS 5.0 | Web-front-end, OAuth client, file handling and logging requirements that apply to the app's webview UI |
| MITRE CWE Top 25 (2025) | Concrete weakness classes to test against (XSS, path traversal, missing authorization, etc.) |
| RFC 8252 (OAuth for Native Apps) and RFC 9700 (OAuth Security BCP) | Sign-in flow rules: external browser, loopback redirect, PKCE S256, state checks |
| RFC 7636 (PKCE) | Known-answer test vector for the code challenge |
| Tauri 2 security guidance | CSP, capabilities (least privilege), IPC input validation, prototype freezing |
| ISO/IEC 25010:2023 | Quality characteristics: functional suitability, performance efficiency, compatibility, interaction capability, reliability, security, maintainability, flexibility |
| WCAG 2.2 AA | Accessibility of the settings window |

Legend for **Type**: `unit` · `integration` (several modules, fake Drive) · `http` (real HTTP against a local mock server) · `ui` (JavaScript, jsdom) · `static` (linters, config checks, dependency audit) · `manual`.

---

## 1. Sync engine — functional correctness (ISO 25010: functional suitability)

| ID | Test | Type | Where |
|---|---|---|---|
| SYNC-001 | First sync merges both sides: Drive-only files download, local-only files upload, nested folders created on both sides | integration | `crates/gds-core/tests/engine.rs` |
| SYNC-002 | A second run right after a clean sync makes no changes (idempotent) | integration | engine.rs |
| SYNC-003 | A local edit uploads as an update to the same Drive file (same file ID, no duplicate) | integration | engine.rs |
| SYNC-004 | A Drive edit downloads and overwrites the local copy | integration | engine.rs |
| SYNC-005 | Touching a file (new timestamp, same content) does not upload | integration | engine.rs |
| SYNC-006 | Identical content on both sides with no saved state is adopted, not treated as a conflict | integration | engine.rs |
| SYNC-007 | Conflict, local newer: local version wins and the Drive version goes to recovery | integration | engine.rs |
| SYNC-008 | Conflict, Drive newer: Drive version wins and the local version goes to recovery | integration | engine.rs |
| SYNC-009 | File deleted locally (unchanged on Drive) goes to Drive trash | integration | engine.rs |
| SYNC-010 | File deleted on Drive (unchanged locally) is moved to recovery, not deleted | integration | engine.rs |
| SYNC-011 | Deleted locally but edited on Drive: the edit wins and is downloaded again | integration | engine.rs |
| SYNC-012 | Deleted on Drive but edited locally: the edit wins and is uploaded again as a new file | integration | engine.rs |
| SYNC-013 | Folder deleted locally: its Drive folder is trashed after its files | integration | engine.rs |
| SYNC-014 | Folder deleted on Drive: local folder removed once empty; kept and re-created on Drive if it holds new files | integration | engine.rs |
| SYNC-015 | Empty (0-byte) files sync both ways | integration | engine.rs |
| SYNC-016 | Files with Unicode names (Bangla, emoji, accents) sync both ways | integration | engine.rs |
| SYNC-017 | Ignored files (`desktop.ini`, `Thumbs.db`, `.DS_Store`, `~$x.docx`, `.~lock.x#`, partial downloads) are never uploaded | integration | engine.rs |
| SYNC-018 | Google Docs, Sheets and Slides become `.gdlink.html` shortcut files and are never uploaded back | integration | engine.rs |
| SYNC-019 | Link files are removed when the Google Doc is removed | integration | engine.rs |
| SYNC-020 | Drive shortcuts are skipped | integration | engine.rs |
| SYNC-021 | Two Drive items with the same name: only the newest is synced, the other is reported | integration | engine.rs |
| SYNC-022 | A file on one side and a folder of the same name on the other: skipped and reported, nothing deleted | integration | engine.rs |
| SYNC-023 | A file still being written (changed within the settle time) is not uploaded until it settles | integration | engine.rs |
| SYNC-024 | A local file created after the scan but before a download is not overwritten | integration | engine.rs |
| SYNC-025 | Two devices mirroring the same Drive folder converge on the same content | integration | engine.rs |
| SYNC-026 | Random sequences of edits, creates and deletes on two devices always converge, with no data lost (property-based) | integration | `tests/convergence_prop.rs` |
| SYNC-027 | Sync of a deep tree (10 levels) and a wide folder (2,000 files) completes and is idempotent | integration | engine.rs |
| SYNC-028 | Sync of a shared folder owned by someone else (edit access) uploads and downloads normally | integration | engine.rs |
| SYNC-029 | `local_changed()` is false after a clean sync and true after any local add, edit or delete | integration | engine.rs |
| SYNC-030 | Upload integrity: when Drive's returned MD5 differs from the local file, the state is not saved and the upload is retried next run | integration | engine.rs |
| SYNC-032 | A folder that already matches Drive (e.g. the same external disk mirrored from a second PC) transfers nothing; each file is checked byte for byte and remembered | integration | engine.rs |
| SYNC-033 | Byte-identical files with different modification dates are not transferred (content decides; FAT/exFAT and other OSes shift times) | integration | engine.rs |
| SYNC-034 | After re-attaching a disk elsewhere, only files that really differ move: newer Drive copy downloads, newer disk copy uploads | integration | engine.rs |
| SYNC-035 | Byte-identical copies with one name in a Drive folder (two devices uploading the same new file at once) sync once with no warning; extra copies GD Sync itself uploaded go to the Drive trash (max 500 a run); other people's copies are never touched | integration | engine.rs |
| SYNC-036 | Drive names a computer or disk cannot store (control characters such as macOS `Icon\r`) and macOS metadata (`._*`, `.Spotlight-V100`, …) are skipped, not errors; a write the disk refuses (EINVAL / ERROR_INVALID_NAME) is reported as skipped | integration | engine.rs, names.rs (NAME-011, NAME-012) |
| SYNC-031 | Download integrity: a download whose MD5 does not match is discarded and the old local file is kept | integration | engine.rs |

## 1b. Parallel transfers

| ID | Test | Type | Where |
|---|---|---|---|
| XFER-001 | Admission rule: always up to 30 files at once whatever their size; more while bytes in flight stay ≤ 100 MB (whichever allows more); never more than 100 | unit | `crates/gds-core/tests/transfers.rs` |
| XFER-002 | Large files run exactly `files` at a time | integration | transfers.rs |
| XFER-003 | Small files fill the byte budget beyond `files` | integration | transfers.rs |
| XFER-004 | Hard cap applies; downloads are parallel too | integration | transfers.rs |
| XFER-005 | Parallel uploads and downloads give the same result as sequential ones, and the next run is idle | integration | transfers.rs |
| XFER-006 | A single file larger than the byte budget still transfers | integration | transfers.rs |
| XFER-007 | Parallel settings (1–100 files, 1–4096 MB) are validated in Rust and saved | unit | `src-tauri/tests/service.rs` |

## 2. Safety and recovery (ISO 25010: reliability — fault tolerance, recoverability)

| ID | Test | Type | Where |
|---|---|---|---|
| SAFE-001 | Local folder emptied (e.g. unmounted disk) with ≥5 synced files: run stops with a safety error and trashes nothing on Drive | integration | engine.rs |
| SAFE-002 | Drive folder emptied with ≥5 synced files: run stops and deletes nothing locally | integration | engine.rs |
| SAFE-003 | Local root folder missing after earlier syncs: the run stops (LocalMissing), the folder is not silently re-created and refilled, nothing is deleted on Drive | integration | engine.rs |
| SAFE-004 | Drive listing fails half-way (network error): run aborts before any delete or recovery move | integration | engine.rs |
| SAFE-005 | Crash mid-run (Drive fails after N operations): the next run finishes the job with no duplicates and no lost files | integration | engine.rs |
| SAFE-006 | State file is written atomically (temp file + rename); a leftover temp file never replaces good state | unit | `tests/state.rs` |
| SAFE-007 | Corrupted or truncated state file returns an error, never a panic, and never starts a "first sync" that could re-upload or delete | unit | state.rs |
| SAFE-008 | State saved from a newer app version with unknown fields still loads | unit | state.rs |
| SAFE-009 | Drive folder lost edit access: run stops with a clear error | integration | engine.rs |
| SAFE-010 | Drive folder trashed: run stops with a clear error, local files untouched | integration | engine.rs |
| SAFE-011 | Disk full / write error during download: temp file removed, original kept, error reported for that file only | integration | engine.rs |
| REC-001 | Recovery path layout is `<PCNAME>-<YYYY-MM-DD>/<pair>/<sub folders>/<name> (synced <YYYY-MM-DD HH-MM-SS>).<ext>` | unit | `tests/recovery.rs` |
| REC-002 | PCNAME for a Drive version is the uploading device's name from file properties; for web edits it is `Drive web (<person>)` | integration | engine.rs |
| REC-003 | The time in the file name is when that version was synced from its origin device | integration | engine.rs |
| REC-004 | Recovery names never collide: a second file gets ` (2)` | unit | recovery.rs |
| REC-005 | Dot-files (`.env`) and files without an extension get correct names | unit | recovery.rs |
| REC-006 | Retention: folders older than N days are deleted; today's and the boundary day are kept; non-matching folders are never touched | unit | recovery.rs |
| REC-007 | Retention 0 keeps everything | unit | recovery.rs |
| REC-008 | Moving to recovery works across disks (rename fails → copy + delete) and keeps the file's timestamp | unit | recovery.rs |
| REC-009 | The recovery folder is never scanned or uploaded, even when placed inside a mirrored folder | integration | engine.rs |

## 3. Device tracking

| ID | Test | Type | Where |
|---|---|---|---|
| DEV-001 | Every upload and created folder carries `gds_dev`, `gds_dn` and `gds_at` properties | integration | engine.rs |
| DEV-002 | Downloads are logged with the device that made the Drive version | integration | engine.rs |
| DEV-003 | The run result lists devices with file counts and last sync time, newest first | integration | engine.rs |
| DEV-004 | Device names longer than Drive's property limit are truncated safely (UTF-8 boundary, no panic) | unit | engine.rs |
| DEV-005 | A new install gets a random device ID; it is stable across restarts | unit | `tests/config.rs` |

## 4. Folder pairs, settings and edit access

| ID | Test | Type | Where |
|---|---|---|---|
| PAIR-001 | Adding a pair requires an absolute local path | unit | config.rs |
| PAIR-002 | A pair's local folder may not equal, contain, or sit inside another pair's folder | unit | config.rs |
| PAIR-003 | Overlap checks are case-insensitive on Windows and treat `a/b` and `a/bc` as separate | unit | config.rs |
| PAIR-004 | The local folder may not overlap the recovery folder or the app's data folder | unit | config.rs |
| PAIR-005 | The same Drive folder cannot be added twice on one device | unit | config.rs |
| PAIR-006 | View-only Drive folders are rejected; edit-access folders (owned or shared) are accepted | integration | `src-tauri` command tests |
| PAIR-007 | Removing a pair deletes its sync state but no files | integration | src-tauri |
| PAIR-008 | Pasted Drive links (`/folders/<id>`, `?id=<id>`, bare ID) resolve; other text is rejected | unit | `crates/gds-drive/tests/links.rs` |
| PAIR-009 | A mirrored folder that disappears (local folder moved / renamed / deleted / disk unplugged; Drive folder deleted, trashed, unshared, or edit access lost) pauses that pair with an alert and a banner; the pause is saved and survives a restart; nothing is listed, synced or deleted while paused; if the folder comes back by itself the pair resumes; a Drive folder that is only moved or renamed keeps syncing (mirroring follows its ID) | integration + ui | `src-tauri` runner tests, ui.test.js |
| PAIR-010 | "Locate folder" (this computer) points the pair at an existing folder, refuses relative paths, non-folders and overlaps with other pairs, clears the alert and resets sync state so the next run merges without deleting | integration | `src-tauri` service tests |
| PAIR-011 | "Locate folder on Drive" points the pair at another editable Drive folder through the Drive picker, refuses folders already mirrored and invalid IDs, keeps the local folder, clears the alert and resets sync state | integration + ui | `src-tauri` service tests, ui.test.js |
| PAIR-012 | Any pair can be pointed at a different local folder or Drive folder ("Change local folder" / "Change Drive folder", confirmed first); the other side is unchanged; the next run merges without deleting; sync state from the old folder (even one a still-running sync saves) is never used | integration + ui | engine.rs, `src-tauri` service tests, ui.test.js |
| PAIR-013 | Each pair shows its full Drive location (My Drive › Work › Reels, Shared drives › Team › …, Shared with me › …, Computers › …) and its local path; after the folder is moved or renamed on Drive the path and name follow and syncing continues | integration + ui | `src-tauri` runner tests, ui.test.js |
| SET-001 | Device name: 1–60 characters after trimming | unit | config.rs |
| SET-002 | Retention 0–3650 days; check interval 10–3600 seconds | unit | config.rs |
| SET-003 | Defaults on first run: device name = host name, recovery inside the data folder, 30 days, 30 seconds | unit | config.rs |
| SET-004 | Config saves atomically and a corrupted config returns an error, not a panic | unit | config.rs |

## 4c. `.gdsignore` patterns file (like `.gitignore`)

| ID | Test | Type | Where |
|---|---|---|---|
| IGN-001 | Patterns in the mirrored folder's `.gdsignore` leave matching items alone on both sides (not uploaded, not downloaded, never deleted), together with the exceptions; the file itself syncs like any other file | integration | `gds-core` ignore_file tests |
| IGN-002 | Editing `.gdsignore` applies at the next sync; newly matching items already on both sides are forgotten, never deleted; removing a line brings items back into syncing | integration | `gds-core` ignore_file tests |
| IGN-003 | A computer syncing a folder for the first time reads `.gdsignore` from Drive before downloading, so left-out items never arrive | integration | `gds-core` ignore_file tests |
| IGN-004 | Git rules: names at any depth take their contents, `*` `?` `[a-z]` `[!a]`, `\` escapes, leading/inner `/` ties to the top, trailing `/` folders only, `**` (leading, inner, trailing = contents only), `!` brings back, last match wins, nothing comes back from inside a left-out folder, comments, blank lines, CRLF, BOM, escaped trailing spaces | unit | `gds-core` ignore_file tests |
| IGN-005 | Letter case is ignored on Windows and macOS, matched exactly on Linux | unit | `gds-core` ignore_file tests |
| IGN-006 | The exceptions dialog shows the folder's `.gdsignore` with the number of patterns in use, saves it (empty removes it; at most 64 KB; no NUL; CRLF stored as LF; written beside and moved into place), offers a common-clutter template, asks before closing with unsaved changes, and opens the file in the system's text editor (created from the template when missing) | ui + unit | ui.test.js, `src-tauri` service tests |
| IGN-007 | Bounded: at most 1000 patterns and 64 KB are read; pathological patterns finish quickly | unit | `gds-core` ignore_file tests |
| IGN-008 | The 3-second local check applies the patterns, so a left-out file appearing is no change | integration | `gds-core` ignore_file tests |

## 5. File names and paths across platforms (ISO 25010: compatibility; CWE-22)

| ID | Test | Type | Where |
|---|---|---|---|
| NAME-001 | Windows rejects `< > : " / \ | ? *`, control characters, trailing dot or space, and reserved names (`CON`, `nul.txt`, `COM1`…) | unit | `tests/names.rs` |
| NAME-002 | Linux accepts everything except `/` and NUL | unit | names.rs |
| NAME-003 | `.` and `..` are always rejected (path traversal, CWE-22) | unit | names.rs |
| NAME-004 | Names longer than 255 bytes are rejected | unit | names.rs |
| NAME-005 | Case-insensitive matching on Windows (`Report.txt` and `report.txt` are the same item); case-sensitive on Linux | unit | names.rs |
| NAME-006 | Device and folder names used in recovery paths are sanitized: `../../x`, `C:\x`, `a/b` cannot escape the recovery root | unit | recovery.rs |
| NAME-007 | Drive names that are invalid on this OS are skipped and reported, never written | integration | engine.rs |
| NAME-008 | Symlinks inside a mirrored folder are not followed (Linux) | integration | engine.rs (`#[cfg(unix)]`) |
| NAME-009 | Windows paths longer than 260 characters work | manual | checklist |
| NAME-010 | Unicode normalization: a name typed as NFD on one system and NFC on another is reported, not duplicated silently | manual | checklist |
| NAME-011 | Names with control characters (e.g. macOS `Icon\r`) are invalid on every OS, since NTFS / exFAT / FAT disks refuse them | unit | names.rs |
| NAME-012 | macOS metadata (`._*` AppleDouble files, `Icon\r`, `.Spotlight-V100`, `.fseventsd`, `.Trashes`, `.TemporaryItems`) is ignored on both sides | unit | names.rs |

## 6. Google Drive client (ISO 25010: reliability; OWASP A10)

| ID | Test | Type | Where |
|---|---|---|---|
| NET-001 | Folder listings follow `nextPageToken` across pages | http | `crates/gds-drive/tests/client.rs` |
| NET-002 | 429 and 5xx responses are retried with backoff, then succeed | http | client.rs |
| NET-003 | 403 `rateLimitExceeded` / `userRateLimitExceeded` is retried; 403 `insufficientFilePermissions` is not | http | client.rs |
| NET-004 | 401 makes the client refresh the token once and retry; a second 401 is returned as an error | http | client.rs |
| NET-005 | Retries stop after the maximum attempts and return the last error | http | client.rs |
| NET-006 | Resumable upload: start request has metadata (name, parents, modifiedTime, properties) and `X-Upload-Content-Length`; body is sent to the session URL | http | client.rs |
| NET-007 | Zero-byte upload works | http | client.rs |
| NET-008 | Update uses `PATCH` on the file's upload URL | http | client.rs |
| NET-009 | Trash falls back to removing the item from the folder when Drive refuses the trash (file owned by someone else) | http | client.rs |
| NET-010 | Changes feed sums changes across pages and returns the new start token | http | client.rs |
| NET-011 | Download streams to disk and the written bytes match | http | client.rs |
| NET-012 | Drive API error bodies are parsed into status, reason and message | http | client.rs |
| NET-013 | Folder picker queries: `'<id>' in parents` for My Drive, `sharedWithMe = true` for shared folders, folders only, not trashed | http | client.rs |
| NET-017 | Folder picker lists Shared drives (with edit rights) and Computers (own folders outside My Drive); listings use `corpora=allDrives` so shared-drive folders sync | http | client.rs |
| NET-018 | Starred, Suggested (recently viewed) and name search queries; search text is escaped | http | client.rs |
| NET-019 | Uploads go in 16 MiB chunks (256 KiB multiples); after a dropped connection or 5xx the client asks Drive how many bytes it holds and resumes from there, never re-sending stored chunks; network errors keep their cause (e.g. "connection reset", "timed out") and never the URL | integration | client.rs (wiremock) |
| NET-020 | Transfers use their own HTTP/1.1 connections (one per transfer), so one dropped connection cannot fail all parallel transfers; a download cut part-way continues with a `Range` request from the bytes already written | integration / manual | client.rs; checklist (pull the network cable mid-transfer) |
| NET-021 | Drive folder paths: My Drive root, shared drive roots (named from the drive), folders whose parent cannot be seen ("Shared with me") and top-level owned folders outside My Drive ("Computers") are told apart | manual | checklist (one folder of each kind) |
| NET-014 | Request timeouts are set; a stalled server makes the call fail instead of hanging forever | http | client.rs |
| NET-015 | Offline start: no network → pairs show "waiting", nothing is deleted, sync resumes when online | manual | checklist |
| NET-016 | Laptop sleep and resume during a sync | manual | checklist |

## 7. Sign-in (RFC 8252, RFC 9700, RFC 7636; OWASP A07 is now "Authentication Failures")

| ID | Test | Type | Where |
|---|---|---|---|
| AUTH-001 | PKCE verifier is 43–128 characters from the unreserved set, and different every time | unit | `crates/gds-drive/tests/oauth.rs` |
| AUTH-002 | PKCE S256 challenge matches the RFC 7636 Appendix B test vector | unit | oauth.rs |
| AUTH-003 | Authorization URL: `code_challenge_method=S256`, random `state`, loopback redirect on `127.0.0.1` (not `localhost`), scope is Drive only, `access_type=offline` | unit | oauth.rs |
| AUTH-004 | Callback with a wrong or missing `state` is rejected (CSRF, RFC 9700 §4.7) | http | oauth.rs |
| AUTH-005 | Callback with `error=access_denied` reports the error and stores no token | http | oauth.rs |
| AUTH-006 | Callback listener binds 127.0.0.1 only, on a random port, answers only `/`, and accepts one valid callback | http | oauth.rs |
| AUTH-007 | Code exchange sends `code_verifier`, client ID and redirect URI; refresh sends `grant_type=refresh_token` | http | oauth.rs |
| AUTH-008 | `invalid_grant` on refresh returns "sign in again" and does not loop | http | oauth.rs |
| AUTH-009 | A token response without a refresh token is rejected with a clear message | http | oauth.rs |
| AUTH-010 | Sign-in uses the system browser, never an embedded webview (RFC 8252 §8.12) | static | `src-tauri/tests/security_config.rs` |
| AUTH-011 | Logout revokes the refresh token at Google and deletes it locally | http | oauth.rs |
| AUTH-012 | Access token is refreshed before expiry and cached between calls | http | oauth.rs |

## 8. Security (OWASP Top 10:2025, TCASVS 5.0, CWE Top 25 2025, Tauri)

| ID | Test | Maps to | Type | Where |
|---|---|---|---|---|
| SEC-001 | Refresh token is stored in the OS keychain (Windows Credential Manager, Linux Secret Service); file fallback is permission 0600 on Linux | TCASVS V3, CWE-312, CWE-522 | unit | `crates/gds-drive/tests/token_store.rs` |
| SEC-002 | `Debug` output of tokens and OAuth config is redacted | CWE-532, A09 | unit | oauth.rs |
| SEC-003 | Error messages and logs never contain the access token, refresh token, client secret or auth code | CWE-532, A09 | http | client.rs, oauth.rs |
| SEC-004 | The bearer token is only sent over HTTPS to Google hosts; an upload session URL pointing anywhere else is refused | A01, CWE-918 (SSRF), CWE-200 | http | client.rs |
| SEC-005 | Drive query strings escape `'` and `\` in IDs (query injection) | A05 Injection, CWE-74 | unit | client.rs |
| SEC-006 | Drive file names are never trusted as paths: traversal names and separators are rejected before any file system call | CWE-22, CWE-23, A01 | integration | engine.rs |
| SEC-007 | Drive file names, owners and error text are shown in the UI as text, never as HTML | CWE-79 (XSS), A05 | ui | `ui/tests/ui.test.js` |
| SEC-008 | Generated `.gdlink.html` files escape the document name and link | CWE-79 | integration | engine.rs |
| SEC-009 | The `open_path` command only opens mirrored folders or the recovery folder | A01 Broken Access Control, CWE-862 | integration | src-tauri |
| SEC-010 | All IPC command inputs are validated in Rust (lengths, ranges, absolute paths), not only in the UI | TCASVS V4, ASVS V2, CWE-20 | integration | src-tauri |
| SEC-011 | Tauri CSP is set and strict: `default-src 'self'`, no `unsafe-inline` or `unsafe-eval` for scripts, `object-src 'none'` | A02 Misconfiguration, ASVS V3 | static | security_config.rs |
| SEC-012 | Capabilities are least-privilege: no `fs`, `shell` or `http` plugin, no wildcard permissions, only the main window | A02, TCASVS V1 | static | security_config.rs |
| SEC-013 | `freezePrototype` is on and `withGlobalTauri` is off | A02, CWE-1321 | static | security_config.rs |
| SEC-014 | No `unsafe` Rust in any crate (`unsafe_code = "forbid"`) | TCASVS V4, CWE-787/125/416 | static | workspace lints |
| SEC-015 | No `unwrap()`/`expect()`/`panic!` in non-test code paths that handle outside input | A10, CWE-248 | static | clippy config |
| SEC-016 | Dependency audit: no known-vulnerable Rust crates (RustSec) or npm packages (high or critical) | A03 Supply Chain, TCASVS V2 | static | `cargo audit`, `npm audit` |
| SEC-017 | Dependency policy: only crates.io sources, allowed licenses, no duplicate major versions of security-critical crates | A03 | static | `cargo deny check` (`deny.toml`) |
| SEC-018 | Lock files committed and used (`Cargo.lock`, `package-lock.json`); builds use `--locked` / `npm ci` | A03, A08 Integrity | static | CI + scripts |
| SEC-019 | TLS: rustls with certificate verification on; no option to turn it off in release builds | A04 Cryptographic Failures, TCASVS V6 | static | security_config.rs |
| SEC-020 | Files the app creates (config, state, token fallback, logs) are readable only by the user on Linux | CWE-276, CWE-732 | unit | config.rs, token_store.rs |
| SEC-021 | TOCTOU: the local file is re-checked right before it is overwritten or moved | CWE-367 | integration | engine.rs (SYNC-024) |
| SEC-022 | Large or hostile Drive responses (huge names, deep nesting, 100k entries) do not crash the app | A10, CWE-400, CWE-770 | integration | engine.rs |
| SEC-023 | Secret scanning: no client secrets, tokens or keys committed to the repo | A08, CWE-798 | static | `gitleaks` in CI (optional) |
| SEC-024 | Single instance: a second launch focuses the first, so two engines never sync the same folder at once | CWE-362 race | manual | checklist |
| SEC-025 | Threat model document exists and is reviewed per release | TCASVS V1 | manual | `docs/threat-model.md` |
| SEC-026 | The isolation hook allows exactly the commands the app registers (a command missing from the list is silently dropped, so its button waits forever) | CWE-754 | static | `src-tauri/tests/security_config.rs` (sec_014) |

## 8b. OAuth client configuration (no setup screen)

| ID | Test | Type | Where |
|---|---|---|---|
| CRED-001 | `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET` in the process environment take priority | unit | `src-tauri/tests/service.rs` |
| CRED-002 | `.env` parsing: comments, blank lines, `export`, quotes, Windows line endings; the first existing file is used | unit | service.rs |
| CRED-003 | Values embedded at build time from the repo `.env`, then a client saved by an older version, are used as fallbacks | unit | service.rs |
| CRED-004 | Invalid or empty values are skipped, never used | unit | service.rs |

## 6b. Ownership transfer (v0.2.0)

Sources: Drive API "Transfer file ownership" (consumer accounts: `role=writer` + `pendingOwner=true`,
then the recipient sets `role=owner` with `transferOwnership=true`; not for shared drives), Drive API
usage limits (quota units), Drive "Resolve errors" (`sharingRateLimitExceeded` is linked to email
limits), Google Cloud "Manage App Audience" (Testing: at most 100 test users; authorizations expire
after 7 days).

| ID | Requirement | Kind | Where |
|---|---|---|---|
| OWN-001 | "Everything" offers every item the sender owns in the tree (folders and files); items owned by others are left out and counted; nothing changes owner until accepted | integration | gds-core ownership.rs |
| OWN-002 | "This folder only" offers just the folder | integration | gds-core ownership.rs |
| OWN-003 | Work goes in batches (default 1000, never above 1000) with a wait between batches (default 10 min); both settable in Settings (1–1000, 1–1440 min) | integration + ui | gds-core ownership.rs, `src-tauri` service tests, ui.test.js |
| OWN-004 | When Drive reports the sharing limit (`sharingRateLimitExceeded`), the client returns it at once (no quick retries), the job waits at least an hour and retries the same item; nothing is lost or marked failed | integration | gds-core ownership.rs, gds-drive ownership.rs |
| OWN-005 | The recipient accepts every offered item in "Everything"; items not offered are skipped | integration | gds-core ownership.rs |
| OWN-006 | Accepting "This folder only" leaves the rest offered, to accept later | integration | gds-core ownership.rs |
| OWN-007 | A sign-in problem (incl. the 7-day expiry in Google's Testing mode) pauses the job with a message; signing in again resumes it | integration | gds-core ownership.rs, `src-tauri` ownership tests |
| OWN-008 | If Drive ignores the request (e.g. Workspace↔personal), the job stops after the first item instead of sending thousands of emails | integration | gds-core ownership.rs |
| OWN-009 | Jobs are saved and continue after a restart without redoing finished items | integration | gds-core ownership.rs |
| OWN-010 | Items that fail are listed with the reason; the rest continue | integration | gds-core ownership.rs |
| OWN-011 | Cancel stops all further requests; the email address is checked | integration | gds-core ownership.rs |
| OWN-012 | Drive requests: offer = PATCH permission `{role: writer, pendingOwner: true}`; accept = PATCH own permission `{role: owner}` with `transferOwnership=true`; the recipient's permission is reused (also when inherited) or created as writer without an email; "offered to me" comes from `capabilities.canAcceptOwnership` and a folder property GD Sync sets | integration | gds-drive tests/ownership.rs |
| OWN-013 | Pause and Cancel take effect before the next item, also in the middle of a batch | integration | gds-core ownership.rs |
| OWN-014 | The app runs one job at a time in the background, keeps them on disk, and allows removing only finished, failed, cancelled or paused jobs | integration | `src-tauri` ownership tests |
| OWN-015 | Ownership tab: give a folder (owned folders only; email; "This folder only" / "Folder and everything inside" confirmation, server errors shown in the dialog), offers to accept with the same two choices, and per-transfer progress, next batch time, failures, Pause / Resume / Cancel / Remove | ui | ui.test.js |
| OWN-016 | End to end with two real personal Google accounts: give a 3-level folder with 1500 files, accept everything on the other account, check owners in Drive; check the emails received | manual | checklist |
| OWN-017 | Left-out items are listed with name, owner and why (not yours / already the recipient's / already yours / not offered to you), up to 2,000 per transfer with the full count always kept; the Ownership tab loads the list only when opened, shows 100 at a time, keeps it open and scrolled where the user left it across refreshes (unchanged transfer cards are not redrawn) and opens each item in Drive as the right account | unit + ui | `gds-core` ownership tests, ui.test.js |
| OWN-018 | Send again / Accept again on a finished, failed or cancelled transfer (after a confirmation) starts a new transfer of the same folder, person, scope and account; a send skips items already offered to the recipient (read from the item's permissions), so only items you own that were not offered yet get a request; an accept takes only what is still offered; not allowed while the folder is already being transferred | unit + integration + ui | `gds-core` and `gds-drive` ownership tests, ui.test.js |
| NET-022 | Drive quota units are counted per request (read 5, list 100, edit 50, download 200) and one client stays under 250,000 units per rolling minute (Google allows 325,000 per user), waiting instead of going over; sync and ownership share the budget | integration | gds-drive tests/ownership.rs |

## 9. User interface (ISO 25010: interaction capability; WCAG 2.2 AA)

| ID | Test | Type | Where |
|---|---|---|---|
| UI-001 | First run shows only "Sign in with Google" (never a credentials form); sign-in opens the system browser and, once Google redirects back, the main tabs appear; sign-in errors stay on that screen; a build without an OAuth client explains how to add one | ui | `ui/tests/ui.test.js` |
| UI-002 | Folder list shows name, owner, local path, status badge, last sync summary and error text | ui | ui.test.js |
| UI-003 | View-only Drive folders are greyed out and cannot be picked | ui | ui.test.js |
| UI-004 | Add-folder flow sends the chosen Drive folder ID and the picked local path | ui | ui.test.js |
| UI-012 | Add-folder dialog works like Drive's Move dialog: current-location breadcrumb, Suggested / Starred / All locations tabs, My Drive / Shared drives / Computers / Shared with me, search, open on double-click, select the folder being viewed | ui | ui.test.js |
| UI-013 | Activity tab pages through events newest first with 50 / 100 / 300 per page, Previous / Next and a page count; the choice is kept | ui + integration | ui.test.js, `src-tauri` runner tests |
| UI-014 | Each syncing folder shows a live status line (stage, counts, data left, transfers running) and a progress bar | ui | ui.test.js |
| UI-015 | A "Skipped" notice for the same file and reason appears once in Activity, not on every re-check (also after a restart) | integration | `src-tauri` runner tests |
| UI-017 | Tauri's isolation iframe (`#__tauri_isolation__`) is hidden by the app's own stylesheet, so no empty box appears in production builds where the strict CSP blocks Tauri's runtime style | ui + manual | ui.test.js; checklist (release build, every tab) |
| UI-018 | While files transfer, each syncing folder lists the files moving now (up to 8, then "+ N more"): direction, file name, its folder, bytes moved of size with percent, and a bar; uploads and downloads count real bytes (resent chunks count up from what Drive already holds) and refresh about every 0.4 s even when nothing finishes; overall bytes include files still moving | integration + ui | progress.rs, client.rs (net_019), ui.test.js |
| UI-019 | Conflicts tab (count badge) lists each conflict with both versions (device, size, time; "Show in folder" reveals without opening). Keep newer deletes only the saved older copy; Keep older (confirmed) puts it back stamped newest so it syncs everywhere, leaving no temp file; Keep both moves it next to the file as "name (from DEVICE).ext" (numbered if taken); "Keep the newer version of all" (confirmed). Paths outside the mirrored folder or recovery folder are refused. Records survive restarts, vanish when the saved copy is cleaned up, and conflicts from before this version are rebuilt from the activity log | integration + ui | engine.rs, `src-tauri` conflicts tests, ui.test.js |
| UI-020 | Google Drive-style layout: sidebar (Add folder button; Home, Sync activity, Folders, Ownership, Conflicts, Devices, Settings), top bar (search, pause/resume all, settings, account menu with name, storage use, Manage storage, Sync now, Sign out, Quit). Home: "Syncing…" with files left and time left from the measured speed, yellow "N errors · View" banner, the top 3 moving files with ring progress, "You're all caught up!" or what needs attention, quick links (Add folder, Open Drive web, Give a folder, Preferences). Sync activity: every moving and waiting file (Name, File size, ring Status; "Upload will begin shortly") with 25/50/100 rows per page and first/previous/next/last, then History. Search filters folders, files and history. Pause stops all folders and survives restarts | ui + integration | ui.test.js, progress.rs, `src-tauri` runner tests |
| UI-021 | Home status: the loop icon is blue when idle, green and turning while syncing, red while conflicts wait to be resolved (turning if syncing too), grey pause icon when paused; the line under the title adds "N conflicts to resolve". Nothing in the UI ever prints "null" for an empty slot (status card, conflicts list) | ui | ui.test.js |
| UI-005 | Settings form sends all values; server-side errors are shown next to the form | ui | ui.test.js |
| UI-006 | Activity table shows time, folder, action, file and device | ui | ui.test.js |
| UI-007 | Devices tab marks this computer | ui | ui.test.js |
| UI-008 | Every input has a label; every button has text; tabs work with the keyboard | ui | ui.test.js |
| UI-009 | Colour contrast meets WCAG 2.2 AA in light and dark mode | manual | checklist |
| UI-010 | Closing the window hides it to the tray; the tray menu can open the window, sync now and quit | manual | checklist |
| UI-011 | "Start when I log in" adds and removes the autostart entry, and autostart launches hidden in the tray | manual | checklist |

## 10. Performance and resources (ISO 25010: performance efficiency)

| ID | Test | Type | Where |
|---|---|---|---|
| PERF-001 | Idle check with no changes does not list Drive (uses the change log and the saved Drive tree, SCALE-001) and does not re-hash files | integration | `src-tauri` runner tests |
| PERF-002 | Unchanged files are not re-hashed on each run (size + mtime fast path) | integration | engine.rs |
| PERF-003 | 2,000-file first sync finishes under 10 s against the fake Drive | integration | engine.rs (SYNC-027) |
| PERF-004 | Idle memory under 150 MB and CPU near 0% with 3 pairs | manual | checklist |
| PERF-005 | Downloads stream to disk; memory does not grow with file size (1 GB file) | manual | checklist |
| PERF-006 | MD5 checks run on worker threads, so hashing a big file never stalls the other parallel transfers; identical files still match without transfer | integration | progress.rs |
| PERF-007 | Progress is reported for every stage (scan, list, folders, check, transfer) in order, with file and byte counts; UI refreshes are throttled (~0.7 s) and progress clears after the run | integration | progress.rs, `src-tauri` runner tests |
| PERF-008 | The Drive tree is listed one depth level at a time, 10 folders at once, and a deep and wide tree is listed completely | integration | progress.rs |
| PERF-009 | Folders that exist only locally are created on Drive level by level, 8 at once, each exactly once, before any upload is queued; a second device mirrors the tree | integration | progress.rs |

## 10b. Fewer Drive calls (saved Drive tree + change log)

| ID | Test | Type | Where |
|---|---|---|---|
| SCALE-001 | Each Drive folder is listed once; after that Drive's change log keeps the saved tree current: a new, edited, renamed or trashed file on Drive syncs with no folder listing, and a folder made on the web is listed once (only that folder) | integration | `gds-core` remote_index tests |
| SCALE-002 | GD Sync's own uploads and new folders go into the saved tree at once (a local check right after never mistakes them for deletions), and when the change log reports them they wake nothing | integration | `gds-core` remote_index tests |
| SCALE-003 | Changes elsewhere in Drive (outside every mirrored folder) are ignored | integration | `gds-core` remote_index tests |
| SCALE-004 | A folder moved out of a mirrored folder is gone locally; moved back in, its contents are listed again; a trashed folder takes its contents with it | integration | `gds-core` remote_index tests |
| SCALE-005 | The saved tree and its change-log position survive a restart (no folder listed again); a damaged or missing file means listing again, never a wrong tree | integration | `gds-core` remote_index tests |
| SCALE-006 | Change-log rules: same details = nothing to do; new details, removal, trash, rename of the mirrored folder itself wake that folder only | unit | `gds-core` remote_index tests |
| SCALE-007 | The Drive client reads the change log with every item's full details (same fields as a listing), follows pages, includes removed items and shared drives, skips changes to a shared drive itself | integration | `gds-drive` client tests |
| SCALE-008 | This computer's folders are checked 3 s after the last check finished, with no Drive call unless something changed locally; a local change uploads without listing Drive; Drive's change log is read every `interval_secs` (default 60) | integration | `src-tauri` runner tests |
| SCALE-009 | The saved tree is kept across restarts by the runner; changes made while the app was closed come from the change log; every folder is listed in full once a day or when the change log can't be used | integration | `src-tauri` runner tests |

## 11. Code quality and maintainability (ISO 25010: maintainability)

| ID | Check | Type | Command |
|---|---|---|---|
| QA-001 | Formatting | static | `cargo fmt --all --check` |
| QA-002 | Clippy, all targets, warnings are errors (pedantic set enabled as warnings) | static | `cargo clippy --workspace --all-targets -- -D warnings` |
| QA-003 | JavaScript lint | static | `npm run lint` |
| QA-004 | Line coverage ≥ 80% for `gds-core` and `gds-drive` | static | `cargo llvm-cov` |
| QA-005 | Public items documented (`missing_docs` warns) | static | workspace lints |
| QA-006 | Builds on Ubuntu and Windows from a clean checkout with locked dependencies | static | CI matrix |
| QA-007 | Release build of the app bundles (`.deb`, `.AppImage`, `.msi`/`.exe`) | manual | `npm run tauri build` |

## 12. Install, upgrade, uninstall

| ID | Test | Type |
|---|---|---|
| PKG-001 | Install from `.deb` on Ubuntu 24.04/26.04 and from `.AppImage` on another distro | manual |
| PKG-002 | Install from `.msi`/NSIS `.exe` on Windows 10/11 (WebView2 present) | manual |
| PKG-003 | Upgrading keeps settings, pairs, sign-in and sync state | manual |
| PKG-004 | Uninstall removes the app; settings and recovery files are kept unless the user deletes them | manual |

### Multiple accounts (0.3.0)

| ID | Test | Level | Where |
|---|---|---|---|
| ACC-001 | Accounts get random IDs; at most 10; signing in to a known account (Google ID first, then email) updates it instead of adding one | unit | `gds-core` config tests |
| ACC-002 | Each folder pair and ownership job records its account; unowned pairs/jobs from 0.2 are assigned to the first account; removing an account keeps its folders | unit | `gds-core` config, ownership tests |
| ACC-003 | Tokens are stored per account (`google-account:<id>` / `tokens/<id>.json`); the 0.2 single sign-in migrates to the first account offline | unit | `gds-drive` accounts tests |
| ACC-004 | Per-account 250,000 units/min plus shared 800,000 units/min across accounts | unit | `gds-drive` quota tests |
| ACC-005 | Profile picture only from googleusercontent.com over https, size-capped, fetched without the token | unit | `gds-drive` accounts tests |
| ACC-006 | One signed-out account pauses only its own folders and transfers; disconnect revokes and deletes its sign-in; re-adding resumes its folders | integration | `src-tauri/tests/accounts.rs` |
| ACC-007 | Account menu: picture, other accounts, Add account, Disconnect, legal links; Quit in Settings; no Sync now in the popup; account chips and selectors | ui | ui.test.js (UI-030) |
| ACC-008 | IPC commands pass the account ID | ui | api.test.js |
| ACC-009 | End to end with two real accounts, see the checklist | manual | checklist |

### Sync exceptions (0.4.0)

| ID | Test | Level | Where |
|---|---|---|---|
| EXC-001 | Rule parsing cleans and validates folder, file, extension and name values (slashes, `*.`, `..`, empty, too long) | unit | `gds-core/tests/exclude.rs` |
| EXC-002 | An absolute path inside the pair's local folder becomes a relative path | unit | `gds-core/tests/exclude.rs` |
| EXC-003 | Matching: folder rules cover everything inside and not look-alike prefixes; extensions at any depth, any case; names for files and folders; file rules exact | unit | `gds-core/tests/exclude.rs` |
| EXC-004 | Path rules follow the computer's letter-case rules | unit | `gds-core/tests/exclude.rs` |
| EXC-005 | Duplicate rules are not added twice; at most 200 rules | unit | `gds-core/tests/exclude.rs` |
| EXC-010 | Excluded local items are not uploaded, excluded Drive items are not downloaded or created locally, nothing excluded is touched | integration | `gds-core/tests/exclude.rs` |
| EXC-011 | Editing an excluded file does not sync it | integration | `gds-core/tests/exclude.rs` |
| EXC-012 | Excluding something already synced deletes nothing on either side, stops safety-stop false alarms and later edits do not travel | integration | `gds-core/tests/exclude.rs` |
| EXC-013 | Removing a rule syncs the held-back items in both directions | integration | `gds-core/tests/exclude.rs` |
| EXC-014 | A Drive folder holding only excluded items is not trashed when the local folder is deleted | integration | `gds-core/tests/exclude.rs` |
| EXC-015 | The cheap "did anything change locally" check ignores excluded files | integration | `gds-core/tests/exclude.rs` |
| EXC-020 | add/remove rule commands, repeat is not an error | unit | `src-tauri/tests/excludes.rs` |
| EXC-021 | Bad input or an unknown pair changes nothing | unit | `src-tauri/tests/excludes.rs` |
| EXC-022 | Settings with rules round-trip; 0.3 settings without rules load | unit | `src-tauri/tests/excludes.rs` |
| EXC-023 | A picked item must be inside the mirrored folder: inside works (relative `/` path), outside, a look-alike sibling, a parent, the folder itself and a missing item are refused with a message | unit | `src-tauri/tests/excludes.rs` |
| EXC-024 | A link inside the folder that points outside is refused | unit | `src-tauri/tests/excludes.rs` |
| EXC-030 | Exceptions dialog: list, folders and files are picked (not typed), cancelling changes nothing, an outside pick shows an alert and adds nothing, file types/names typed, remove, Done closes | ui | ui.test.js (UI-040) |
| EXC-031 | IPC names and argument keys for add/remove | ui | api.test.js |
| EXC-040 | End to end with a real Drive folder, see the checklist | manual | checklist |
| EXC-041 | An exception added while a sync is running applies at once: folders not yet created on Drive, files not yet compared, and queued uploads and downloads inside it are dropped (a transfer already running finishes); nothing is deleted on either side, and the next run leaves the item alone. Without a live source the run keeps the rules it started with | integration | `gds-core` exclude tests |

### Deletions and restores (0.4.1)

| ID | Test | Level | Where |
|---|---|---|---|
| SYNC-040 | A local deletion is saved in the state file before the Drive copy is trashed (checked at every trash event) | integration | `gds-core/tests/restore.rs` |
| SYNC-041 | A deletion on Drive is saved in the state file before the local copy is moved to recovery | integration | `gds-core/tests/restore.rs` |
| SYNC-042 | A file deleted here, trashed on Drive and then restored there is downloaded again, not trashed, and stays | integration | `gds-core/tests/restore.rs` |
| SYNC-043 | A file trashed on Drive (copy moved to recovery) and then restored there comes back here | integration | `gds-core/tests/restore.rs` |

