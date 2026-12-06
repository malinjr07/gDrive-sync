//! AUTH-001..012, SEC-002 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gds_drive::oauth::{
    build_auth_url, pkce_challenge, pkce_verifier, random_state, start_login, ClientCreds, Endpoints, Token,
};
use gds_drive::token_store::{MemoryStore, TokenStore};
use gds_drive::{Auth, AuthError};
use serde_json::json;
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn creds() -> ClientCreds {
    ClientCreds {
        client_id: "cid.apps.googleusercontent.com".into(),
        client_secret: "csecret-XYZ".into(),
    }
}

fn endpoints(server: &MockServer) -> Endpoints {
    Endpoints {
        auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
        token_url: format!("{}/token", server.uri()),
        revoke_url: format!("{}/revoke", server.uri()),
    }
}

fn params(url: &str) -> HashMap<String, String> {
    url::Url::parse(url).unwrap().query_pairs().into_owned().collect()
}

#[test]
fn auth_001_verifier_format_and_uniqueness() {
    let mut seen = std::collections::HashSet::new();
    for _ in 0..100 {
        let v = pkce_verifier();
        assert!((43..=128).contains(&v.len()), "{}", v.len());
        assert!(
            v.chars().all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)),
            "{v}"
        );
        assert!(seen.insert(v));
    }
    let s1 = random_state();
    assert!(s1.len() >= 22 && s1 != random_state());
}

#[test]
fn auth_002_rfc7636_test_vector() {
    assert_eq!(
        pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn auth_003_authorization_url() {
    let e = Endpoints::google();
    let u = build_auth_url(&e, "cid", "http://127.0.0.1:5555/", "chal", "st8");
    assert!(u.starts_with("https://accounts.google.com/"));
    let p = params(&u);
    assert_eq!(p["code_challenge_method"], "S256");
    assert_eq!(p["code_challenge"], "chal");
    assert_eq!(p["state"], "st8");
    assert_eq!(p["redirect_uri"], "http://127.0.0.1:5555/");
    assert_eq!(p["response_type"], "code");
    assert_eq!(p["scope"], "https://www.googleapis.com/auth/drive");
    assert_eq!(p["access_type"], "offline");
    assert!(
        !p.contains_key("client_secret"),
        "secret never goes in the browser URL"
    );
}

async fn token_mock(server: &MockServer, body: serde_json::Value) {
    Mock::given(method("POST"))
        .and(path("/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

fn good_token() -> serde_json::Value {
    json!({"access_token": "at-1", "refresh_token": "rt-1", "expires_in": 3599, "token_type": "Bearer"})
}

#[tokio::test]
async fn auth_004_006_007_loopback_flow() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/token"))
        .and(body_string_contains("grant_type=authorization_code"))
        .and(body_string_contains("code=the-code"))
        .and(body_string_contains("code_verifier="))
        .and(body_string_contains("client_id=cid.apps.googleusercontent.com"))
        .and(body_string_contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"))
        .respond_with(ResponseTemplate::new(200).set_body_json(good_token()))
        .expect(1)
        .mount(&server)
        .await;
    let http = reqwest::Client::new();
    let pending = start_login(http, endpoints(&server), creds()).await.unwrap();
    assert!(pending.local_addr().ip().is_loopback(), "AUTH-006: loopback only");
    let state = params(&pending.auth_url)["state"].clone();
    let base = format!("http://127.0.0.1:{}", pending.local_addr().port());
    let waiter = tokio::spawn(pending.wait(Duration::from_secs(10)));

    let c = reqwest::Client::new();
    // AUTH-006: other paths are ignored
    assert_eq!(
        c.get(format!("{base}/favicon.ico"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    // AUTH-004: wrong state is rejected and the login keeps waiting
    let r = c
        .get(format!("{base}/?code=evil&state=wrong"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    // the real callback completes it
    let r = c
        .get(format!("{base}/?code=the-code&state={state}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let tok = waiter.await.unwrap().unwrap();
    assert_eq!(
        (tok.access_token.as_str(), tok.refresh_token.as_str()),
        ("at-1", "rt-1")
    );
    // single use: listener is closed afterwards
    assert!(c
        .get(format!("{base}/?code=x&state={state}"))
        .send()
        .await
        .is_err());
}

#[tokio::test]
async fn auth_005_user_denied() {
    let server = MockServer::start().await;
    let pending = start_login(reqwest::Client::new(), endpoints(&server), creds())
        .await
        .unwrap();
    let state = params(&pending.auth_url)["state"].clone();
    let port = pending.local_addr().port();
    let waiter = tokio::spawn(pending.wait(Duration::from_secs(10)));
    reqwest::get(format!(
        "http://127.0.0.1:{port}/?error=access_denied&state={state}"
    ))
    .await
    .unwrap();
    assert!(matches!(waiter.await.unwrap(), Err(AuthError::Denied(_))));
}

#[tokio::test]
async fn auth_login_times_out() {
    let server = MockServer::start().await;
    let pending = start_login(reqwest::Client::new(), endpoints(&server), creds())
        .await
        .unwrap();
    assert!(matches!(
        pending.wait(Duration::from_millis(200)).await,
        Err(AuthError::Timeout)
    ));
}

#[tokio::test]
async fn auth_009_missing_refresh_token_rejected() {
    let server = MockServer::start().await;
    token_mock(&server, json!({"access_token": "at", "expires_in": 3600})).await;
    let r = gds_drive::oauth::exchange_code(
        &reqwest::Client::new(),
        &endpoints(&server),
        &creds(),
        "code",
        "http://127.0.0.1:1/",
        "verifier",
    )
    .await;
    assert!(matches!(r, Err(AuthError::NoRefreshToken)), "{r:?}");
}

#[tokio::test]
async fn auth_008_invalid_grant_means_sign_in_again() {
    let server = MockServer::start().await;
    Mock::given(path("/token"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": "invalid_grant"})))
        .expect(1)
        .mount(&server)
        .await;
    let r = gds_drive::oauth::refresh(&reqwest::Client::new(), &endpoints(&server), &creds(), "rt").await;
    assert!(matches!(r, Err(AuthError::InvalidGrant)), "{r:?}");
}

fn expired(refresh: &str) -> Token {
    Token {
        access_token: "old".into(),
        refresh_token: refresh.into(),
        expires_at_ms: 0,
        email: None,
    }
}

#[tokio::test]
async fn auth_012_refresh_is_cached() {
    let server = MockServer::start().await;
    Mock::given(path("/token"))
        .and(body_string_contains("grant_type=refresh_token"))
        .and(body_string_contains("refresh_token=rt-9"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"access_token": "fresh", "expires_in": 3599})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    store.save(&expired("rt-9")).unwrap();
    let auth = Auth::with_endpoints(creds(), store.clone(), endpoints(&server));
    assert_eq!(auth.access_token().await.unwrap(), "fresh");
    assert_eq!(
        auth.access_token().await.unwrap(),
        "fresh",
        "second call uses the cache"
    );
    // refresh token kept when Google does not send a new one
    assert_eq!(store.load().unwrap().unwrap().refresh_token, "rt-9");
}

#[tokio::test]
async fn auth_011_logout_revokes_and_deletes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/revoke"))
        .and(body_string_contains("token=rt-5"))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let store = Arc::new(MemoryStore::default());
    store.save(&expired("rt-5")).unwrap();
    let auth = Auth::with_endpoints(creds(), store.clone(), endpoints(&server));
    assert!(auth.signed_in());
    auth.logout().await.unwrap();
    assert!(!auth.signed_in());
    assert!(store.load().unwrap().is_none());
    assert!(matches!(auth.access_token().await, Err(AuthError::NotSignedIn)));
}

#[test]
fn sec_002_debug_output_is_redacted() {
    let t = Token {
        access_token: "AT-secret".into(),
        refresh_token: "RT-secret".into(),
        expires_at_ms: 1,
        email: None,
    };
    let c = creds();
    let s = format!("{t:?} {c:?}");
    assert!(
        !s.contains("AT-secret") && !s.contains("RT-secret") && !s.contains("csecret-XYZ"),
        "{s}"
    );
}

#[tokio::test]
async fn sec_003_auth_errors_carry_no_secrets() {
    let server = MockServer::start().await;
    Mock::given(path("/token"))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal"))
        .mount(&server)
        .await;
    let e = gds_drive::oauth::refresh(
        &reqwest::Client::new(),
        &endpoints(&server),
        &creds(),
        "RT-SECRET",
    )
    .await
    .unwrap_err();
    let s = format!("{e} {e:?}");
    assert!(!s.contains("RT-SECRET") && !s.contains("csecret-XYZ"), "{s}");
}
