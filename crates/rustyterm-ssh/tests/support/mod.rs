//! Shared test helpers.
//!
//! The in-process SSH/SFTP test server lives in the crate itself behind the
//! `testing` feature (`rustyterm_ssh::testing`) so the integration tests, the
//! `dev_server` example and the desktop app's smoke tests all use the same
//! implementation. This module simply re-exports it into the test crates.

pub use rustyterm_ssh::testing::*;
