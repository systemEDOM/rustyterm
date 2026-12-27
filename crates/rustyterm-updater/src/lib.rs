//! Self-update checks, verification and staged replacement for RustyTerm.
//!
//! The crate is UI-agnostic and dependency-light. It:
//!
//! 1. checks the GitHub Releases API for `systemEDOM/rustyterm` and selects the
//!    payload asset for the current platform ([`check_for_update`]);
//! 2. downloads `SHA256SUMS.txt`, its detached Ed25519 signature
//!    `SHA256SUMS.txt.sig` and the payload over HTTPS via the system `curl`
//!    executable (or any [`HttpTransport`]), verifies the signature with the
//!    embedded release key, then verifies the SHA-256 digest before returning
//!    the bytes ([`download_and_verify`]);
//! 3. before downloading, confirms the install directory is writable
//!    ([`ensure_writable`]) and stages the verified payload next to the
//!    executable as `<exe>.new` plus `<exe>.new.meta` (version and SHA-256)
//!    ([`stage_update`]);
//! 4. on the next process start, re-verifies `<exe>.new` against
//!    `<exe>.new.meta` and swaps it into place ([`apply_on_startup`] /
//!    [`apply_staged`]), relaunching via [`restart_into`];
//! 5. keeps `<exe>.old` until [`confirm_healthy`] is called for the same
//!    version after it has opened the vault successfully, and rolls back to
//!    `<exe>.old` via [`rollback_unconfirmed`] when a newly applied version
//!    never reaches a confirmed unlock;
//! 6. persists non-secret state (24 h check throttle, staged/failed/applied
//!    versions, pending update and unconfirmed launch count) via [`state`].
//!
//! No secrets are handled here and nothing is logged. See the crate README and
//! `docs/adr/0010-auto-updates-github-releases.md` for the release contract
//! (including the checksum signing key) and the security model.

#![forbid(unsafe_code)]

pub mod error;
pub mod http;
pub mod release;
pub mod stage;
pub mod state;
pub mod target;
mod text;
pub mod verify;
pub mod version;

pub use error::UpdateError;
pub use http::{
    ASSET_TIMEOUT_SECS, CONNECT_TIMEOUT_SECS, CurlTransport, HttpTransport, MAX_REDIRECTS,
    METADATA_TIMEOUT_SECS, RELEASE_DOWNLOAD_PREFIX, validate_api_url, validate_download_url,
    validate_github_url,
};
pub use release::{
    ACCEPT_API, API_MAX_BYTES, CHECKSUMS_ASSET, CHECKSUMS_SIGNATURE_ASSET,
    GITHUB_LATEST_RELEASE_URL, MAX_NOTES_BYTES, UpdateCandidate, UpdaterConfig, check_for_update,
};
pub use stage::{
    ApplyOutcome, apply_on_startup, apply_staged, broken_path, cleanup_stale, confirm_healthy,
    ensure_writable, meta_path, old_path, restart_into, rollback_unconfirmed, stage_update,
    staging_path,
};
pub use state::{
    CHECK_INTERVAL_SECS, UpdateState, check_due, load_state, record_checked, save_state,
};
pub use target::{Arch, Target, TargetOs, asset_name, current_target};
pub use verify::{
    ACCEPT_ASSET, ASSET_MAX_BYTES, CHECKSUMS_MAX_BYTES, ChecksumEntry, RELEASE_SIGNING_PUBKEY_HEX,
    SIGNATURE_MAX_BYTES, download_and_verify, parse_checksums, sha256_hex,
};
pub use version::Version;
