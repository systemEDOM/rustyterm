//! Error type for update checks, downloads and staged replacement.

use std::path::PathBuf;

/// Errors returned by the self-updater.
///
/// No variant carries secrets; remote-controlled text (tags, names, stderr)
/// is truncated and stripped of control characters before it is included.
#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    /// The HTTP transport (system `curl`) failed or is unavailable.
    #[error("update transport error: {0}")]
    Transport(String),
    /// GitHub's API rate limit was reached (HTTP 403/429 reported by `curl --fail`).
    #[error("GitHub rate limit reached; try again later")]
    RateLimited,
    /// A URL was not an allowed HTTPS GitHub URL.
    #[error("URL is not an allowed HTTPS GitHub URL")]
    InvalidUrl,
    /// Release metadata, the current version or a downloaded size was malformed.
    #[error("invalid release metadata: {0}")]
    InvalidRelease(String),
    /// `SHA256SUMS.txt` was not valid UTF-8 text in the expected format, or an
    /// expected SHA-256 hex digest was malformed.
    #[error("invalid checksum file format")]
    InvalidChecksumFormat,
    /// The detached Ed25519 signature over `SHA256SUMS.txt` was malformed or
    /// did not verify with the embedded release signing key.
    #[error("release checksum signature verification failed")]
    InvalidSignature,
    /// The downloaded bytes did not match the SHA-256 digest from the release.
    #[error("checksum mismatch for `{asset}`: expected {expected}, got {actual}")]
    ChecksumMismatch {
        /// Asset file name the checksum was looked up for.
        asset: String,
        /// Expected lowercase hex digest from `SHA256SUMS.txt`.
        expected: String,
        /// Actual lowercase hex digest of the downloaded bytes.
        actual: String,
    },
    /// A required release asset or checksum entry was missing.
    #[error("release asset not found: `{0}`")]
    AssetNotFound(String),
    /// A response or payload exceeded the hard size cap.
    #[error("update payload exceeds the allowed size limit")]
    TooLarge,
    /// Self-update is not offered on this platform (for example macOS).
    #[error("self-update is not supported on this platform; download the release manually")]
    UnsupportedPlatform,
    /// The install directory cannot be written by the current user; the update
    /// must be downloaded manually (or installed through the package manager).
    #[error("install directory is not writable, download the update manually: {}", .0.display())]
    NotWritable(PathBuf),
    /// A local filesystem operation failed while staging or applying an update.
    #[error("update I/O error: {0}")]
    Io(#[from] std::io::Error),
}
