# Changelog

## Unreleased

### Ownership transfer

- **See what was left out.** A finished transfer that left items out now has a "N items left out: see
  which and why" list: each item's name (opens in Google Drive), its owner and the reason: someone
  else owns it, the recipient already owns it, it's already yours, or it wasn't offered to you.
- **Send again / Accept again.** Runs a finished transfer again. A send only asks for items you still
  own that aren't offered to the recipient yet, so nobody gets a second request for the same item;
  the card shows how many were already offered. An accept takes whatever is still offered to you.

### `.gdsignore`: leave things out like `.gitignore`

- Put a **`.gdsignore`** file at the top of a mirrored folder, written exactly like a `.gitignore`
  (`*.tmp`, `node_modules/`, `/build`, `**/cache`, `!keep.log`, `# comments`). Matching items are left
  alone on this computer and on Google Drive, the same way as exceptions.
- The file syncs with the folder, so every computer mirroring it uses the same patterns; a computer
  syncing the folder for the first time reads it from Drive before downloading anything.
- Edit it in the folder's **Exceptions** dialog (with a count of the patterns in use, and a starting
  file covering macOS, Windows and Linux clutter), or open it in your own text editor from there.

### Fewer calls to Google Drive

- **Drive folders are listed once, then kept current from Drive's change log.** Before, any change
  anywhere in your Drive (even GD Sync's own uploads), and a timer every 10 minutes, made every
  mirrored folder list all of its Drive folders again: thousands of calls for a large tree. Now GD Sync
  keeps a saved copy of each mirrored Drive tree and reads Google's change log, which lists exactly the
  items that changed, with their details. Only folders with real changes sync, changes elsewhere in
  your Drive are ignored, and GD Sync's own uploads don't wake anything. The saved tree survives
  restarts; every folder is still listed in full once a day as a safety check.
- **This computer's folders are checked every 3 seconds** (3 seconds after the last check finished),
  without any call to Drive unless something changed. A local change uploads right away, without
  listing Drive.
- **Google Drive is checked every 60 seconds** by default (Settings → *Check Google Drive for changes
  every*): one small change-log request per account. Folders that hit an error retry at that pace,
  not every few seconds.

### Fixed

- **An exception added during a sync was ignored until that sync finished.** A sync reads a folder's
  exceptions when it starts; one added while it was running (for example a `.git` folder spotted
  during a long first sync) did not stop that run from creating the folder's subfolders on Drive and
  uploading its files. A running sync now checks the current exceptions before each folder it
  creates and each file it compares or transfers, so a new exception takes effect at once.
- **The "left out" list of a transfer jumped back to the top** every few seconds. A refresh now only
  redraws transfers that changed, and a redrawn list keeps its scroll position.


## 0.4.1 (2026-12-10)

### Fixed

- **Files restored on Google Drive were trashed again.** Deletions are now written to the saved sync
  state *before* they are carried out (it used to be saved every 25 changes and at the end of a run).
  If GD Sync was stopped or restarted in the middle of a run, the saved state still listed files that
  had already been removed. After you restored them on Drive, the next run took them for "known file,
  deleted on this computer" and moved the restored copy back to the Drive trash. Now a file that is
  missing on one side and not in the saved state is treated as new and downloaded or uploaded.
- Files you restore on Drive ("Restore" in the trash) are downloaded again, and stay.

## 0.4.0 (2026-12-10)

### Fixed

- **Commands were silently blocked.** The security hook between the window and the app only knew the 0.2
  commands, so Add account, Disconnect, Privacy policy / Terms and the new exception pickers did nothing
  (their buttons waited forever). The list now matches the app's commands, and a test keeps it that way.

### New: sync exceptions

- **Leave things out of a mirrored folder.** Every folder card has an *Exceptions* button. Add a rule for
  a **folder** or a **file** (you pick it with the usual picker; picking
  anything outside the mirrored folder shows a warning and adds nothing), a **file type**
  (`tmp`, `psd`: any folder) or a **name anywhere** (`node_modules`, `Thumbs.db`: files or folders).
- **Both sides are left alone.** An excluded item is not downloaded from Drive, not uploaded from this
  computer, and never deleted or moved to recovery on either side.
- **Syncs right away.** Adding or removing a rule starts a sync at once. Removing a rule brings the
  items it held back into sync (the usual merge: missing items are copied, nothing is deleted).
- **Safe for what was already synced.** Excluding something that is already mirrored just stops
  syncing it: both copies stay where they are. A Drive folder that still holds excluded items is never
  trashed when its local copy is deleted.
- Rules belong to one folder pair, are kept in `config.json`, and are limited to 200 per folder.
  Names and file types ignore letter case; paths follow your computer's rules (case-insensitive on
  Windows and macOS).
- Upgrading from 0.3 needs nothing: existing folders simply have no exceptions.

## 0.3.0 (2026-12-10)

### New: several Google accounts at once

- **Up to 10 accounts per computer**, each with its own folders, syncing at the same time.
- **Add account / Disconnect** in the account menu (your picture, top right). Folder cards and
  transfers show which account they use when there is more than one.
- **Signing in again updates the account** instead of adding a copy (matched by Google's stable ID,
  then by email).
- **One account signed out stops only its own folders and transfers.** The others keep going.
- **Disconnect** revokes and deletes that account's sign-in. Its folders stay listed and paused, and
  continue when you add the account again. Your files are never touched.
- **Quota.** Each account gets 250,000 quota units per minute, and all accounts together share
  800,000 per minute.
- **Upgrading from 0.2** moves your existing sign-in to the first account and assigns all folders and
  transfers to it, offline.

### Also in this release

- The account menu shows your Google profile picture (downloaded by GD Sync from googleusercontent.com,
  without your sign-in token), plus links to the Privacy policy and Terms of service.
- **Quit** moved to Settings (it stays in the tray menu). **Sync now** is gone from the popup (it stays
  in the tray menu).
- Added `PRIVACY.md` and `TERMS.md`. `GDS_PRIVACY_URL` and `GDS_TERMS_URL` in `.env` override the links.

## 0.2.0 (2026-12-08)

### New: ownership transfer of whole folder trees

- **Ownership tab.** Give a folder you own to another Google account: choose *this folder only* or
  *the folder and everything inside*. GD Sync offers ownership of every item you own in the tree
  (Google itself only moves one item at a time).
- **Accept offers in the app.** Folders offered to you are listed; accept *this folder only* or
  *everything inside*, the same way.
- **Batches.** Requests are sent (and accepted) 1000 at a time with a 10-minute wait in between, both
  adjustable in Settings. If Google reports its sharing limit, GD Sync waits an hour and continues.
- **Resumable.** Transfers survive restarts, sign-outs and network problems; pause, resume and cancel
  them at any time. Items that fail are listed with the reason.
- **Quota pacing.** All Drive traffic (sync and ownership) stays under 250,000 quota units per minute
  per user, below Google's 325,000 limit, waiting instead of getting rate-limited.
- **Testing mode.** When Google's 7-day sign-in expiry for apps in Testing hits, syncing and transfers
  pause and continue after you sign in again.

### Also in this release

- **New look, like Google Drive for desktop:** sidebar with an Add folder button, a Home page
  ("Syncing… 2,113 files, 10 minutes left", an errors banner, the files moving now, what needs your
  attention, quick links), a Sync activity page listing every moving and waiting file with ring
  progress and paging, search in the top bar, a pause/resume button for all syncing, and an
  account menu with your storage use.

- Conflicts tab: review each conflict and keep the newer version, the older one, or both.
- Live per-file upload and download progress.
- Missing mirrored folders pause with "Locate folder" / "Remove from mirroring".
- Each folder shows its full Drive path; change a pair's local or Drive folder at any time.
- Resumable chunked uploads and downloads; one connection per transfer; clearer network errors.
- Parallel Drive listing and folder creation; hashing off the transfer threads.
- Activity tab paging (50 / 100 / 300).
- Fixes: empty box in release builds; macOS `Icon\r` / `._*` files; duplicate identical uploads;
  repeated "Skipped" notices.

## 0.1.0

First release: two-way mirroring of Google Drive folders on Ubuntu and Windows.
