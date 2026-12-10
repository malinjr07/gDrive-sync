//! ACCT-010..012, ACCT-017 (docs/test-catalogue.md): several Google accounts at once.
#![allow(missing_docs, clippy::unwrap_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gd_sync_lib::ownership::OwnershipManager;
use gd_sync_lib::runner::{ChangeFeed, Runner, Shared};
use gd_sync_lib::service::{drive_web_url, https_url, legal_url, Legal};
use gds_core::config::{AccountConfig, Config, PairConfig};
use gds_core::ownership::{Direction, Job, JobFiles, OwnershipApi, Scope};
use gds_core::remote::{Props, Remote, RemoteError, RemoteFile};
use gds_core::testing::{FakeOwnership, FakeRemote, ROOT};

/// A fake Drive that reports no changes (every cycle is forced anyway).
#[derive(Clone)]
struct Feed(FakeRemote);

impl ChangeFeed for Feed {
    async fn start_token(&self) -> Result<String, RemoteError> {
        Ok("t0".into())
    }
    async fn changes_since(&self, _t: &str) -> Result<(usize, String), RemoteError> {
        Ok((0, "t1".into()))
    }
    async fn folder_path(&self, _id: &str) -> Result<Vec<String>, RemoteError> {
        Ok(vec!["My Drive".into()])
    }
}

impl Remote for Feed {
    async fn get_file(&self, id: &str) -> Result<RemoteFile, RemoteError> {
        self.0.get_file(id).await
    }
    async fn list_children(&self, id: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        self.0.list_children(id).await
    }
    async fn download_to(&self, id: &str, dest: &Path) -> Result<(), RemoteError> {
        self.0.download_to(id, dest).await
    }
    async fn create_folder(&self, p: &str, n: &str, props: &Props) -> Result<RemoteFile, RemoteError> {
        self.0.create_folder(p, n, props).await
    }
    async fn upload(
        &self,
        p: &str,
        n: &str,
        l: &Path,
        m: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        self.0.upload(p, n, l, m, props).await
    }
    async fn update(&self, id: &str, l: &Path, m: i64, props: &Props) -> Result<RemoteFile, RemoteError> {
        self.0.update(id, l, m, props).await
    }
    async fn trash(&self, id: &str, p: Option<&str>) -> Result<(), RemoteError> {
        self.0.trash(id, p).await
    }
}

fn pair(id: &str, account: &str, local: &Path) -> PairConfig {
    PairConfig {
        id: id.into(),
        account_id: account.into(),
        remote_id: ROOT.into(),
        remote_name: format!("Folder {id}"),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: local.to_path_buf(),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    }
}

fn account(id: &str, email: &str) -> AccountConfig {
    AccountConfig {
        id: id.into(),
        google_id: None,
        email: email.into(),
        name: String::new(),
        disconnected: false,
    }
}

struct Two {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    cfg: Arc<tokio::sync::Mutex<Config>>,
    shared: Shared,
    data: std::path::PathBuf,
    fake_a: FakeRemote,
    fake_b: FakeRemote,
}

fn two_accounts() -> Two {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut cfg = Config::load_or_init(&data, "pc").unwrap();
    cfg.accounts.push(account("a", "ann@gmail.com"));
    cfg.accounts.push(account("b", "bob@gmail.com"));
    cfg.pairs.push(pair("pa", "a", &dir.path().join("mirror-a")));
    cfg.pairs.push(pair("pb", "b", &dir.path().join("mirror-b")));
    cfg.save(&data).unwrap();
    let fake_a = FakeRemote::new();
    fake_a.web_put(ROOT, "from-a.txt", b"a", "Ann");
    let fake_b = FakeRemote::new();
    fake_b.web_put(ROOT, "from-b.txt", b"b", "Bob");
    let shared = Shared::open(&data, &cfg.pairs);
    Two {
        root: dir.path().to_path_buf(),
        _dir: dir,
        cfg: Arc::new(tokio::sync::Mutex::new(cfg)),
        shared,
        data,
        fake_a,
        fake_b,
    }
}

fn runner(t: &Two, id: &str, fake: &FakeRemote) -> Runner<Feed> {
    Runner::with_shared(
        t.data.clone(),
        Feed(fake.clone()),
        Arc::clone(&t.cfg),
        t.shared.clone(),
    )
    .account(id)
}

#[tokio::test]
async fn acct_010_each_account_syncs_only_its_own_folders() {
    let t = two_accounts();
    let ra = runner(&t, "a", &t.fake_a);
    let rb = runner(&t, "b", &t.fake_b);
    ra.cycle(true).await;
    rb.cycle(true).await;
    assert!(t.root.join("mirror-a/from-a.txt").exists());
    assert!(!t.root.join("mirror-a/from-b.txt").exists());
    assert!(t.root.join("mirror-b/from-b.txt").exists());
    assert!(!t.root.join("mirror-b/from-a.txt").exists());
    // One status table for the UI, whichever runner you ask.
    let st = ra.status();
    assert_eq!(st["pa"].state, "idle");
    assert_eq!(st["pb"].state, "idle");
    assert_eq!(t.shared.status().len(), 2);
}

#[tokio::test]
async fn acct_010_a_signed_out_account_only_stops_its_own_folders() {
    let t = two_accounts();
    let ra = runner(&t, "a", &t.fake_a);
    let rb = runner(&t, "b", &t.fake_b).signed_in(|| false);
    ra.cycle(true).await;
    rb.cycle(true).await;
    assert!(t.root.join("mirror-a/from-a.txt").exists(), "account a keeps syncing");
    assert!(!t.root.join("mirror-b").join("from-b.txt").exists(), "account b waits");
    let st = rb.status();
    assert_eq!(st["pa"].state, "idle");
    assert_eq!(st["pb"].state, "waiting");
    let msg = st["pb"].last_error.clone().unwrap();
    assert!(msg.contains("bob@gmail.com"), "{msg}");
}

#[tokio::test]
async fn acct_005_a_disconnected_account_says_so() {
    let t = two_accounts();
    t.cfg.lock().await.accounts[1].disconnected = true;
    let rb = runner(&t, "b", &t.fake_b).signed_in(|| false);
    rb.cycle(true).await;
    let msg = rb.status()["pb"].last_error.clone().unwrap();
    assert!(msg.contains("disconnected") && msg.contains("bob@gmail.com"), "{msg}");
    assert_eq!(rb.status()["pb"].state, "waiting");
}

#[tokio::test]
async fn acct_010_a_runner_without_an_account_syncs_everything() {
    // 0.2 behaviour, kept for tests and for folders not yet given an account.
    let t = two_accounts();
    let all = Runner::with_shared(
        t.data.clone(),
        Feed(t.fake_a.clone()),
        Arc::clone(&t.cfg),
        t.shared.clone(),
    );
    all.cycle(true).await;
    assert!(t.root.join("mirror-a/from-a.txt").exists());
    assert!(t.root.join("mirror-b/from-a.txt").exists());
}

fn drive() -> FakeOwnership {
    let d = FakeOwnership::new("ann@gmail.com");
    d.add("Project", None, true, "ann@gmail.com");
    d.add("f0", Some("Project"), false, "ann@gmail.com");
    d
}

async fn job(d: &FakeOwnership, id: &str) -> Job {
    let root = d.item("Project").await.unwrap();
    Job::new(id.into(), Direction::Send, Scope::Everything, &root, "bob@gmail.com", 1)
}

#[tokio::test]
async fn acct_011_each_manager_loads_and_runs_only_its_accounts_transfers() {
    let dir = tempfile::tempdir().unwrap();
    let d = drive();
    let files = JobFiles::new(dir.path());
    files.save(&job(&d, "ja").await.for_account("a")).unwrap();
    files.save(&job(&d, "jb").await.for_account("b")).unwrap();
    let cfg = Arc::new(tokio::sync::Mutex::new(Config::load_or_init(dir.path(), "pc").unwrap()));
    let ma = OwnershipManager::new(dir.path(), d.clone(), Arc::clone(&cfg)).for_account("a");
    let mb = OwnershipManager::new(dir.path(), d.clone(), cfg).for_account("b");
    assert_eq!(ma.jobs().len(), 1);
    assert_eq!(ma.jobs()[0].id, "ja");
    assert!(ma.has_job("ja") && !ma.has_job("jb"));
    assert!(mb.has_job("jb") && !mb.has_job("ja"));
    assert_eq!(ma.account_id(), Some("a"));
}

#[tokio::test]
async fn acct_011_new_transfers_are_stamped_with_the_managers_account() {
    let dir = tempfile::tempdir().unwrap();
    let d = drive();
    let cfg = Arc::new(tokio::sync::Mutex::new(Config::load_or_init(dir.path(), "pc").unwrap()));
    let m = OwnershipManager::new(dir.path(), d.clone(), cfg).for_account("b");
    let changes = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&changes);
    m.set_on_change(move || {
        c.fetch_add(1, Ordering::SeqCst);
    });
    m.add(job(&d, "j1").await); // made without an account
    assert_eq!(m.jobs()[0].account_id, "b");
    let saved = JobFiles::new(dir.path()).load_all();
    assert_eq!(saved[0].account_id, "b", "the saved copy carries the account too");
    assert!(changes.load(Ordering::SeqCst) >= 1);
}

#[tokio::test]
async fn acct_012_upgrade_gives_unassigned_transfers_to_the_first_account() {
    let dir = tempfile::tempdir().unwrap();
    let d = drive();
    let files = JobFiles::new(dir.path());
    files.save(&job(&d, "old").await).unwrap(); // as 0.2 saved it
    files.save(&job(&d, "mine").await.for_account("z")).unwrap();
    assert_eq!(files.assign_unowned("first"), 1);
    let jobs = files.load_all();
    let acct = |id: &str| jobs.iter().find(|j| j.id == id).unwrap().account_id.clone();
    assert_eq!(acct("old"), "first");
    assert_eq!(acct("mine"), "z", "a job that has an account is left alone");
}

#[test]
fn acct_017_only_https_addresses_are_opened() {
    assert_eq!(https_url("https://example.com/p").as_deref(), Some("https://example.com/p"));
    assert!(https_url("http://example.com").is_none());
    assert!(https_url("javascript:alert(1)").is_none());
    assert!(https_url("file:///etc/passwd").is_none());
    assert!(https_url("https://user:pw@example.com").is_none());
    assert!(https_url("not a url").is_none());
}

#[test]
fn acct_017_legal_links_come_from_env_then_dotenv_then_the_repository() {
    let repo = "https://github.com/me/gd-sync.git";
    let none = |_: &str| None;
    assert_eq!(
        legal_url(Legal::Privacy, none, &[], repo).as_deref(),
        Some("https://github.com/me/gd-sync/blob/main/PRIVACY.md")
    );
    assert_eq!(
        legal_url(Legal::Terms, none, &[], "https://github.com/me/gd-sync/").as_deref(),
        Some("https://github.com/me/gd-sync/blob/main/TERMS.md")
    );
    let env = |k: &str| (k == "GDS_PRIVACY_URL").then(|| "https://example.org/privacy".to_string());
    assert_eq!(
        legal_url(Legal::Privacy, env, &[], repo).as_deref(),
        Some("https://example.org/privacy")
    );
    assert_eq!(
        legal_url(Legal::Terms, env, &[], repo).as_deref(),
        Some("https://github.com/me/gd-sync/blob/main/TERMS.md"),
        "the other page keeps its default"
    );
    // A plain http address in the environment is ignored.
    let bad = |_: &str| Some("http://example.org/p".to_string());
    assert_eq!(
        legal_url(Legal::Privacy, bad, &[], repo).as_deref(),
        Some("https://github.com/me/gd-sync/blob/main/PRIVACY.md")
    );
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join(".env");
    std::fs::write(&f, "GDS_TERMS_URL=\"https://example.org/terms\"\n").unwrap();
    assert_eq!(
        legal_url(Legal::Terms, none, &[f], repo).as_deref(),
        Some("https://example.org/terms")
    );
}

#[test]
fn acct_018_drive_pages_open_as_the_chosen_account() {
    assert_eq!(
        drive_web_url("https://drive.google.com/drive/my-drive", Some("a+b@gmail.com")),
        "https://drive.google.com/drive/my-drive?authuser=a%2Bb%40gmail.com"
    );
    assert_eq!(
        drive_web_url("https://drive.google.com/drive/my-drive", None),
        "https://drive.google.com/drive/my-drive"
    );
    assert_eq!(
        drive_web_url("https://drive.google.com/drive/my-drive", Some("")),
        "https://drive.google.com/drive/my-drive"
    );
}
