//! NET-001..014, SEC-003..005 (docs/test-catalogue.md). Runs against a local mock HTTP server.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use gds_core::remote::{Props, Remote, RemoteError, PROP_DEVICE_NAME};
use gds_drive::client::{escape_query, ClientOptions, DriveClient, TokenProvider};
use gds_drive::AuthError;
use serde_json::json;
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TOKEN: &str = "tok-SECRET-123";

#[derive(Default)]
struct FakeTokens {
    invalidated: AtomicUsize,
}

impl TokenProvider for FakeTokens {
    async fn token(&self) -> Result<String, AuthError> {
        Ok(TOKEN.to_string())
    }
    fn invalidate(&self) {
        self.invalidated.fetch_add(1, Ordering::SeqCst);
    }
}

fn opts() -> ClientOptions {
    ClientOptions {
        max_attempts: 4,
        base_delay: Duration::from_millis(5),
        request_timeout: Duration::from_secs(2),
        upload_chunk: 256 * 1024,
        quota_units_per_min: 1_000_000,
    }
}

async fn setup() -> (MockServer, DriveClient<FakeTokens>, Arc<FakeTokens>) {
    let server = MockServer::start().await;
    let tokens = Arc::new(FakeTokens::default());
    let client = DriveClient::for_tests(tokens.clone(), &server.uri(), opts());
    (server, client, tokens)
}

fn file_json(id: &str, name: &str) -> serde_json::Value {
    json!({"id": id, "name": name, "mimeType": "text/plain", "md5Checksum": "5d41402abc4b2a76b9719d911017c592",
           "size": "5", "modifiedTime": "2026-12-05T10:00:00.123Z", "parents": ["root"], "trashed": false,
           "ownedByMe": true, "capabilities": {"canAddChildren": false}})
}

#[tokio::test]
async fn net_001_listing_follows_pages_and_parses_fields() {
    let (server, client, _) = setup().await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .and(query_param("pageToken", "p2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": [file_json("2", "b")]})))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/drive/v3/files"))
        .and(header("authorization", format!("Bearer {TOKEN}").as_str()))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"nextPageToken": "p2", "files": [file_json("1", "a")]})),
        )
        .with_priority(2)
        .mount(&server)
        .await;
    let files = client.list_children("root").await.unwrap();
    assert_eq!(files.len(), 2);
    let a = &files[0];
    assert_eq!((a.id.as_str(), a.name.as_str(), a.size), ("1", "a", 5));
    assert_eq!(a.md5.as_deref(), Some("5d41402abc4b2a76b9719d911017c592"));
    assert_eq!(a.modified_ms, 1_796_464_800_123);
    let req = &server.received_requests().await.unwrap()[0];
    let q: String = req
        .url
        .query_pairs()
        .find(|(k, _)| k == "q")
        .unwrap()
        .1
        .into_owned();
    assert_eq!(q, "'root' in parents and trashed = false");
}

#[tokio::test]
async fn net_002_429_and_5xx_are_retried() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/files/x"))
        .respond_with(ResponseTemplate::new(429))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/files/x"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/files/x"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file_json("x", "x.txt")))
        .with_priority(3)
        .mount(&server)
        .await;
    assert_eq!(client.get_file("x").await.unwrap().id, "x");
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

fn err403(reason: &str) -> ResponseTemplate {
    ResponseTemplate::new(403)
        .set_body_json(json!({"error": {"code": 403, "message": "nope", "errors": [{"reason": reason}]}}))
}

#[tokio::test]
async fn net_003_rate_limit_403_retried_permission_403_not() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/files/rl"))
        .respond_with(err403("userRateLimitExceeded"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/files/rl"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file_json("rl", "a")))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/files/perm"))
        .respond_with(err403("insufficientFilePermissions"))
        .expect(1)
        .mount(&server)
        .await;
    assert!(client.get_file("rl").await.is_ok());
    let e = client.get_file("perm").await.unwrap_err();
    assert!(matches!(e, RemoteError::Forbidden(_)), "{e:?}");
}

#[tokio::test]
async fn net_004_401_refreshes_once() {
    let (server, client, tokens) = setup().await;
    Mock::given(path("/drive/v3/files/a"))
        .respond_with(ResponseTemplate::new(401))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/files/a"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file_json("a", "a")))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/files/b"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    assert!(client.get_file("a").await.is_ok());
    assert_eq!(tokens.invalidated.load(Ordering::SeqCst), 1);
    let e = client.get_file("b").await.unwrap_err();
    assert!(matches!(e, RemoteError::Auth(_)), "{e:?}");
}

#[tokio::test]
async fn net_005_retries_stop_at_max_attempts() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/files/x"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    assert!(client.get_file("x").await.is_err());
    assert_eq!(server.received_requests().await.unwrap().len(), 4);
}

#[tokio::test]
async fn net_006_resumable_upload_and_dev_001_properties() {
    let (server, client, _) = setup().await;
    let session = format!("{}/upload/session/abc", server.uri());
    Mock::given(method("POST"))
        .and(path("/upload/drive/v3/files"))
        .and(query_param("uploadType", "resumable"))
        .and(header("x-upload-content-length", "5"))
        .and(body_string_contains("\"name\":\"x.txt\""))
        .and(body_string_contains("\"parents\":[\"parent\"]"))
        .and(body_string_contains(PROP_DEVICE_NAME))
        .and(body_string_contains(
            "\"modifiedTime\":\"2026-12-05T10:00:00.123Z\"",
        ))
        .respond_with(ResponseTemplate::new(200).insert_header("Location", session.as_str()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/session/abc"))
        .and(body_string_contains("hello"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file_json("new", "x.txt")))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("x.txt");
    std::fs::write(&p, "hello").unwrap();
    let mut props = Props::new();
    props.insert(PROP_DEVICE_NAME.into(), "pc".into());
    let f = client
        .upload("parent", "x.txt", &p, 1_796_464_800_123, &props)
        .await
        .unwrap();
    assert_eq!(f.id, "new");
}

#[tokio::test]
async fn net_007_zero_byte_upload() {
    let (server, client, _) = setup().await;
    let session = format!("{}/upload/session/z", server.uri());
    Mock::given(method("POST"))
        .and(path("/upload/drive/v3/files"))
        .and(header("x-upload-content-length", "0"))
        .respond_with(ResponseTemplate::new(200).insert_header("Location", session.as_str()))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/session/z"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file_json("z", "empty")))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("empty");
    std::fs::write(&p, "").unwrap();
    assert_eq!(
        client
            .upload("root", "empty", &p, 0, &Props::new())
            .await
            .unwrap()
            .id,
        "z"
    );
}

#[tokio::test]
async fn net_008_update_uses_patch() {
    let (server, client, _) = setup().await;
    let session = format!("{}/upload/session/u", server.uri());
    Mock::given(method("PATCH"))
        .and(path("/upload/drive/v3/files/fid"))
        .and(query_param("uploadType", "resumable"))
        .respond_with(ResponseTemplate::new(200).insert_header("Location", session.as_str()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/session/u"))
        .respond_with(ResponseTemplate::new(200).set_body_json(file_json("fid", "a")))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a");
    std::fs::write(&p, "data").unwrap();
    assert_eq!(
        client.update("fid", &p, 0, &Props::new()).await.unwrap().id,
        "fid"
    );
}

#[tokio::test]
async fn net_009_trash_falls_back_to_remove_parent() {
    let (server, client, _) = setup().await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/f1"))
        .and(query_param("removeParents", "par"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .with_priority(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/drive/v3/files/f1"))
        .and(body_string_contains("\"trashed\":true"))
        .respond_with(err403("insufficientFilePermissions"))
        .with_priority(2)
        .mount(&server)
        .await;
    client.trash("f1", Some("par")).await.unwrap();
}

#[tokio::test]
async fn net_010_changes_feed() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/changes"))
        .and(query_param("pageToken", "t1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"nextPageToken": "t2", "changes": [{"fileId": "a"}]})),
        )
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/changes"))
        .and(query_param("pageToken", "t2"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"newStartPageToken": "t3", "changes": [{"fileId": "b"}, {"fileId": "c"}]}),
            ),
        )
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/changes/startPageToken"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"startPageToken": "t1"})))
        .mount(&server)
        .await;
    assert_eq!(client.changes_start_token().await.unwrap(), "t1");
    assert_eq!(client.changes_since("t1").await.unwrap(), (3, "t3".to_string()));
}

#[tokio::test]
async fn net_011_download_streams_to_disk() {
    let (server, client, _) = setup().await;
    let body: Vec<u8> = (0..200_000u32).map(|i| u8::try_from(i % 251).unwrap()).collect();
    Mock::given(path("/drive/v3/files/big"))
        .and(query_param("alt", "media"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("big.bin");
    client.download_to("big", &dest).await.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), body);
}

#[tokio::test]
async fn net_012_error_bodies_are_parsed() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/files/gone"))
        .respond_with(ResponseTemplate::new(404).set_body_json(
            json!({"error": {"code": 404, "message": "File not found: gone.", "errors": [{"reason": "notFound"}]}}),
        ))
        .mount(&server)
        .await;
    let e = client.get_file("gone").await.unwrap_err();
    assert!(
        matches!(&e, RemoteError::NotFound(m) if m.contains("File not found")),
        "{e:?}"
    );
}

#[tokio::test]
async fn net_013_folder_picker_queries() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": []})))
        .mount(&server)
        .await;
    client.list_folders("root").await.unwrap();
    client.list_folders("shared").await.unwrap();
    let reqs = server.received_requests().await.unwrap();
    let q = |r: &Request| {
        r.url
            .query_pairs()
            .find(|(k, _)| k == "q")
            .unwrap()
            .1
            .into_owned()
    };
    assert_eq!(
        q(&reqs[0]),
        "mimeType = 'application/vnd.google-apps.folder' and trashed = false and 'root' in parents"
    );
    assert_eq!(
        q(&reqs[1]),
        "mimeType = 'application/vnd.google-apps.folder' and trashed = false and sharedWithMe = true"
    );
}

#[tokio::test]
async fn net_014_stalled_server_times_out() {
    let server = MockServer::start().await;
    let tokens = Arc::new(FakeTokens::default());
    let o = ClientOptions {
        max_attempts: 1,
        base_delay: Duration::from_millis(1),
        request_timeout: Duration::from_millis(300),
        upload_chunk: 256 * 1024,
        quota_units_per_min: 1_000_000,
    };
    let client = DriveClient::for_tests(tokens, &server.uri(), o);
    Mock::given(path("/drive/v3/files/slow"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(5))
                .set_body_json(file_json("slow", "s")),
        )
        .mount(&server)
        .await;
    let started = std::time::Instant::now();
    assert!(client.get_file("slow").await.is_err());
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[tokio::test]
async fn sec_003_errors_never_contain_the_token() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/files/x"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    let e = client.get_file("x").await.unwrap_err();
    assert!(!format!("{e} {e:?}").contains(TOKEN));
    let e = client
        .download_to("x", Path::new("/definitely/not/a/dir/f"))
        .await
        .unwrap_err();
    assert!(!format!("{e} {e:?}").contains(TOKEN));
}

#[tokio::test]
async fn sec_004_token_never_sent_to_untrusted_upload_url() {
    let (server, client, _) = setup().await;
    let evil = MockServer::start().await;
    let session = format!("{}/steal", evil.uri());
    Mock::given(method("POST"))
        .and(path("/upload/drive/v3/files"))
        .respond_with(ResponseTemplate::new(200).insert_header("Location", session.as_str()))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("a");
    std::fs::write(&p, "a").unwrap();
    let e = client
        .upload("root", "a", &p, 0, &Props::new())
        .await
        .unwrap_err();
    assert!(format!("{e}").contains("untrusted"), "{e}");
    assert!(
        evil.received_requests().await.unwrap().is_empty(),
        "nothing may reach the other host"
    );
}

#[test]
fn sec_005_query_escaping() {
    assert_eq!(escape_query("abc"), "'abc'");
    assert_eq!(escape_query("a'b"), r"'a\'b'");
    assert_eq!(escape_query(r"a\b"), r"'a\\b'");
    assert_eq!(
        escape_query(r"x' or name contains 'y"),
        r"'x\' or name contains \'y'"
    );
}

#[test]
fn sec_019_production_client_is_https_only() {
    let tokens = Arc::new(FakeTokens::default());
    let client = DriveClient::new(tokens).unwrap();
    assert!(client.api_base().starts_with("https://www.googleapis.com/"));
    assert!(client.upload_base().starts_with("https://www.googleapis.com/"));
}

#[tokio::test]
async fn net_017_shared_drives_and_computers() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/drives"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"drives": [
            {"id": "d1", "name": "Team", "capabilities": {"canAddChildren": true}},
            {"id": "d2", "name": "Readers", "capabilities": {"canAddChildren": false}}
        ]})))
        .mount(&server)
        .await;
    let mut laptop = file_json("c1", "My Laptop");
    laptop["mimeType"] = json!("application/vnd.google-apps.folder");
    laptop["parents"] = json!([]);
    laptop["capabilities"] = json!({"canAddChildren": true});
    let mut normal = file_json("f1", "Inside My Drive");
    normal["mimeType"] = json!("application/vnd.google-apps.folder");
    Mock::given(path("/drive/v3/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": [laptop, normal]})))
        .mount(&server)
        .await;

    let drives = client.list_folders("drives").await.unwrap();
    assert_eq!(drives.len(), 2);
    assert!(drives[0].is_folder() && drives[0].can_add_children && !drives[1].can_add_children);

    let computers = client.list_folders("computers").await.unwrap();
    assert_eq!(
        computers.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        ["c1"],
        "only folders outside My Drive"
    );

    let reqs = server.received_requests().await.unwrap();
    let files_req = reqs.iter().find(|r| r.url.path() == "/drive/v3/files").unwrap();
    let qp: std::collections::HashMap<String, String> = files_req.url.query_pairs().into_owned().collect();
    assert_eq!(
        qp["corpora"], "allDrives",
        "shared drive items need corpora=allDrives"
    );
    assert!(qp["q"].contains("'me' in owners"));
}

#[tokio::test]
async fn net_018_starred_recent_and_search_queries() {
    let (server, client, _) = setup().await;
    Mock::given(path("/drive/v3/files"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"files": []})))
        .mount(&server)
        .await;
    client.list_folders("starred").await.unwrap();
    client.list_folders("recent").await.unwrap();
    client.search_folders("it's").await.unwrap();
    let reqs = server.received_requests().await.unwrap();
    let qp = |i: usize| -> std::collections::HashMap<String, String> {
        reqs[i].url.query_pairs().into_owned().collect()
    };
    assert!(qp(0)["q"].ends_with("starred = true"));
    assert_eq!(qp(1)["orderBy"], "viewedByMeTime desc");
    assert!(
        qp(2)["q"].ends_with(r"name contains 'it\'s'"),
        "SEC-005: search text is escaped: {}",
        qp(2)["q"]
    );
}

/// NET-019: a large upload goes in 256 KiB-multiple chunks; after a failed chunk the
/// client asks Drive how much it has and resumes there instead of restarting.
#[tokio::test]
async fn net_019_chunked_upload_resumes_after_a_failed_chunk() {
    let (server, client, _) = setup().await;
    let session = format!("{}/upload/session/big", server.uri());
    let size: u64 = 600 * 1024;
    Mock::given(method("POST"))
        .and(path("/upload/drive/v3/files"))
        .and(header("x-upload-content-length", size.to_string().as_str()))
        .respond_with(ResponseTemplate::new(200).insert_header("Location", session.as_str()))
        .expect(1)
        .mount(&server)
        .await;
    let range = |a: u64, b: u64| format!("bytes {a}-{b}/{size}");
    // Chunk 1 is stored.
    Mock::given(method("PUT"))
        .and(path("/upload/session/big"))
        .and(header("content-range", range(0, 262_143).as_str()))
        .respond_with(ResponseTemplate::new(308).insert_header("Range", "bytes=0-262143"))
        .expect(1)
        .mount(&server)
        .await;
    // Chunk 2 fails once with a server error, then is stored.
    Mock::given(method("PUT"))
        .and(path("/upload/session/big"))
        .and(header("content-range", range(262_144, 524_287).as_str()))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/upload/session/big"))
        .and(header("content-range", range(262_144, 524_287).as_str()))
        .respond_with(ResponseTemplate::new(308).insert_header("Range", "bytes=0-524287"))
        .with_priority(2)
        .mount(&server)
        .await;
    // The status check after the failure says only chunk 1 arrived.
    Mock::given(method("PUT"))
        .and(path("/upload/session/big"))
        .and(header("content-range", format!("bytes */{size}").as_str()))
        .respond_with(ResponseTemplate::new(308).insert_header("Range", "bytes=0-262143"))
        .expect(1)
        .mount(&server)
        .await;
    // The last chunk completes the file.
    Mock::given(method("PUT"))
        .and(path("/upload/session/big"))
        .and(header("content-range", range(524_288, size - 1).as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(file_json("big", "big.bin")))
        .expect(1)
        .mount(&server)
        .await;

    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("big.bin");
    let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    std::fs::write(&p, &data).unwrap();
    let meter = gds_core::remote::Meter::new();
    let f = client
        .upload_metered("root", "big.bin", &p, 1_796_464_800_000, &Props::new(), &meter)
        .await
        .unwrap();
    assert_eq!(f.id, "big");
    // UI-018: the meter ends at the file size (it went back to 256 KiB after the
    // failed chunk, not to zero).
    assert_eq!(meter.get(), size);

    // Bytes were never sent twice from the start, and each chunk carried its own slice.
    let puts: Vec<_> = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.method.as_str() == "PUT")
        .collect();
    let first = puts
        .iter()
        .filter(|r| {
            r.headers
                .get("content-range")
                .is_some_and(|v| v == range(0, 262_143).as_str())
        })
        .count();
    assert_eq!(first, 1, "chunk 1 must not be re-sent");
    let last = puts
        .iter()
        .find(|r| {
            r.headers
                .get("content-range")
                .is_some_and(|v| v == range(524_288, size - 1).as_str())
        })
        .unwrap();
    assert_eq!(last.body, data[524_288..].to_vec());
}

/// NET-019: network errors keep their cause ("error sending request: …") so the
/// Activity tab says why a transfer failed.
#[tokio::test]
async fn net_019_network_errors_include_the_cause() {
    let tokens = Arc::new(FakeTokens::default());
    let o = ClientOptions {
        max_attempts: 1,
        base_delay: Duration::from_millis(1),
        request_timeout: Duration::from_millis(500),
        upload_chunk: 256 * 1024,
        quota_units_per_min: 1_000_000,
    };
    // Nothing listens on port 9 (discard) on test machines.
    let client = DriveClient::for_tests(tokens, "http://127.0.0.1:9", o);
    let err = client.get_file("x").await.unwrap_err();
    let RemoteError::Network(msg) = err else {
        panic!("expected a network error, got {err:?}");
    };
    assert!(msg.contains(": "), "cause missing from {msg:?}");
    assert!(!msg.contains("127.0.0.1:9/"), "no URLs in messages: {msg:?}");
}

#[tokio::test]
async fn scale_007_change_log_brings_each_items_details() {
    let (server, client, _) = setup().await;
    let mut trashed = file_json("t", "old.txt");
    trashed["trashed"] = json!(true);
    Mock::given(path("/drive/v3/changes"))
        .and(query_param("pageToken", "t1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"nextPageToken": "t2", "changes": [
                {"fileId": "a", "removed": false, "changeType": "file", "file": file_json("a", "a.txt")},
                {"fileId": "gone", "removed": true, "changeType": "file"}
            ]})),
        )
        .mount(&server)
        .await;
    Mock::given(path("/drive/v3/changes"))
        .and(query_param("pageToken", "t2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"newStartPageToken": "t3", "changes": [
                {"fileId": "t", "removed": false, "changeType": "file", "file": trashed},
                {"driveId": "sd1", "removed": false, "changeType": "drive"}
            ]}),
        ))
        .mount(&server)
        .await;
    let (changes, next) = client.changes_list("t1").await.unwrap();
    assert_eq!(next, "t3");
    assert_eq!(changes.len(), 3, "the shared drive's own change is skipped");
    let a = changes[0].file.as_ref().unwrap();
    assert_eq!(
        (a.name.as_str(), a.md5.as_deref(), a.size),
        ("a.txt", Some("5d41402abc4b2a76b9719d911017c592"), 5)
    );
    assert_eq!(a.parents, vec!["root".to_string()]);
    assert!(changes[1].removed && changes[1].file.is_none());
    assert!(changes[2].file.as_ref().unwrap().trashed);

    let req = &server.received_requests().await.unwrap()[0];
    let q: std::collections::HashMap<String, String> = req.url.query_pairs().into_owned().collect();
    assert!(
        q["fields"].contains("changes(fileId,removed,changeType,file(id,name,mimeType,md5Checksum"),
        "{}",
        q["fields"]
    );
    assert_eq!(q["includeRemoved"], "true");
    assert_eq!(q["includeItemsFromAllDrives"], "true");
    assert_eq!(q["pageSize"], "1000");
}
