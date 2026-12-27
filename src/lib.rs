//! cpz-mail: an IMAP and SMTP mail client for the CardputerZero.
//!
//! Accounts use provider presets, passwords live in the keyring, and the
//! server work runs through curl in the SDK's one poll loop. Messages prefer
//! their text part and fall back to HTML rendered as clean text.

// Release builds abort on a panic.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod account;
pub mod app;
pub mod html;
pub mod layout;
pub mod markdown;
pub mod mime;
pub mod provider;
pub mod transport;
pub mod url;
pub mod vault;
pub mod videos;
