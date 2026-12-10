# Threat Model (v1, desktop)

Method: STRIDE over the data flows below. Review on every release (SEC-025).

## Assets
1. The user's Google refresh token (full Drive access).
2. The user's files, locally and on Drive.
3. The OAuth client secret (low value for desktop clients, but still not to be leaked in logs).

## Trust boundaries and data flows
```
[Webview UI] --Tauri IPC--> [Rust core] --HTTPS--> [Google OAuth / Drive API]
                                 |
                                 +--> local file system (mirrored folders, recovery, app data)
[System browser] --loopback 127.0.0.1:<random>--> [Rust OAuth callback listener]
```

## Threats and controls

| STRIDE | Threat | Control | Tests |
|---|---|---|---|
| Spoofing | Another local process hits the OAuth callback with its own code | Random port, single use, `state` check, PKCE | AUTH-004, AUTH-006 |
| Spoofing | A web page in the webview calls IPC | No remote content loaded; strict CSP; least-privilege capabilities; isolation-ready config | SEC-011..013 |
| Tampering | Malicious Drive file name writes outside the mirrored folder | Names validated before any path join; `.`/`..`/separators rejected | SEC-006, NAME-003 |
| Tampering | Malicious device name in file properties escapes the recovery root | Sanitized path components | NAME-006 |
| Tampering | Symlink in mirrored folder redirects writes | Symlinks are not followed | NAME-008 |
| Repudiation | User cannot tell which device changed a file | Device properties on every upload; activity log | DEV-001..003 |
| Information disclosure | Token in logs or error messages | Redacted Debug; errors carry no secrets | SEC-002, SEC-003 |
| Information disclosure | Token readable by other users | OS keychain; 0600 fallback | SEC-001, SEC-020 |
| Information disclosure | Bearer token sent to a non-Google host | Host allow-list on authorized requests | SEC-004 |
| Denial of service | Huge listings or names crash the app | Bounded handling; no panics on input | SEC-022 |
| Denial of service | Mass deletion after a disk is unplugged | Safety stop | SAFE-001..003 |
| Elevation of privilege | XSS in UI from file names then IPC abuse | Text-only rendering, CSP, frozen prototypes | SEC-007, SEC-013 |
| Elevation of privilege | Script in the UI gives away the user's folders | Ownership commands only via the isolation allow-list; text-only rendering and CSP keep untrusted text from running; every transfer needs an explicit two-button confirmation; nothing moves until the recipient accepts; transfers can be cancelled | SEC-007, OWN-011, OWN-015 |
| Tampering | A shared folder's "offered to you" property is forged by someone else | It only lists the folder; accepting still needs the user's confirmation and Drive's own `canAcceptOwnership`; items not offered are skipped | OWN-005, OWN-012 |
| Denial of service | Thousands of ownership emails get the account rate-limited or flagged | Batches of at most 1000 with a wait; one-hour pause on `sharingRateLimitExceeded`; stop after the first item if Drive ignores the request; quota pacing | OWN-003, OWN-004, OWN-008, NET-022 |
| Supply chain | Vulnerable or malicious dependency | cargo-audit, cargo-deny, npm audit, lock files | SEC-016..018 |

## Added in 0.3.0 (several accounts)

- **Token isolation.** Each account's sign-in lives under its own random ID in the OS keychain or a `tokens/<id>.json` file (owner-only permissions). Disconnect revokes and deletes it.
- **No cross-account actions.** Every folder pair and job carries its account ID; a runner only touches its own account's pairs.
- **Quota.** Per-account and shared budgets keep several accounts from exhausting Google's limits.
- **Profile picture.** Fetched by Rust only from `googleusercontent.com` over https, without the token, size-capped and handed to the UI as a `data:` URL, so the CSP stays `img-src 'self' data:`.
- **Legal links.** Opened only if they are https URLs.

## Added in 0.4.0 (sync exceptions)

- **Exceptions never delete.** Excluded items are invisible to the engine on both sides, so no rule can cause a delete, trash or recovery move. Excluding already-synced items only forgets their saved state.
- **Rules are data, not patterns.** Only exact paths, extensions and names are matched (no globs or regular expressions), values are length-limited, cleaned and checked for `..`, so a rule cannot reach outside the mirrored folder.
- **Trash protection.** A Drive folder that holds excluded items counts as non-empty and is not trashed when its local twin disappears.

