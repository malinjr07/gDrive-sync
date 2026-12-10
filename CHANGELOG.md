# Changelog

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
