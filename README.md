# GD Sync

Open-source, two-way Google Drive folder mirroring for **Ubuntu (and other Linux distros) and Windows**,
running quietly in the system tray. macOS, Android and iOS come later.

Built with **Tauri 2**: the sync engine and Google client are Rust, the settings window is plain
JavaScript.

## What it does

- **Mirror any Drive folder to any local folder.** Pick a folder in My Drive, or one shared with you
  with edit access, and a folder on this computer. Changes flow both ways.
- **One folder on every computer.** Sign in with the same Google account on each computer and mirror
  the same Drive folder. Unlike Google's own app, there is no per-computer "Computers" container.
- **Knows which device changed what.** Every upload stores the device name, device ID and sync time on
  the Drive file. The Devices and Activity tabs show it.
- **Newest wins, nothing is lost.** When two computers change the same file, the newest version wins.
  The other version goes to the recovery folder as
  `Recovery/<PCNAME>-<YYYY-MM-DD>/<folder>/<path>/<name> (synced <YYYY-MM-DD HH-MM-SS>).<ext>`.
  Files deleted on Drive are kept there too. You choose the recovery folder and how long files are kept.
- **Safety stops.** If a mirrored folder suddenly looks empty (an unplugged disk, a wrong folder), sync
  stops instead of deleting everything on the other side.
- **Google Docs, Sheets and Slides** appear as small `.gdlink.html` files that open the document.

- **Sync exceptions (v0.4.0).** Per folder, leave out a folder, a file, a file type or a name
  (like `node_modules`). Excluded items are not downloaded, not uploaded and never deleted, on
  either side; changing a rule syncs right away.
- **Several Google accounts at once (v0.3.0).** Add up to 10 accounts from the account menu (your
  picture, top right). Each account syncs its own folders at the same time; if one is signed out,
  only its folders wait. Disconnect removes an account's sign-in but never touches your files, and
  its folders resume when you add the account again. Privacy policy and Terms of service are in
  `PRIVACY.md` and `TERMS.md` (override the menu links with `GDS_PRIVACY_URL` / `GDS_TERMS_URL` in `.env`;
  they are templates, not legal advice).
- **Give a whole folder tree to another Google account (v0.2.0).** Google transfers ownership one
  item at a time, so giving away a folder normally leaves everything inside it with you. In the
  **Ownership** tab, pick a folder you own and the new owner's email, then choose *this folder only* or
  *the folder and everything inside*. GD Sync sends a request for every item you own in it. The new
  owner sees the offer in their own GD Sync (or Google Drive) and accepts the folder only or
  everything, the same way. Requests go out in batches (1000 by default, with a 10-minute wait in
  between, both adjustable in Settings) to stay under Google's sharing limits; transfers resume after
  restarts and sign-ins. Ownership moves only between personal Google accounts (or within one
  Workspace organisation), and never for items in shared drives.

Planned: Android and iOS.

## Google setup (about ten minutes, once)

GD Sync signs in with **your own** Google Cloud OAuth client (set once by whoever builds the app), so
files travel only between each computer and Google.

1. Open <https://console.cloud.google.com/>, create a project, and enable the **Google Drive API**.
2. **OAuth consent screen**: choose *External*, fill in the app name and your email, add the scope
   `.../auth/drive`, and add your Google account as a test user. Then **Publish app** so sign-ins do not
   expire after 7 days (an unverified app shows a warning screen and allows up to 100 users, which is
   fine for personal use).

   While the app stays in **Testing**: only the (at most 100) test users can sign in, so add the
   account that will *receive* a folder as a test user too; and Google signs everyone out after
   7 days. GD Sync then pauses syncing and ownership transfers and carries on after you sign in again.
   API quotas are the same in Testing and in production: 325,000 quota units per minute per user and
   1,000,000 per project (a change costs 50 units, a listing 100). GD Sync keeps itself to 250,000
   units per minute per user.
3. **Credentials → Create credentials → OAuth client ID → Desktop app.** Copy the client ID and secret.
4. Copy `.env.example` to `.env` in the project folder and fill in `GOOGLE_CLIENT_ID` and
   `GOOGLE_CLIENT_SECRET`. They are built into the app, so users only ever see **Sign in with Google**.
   (`.env` is git-ignored. Desktop OAuth client secrets are not treated as confidential by Google.)
   You can also override them at run time with environment variables of the same names.
5. Start GD Sync and click **Sign in with Google**. Your browser opens Google's sign-in page; when you
   finish, the app moves straight to your folders.

## Development

See [TESTING.md](TESTING.md) for installing the tools, running every check, and building installers.

```
crates/gds-core    Sync engine, recovery folder, state, settings (no network code)
crates/gds-drive   OAuth (loopback + PKCE), keychain token store, Drive v3 client
src-tauri          Tauri app: tray, autostart, IPC commands, background runner
ui                 Settings window (vanilla JS) and its tests
ui-isolation       Tauri isolation-pattern hook (filters IPC calls)
docs               Test catalogue, exclusions, manual checklist, threat model
scripts            run-all-tests.sh / run-all-tests.ps1
```

## Security notes

- Sign-in follows RFC 8252 and RFC 9700: system browser, loopback redirect on 127.0.0.1, PKCE S256,
  `state` check.
- The refresh token is stored in the OS keychain (Windows Credential Manager / Linux Secret Service),
  with a private file as a fallback.
- The webview has a strict CSP, frozen prototypes, the isolation pattern and only `core:default`
  permissions. File dialogs, opening folders and autostart run in Rust.
- No `unsafe` Rust. TLS is rustls with certificate checks always on.
- Details: [docs/threat-model.md](docs/threat-model.md) and [docs/test-catalogue.md](docs/test-catalogue.md).

## License

Not chosen yet (MIT/Apache-2.0 or GPL-3.0).
