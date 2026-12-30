//! A saved copy of the Drive folder trees GD Sync mirrors, kept current from
//! Drive's change log (SCALE-001..006).
//!
//! Without it every sync lists every Drive folder again: one `files.list` call per
//! folder, thousands for a large tree. With it a folder is listed once; after that
//! Drive's change log (`changes.list`, one call per poll) says which items changed,
//! with their full details, and only those are updated here. [`Indexed`] wraps a
//! [`Remote`]: it answers folder listings from the saved copy and records every
//! change GD Sync itself makes, so the copy never trails behind its own uploads.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::remote::{Change, Meter, Props, Remote, RemoteError, RemoteFile};

/// Deepest folder nesting followed when finding which mirrored folder an item is in.
const MAX_DEPTH: usize = 2000;

/// The saved Drive tree of one account.
#[derive(Debug, Default)]
pub struct RemoteIndex {
    /// Items by ID (never trashed ones).
    items: HashMap<String, RemoteFile>,
    /// Folder ID -> IDs of the items inside it that are known here.
    kids: HashMap<String, BTreeSet<String>>,
    /// Folders whose contents are all known, so listing them needs no Drive call.
    complete: HashSet<String>,
    /// Mirrored folder IDs this copy is actively tracking via the change log.
    tracked_roots: HashSet<String>,
    /// When the last full Drive listing started (Unix ms), persisted across restarts.
    pub last_full_list_ms: Option<i64>,
    /// Drive change-log position this copy is current to.
    pub token: Option<String>,
    /// Set when a live Drive read disagrees with a cached entry, signalling that the
    /// index may have missed changes and should be listed again.
    pub drift: bool,
    /// Whether something changed since the copy was last saved to disk.
    dirty: bool,
}

/// What [`RemoteIndex::apply`] found in a batch of changes.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Applied {
    /// Mirrored folders (their Drive IDs) with something new inside, and only those.
    pub roots: BTreeSet<String>,
    /// Changes about items inside mirrored folders that were already known here,
    /// usually GD Sync's own uploads coming back through the change log.
    pub unchanged: usize,
    /// Changes about items elsewhere in Drive, ignored.
    pub elsewhere: usize,
}

/// The saved form of a [`RemoteIndex`].
#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    version: u32,
    token: Option<String>,
    #[serde(default)]
    last_full_list_ms: Option<i64>,
    #[serde(default)]
    tracked_roots: Vec<String>,
    complete: Vec<String>,
    items: Vec<RemoteFile>,
}

/// Whether two versions of an item are the same for syncing: same place, name,
/// content and properties. Other details (who modified it, links) do not count.
fn same_for_sync(a: &RemoteFile, b: &RemoteFile) -> bool {
    a.name == b.name
        && a.mime_type == b.mime_type
        && a.md5 == b.md5
        && a.size == b.size
        && a.modified_ms == b.modified_ms
        && a.parents == b.parents
        && a.trashed == b.trashed
        && a.properties == b.properties
}

impl RemoteIndex {
    /// An empty copy: every folder will be listed from Drive once.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of items known.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether nothing is known.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// One item, if known.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&RemoteFile> {
        self.items.get(id)
    }

    /// Whether a folder's contents are all known.
    #[must_use]
    pub fn is_complete(&self, folder: &str) -> bool {
        self.complete.contains(folder)
    }

    /// Whether the copy changed since [`Self::mark_saved`].
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Notes that the copy was saved.
    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    /// Forgets every item, so each folder is listed from Drive again (a full
    /// check). The change-log position is kept.
    pub fn clear(&mut self) {
        self.items.clear();
        self.kids.clear();
        self.complete.clear();
        self.tracked_roots.clear();
        self.drift = false;
        self.dirty = true;
    }

    /// Marks that a full listing is starting now for `roots`.
    pub fn mark_full_list(&mut self, roots: &HashSet<&str>, now_ms: i64) {
        self.tracked_roots = roots.iter().map(|r| (*r).to_string()).collect();
        self.last_full_list_ms = Some(now_ms);
        self.drift = false;
        self.dirty = true;
    }

    /// Whether a full Drive listing is due: no token, never full-listed, drift was
    /// detected, or the last full listing is older than `max_age_ms`.
    #[must_use]
    pub fn needs_full_list(&self, now_ms: i64, max_age_ms: i64) -> bool {
        if self.drift || self.token.is_none() || self.is_empty() {
            return true;
        }
        let Some(last) = self.last_full_list_ms else {
            return true;
        };
        now_ms.saturating_sub(last) >= max_age_ms
    }

    /// Keeps `tracked_roots` aligned with the active `roots`. Any root added since
    /// the last poll has its cached subtree cleared so it is listed fresh from Drive,
    /// and its ID is returned so the caller wakes that pair.
    pub fn ensure_roots(&mut self, roots: &HashSet<&str>) -> BTreeSet<String> {
        let before = self.tracked_roots.len();
        self.tracked_roots.retain(|r| roots.contains(r.as_str()));
        if self.tracked_roots.len() != before {
            self.dirty = true;
        }
        let mut added = BTreeSet::new();
        for &r in roots {
            if !self.tracked_roots.contains(r) {
                self.remove(r);
                self.tracked_roots.insert(r.to_string());
                added.insert(r.to_string());
                self.dirty = true;
            }
        }
        added
    }

    /// Schedules a full listing on the next Drive poll (e.g. after drift).
    pub fn schedule_full_list(&mut self) {
        self.last_full_list_ms = None;
        self.drift = false;
        self.dirty = true;
    }

    /// The contents of `folder`, when they are all known.
    #[must_use]
    pub fn children(&self, folder: &str) -> Option<Vec<RemoteFile>> {
        if !self.complete.contains(folder) {
            return None;
        }
        Some(
            self.kids
                .get(folder)
                .map(|ids| ids.iter().filter_map(|id| self.items.get(id).cloned()).collect())
                .unwrap_or_default(),
        )
    }

    /// Records a fresh listing of `folder` from Drive: its contents are exactly
    /// `files` now.
    pub fn set_children(&mut self, folder: &str, files: &[RemoteFile]) {
        let new: HashSet<&str> = files.iter().map(|f| f.id.as_str()).collect();
        let gone: Vec<String> = self
            .kids
            .get(folder)
            .map(|k| {
                k.iter()
                    .filter(|id| !new.contains(id.as_str()))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        for id in gone {
            self.unlink(&id, folder);
        }
        for f in files {
            if f.trashed {
                self.remove(&f.id);
            } else {
                self.upsert(f.clone());
            }
        }
        self.complete.insert(folder.to_string());
        self.dirty = true;
    }

    /// Adds or updates one item (a trashed one is removed).
    pub fn upsert(&mut self, f: RemoteFile) {
        if f.trashed {
            self.remove(&f.id);
            return;
        }
        if let Some(old) = self.items.get(&f.id) {
            for p in old.parents.clone() {
                if !f.parents.contains(&p) {
                    if let Some(k) = self.kids.get_mut(&p) {
                        k.remove(&f.id);
                    }
                }
            }
        }
        for p in &f.parents {
            self.kids.entry(p.clone()).or_default().insert(f.id.clone());
        }
        self.items.insert(f.id.clone(), f);
        self.dirty = true;
    }

    /// Takes an item out of one folder; once it is in no known folder it is
    /// forgotten with everything inside it.
    fn unlink(&mut self, id: &str, folder: &str) {
        if let Some(k) = self.kids.get_mut(folder) {
            k.remove(id);
        }
        let orphan = self.items.get_mut(id).is_some_and(|f| {
            f.parents.retain(|p| p != folder);
            f.parents.is_empty()
        });
        if orphan {
            self.remove(id);
        }
        self.dirty = true;
    }

    /// Forgets an item and, for a folder, everything inside it.
    pub fn remove(&mut self, id: &str) {
        let mut stack = vec![id.to_string()];
        while let Some(id) = stack.pop() {
            if let Some(f) = self.items.remove(&id) {
                for p in &f.parents {
                    if let Some(k) = self.kids.get_mut(p) {
                        k.remove(&id);
                    }
                }
            }
            if let Some(k) = self.kids.remove(&id) {
                stack.extend(k);
            }
            self.complete.remove(&id);
        }
        self.dirty = true;
    }

    /// The mirrored folder (one of `roots`) that contains `id`, if any.
    #[must_use]
    pub fn root_of(&self, id: &str, roots: &HashSet<&str>) -> Option<String> {
        let mut cur = id.to_string();
        for _ in 0..MAX_DEPTH {
            if roots.contains(cur.as_str()) {
                return Some(cur);
            }
            let f = self.items.get(&cur)?;
            cur = f.parents.first()?.clone();
        }
        None
    }

    /// Like [`Self::root_of`] for an item that may not be known yet: looks at its
    /// parents.
    fn root_of_file(&self, f: &RemoteFile, roots: &HashSet<&str>) -> Option<String> {
        if roots.contains(f.id.as_str()) {
            return Some(f.id.clone());
        }
        f.parents.iter().find_map(|p| self.root_of(p, roots))
    }

    /// Updates the copy from Drive's change log. `roots` are the Drive IDs of the
    /// mirrored folders; changes elsewhere in Drive are ignored, and so are
    /// changes that leave an item as it is already known here.
    pub fn apply(&mut self, changes: &[Change], roots: &HashSet<&str>) -> Applied {
        let mut out = Applied::default();
        for c in changes {
            let before = self.root_of(&c.file_id, roots);
            match c.file.as_ref().filter(|f| !c.removed && !f.trashed) {
                None => {
                    // Drive sent no metadata and did not mark the item removed: do not
                    // treat that as a deletion.
                    if !c.removed && c.file.is_none() {
                        out.elsewhere += 1;
                        continue;
                    }
                    // Deleted, trashed or no longer shared. Ignore items outside active
                    // mirrored roots so an empty/partial root set never strips cached items
                    // while skipping additions and updates.
                    let after = c.file.as_ref().and_then(|f| self.root_of_file(f, roots));
                    if before.is_some() || after.is_some() || roots.contains(c.file_id.as_str()) {
                        out.roots.extend(before);
                        out.roots.extend(after);
                        self.remove(&c.file_id);
                    } else {
                        out.elsewhere += 1;
                    }
                }
                Some(f) => {
                    let after = self.root_of_file(f, roots);
                    if before.is_none() && after.is_none() {
                        out.elsewhere += 1;
                        continue;
                    }
                    if self.items.get(&f.id).is_some_and(|known| same_for_sync(known, f)) {
                        out.unchanged += 1;
                        continue;
                    }
                    out.roots.extend(before);
                    out.roots.extend(after.clone());
                    if after.is_some() {
                        // Moved in, renamed, edited or new: a folder that arrives with
                        // contents is listed from Drive when a sync reaches it.
                        self.upsert(f.clone());
                    } else {
                        // Moved out of every mirrored folder.
                        self.remove(&f.id);
                    }
                }
            }
        }
        out
    }

    /// Saves the copy to `path` (written whole, then renamed).
    ///
    /// # Errors
    /// If the file cannot be written.
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        let saved = Saved {
            version: 1,
            token: self.token.clone(),
            last_full_list_ms: self.last_full_list_ms,
            tracked_roots: self.tracked_roots.iter().cloned().collect(),
            complete: self.complete.iter().cloned().collect(),
            items: self.items.values().cloned().collect(),
        };
        let bytes = serde_json::to_vec(&saved).map_err(std::io::Error::other)?;
        crate::fsutil::write_private_atomic(path, &bytes)?;
        self.dirty = false;
        Ok(())
    }

    /// Loads a saved copy, or an empty one when there is none or it cannot be read
    /// (then every folder is listed again, which is always safe).
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else {
            return Self::new();
        };
        let Ok(saved) = serde_json::from_slice::<Saved>(&bytes) else {
            return Self::new();
        };
        if saved.version != 1 {
            return Self::new();
        }
        let mut me = Self::new();
        for f in saved.items {
            me.upsert(f);
        }
        me.complete = saved.complete.into_iter().collect();
        me.tracked_roots = saved.tracked_roots.into_iter().collect();
        me.last_full_list_ms = saved.last_full_list_ms;
        me.token = saved.token;
        me.drift = false;
        me.dirty = false;
        me
    }
}

/// A [`Remote`] that answers folder listings from a shared [`RemoteIndex`] and
/// records every change it makes there, so a sync lists only folders it has never
/// seen (SCALE-002). Reads of single items and downloads go straight to Drive.
#[derive(Clone)]
pub struct Indexed<R> {
    inner: R,
    index: Arc<Mutex<RemoteIndex>>,
}

impl<R> Indexed<R> {
    /// Wraps `inner`, keeping `index` current.
    pub fn new(inner: R, index: Arc<Mutex<RemoteIndex>>) -> Self {
        Self { inner, index }
    }

    /// The wrapped remote.
    pub fn inner(&self) -> &R {
        &self.inner
    }

    fn record(&self, f: &RemoteFile) {
        if let Ok(mut g) = self.index.lock() {
            g.upsert(f.clone());
        }
    }
}

impl<R: Remote> Remote for Indexed<R> {
    async fn get_file(&self, id: &str) -> Result<RemoteFile, RemoteError> {
        let f = self.inner.get_file(id).await?;
        if let Ok(mut g) = self.index.lock() {
            if let Some(known) = g.items.get(id) {
                if !same_for_sync(known, &f) {
                    g.drift = true;
                    g.upsert(f.clone());
                }
            }
        }
        Ok(f)
    }

    async fn list_children(&self, folder_id: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        let cached = self.index.lock().ok().and_then(|g| g.children(folder_id));
        if let Some(kids) = cached {
            return Ok(kids);
        }
        let kids = self.inner.list_children(folder_id).await?;
        if let Ok(mut g) = self.index.lock() {
            g.set_children(folder_id, &kids);
        }
        Ok(kids)
    }

    async fn download_to(&self, id: &str, dest: &Path) -> Result<(), RemoteError> {
        self.inner.download_to(id, dest).await
    }

    async fn create_folder(
        &self,
        parent: &str,
        name: &str,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        let f = self.inner.create_folder(parent, name, props).await?;
        self.record(&f);
        // A folder GD Sync just made is empty.
        if let Ok(mut g) = self.index.lock() {
            g.set_children(&f.id, &[]);
        }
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
        let f = self.inner.upload(parent, name, local, modified_ms, props).await?;
        self.record(&f);
        Ok(f)
    }

    async fn update(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        let f = self.inner.update(id, local, modified_ms, props).await?;
        self.record(&f);
        Ok(f)
    }

    async fn download_metered(&self, id: &str, dest: &Path, meter: &Meter) -> Result<(), RemoteError> {
        self.inner.download_metered(id, dest, meter).await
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
        let f = self
            .inner
            .upload_metered(parent, name, local, modified_ms, props, meter)
            .await?;
        self.record(&f);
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
        let f = self
            .inner
            .update_metered(id, local, modified_ms, props, meter)
            .await?;
        self.record(&f);
        Ok(f)
    }

    async fn trash(&self, id: &str, parent: Option<&str>) -> Result<(), RemoteError> {
        self.inner.trash(id, parent).await?;
        if let Ok(mut g) = self.index.lock() {
            g.remove(id);
        }
        Ok(())
    }
}
