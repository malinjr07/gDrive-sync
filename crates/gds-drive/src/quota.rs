//! Drive API quota pacing (NET-022).
//!
//! Google meters the Drive API in *quota units* per minute
//! (developers.google.com/workspace/drive/api/guides/limits):
//!
//! | limit                          | units / minute |
//! |--------------------------------|---------------:|
//! | per project (all users)        | 1,000,000      |
//! | per user per project           | 325,000        |
//!
//! | request kind                                   | units |
//! |------------------------------------------------|------:|
//! | read (`files.get`, `permissions.get`, `about`) | 5     |
//! | list (`files.list`, `permissions.list`, …)     | 100   |
//! | edit (create, update, permissions changes)     | 50    |
//! | download (`alt=media`, export)                 | 200   |
//!
//! These are the same in Google's "Testing" publishing status; what Testing
//! changes is who may sign in (at most 100 test users) and that sign-ins expire
//! after 7 days. Going over gives `403 userRateLimitExceeded` or `429`.
//!
//! [`QuotaGate`] keeps one user's requests under a budget per rolling minute
//! (default 250,000 units, well under the 325,000 per-user limit) by waiting
//! before a request that would go over.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::Method;

/// Google's per-user, per-project limit (units per minute).
pub const USER_UNITS_PER_MIN: u64 = 325_000;
/// Google's per-project limit, shared by every user of the app (units per minute).
pub const PROJECT_UNITS_PER_MIN: u64 = 1_000_000;
/// What GD Sync allows itself by default, per account (units per minute).
pub const DEFAULT_UNITS_PER_MIN: u64 = 250_000;
/// What all accounts on one computer may use together (units per minute): below
/// the per-project limit, which every user of the app shares (ACCT-020).
pub const ALL_ACCOUNTS_UNITS_PER_MIN: u64 = 800_000;

/// Units one request costs.
#[must_use]
pub fn units_for(method: &Method, url: &url::Url) -> u64 {
    let path = url.path().trim_end_matches('/');
    let media = url
        .query_pairs()
        .any(|(k, v)| (k == "alt" && v == "media") || (k == "mimeType" && path.ends_with("/export")));
    if *method == Method::GET {
        if media || path.ends_with("/export") || path.ends_with("/download") {
            return 200;
        }
        let last = path.rsplit('/').next().unwrap_or("");
        // Collections: files, permissions, drives, changes, revisions, comments, replies.
        let list = matches!(
            last,
            "files"
                | "permissions"
                | "drives"
                | "changes"
                | "revisions"
                | "comments"
                | "replies"
                | "teamdrives"
        );
        return if list { 100 } else { 5 };
    }
    if path.ends_with("/startPageToken") || path.ends_with("/generateIds") {
        return 5;
    }
    50
}

/// A rolling one-minute budget of quota units.
pub struct QuotaGate {
    cap: u64,
    window: Duration,
    used: Mutex<VecDeque<(Instant, u64)>>,
}

impl QuotaGate {
    /// `cap` units per minute (at least 200, so every request fits).
    #[must_use]
    pub fn per_minute(cap: u64) -> Self {
        Self::with_window(cap, Duration::from_secs(60))
    }

    /// Same with another window (tests).
    #[must_use]
    pub fn with_window(cap: u64, window: Duration) -> Self {
        Self {
            cap: cap.max(200),
            window,
            used: Mutex::new(VecDeque::new()),
        }
    }

    /// Units used in the current window.
    #[must_use]
    pub fn used(&self) -> u64 {
        let now = Instant::now();
        self.used
            .lock()
            .map(|mut g| {
                prune(&mut g, now, self.window);
                g.iter().map(|x| x.1).sum()
            })
            .unwrap_or(0)
    }

    /// Waits until `units` fit in the budget, then records them.
    pub async fn take(&self, units: u64) {
        loop {
            let wait = {
                let Ok(mut g) = self.used.lock() else { return };
                let now = Instant::now();
                prune(&mut g, now, self.window);
                let sum: u64 = g.iter().map(|x| x.1).sum();
                if g.is_empty() || sum + units <= self.cap {
                    g.push_back((now, units));
                    return;
                }
                // Wait until enough of the oldest requests leave the window.
                let mut freed = 0;
                let mut until = now;
                for (t, u) in g.iter() {
                    freed += u;
                    until = *t + self.window;
                    if sum - freed + units <= self.cap {
                        break;
                    }
                }
                until.saturating_duration_since(now) + Duration::from_millis(5)
            };
            tokio::time::sleep(wait).await;
        }
    }
}

fn prune(g: &mut VecDeque<(Instant, u64)>, now: Instant, window: Duration) {
    while g.front().is_some_and(|(t, _)| now.duration_since(*t) >= window) {
        g.pop_front();
    }
}
