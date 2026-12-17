//! GD Sync core: the two-way sync engine and everything it needs that does not
//! talk to the network. The Google Drive client lives in `gds-drive` and plugs in
//! through the [`remote::Remote`] trait.

pub mod clock;
pub mod config;
pub mod engine;
pub mod exclude;
pub mod ignore_file;
pub mod fsutil;
pub mod names;
pub mod ownership;
pub mod recovery;
pub mod remote;
pub mod remote_index;
pub mod state;

#[cfg(any(test, feature = "test-util"))]
pub mod testing;
