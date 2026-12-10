//! GD Sync's Google side: OAuth 2.0 sign-in for native apps (RFC 8252: system
//! browser, loopback redirect, PKCE S256), token storage in the OS keychain,
//! and a small Google Drive v3 REST client that implements
//! [`gds_core::remote::Remote`].

pub mod accounts;
pub mod auth;
pub mod client;
mod error;
pub mod links;
pub mod oauth;
pub mod ownership;
pub mod quota;
pub mod token_store;

pub use auth::Auth;
pub use error::AuthError;
