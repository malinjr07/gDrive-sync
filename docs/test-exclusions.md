# Test Exclusions — for your audit

These are test areas from the same standards (OWASP Top 10:2025, OWASP ASVS 5.0, OWASP TCASVS 5.0,
CWE Top 25 2025, ISO/IEC 25010:2023, OWASP MASVS) that I judged **not relevant** to GD Sync's desktop
phase. Each row says why. If you disagree with any line, tell me its ID and I'll turn it into a test.

Status column: **Excluded** = does not apply to this app's design. **Deferred** = applies to a later
phase (mobile, ownership transfer, public release) and will be added then. **Covered by design** = the
weakness cannot occur because of a design choice, and a static check enforces that choice instead of a
runtime test.

## A. No server, no database, no web sessions

| ID | Area (source) | Status | Why |
|---|---|---|---|
| X-001 | SQL injection, CWE-89 (Top 25 #2) | Excluded | No SQL database. State is JSON files. |
| X-002 | NoSQL / LDAP / XPath injection (ASVS V1) | Excluded | None of these are used. |
| X-003 | OS command injection, CWE-78 | Covered by design | The app never builds shell commands from data. The only process launched is the OS "open" handler through the Tauri opener plugin, with paths restricted by SEC-009. |
| X-004 | Cross-site request forgery, CWE-352 (Top 25 #3) | Excluded | No HTTP server inside the app; the UI talks to Rust through Tauri IPC, which a web page cannot reach. (The earlier Go prototype had a localhost server; this design removes it.) The OAuth loopback callback is protected by `state` (AUTH-004). |
| X-005 | Session management: cookies, session fixation, session timeout (ASVS V7) | Excluded | No user sessions or cookies. |
| X-006 | Password storage, password policy, credential stuffing (ASVS V6) | Excluded | The app never sees a password; Google handles sign-in in the browser. |
| X-007 | Multi-factor authentication (ASVS V6) | Excluded | Handled by the user's Google account. |
| X-008 | Account registration, recovery, lockout (ASVS V6) | Excluded | No accounts of our own. |
| X-009 | Server HTTP security headers (HSTS, X-Frame-Options, cookies flags) (ASVS V3) | Excluded | No server. The webview's CSP is tested instead (SEC-011). |
| X-010 | Server-side request forgery from user-supplied URLs (A01:2025 includes SSRF) | Excluded, partly | The app never fetches a URL the user types. Pasted Drive links are parsed for an ID only (PAIR-008). The one related risk, an upload session URL from a response, is tested (SEC-004). |
| X-011 | Rate limiting / anti-automation of our own API (ASVS V2) | Excluded | No public API. |
| X-012 | Load, stress and scalability testing of a backend (ISO 25010 capacity) | Excluded | No backend. Client-side volume is tested (SYNC-027, SEC-022). |
| X-013 | Database backup and restore | Excluded | No database. |
| X-014 | Multi-tenant isolation / authorization between users (A01) | Excluded | One user per install; Google enforces access to files. |

## B. Protocols and features GD Sync does not use

| ID | Area (source) | Status | Why |
|---|---|---|---|
| X-020 | WebRTC (ASVS V17) | Excluded | Not used. |
| X-021 | WebSockets (ASVS V4) | Excluded | Not used. |
| X-022 | GraphQL (ASVS V4) | Excluded | Not used. |
| X-023 | OAuth / OIDC **authorization server** and **resource server** requirements (ASVS V10) | Excluded | GD Sync is only an OAuth client; Google is the server. Client requirements are covered (AUTH-*). |
| X-024 | OpenID Connect ID token validation (ASVS V10) | Excluded | The app requests no ID token; it reads the email from the Drive API. |
| X-025 | JWT signing and validation (ASVS V9) | Excluded | No JWTs are created or validated by the app. |
| X-026 | XML parsing, XXE, CWE-611 | Excluded | No XML is parsed. |
| X-027 | File **upload to our server**, antivirus scanning of uploads (ASVS V5) | Excluded | Files go only to the user's own Drive. |
| X-028 | Server-side template injection | Excluded | No templates rendered server-side. |
| X-029 | Deserialization of untrusted objects into code (CWE-502) | Covered by design | Only JSON into plain data structs with serde; no polymorphic or code-loading deserialization. Corrupted input is tested (SAFE-007, SET-004). |
| X-030 | Email / SMS / push notification security | Excluded | The app sends none. |
| X-031 | Payments, PCI DSS | Excluded | Subscription and ads were dropped. |
| X-032 | Ad SDK privacy and policy compliance | Deferred | Only if ads come back. |
| X-033 | Cryptographic key management, encryption at rest of synced files (TCASVS V5) | Excluded, partly | The app does not encrypt files; it relies on Google and the OS. Token storage is covered (SEC-001). MD5 is used only to compare files with Drive (Drive's own checksum), not for security. |
| X-034 | Random number quality for keys | Excluded, partly | Only PKCE verifier, OAuth `state` and device ID need randomness; they use the OS CSPRNG and are tested for format and uniqueness (AUTH-001). |
| X-035 | Auto-update signing and update channel (Tauri updater) | Deferred | No auto-updater in v1. Required before public release. |
| X-036 | Code signing of Windows/macOS binaries | Deferred | Needs certificates (and the Apple Developer account for macOS). |

## C. Memory-safety weaknesses from CWE Top 25

| ID | Area (source) | Status | Why |
|---|---|---|---|
| X-040 | Out-of-bounds write / read (CWE-787, CWE-125) | Covered by design | Safe Rust only; `unsafe_code = "forbid"` is a workspace lint (SEC-014). |
| X-041 | Use after free (CWE-416), double free, NULL dereference (CWE-476) | Covered by design | Same as above. |
| X-042 | Integer overflow (CWE-190) | Covered by design, partly | Sizes use `u64`; debug builds and tests panic on overflow; clippy's arithmetic lints are on as warnings. |
| X-043 | Fuzzing native parsers (cargo-fuzz) | Deferred | The only parsers are serde_json and the tiny OAuth callback query parser; fuzzing them is optional (needs nightly Rust). A property test covers the sync engine instead (SYNC-026). |
| X-044 | Miri undefined-behaviour checks | Excluded | Meaningful only with `unsafe` code, which is forbidden. |

## D. Platforms and phases not in this build

| ID | Area (source) | Status | Why |
|---|---|---|---|
| X-050 | OWASP MASVS (Android and iOS security) | Deferred | Mobile phase. |
| X-051 | macOS: Gatekeeper, notarization, Keychain prompts, APFS case rules | Deferred | You run macOS from source for now; tests will be added with the macOS build. |
| X-052 | Recursive ownership transfer (sharing quota, pending-owner acceptance) | Deferred | Phase 2 feature. |
| X-053 | Google Workspace accounts, shared drives | Deferred | Gmail only for v1. |
| X-054 | Real Google Drive end-to-end tests in CI | Deferred | Needs a dedicated test Google account and stored credentials. Covered for now by the fake Drive and the local mock server; the manual checklist covers a real account. |
| X-055 | Proxy servers and corporate TLS interception | Deferred | reqwest honours system proxy settings; not tested until a user needs it. |

## E. Quality characteristics that do not apply

| ID | Area (source) | Status | Why |
|---|---|---|---|
| X-060 | Safety (ISO/IEC 25010:2023, new characteristic: risk of harm to people or the environment) | Excluded | Software with no physical effect. |
| X-061 | Localization / translation testing | Deferred | English only in v1. |
| X-062 | Right-to-left layout | Deferred | With localization. |
| X-063 | Browser compatibility matrix | Excluded | The UI runs only inside the OS webview (WebView2 on Windows, WebKitGTK on Linux), not in users' browsers. |
| X-064 | SEO, analytics, cookie consent | Excluded | Not a website. |
| X-065 | Mutation testing (cargo-mutants) | Deferred | Useful once the test suite is stable; optional. |
| X-066 | Privacy policy and Google OAuth verification evidence | Deferred | Needed before a public release with a shared client ID; not a code test. |
