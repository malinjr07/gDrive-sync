# Manual Test Checklist

Use a spare Google account and test folders. Tick each line and note the result in
`test-reports/manual-results.md` (copy this file there).

## Setup
- [ ] Credentials screen accepts a Desktop OAuth client ID and secret.
- [ ] Sign-in opens the system browser (not a window inside the app). After consent, the app shows your email.

## Sync on two computers (Ubuntu + Windows)
- [ ] Add the same Drive folder on both computers. Files appear on both.
- [ ] Edit a file on Ubuntu → it appears on Windows within about one check interval.
- [ ] Edit the same file on both while one is offline → after reconnecting, the newest wins; the other is in `Recovery/<PCNAME>-<date>/`, with the sync time in its name.
- [ ] Devices tab on each computer lists both computers.
- [ ] Activity tab shows "Downloaded … from device: <other PC>".

## Edge cases
- [ ] NAME-009: create a path longer than 260 characters on Windows; it syncs.
- [ ] NAME-010: create `é` as NFD on Linux (`printf 'é'`) and NFC on Windows; result reported, no silent duplicate loop.
- [ ] Unplug the USB drive holding a mirrored folder → safety stop shown, nothing trashed on Drive.
- [ ] NET-015: start with no network → status "waiting/error", nothing deleted; reconnect → sync resumes.
- [ ] NET-016: sleep the laptop during a large upload; after wake, sync completes.
- [ ] A shared folder where you only have view access is greyed out in the picker.
- [ ] A Google Doc inside a mirrored folder appears as `<name>.gdlink.html` and opens the doc.

## Background running
- [ ] UI-010: closing the window hides it; tray icon stays; tray menu → Open, Sync now, Quit all work.
- [ ] UI-011: "Start when I log in" → log out and in → app starts hidden in the tray.
- [ ] SEC-024: launch the app a second time → the existing window comes forward; no second engine.

## Accessibility and look
- [ ] UI-009: check contrast in light and dark mode (any WCAG contrast checker).
- [ ] Keyboard only: Tab through every control; Enter/Space activates buttons.

## Performance
- [ ] PERF-004: with 3 pairs idle for 10 minutes, memory under 150 MB, CPU near 0%.
- [ ] PERF-005: sync a 1 GB file; memory stays flat.

## Install
- [ ] PKG-001 / PKG-002: install from the built packages.
- [ ] PKG-003: install a newer build over an older one; pairs and sign-in kept.
- [ ] PKG-004: uninstall; reinstall; settings still there.

## Ownership transfer (v0.2.0, OWN-016)

Use two personal Google accounts, both added as test users while the app is in Testing.

1. Account A: create `Transfer test/` with 3 levels of subfolders and about 1500 small files; put one
   file owned by someone else inside (shared to A with edit access).
2. A: Ownership → Choose a folder… → `Transfer test` → enter B's email → *Folder and everything inside*.
   Expect: "Finding items", then 1000 requests, then "next batch at …" about 10 minutes later, then
   the rest. The file A doesn't own is "left out".
3. B (another computer or after switching accounts): Ownership → *Offered to you* lists
   `Transfer test` from A → Accept… → *Folder and everything inside*. Expect batches the same way.
4. In Google Drive, check that every item's owner is B and A is an editor. Check B's inbox: one
   "shared a folder" email plus ownership emails.
5. Repeat with *This folder only* on both sides: only the folder changes owner.
6. Pause a running transfer, quit the app, start it again, Resume: it continues where it stopped.
7. Revoke the app's access (myaccount.google.com → Security → Third-party access) during a transfer:
   it pauses with "Sign in to Google again"; after signing in it continues.

## Several accounts (0.3.0)

1. Sign in with account A, add a folder. Account menu → Add account → sign in with B, add a folder as B.
   Both sync at the same time; folder cards show the account.
2. Add account again with A: no duplicate appears.
3. Revoke only B at myaccount.google.com: B's folders wait with a sign-in message; A keeps syncing.
4. Disconnect B in the menu: B's folders stay listed and paused; no files change. Add B again: they resume.
5. Upgrade a 0.2.0 install: it opens signed in, with one account owning all folders and transfers.
6. The menu shows your picture; Privacy policy and Terms of service open in the browser. Quit works from Settings and the tray.

## Sync exceptions (0.4.0)

1. Mirror a folder that has `Drafts/`, `a.tmp`, `notes.txt` and `src/node_modules/x.js` on this computer,
   and put `cloud.tmp` and `Drafts/c.txt` on Drive. Open *Exceptions* and add: Folder `Drafts` and File `notes.txt`
   (both picked with the Choose button), Type `tmp` and Name `node_modules` (typed).
   Try picking a folder outside the mirrored folder and the mirrored folder itself: a red message appears and nothing is added. A sync starts at once.
2. Drive gets `notes.txt` but none of the excluded local items. This computer does not get `cloud.tmp`
   or `Drafts/c.txt`. Nothing was deleted anywhere.
3. Edit `a.tmp` locally and `Drafts/c.txt` on Drive: neither change travels.
4. Remove the `tmp` rule: `a.tmp` uploads and `cloud.tmp` downloads within one sync.
5. Add a rule for something already synced (a file in Drive and here): both copies stay.
6. Delete a local folder whose Drive twin holds an excluded file: the Drive folder and that file stay.

