//! GitHub Releases metadata: configuration, candidate selection and parsing.
//!
//! The updater reads the latest release from
//! `https://api.github.com/repos/systemEDOM/rustyterm/releases/latest` and
//! expects assets published by release CI:
//!
//! - `rustyterm-<version>-windows-x64.exe` (portable binary, updater payload)
//! - `rustyterm-<version>-linux-x64` and `rustyterm-<version>-linux-arm64`
//! - `SHA256SUMS.txt` with lines `<64 lowercase hex>  <filename>`
//! - `SHA256SUMS.txt.sig` with 64 raw Ed25519 signature bytes over the exact
//!   `SHA256SUMS.txt` bytes
//!
//! `<version>` is the tag without its leading `v` and without build metadata.
//! Only stable `vMAJOR.MINOR.PATCH` release tags are accepted; drafts and
//! prereleases are ignored before the tag is validated.

use serde::Deserialize;

use crate::error::UpdateError;
use crate::http::{HttpTransport, validate_api_url, validate_download_url, validate_github_url};
use crate::target::{Target, asset_name, asset_suffix};
use crate::text::{clean_text, truncate_utf8};
use crate::version::Version;

/// GitHub API endpoint for the latest non-draft, non-prerelease release.
pub const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/systemEDOM/rustyterm/releases/latest";
/// File name of the checksums asset attached to every release.
pub const CHECKSUMS_ASSET: &str = "SHA256SUMS.txt";
/// File name of the detached Ed25519 signature over the checksums asset.
pub const CHECKSUMS_SIGNATURE_ASSET: &str = "SHA256SUMS.txt.sig";
/// `Accept` header sent to the GitHub Releases API.
pub const ACCEPT_API: &str = "application/vnd.github+json";
/// Hard cap for the release metadata response (2 MiB).
pub const API_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Maximum bytes kept from the release notes (`body`).
pub const MAX_NOTES_BYTES: usize = 4 * 1024;
/// Maximum accepted length of an asset file name.
pub(crate) const MAX_ASSET_NAME_LEN: usize = 256;

const RELEASE_HTML_PREFIX: &str = "https://github.com/systemEDOM/rustyterm/releases/";

/// Configuration for [`check_for_update`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdaterConfig {
    /// Version of the running build, for example `0.2.0`.
    pub current_version: String,
    /// GitHub Releases API URL; defaults to [`GITHUB_LATEST_RELEASE_URL`].
    pub api_url: String,
    /// Name of the checksums asset in the release; defaults to [`CHECKSUMS_ASSET`].
    pub checksums_asset: String,
}

impl UpdaterConfig {
    /// Creates a configuration for `current_version` using the real GitHub URLs.
    pub fn new(current_version: impl Into<String>) -> Self {
        Self {
            current_version: current_version.into(),
            api_url: GITHUB_LATEST_RELEASE_URL.to_owned(),
            checksums_asset: CHECKSUMS_ASSET.to_owned(),
        }
    }
}

/// A newer release that has an asset for the current platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCandidate {
    /// Normalized version without the leading `v`, for example `0.3.0`.
    pub version: String,
    /// Original release tag, for example `v0.3.0`.
    pub tag: String,
    /// Release notes (`body`), control characters stripped and capped at
    /// [`MAX_NOTES_BYTES`].
    pub notes: String,
    /// Release page URL on github.com.
    pub html_url: String,
    /// Expected payload asset file name for this target.
    pub asset_name: String,
    /// Validated `browser_download_url` of the payload asset.
    pub asset_url: String,
    /// Validated `browser_download_url` of the checksums asset.
    pub checksums_url: String,
    /// Validated `browser_download_url` of the detached Ed25519 signature
    /// over the checksums asset (`<checksums asset>.sig`).
    pub checksums_signature_url: String,
    /// Size in bytes reported by the GitHub API, when present.
    pub size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct Release {
    #[serde(default)]
    tag_name: Option<String>,
    #[serde(default, rename = "name")]
    _name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Deserialize)]
struct ReleaseAsset {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    browser_download_url: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

/// Checks the configured GitHub release and returns a candidate when it is
/// newer than `config.current_version` and has a payload for `target`.
///
/// Drafts and prereleases are ignored (`Ok(None)`). A release tag must be a
/// strict stable `vMAJOR.MINOR.PATCH` tag (leading `v`, exactly three
/// dot-separated non-empty ASCII-digit segments, no `-`/`+` suffix); any other
/// tag is rejected with [`UpdateError::InvalidRelease`]. Releases that are not
/// newer than the running version yield `Ok(None)`. The API response is capped
/// at [`API_MAX_BYTES`] and the API URL must be on `api.github.com`.
///
/// # Errors
///
/// - [`UpdateError::UnsupportedPlatform`] for macOS, Windows on Arm and other
///   platforms without a payload (returned before any network request);
/// - [`UpdateError::InvalidUrl`] if an asset download URL is not on
///   `https://github.com/systemEDOM/rustyterm/releases/download/`;
/// - [`UpdateError::InvalidRelease`] for malformed JSON, a missing/malformed
///   tag, a non-stable release tag, or an invalid `html_url`;
/// - [`UpdateError::AssetNotFound`] when the release lacks the payload,
///   checksums or checksums signature asset;
/// - transport errors from `http`.
pub fn check_for_update(
    config: &UpdaterConfig,
    target: Target,
    http: &dyn HttpTransport,
) -> Result<Option<UpdateCandidate>, UpdateError> {
    validate_api_url(&config.api_url)?;
    let current = Version::parse(&config.current_version).map_err(|_| {
        UpdateError::InvalidRelease(format!(
            "invalid current version `{}`",
            truncate_utf8(&config.current_version, 64)
        ))
    })?;
    asset_suffix(target)?;
    validate_asset_file_name(&config.checksums_asset, "checksums asset")?;
    let signature_asset = format!("{}.sig", config.checksums_asset);
    validate_asset_file_name(&signature_asset, "checksums signature asset")?;

    let bytes = http.get(&config.api_url, ACCEPT_API, API_MAX_BYTES)?;
    let release: Release = serde_json::from_slice(&bytes)
        .map_err(|error| UpdateError::InvalidRelease(format!("malformed release JSON: {error}")))?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let tag = release
        .tag_name
        .ok_or_else(|| UpdateError::InvalidRelease("release is missing `tag_name`".to_owned()))?;
    if !is_stable_release_tag(&tag) {
        return Err(UpdateError::InvalidRelease(
            "release tag is not a stable vMAJOR.MINOR.PATCH version".to_owned(),
        ));
    }
    let version = Version::parse(&tag)?;
    if version <= current {
        return Ok(None);
    }
    let html_url = release
        .html_url
        .ok_or_else(|| UpdateError::InvalidRelease("release is missing `html_url`".to_owned()))?;
    validate_release_html_url(&html_url)?;

    let asset_name = asset_name(&version, target)?;
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name.as_deref() == Some(asset_name.as_str()))
        .ok_or_else(|| UpdateError::AssetNotFound(asset_name.clone()))?;
    let asset_url = asset
        .browser_download_url
        .clone()
        .ok_or(UpdateError::InvalidUrl)?;
    validate_download_url(&asset_url)?;

    let checksums = release
        .assets
        .iter()
        .find(|asset| asset.name.as_deref() == Some(config.checksums_asset.as_str()))
        .ok_or_else(|| UpdateError::AssetNotFound(config.checksums_asset.clone()))?;
    let checksums_url = checksums
        .browser_download_url
        .clone()
        .ok_or(UpdateError::InvalidUrl)?;
    validate_download_url(&checksums_url)?;

    let signature = release
        .assets
        .iter()
        .find(|asset| asset.name.as_deref() == Some(signature_asset.as_str()))
        .ok_or_else(|| UpdateError::AssetNotFound(signature_asset.clone()))?;
    let checksums_signature_url = signature
        .browser_download_url
        .clone()
        .ok_or(UpdateError::InvalidUrl)?;
    validate_download_url(&checksums_signature_url)?;

    let notes = clean_text(release.body.as_deref().unwrap_or(""), MAX_NOTES_BYTES, true);
    Ok(Some(UpdateCandidate {
        version: version.to_string(),
        tag,
        notes,
        html_url,
        asset_name,
        asset_url,
        checksums_url,
        checksums_signature_url,
        size: asset.size,
    }))
}

/// `true` for strict stable release tags of the form `vMAJOR.MINOR.PATCH`:
/// a leading `v`, exactly three non-empty ASCII-digit segments, and no
/// `-prerelease` or `+build` suffix.
fn is_stable_release_tag(tag: &str) -> bool {
    let Some(rest) = tag.strip_prefix('v') else {
        return false;
    };
    let mut parts = rest.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    [major, minor, patch]
        .into_iter()
        .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn validate_release_html_url(url: &str) -> Result<(), UpdateError> {
    validate_github_url(url).map_err(|_| {
        UpdateError::InvalidRelease("release `html_url` is not an allowed GitHub URL".to_owned())
    })?;
    let rest = url.strip_prefix(RELEASE_HTML_PREFIX).unwrap_or("");
    if rest.is_empty() || rest.starts_with('/') {
        return Err(UpdateError::InvalidRelease(
            "release `html_url` does not point to RustyTerm releases".to_owned(),
        ));
    }
    Ok(())
}

/// Validates a remote-controlled asset/checksum file name before it is used
/// for matching or shown in errors.
pub(crate) fn validate_asset_file_name(name: &str, what: &str) -> Result<(), UpdateError> {
    if name.is_empty()
        || name.len() > MAX_ASSET_NAME_LEN
        || name == "."
        || name == ".."
        || name
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '/' || c == '\\')
    {
        return Err(UpdateError::InvalidRelease(format!("invalid {what} name")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_new_uses_real_urls() {
        let config = UpdaterConfig::new("0.2.0");
        assert_eq!(config.current_version, "0.2.0");
        assert_eq!(config.api_url, GITHUB_LATEST_RELEASE_URL);
        assert_eq!(config.checksums_asset, "SHA256SUMS.txt");
        assert_eq!(CHECKSUMS_SIGNATURE_ASSET, "SHA256SUMS.txt.sig");
        assert_eq!(
            format!("{}.sig", config.checksums_asset),
            CHECKSUMS_SIGNATURE_ASSET
        );
        assert!(validate_api_url(&config.api_url).is_ok());
    }

    #[test]
    fn asset_file_names_reject_traversal_and_controls() {
        assert!(validate_asset_file_name("SHA256SUMS.txt", "checksums asset").is_ok());
        assert!(validate_asset_file_name("rustyterm-0.3.0-windows-x64.exe", "asset").is_ok());
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a b",
            "a\nb",
            &"x".repeat(300),
        ] {
            assert!(
                matches!(
                    validate_asset_file_name(bad, "asset"),
                    Err(UpdateError::InvalidRelease(_))
                ),
                "expected `{bad}` to be rejected"
            );
        }
    }

    #[test]
    fn release_html_url_must_be_rustyterm_releases() {
        assert!(
            validate_release_html_url(
                "https://github.com/systemEDOM/rustyterm/releases/tag/v0.3.0"
            )
            .is_ok()
        );
        for bad in [
            "http://github.com/systemEDOM/rustyterm/releases/tag/v0.3.0",
            "https://github.com/systemEDOM/rustyterm/releases/",
            "https://github.com/systemEDOM/other/releases/tag/v0.3.0",
            "https://evil.example/systemEDOM/rustyterm/releases/tag/v0.3.0",
        ] {
            assert!(
                validate_release_html_url(bad).is_err(),
                "expected `{bad}` to be rejected"
            );
        }
    }
}
