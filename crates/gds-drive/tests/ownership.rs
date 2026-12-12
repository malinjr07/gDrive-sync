//! OWN-012, NET-022: the Drive requests behind ownership transfer, the sharing
//! limit, and quota pacing (docs/test-catalogue.md). Runs against a mock server.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use gds_core::ownership::{OwnershipApi, SHARING_LIMIT};
use gds_core::remote::RemoteError;
use gds_drive::client::{ClientOptions, DriveClient, TokenProvider};
use gds_drive::quota::{units_for, QuotaGate};
use gds_drive::AuthError;
use reqwest::Method;
use serde_json::json;
use wiremock::matchers::{body_partial_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

struct Tokens;

impl TokenProvider for Tokens {
    async fn token(&self) -> Result<String, AuthError> {
        Ok("tok".into())
    }
    fn invalidate(&self) {}
}

async fn setup() -> (MockServer, DriveClient<Tokens>) {
    let server = MockServer::start().await;
    let opts = ClientOptions {
        max_attempts: 4,
        base_delay: Duration::from_millis(5),
        request_timeout: Duration::from_secs(2),
        upload_chunk: 256 * 1024,
        quota_units_per_min: 1_000_000,
    };
    let client = DriveClient::for_tests(Arc::new(Tokens), &server.uri(), opts);
    (server, client)
}

#[tokio::test]
async fn own_012_offer_marks_the_recipient_pending_owner() {
    let (server, client) = setup().await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/f1/permissions/perm-bob"))
        .and(body_partial_json(json!({"role": "writer", "pendingOwner": true})))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": "perm-bob", "pendingOwner": true})),
        )
        .expect(1)
        .mount(&server)
        .await;
    client.offer("f1", "perm-bob").await.unwrap();
}

#[tokio::test]
async fn own_012_accept_transfers_ownership_to_me() {
    let (server, client) = setup().await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/f1/permissions/perm-me"))
        .and(query_param("transferOwnership", "true"))
        .and(body_partial_json(json!({"role": "owner"})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "perm-me"})))
        .expect(1)
        .mount(&server)
        .await;
    client.accept("f1", "perm-me").await.unwrap();
}

#[tokio::test]
async fn own_012_recipient_permission_reuses_or_creates_without_email() {
    let (server, client) = setup().await;
    // Bob already has access on f1 (e.g. inherited from the shared folder).
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/f1/permissions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "permissions": [{"id": "perm-alice", "emailAddress": "alice@gmail.com"},
                            {"id": "perm-bob", "emailAddress": "Bob@Gmail.com"}]})))
        .mount(&server)
        .await;
    assert_eq!(
        client
            .recipient_permission("f1", "bob@gmail.com", true)
            .await
            .unwrap(),
        "perm-bob"
    );
    // No access on f2: a writer permission is created, quietly.
    Mock::given(method("GET"))
        .and(path("/drive/v3/files/f2/permissions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"permissions": []})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/drive/v3/files/f2/permissions"))
        .and(query_param("sendNotificationEmail", "false"))
        .and(body_partial_json(
            json!({"role": "writer", "type": "user", "emailAddress": "bob@gmail.com"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "perm-bob"})))
        .expect(1)
        .mount(&server)
        .await;
    assert_eq!(
        client
            .recipient_permission("f2", "bob@gmail.com", false)
            .await
            .unwrap(),
        "perm-bob"
    );
}

#[tokio::test]
async fn own_012_children_report_what_is_offered_to_me() {
    let (server, client) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": [
            {"id": "a", "name": "a.txt", "mimeType": "text/plain", "ownedByMe": false,
             "owners": [{"emailAddress": "alice@gmail.com"}], "capabilities": {"canAcceptOwnership": true}},
            {"id": "d", "name": "Docs", "mimeType": "application/vnd.google-apps.folder", "ownedByMe": false,
             "capabilities": {"canAcceptOwnership": false}}
        ]})))
        .mount(&server)
        .await;
    let kids = client.children("root1").await.unwrap();
    assert_eq!(kids.len(), 2);
    assert_eq!(kids[0].me_pending, Some(true));
    assert_eq!(kids[0].owner.as_deref(), Some("alice@gmail.com"));
    assert!(kids[1].is_folder);
    assert_eq!(kids[1].me_pending, Some(false));
}

#[tokio::test]
async fn own_004_sharing_limit_is_returned_at_once_not_retried() {
    let (server, client) = setup().await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/f1/permissions/perm-bob"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"error": {
            "code": 403, "message": "Sorry, you have exceeded your sharing quota.",
            "errors": [{"reason": "sharingRateLimitExceeded", "message": "x"}]}})))
        .expect(1)
        .mount(&server)
        .await;
    match client.offer("f1", "perm-bob").await {
        Err(RemoteError::RateLimited(m)) => assert!(m.starts_with(SHARING_LIMIT), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn net_022_quota_units_follow_googles_table() {
    let u = |s: &str| url::Url::parse(s).unwrap();
    let base = "https://www.googleapis.com/drive/v3";
    assert_eq!(units_for(&Method::GET, &u(&format!("{base}/files/abc"))), 5);
    assert_eq!(
        units_for(&Method::GET, &u(&format!("{base}/about?fields=user"))),
        5
    );
    assert_eq!(units_for(&Method::GET, &u(&format!("{base}/files?q=x"))), 100);
    assert_eq!(
        units_for(&Method::GET, &u(&format!("{base}/files/abc/permissions"))),
        100
    );
    assert_eq!(
        units_for(&Method::GET, &u(&format!("{base}/files/abc?alt=media"))),
        200
    );
    assert_eq!(
        units_for(&Method::PATCH, &u(&format!("{base}/files/abc/permissions/p"))),
        50
    );
    assert_eq!(units_for(&Method::POST, &u(&format!("{base}/files"))), 50);
    assert_eq!(
        units_for(&Method::GET, &u(&format!("{base}/changes/startPageToken"))),
        5
    );
}

#[tokio::test]
async fn net_022_quota_gate_waits_instead_of_going_over() {
    let gate = QuotaGate::with_window(250, Duration::from_millis(300));
    let t = Instant::now();
    for _ in 0..5 {
        gate.take(50).await; // 250 units: fits
    }
    assert!(t.elapsed() < Duration::from_millis(100));
    assert_eq!(gate.used(), 250);
    gate.take(50).await; // over: waits for the window to roll
    assert!(t.elapsed() >= Duration::from_millis(290), "{:?}", t.elapsed());
    assert!(gate.used() <= 250);
}

#[tokio::test]
async fn own_018_children_report_who_is_already_offered_ownership() {
    let (server, client) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": [
            {"id": "a", "name": "a.txt", "mimeType": "text/plain", "ownedByMe": true,
             "owners": [{"emailAddress": "me@gmail.com"}],
             "permissions": [
                {"emailAddress": "me@gmail.com", "pendingOwner": false},
                {"emailAddress": "Bob@Gmail.com", "pendingOwner": true},
                {"emailAddress": "carol@gmail.com"}
             ]},
            {"id": "b", "name": "b.txt", "mimeType": "text/plain", "ownedByMe": false,
             "owners": [{"emailAddress": "carol@gmail.com"}]}
        ]})))
        .mount(&server)
        .await;
    let kids = client.children("root").await.unwrap();
    assert_eq!(kids[0].pending_owners, vec!["bob@gmail.com".to_string()]);
    assert!(
        kids[1].pending_owners.is_empty(),
        "no permissions shown to non-owners"
    );
    assert_eq!(kids[1].owner.as_deref(), Some("carol@gmail.com"));
    let req = &server.received_requests().await.unwrap()[0];
    let fields = req
        .url
        .query_pairs()
        .find(|(k, _)| k == "fields")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    assert!(
        fields.contains("permissions(emailAddress,pendingOwner)"),
        "{fields}"
    );
}
