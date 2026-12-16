//! An in-memory fake Google Drive for tests (enabled with the `test-util` feature).
//!
//! It behaves like the parts of Drive the engine uses: folders, files with MD5
//! checksums, custom properties, trash, and modification times. It can also
//! inject failures to test error handling.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::missing_panics_doc)]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use md5::{Digest, Md5};

use crate::remote::{Change, Meter, Props, Remote, RemoteError, RemoteFile, FOLDER_MIME, SHORTCUT_MIME};

/// Root folder ID of every fake Drive.
pub const ROOT: &str = "root";

#[derive(Default)]
struct Inner {
    next_id: u64,
    now_ms: i64,
    files: BTreeMap<String, RemoteFile>,
    content: BTreeMap<String, Vec<u8>>,
    ops: usize,
    list_calls: usize,
    fail_after: Option<usize>,
    fail_listing: Option<String>,
    wrong_upload_md5: bool,
    corrupt_downloads: bool,
    trash_forbidden: bool,
    transfer_yields: usize,
    inflight: usize,
    max_inflight: usize,
    /// The files at each change-log position handed out (the position is the index).
    snapshots: Vec<BTreeMap<String, RemoteFile>>,
}

/// A future that stays pending (waking itself) for `n` yields and at least
/// `n` × 10 ms, so concurrent transfers really overlap in tests even while
/// checksums are computed on other threads.
struct YieldTimes(usize, std::time::Instant);

impl std::future::Future for YieldTimes {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<()> {
        if self.0 == 0 && std::time::Instant::now() >= self.1 {
            return std::task::Poll::Ready(());
        }
        self.0 = self.0.saturating_sub(1);
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    }
}

/// A cheap-to-clone handle to a shared in-memory Drive.
#[derive(Clone, Default)]
pub struct FakeRemote {
    inner: Arc<Mutex<Inner>>,
}

fn md5_hex(b: &[u8]) -> String {
    hex::encode(Md5::digest(b))
}

impl FakeRemote {
    /// Creates a Drive with one editable root folder called "Shared".
    #[must_use]
    pub fn new() -> Self {
        let r = Self::default();
        {
            let mut g = r.inner.lock().unwrap();
            // 2026-01-01T10:00:00Z
            g.now_ms = 1_767_261_600_000;
            g.files.insert(
                ROOT.to_string(),
                RemoteFile {
                    id: ROOT.to_string(),
                    name: "Shared".to_string(),
                    mime_type: FOLDER_MIME.to_string(),
                    owned_by_me: true,
                    can_add_children: true,
                    ..RemoteFile::default()
                },
            );
        }
        r
    }

    /// The fake Drive's current time in Unix milliseconds.
    #[must_use]
    pub fn now_ms(&self) -> i64 {
        self.inner.lock().unwrap().now_ms
    }

    /// Moves the fake Drive's clock forward by `ms`.
    pub fn advance(&self, ms: i64) {
        self.inner.lock().unwrap().now_ms += ms;
    }

    fn tick(g: &mut Inner) -> i64 {
        g.now_ms += 1000;
        g.now_ms
    }

    fn new_id(g: &mut Inner) -> String {
        g.next_id += 1;
        format!("id{}", g.next_id)
    }

    fn count_op(g: &mut Inner) -> Result<(), RemoteError> {
        g.ops += 1;
        if let Some(n) = g.fail_after {
            if g.ops > n {
                return Err(RemoteError::Network("injected failure".into()));
            }
        }
        Ok(())
    }

    fn child(g: &Inner, parent: &str, name: &str) -> Option<String> {
        g.files
            .values()
            .find(|f| !f.trashed && f.parents.first().map(String::as_str) == Some(parent) && f.name == name)
            .map(|f| f.id.clone())
    }

    /// Current position of the change log, like `changes.getStartPageToken`.
    pub fn start_token(&self) -> String {
        let mut g = self.inner.lock().unwrap();
        let snap = g.files.clone();
        g.snapshots.push(snap);
        (g.snapshots.len() - 1).to_string()
    }

    /// Like `changes.list`: one change for every item that differs from what it was
    /// at `token` (a trashed item comes with `trashed` set, an item gone for good as
    /// removed), oldest first, and the new position.
    pub fn changes_since(&self, token: &str) -> (Vec<Change>, String) {
        let then = {
            let g = self.inner.lock().unwrap();
            token
                .parse::<usize>()
                .ok()
                .and_then(|i| g.snapshots.get(i).cloned())
                .unwrap_or_default()
        };
        let next = self.start_token();
        let g = self.inner.lock().unwrap();
        let now = g.snapshots.last().cloned().unwrap_or_default();
        let mut out: Vec<(i64, Change)> = Vec::new();
        for (id, f) in &now {
            if then.get(id) != Some(f) {
                out.push((
                    f.modified_ms,
                    Change {
                        file_id: id.clone(),
                        removed: false,
                        file: Some(f.clone()),
                    },
                ));
            }
        }
        for id in then.keys().filter(|id| !now.contains_key(*id)) {
            out.push((
                i64::MAX,
                Change {
                    file_id: id.clone(),
                    removed: true,
                    file: None,
                },
            ));
        }
        out.sort_by_key(|(t, _)| *t);
        (out.into_iter().map(|(_, c)| c).collect(), next)
    }

    /// Adds a folder (as if made on the web) and returns its ID.
    pub fn add_folder(&self, parent: &str, name: &str) -> String {
        let mut g = self.inner.lock().unwrap();
        let id = Self::new_id(&mut g);
        let t = Self::tick(&mut g);
        g.files.insert(
            id.clone(),
            RemoteFile {
                id: id.clone(),
                name: name.to_string(),
                mime_type: FOLDER_MIME.to_string(),
                parents: vec![parent.to_string()],
                modified_ms: t,
                can_add_children: true,
                ..RemoteFile::default()
            },
        );
        id
    }

    /// Creates or edits a file as a person on the Drive website would.
    /// Device properties are cleared, so the version's origin is "web".
    pub fn web_put(&self, parent: &str, name: &str, content: &[u8], by: &str) -> String {
        let mut g = self.inner.lock().unwrap();
        let t = Self::tick(&mut g);
        let id = match Self::child(&g, parent, name) {
            Some(id) => id,
            None => Self::new_id(&mut g),
        };
        let f = g.files.entry(id.clone()).or_insert_with(|| RemoteFile {
            id: id.clone(),
            name: name.to_string(),
            mime_type: "application/octet-stream".to_string(),
            parents: vec![parent.to_string()],
            can_add_children: false,
            ..RemoteFile::default()
        });
        f.md5 = Some(md5_hex(content));
        f.size = content.len() as u64;
        f.modified_ms = t;
        f.properties.remove(crate::remote::PROP_DEVICE_NAME);
        f.properties.remove(crate::remote::PROP_SYNCED_AT);
        f.properties.remove(crate::remote::PROP_DEVICE_ID);
        f.last_modifying_user = Some(by.to_string());
        g.content.insert(id.clone(), content.to_vec());
        id
    }

    /// Adds a second item with a name that already exists (Drive allows this).
    pub fn put_duplicate(&self, parent: &str, name: &str, content: &[u8]) -> String {
        let mut g = self.inner.lock().unwrap();
        let t = Self::tick(&mut g);
        let id = Self::new_id(&mut g);
        g.files.insert(
            id.clone(),
            RemoteFile {
                id: id.clone(),
                name: name.to_string(),
                mime_type: "application/octet-stream".to_string(),
                parents: vec![parent.to_string()],
                md5: Some(md5_hex(content)),
                size: content.len() as u64,
                modified_ms: t,
                ..RemoteFile::default()
            },
        );
        g.content.insert(id.clone(), content.to_vec());
        id
    }

    /// Like [`Self::put_duplicate`], but as if GD Sync on `device_id` had uploaded it
    /// (owned by the signed-in user, device property set).
    pub fn put_duplicate_from_device(
        &self,
        parent: &str,
        name: &str,
        content: &[u8],
        device_id: &str,
    ) -> String {
        let id = self.put_duplicate(parent, name, content);
        let mut g = self.inner.lock().unwrap();
        if let Some(f) = g.files.get_mut(&id) {
            f.owned_by_me = true;
            f.properties
                .insert(crate::remote::PROP_DEVICE_ID.to_string(), device_id.to_string());
        }
        id
    }

    /// Whether the item with `id` is in the Drive trash.
    pub fn is_trashed(&self, id: &str) -> bool {
        self.inner
            .lock()
            .unwrap()
            .files
            .get(id)
            .is_some_and(|f| f.trashed)
    }

    /// Adds a Google Doc/Sheet/Slide (no binary content).
    pub fn put_native(&self, parent: &str, name: &str, mime: &str, link: &str) -> String {
        let mut g = self.inner.lock().unwrap();
        let t = Self::tick(&mut g);
        let id = Self::new_id(&mut g);
        g.files.insert(
            id.clone(),
            RemoteFile {
                id: id.clone(),
                name: name.to_string(),
                mime_type: mime.to_string(),
                parents: vec![parent.to_string()],
                modified_ms: t,
                web_view_link: Some(link.to_string()),
                ..RemoteFile::default()
            },
        );
        id
    }

    /// Adds a Drive shortcut.
    pub fn put_shortcut(&self, parent: &str, name: &str) -> String {
        self.put_native(parent, name, SHORTCUT_MIME, "https://drive.google.com/")
    }

    /// Finds a non-trashed item by slash-separated path from the root.
    #[must_use]
    pub fn find(&self, path: &str) -> Option<RemoteFile> {
        let g = self.inner.lock().unwrap();
        let mut parent = ROOT.to_string();
        let mut cur = None;
        for part in path.split('/') {
            let id = Self::child(&g, &parent, part)?;
            parent.clone_from(&id);
            cur = g.files.get(&id).cloned();
        }
        cur
    }

    /// Content of a file by path.
    #[must_use]
    pub fn content(&self, path: &str) -> Option<Vec<u8>> {
        let f = self.find(path)?;
        self.inner.lock().unwrap().content.get(&f.id).cloned()
    }

    /// Content of a file by path as UTF-8 text.
    #[must_use]
    pub fn text(&self, path: &str) -> Option<String> {
        self.content(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
    }

    /// Number of non-trashed, non-folder items in the whole Drive.
    #[must_use]
    pub fn file_count(&self) -> usize {
        let g = self.inner.lock().unwrap();
        g.files
            .values()
            .filter(|f| !f.trashed && !f.is_folder() && self.reachable(&g, f))
            .count()
    }

    fn reachable(&self, g: &Inner, f: &RemoteFile) -> bool {
        let mut cur = f.clone();
        loop {
            let Some(p) = cur.parents.first() else {
                return cur.id == ROOT;
            };
            match g.files.get(p) {
                Some(pf) if !pf.trashed => cur = pf.clone(),
                _ => return false,
            }
        }
    }

    /// Moves an item to the trash by path (as if done on the web).
    pub fn trash_path(&self, path: &str) {
        let f = self.find(path).expect("no such path");
        self.inner.lock().unwrap().files.get_mut(&f.id).unwrap().trashed = true;
    }

    /// Changes whether the user may add items to the root folder.
    pub fn set_root_edit_access(&self, can_edit: bool) {
        self.inner
            .lock()
            .unwrap()
            .files
            .get_mut(ROOT)
            .unwrap()
            .can_add_children = can_edit;
    }

    /// Trashes the root folder.
    pub fn trash_root(&self) {
        self.inner.lock().unwrap().files.get_mut(ROOT).unwrap().trashed = true;
    }

    /// Moves and renames an item, as a person on the Drive website would.
    pub fn move_item(&self, id: &str, new_parent: &str, new_name: &str) {
        let mut g = self.inner.lock().unwrap();
        let t = Self::tick(&mut g);
        if let Some(f) = g.files.get_mut(id) {
            f.parents = vec![new_parent.to_string()];
            f.name = new_name.to_string();
            f.modified_ms = t;
        }
    }

    /// Restores an item from the trash by ID, as "Restore" on the Drive website does: same ID,
    /// same content, same modification time.
    pub fn untrash_id(&self, id: &str) {
        self.inner.lock().unwrap().files.get_mut(id).expect("no such id").trashed = false;
    }

    /// Restores the root folder from the trash.
    pub fn untrash_root(&self) {
        self.inner.lock().unwrap().files.get_mut(ROOT).unwrap().trashed = false;
    }

    /// Every operation after the next `n` fails with a network error.
    pub fn fail_after(&self, n: usize) {
        let mut g = self.inner.lock().unwrap();
        g.fail_after = Some(g.ops + n);
    }

    /// Stops injected failures.
    pub fn clear_failures(&self) {
        let mut g = self.inner.lock().unwrap();
        g.fail_after = None;
        g.fail_listing = None;
        g.wrong_upload_md5 = false;
        g.corrupt_downloads = false;
        g.trash_forbidden = false;
    }

    /// Listing this folder fails with a network error.
    pub fn fail_listing(&self, folder_id: &str) {
        self.inner.lock().unwrap().fail_listing = Some(folder_id.to_string());
    }

    /// Uploads report a checksum that does not match what was sent.
    pub fn wrong_upload_md5(&self, on: bool) {
        self.inner.lock().unwrap().wrong_upload_md5 = on;
    }

    /// Downloads return damaged bytes.
    pub fn corrupt_downloads(&self, on: bool) {
        self.inner.lock().unwrap().corrupt_downloads = on;
    }

    /// Number of calls made to the fake so far.
    #[must_use]
    pub fn op_count(&self) -> usize {
        self.inner.lock().unwrap().ops
    }

    /// Makes every upload and download yield `n` times (and take `n` × 10 ms), so parallel transfers overlap.
    pub fn slow_transfers(&self, n: usize) {
        self.inner.lock().unwrap().transfer_yields = n;
    }

    /// Most uploads and downloads that were in progress at the same moment.
    #[must_use]
    pub fn max_parallel_transfers(&self) -> usize {
        self.inner.lock().unwrap().max_inflight
    }

    async fn transfer_gate(&self) {
        let n = {
            let mut g = self.inner.lock().unwrap();
            g.inflight += 1;
            g.max_inflight = g.max_inflight.max(g.inflight);
            g.transfer_yields
        };
        let hold = std::time::Duration::from_millis(10 * n as u64);
        YieldTimes(n, std::time::Instant::now() + hold).await;
        self.inner.lock().unwrap().inflight -= 1;
    }

    /// Number of `list_children` calls so far.
    #[must_use]
    pub fn list_calls(&self) -> usize {
        self.inner.lock().unwrap().list_calls
    }

    fn put_from_path(
        &self,
        id: Option<&str>,
        parent: &str,
        name: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        let bytes = std::fs::read(local).map_err(|e| RemoteError::Other(e.to_string()))?;
        let mut g = self.inner.lock().unwrap();
        Self::count_op(&mut g)?;
        let id = match id {
            Some(i) => {
                if !g.files.contains_key(i) {
                    return Err(RemoteError::NotFound(i.to_string()));
                }
                i.to_string()
            }
            None => Self::new_id(&mut g),
        };
        let wrong = g.wrong_upload_md5;
        let f = g.files.entry(id.clone()).or_insert_with(|| RemoteFile {
            id: id.clone(),
            name: name.to_string(),
            mime_type: "application/octet-stream".to_string(),
            parents: vec![parent.to_string()],
            owned_by_me: true,
            ..RemoteFile::default()
        });
        f.md5 = Some(if wrong {
            md5_hex(b"something else")
        } else {
            md5_hex(&bytes)
        });
        f.size = bytes.len() as u64;
        f.modified_ms = modified_ms;
        for (k, v) in props {
            f.properties.insert(k.clone(), v.clone());
        }
        let out = f.clone();
        g.content.insert(id, bytes);
        Ok(out)
    }
}

impl Remote for FakeRemote {
    async fn get_file(&self, id: &str) -> Result<RemoteFile, RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::count_op(&mut g)?;
        g.files
            .get(id)
            .cloned()
            .ok_or_else(|| RemoteError::NotFound(id.to_string()))
    }

    async fn list_children(&self, folder_id: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::count_op(&mut g)?;
        g.list_calls += 1;
        if g.fail_listing.as_deref() == Some(folder_id) {
            return Err(RemoteError::Network("listing failed".into()));
        }
        Ok(g.files
            .values()
            .filter(|f| !f.trashed && f.parents.first().map(String::as_str) == Some(folder_id))
            .cloned()
            .collect())
    }

    async fn download_to(&self, id: &str, dest: &Path) -> Result<(), RemoteError> {
        self.transfer_gate().await;
        let bytes = {
            let mut g = self.inner.lock().unwrap();
            Self::count_op(&mut g)?;
            let mut b = g
                .content
                .get(id)
                .cloned()
                .ok_or_else(|| RemoteError::NotFound(id.to_string()))?;
            if g.corrupt_downloads {
                b.push(b'!');
            }
            b
        };
        std::fs::write(dest, bytes).map_err(|e| RemoteError::Other(e.to_string()))
    }

    async fn create_folder(
        &self,
        parent: &str,
        name: &str,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::count_op(&mut g)?;
        let id = Self::new_id(&mut g);
        let t = Self::tick(&mut g);
        let f = RemoteFile {
            id: id.clone(),
            name: name.to_string(),
            mime_type: FOLDER_MIME.to_string(),
            parents: vec![parent.to_string()],
            modified_ms: t,
            properties: props.clone(),
            owned_by_me: true,
            can_add_children: true,
            ..RemoteFile::default()
        };
        g.files.insert(id, f.clone());
        Ok(f)
    }

    async fn upload(
        &self,
        parent: &str,
        name: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        self.transfer_gate().await;
        self.put_from_path(None, parent, name, local, modified_ms, props)
    }

    async fn update(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        self.transfer_gate().await;
        self.put_from_path(Some(id), "", "", local, modified_ms, props)
    }

    async fn download_metered(&self, id: &str, dest: &Path, meter: &Meter) -> Result<(), RemoteError> {
        let size = self
            .inner
            .lock()
            .unwrap()
            .content
            .get(id)
            .map_or(0, |b| b.len() as u64);
        meter.set(size / 2);
        self.download_to(id, dest).await?;
        meter.set(size);
        Ok(())
    }

    async fn upload_metered(
        &self,
        parent: &str,
        name: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
        meter: &Meter,
    ) -> Result<RemoteFile, RemoteError> {
        let size = std::fs::metadata(local).map_or(0, |m| m.len());
        meter.set(size / 2);
        let f = self.upload(parent, name, local, modified_ms, props).await?;
        meter.set(size);
        Ok(f)
    }

    async fn update_metered(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
        meter: &Meter,
    ) -> Result<RemoteFile, RemoteError> {
        let size = std::fs::metadata(local).map_or(0, |m| m.len());
        meter.set(size / 2);
        let f = self.update(id, local, modified_ms, props).await?;
        meter.set(size);
        Ok(f)
    }

    async fn trash(&self, id: &str, _parent: Option<&str>) -> Result<(), RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::count_op(&mut g)?;
        if g.trash_forbidden {
            return Err(RemoteError::Forbidden("cannot trash".into()));
        }
        let f = g
            .files
            .get_mut(id)
            .ok_or_else(|| RemoteError::NotFound(id.to_string()))?;
        f.trashed = true;
        Ok(())
    }
}

/// A fake Drive for ownership-transfer tests (OWN-*). Two accounts share one
/// store; `as_user` gives a view signed in as one of them.
#[derive(Clone, Default)]
pub struct FakeOwnership {
    inner: Arc<Mutex<OwnInner>>,
    me: String,
}

#[derive(Default)]
struct OwnInner {
    items: BTreeMap<String, OwnNode>,
    /// Edits (offers and accepts) made so far.
    edits: u64,
    /// After this many offers, Drive answers "sharing limit" once.
    sharing_limit_after: Option<u64>,
    /// Drive silently ignores pendingOwner.
    ignore_pending: bool,
    /// The next call fails with this (then it is cleared).
    fail_next: Option<RemoteError>,
    /// Folders tagged as offered: (folder, email).
    tags: Vec<(String, String)>,
    /// Emails sent to recipients (sharing with notify).
    emails: u64,
}

#[derive(Clone)]
struct OwnNode {
    name: String,
    is_folder: bool,
    parent: Option<String>,
    owner: String,
    /// email -> (role, pending)
    perms: BTreeMap<String, (String, bool)>,
}

/// A user's permission ID in the fake: "perm-" + email.
#[must_use]
pub fn fake_perm(email: &str) -> String {
    format!("perm-{email}")
}

fn email_of(perm: &str) -> String {
    perm.trim_start_matches("perm-").to_string()
}

impl FakeOwnership {
    /// An empty Drive viewed by `me`.
    #[must_use]
    pub fn new(me: &str) -> Self {
        Self {
            inner: Arc::default(),
            me: me.to_string(),
        }
    }

    /// The same Drive, viewed by another account.
    #[must_use]
    pub fn as_user(&self, me: &str) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            me: me.to_string(),
        }
    }

    /// Adds an item owned by `owner` under `parent`; returns its ID (= its name).
    pub fn add(&self, id: &str, parent: Option<&str>, is_folder: bool, owner: &str) -> String {
        let mut g = self.inner.lock().unwrap();
        g.items.insert(
            id.to_string(),
            OwnNode {
                name: id.to_string(),
                is_folder,
                parent: parent.map(str::to_string),
                owner: owner.to_string(),
                perms: BTreeMap::new(),
            },
        );
        id.to_string()
    }

    /// Who owns `id`.
    pub fn owner(&self, id: &str) -> String {
        self.inner.lock().unwrap().items[id].owner.clone()
    }

    /// Whether `email` is pending owner of `id`.
    pub fn pending(&self, id: &str, email: &str) -> bool {
        self.inner.lock().unwrap().items[id]
            .perms
            .get(email)
            .is_some_and(|p| p.1)
    }

    /// Edits so far.
    pub fn edits(&self) -> u64 {
        self.inner.lock().unwrap().edits
    }

    /// Notification emails sent so far.
    pub fn emails(&self) -> u64 {
        self.inner.lock().unwrap().emails
    }

    /// Makes Drive report its sharing limit once, after `n` more offers.
    pub fn sharing_limit_after(&self, n: u64) {
        let mut g = self.inner.lock().unwrap();
        g.sharing_limit_after = Some(g.edits + n);
    }

    /// Makes Drive silently ignore pendingOwner.
    pub fn ignore_pending(&self) {
        self.inner.lock().unwrap().ignore_pending = true;
    }

    /// Makes the next call fail with `e`.
    pub fn fail_next(&self, e: RemoteError) {
        self.inner.lock().unwrap().fail_next = Some(e);
    }

    fn take_fail(g: &mut OwnInner) -> Result<(), RemoteError> {
        g.fail_next.take().map_or(Ok(()), Err)
    }

    /// Whether `email` can see `id` (owner, or a permission here or above).
    fn sees(g: &OwnInner, id: &str, email: &str) -> bool {
        let mut cur = Some(id.to_string());
        while let Some(c) = cur {
            let Some(n) = g.items.get(&c) else { return false };
            if n.owner == email || n.perms.contains_key(email) {
                return true;
            }
            cur = n.parent.clone();
        }
        false
    }

    fn view(&self, id: &str, n: &OwnNode) -> crate::ownership::OwnItem {
        crate::ownership::OwnItem {
            id: id.to_string(),
            name: n.name.clone(),
            is_folder: n.is_folder,
            owned_by_me: n.owner == self.me,
            me_pending: Some(n.perms.get(&self.me).is_some_and(|p| p.1)),
            owner: Some(n.owner.clone()),
            // Drive shows the permissions only to people who can share the item.
            pending_owners: if n.owner == self.me {
                n.perms
                    .iter()
                    .filter(|(_, p)| p.1)
                    .map(|(e, _)| e.to_lowercase())
                    .collect()
            } else {
                Vec::new()
            },
        }
    }
}

impl crate::ownership::OwnershipApi for FakeOwnership {
    async fn item(&self, id: &str) -> Result<crate::ownership::OwnItem, RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::take_fail(&mut g)?;
        if !Self::sees(&g, id, &self.me) {
            return Err(RemoteError::NotFound(id.to_string()));
        }
        Ok(self.view(id, &g.items[id]))
    }

    async fn children(&self, folder_id: &str) -> Result<Vec<crate::ownership::OwnItem>, RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::take_fail(&mut g)?;
        if !Self::sees(&g, folder_id, &self.me) {
            return Err(RemoteError::NotFound(folder_id.to_string()));
        }
        Ok(g.items
            .iter()
            .filter(|(_, n)| n.parent.as_deref() == Some(folder_id))
            .map(|(id, n)| self.view(id, n))
            .collect())
    }

    async fn recipient_permission(
        &self,
        file_id: &str,
        email: &str,
        notify: bool,
    ) -> Result<String, RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::take_fail(&mut g)?;
        let n = g
            .items
            .get_mut(file_id)
            .ok_or_else(|| RemoteError::NotFound(file_id.to_string()))?;
        n.perms
            .entry(email.to_string())
            .or_insert(("writer".into(), false));
        if notify {
            g.emails += 1;
        }
        g.edits += 1;
        Ok(fake_perm(email))
    }

    async fn offer(&self, file_id: &str, perm_id: &str) -> Result<(), RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::take_fail(&mut g)?;
        if g.sharing_limit_after.is_some_and(|n| g.edits >= n) {
            g.sharing_limit_after = None;
            return Err(RemoteError::RateLimited(format!(
                "{}: Sorry, you have exceeded your sharing quota.",
                crate::ownership::SHARING_LIMIT
            )));
        }
        let me = self.me.clone();
        let ignore = g.ignore_pending;
        let n = g
            .items
            .get_mut(file_id)
            .ok_or_else(|| RemoteError::NotFound(file_id.to_string()))?;
        if n.owner != me {
            return Err(RemoteError::Forbidden(
                "only the owner can transfer ownership".into(),
            ));
        }
        // Only a permission directly on this item counts (no inheritance here).
        let Some(p) = n.perms.get_mut(&email_of(perm_id)) else {
            return Err(RemoteError::NotFound(format!("permission {perm_id}")));
        };
        if !ignore {
            p.1 = true;
        }
        g.edits += 1;
        g.emails += 1;
        Ok(())
    }

    async fn is_pending(&self, file_id: &str, perm_id: &str) -> Result<bool, RemoteError> {
        let g = self.inner.lock().unwrap();
        Ok(g.items
            .get(file_id)
            .and_then(|n| n.perms.get(&email_of(perm_id)))
            .is_some_and(|p| p.1))
    }

    async fn my_permission_id(&self) -> Result<String, RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::take_fail(&mut g)?;
        Ok(fake_perm(&self.me))
    }

    async fn accept(&self, file_id: &str, my_perm: &str) -> Result<(), RemoteError> {
        let mut g = self.inner.lock().unwrap();
        Self::take_fail(&mut g)?;
        let me = email_of(my_perm);
        let n = g
            .items
            .get_mut(file_id)
            .ok_or_else(|| RemoteError::NotFound(file_id.to_string()))?;
        if !n.perms.get(&me).is_some_and(|p| p.1) {
            return Err(RemoteError::Forbidden("no pending ownership request".into()));
        }
        let old = std::mem::replace(&mut n.owner, me.clone());
        n.perms.remove(&me);
        n.perms.insert(old, ("writer".into(), false));
        g.edits += 1;
        Ok(())
    }

    async fn tag_offer(&self, folder_id: &str, email: &str) -> Result<(), RemoteError> {
        self.inner
            .lock()
            .unwrap()
            .tags
            .push((folder_id.to_string(), email.to_string()));
        Ok(())
    }

    async fn incoming(&self) -> Result<Vec<crate::ownership::Incoming>, RemoteError> {
        let g = self.inner.lock().unwrap();
        Ok(g.tags
            .iter()
            .filter(|(_, e)| *e == self.me)
            .filter_map(|(id, _)| {
                let n = g.items.get(id)?;
                Some(crate::ownership::Incoming {
                    id: id.clone(),
                    name: n.name.clone(),
                    from: Some(n.owner.clone()),
                    folder_pending: n.perms.get(&self.me).is_some_and(|p| p.1),
                })
            })
            .collect())
    }
}
