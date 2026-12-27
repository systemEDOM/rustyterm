//! Public-API tests for the update flow using an in-memory HTTP mock.
//! No test in this file spawns `curl` or touches the network.

use std::cell::RefCell;

use ed25519_dalek::{Signer, SigningKey};
use rustyterm_updater::{
    ACCEPT_API, ACCEPT_ASSET, API_MAX_BYTES, ASSET_MAX_BYTES, Arch, CHECKSUMS_ASSET,
    CHECKSUMS_MAX_BYTES, CHECKSUMS_SIGNATURE_ASSET, CurlTransport, HttpTransport, MAX_NOTES_BYTES,
    METADATA_TIMEOUT_SECS, Target, TargetOs, UpdateCandidate, UpdateError, UpdaterConfig,
    check_for_update, download_and_verify, parse_checksums,
};

const API_URL: &str = "https://api.github.com/repos/systemEDOM/rustyterm/releases/latest";
const TAG: &str = "v0.3.0";
const VERSION: &str = "0.3.0";
/// SHA-256 of `b"abc"`, the payload used by the happy-path tests.
const PAYLOAD: &[u8] = b"abc";
const PAYLOAD_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const WINDOWS_ASSET: &str = "rustyterm-0.3.0-windows-x64.exe";
const LINUX_X64_ASSET: &str = "rustyterm-0.3.0-linux-x64";
const LINUX_ARM64_ASSET: &str = "rustyterm-0.3.0-linux-arm64";

const WINDOWS: Target = Target {
    os: TargetOs::Windows,
    arch: Arch::X64,
};
const LINUX_X64: Target = Target {
    os: TargetOs::Linux,
    arch: Arch::X64,
};
const LINUX_ARM64: Target = Target {
    os: TargetOs::Linux,
    arch: Arch::Arm64,
};
const MACOS: Target = Target {
    os: TargetOs::MacOs,
    arch: Arch::X64,
};
const WINDOWS_ARM: Target = Target {
    os: TargetOs::Windows,
    arch: Arch::Arm64,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Call {
    url: String,
    accept: String,
    max_bytes: usize,
    timeout_secs: u64,
}

struct MockHttp {
    routes: Vec<(String, Vec<u8>)>,
    calls: RefCell<Vec<Call>>,
}

impl MockHttp {
    fn new(routes: impl IntoIterator<Item = (String, Vec<u8>)>) -> Self {
        Self {
            routes: routes.into_iter().collect(),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

impl HttpTransport for MockHttp {
    fn get(&self, url: &str, accept: &str, max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
        self.get_with_timeout(url, accept, max_bytes, METADATA_TIMEOUT_SECS)
    }

    fn get_with_timeout(
        &self,
        url: &str,
        accept: &str,
        max_bytes: usize,
        timeout_secs: u64,
    ) -> Result<Vec<u8>, UpdateError> {
        self.calls.borrow_mut().push(Call {
            url: url.to_owned(),
            accept: accept.to_owned(),
            max_bytes,
            timeout_secs,
        });
        let Some((_, body)) = self.routes.iter().find(|(route, _)| route == url) else {
            return Err(UpdateError::Transport(format!(
                "mock: unexpected URL {url}"
            )));
        };
        if body.len() > max_bytes {
            return Err(UpdateError::TooLarge);
        }
        Ok(body.clone())
    }
}

fn asset_url(name: &str) -> String {
    format!("https://github.com/systemEDOM/rustyterm/releases/download/{TAG}/{name}")
}

fn checksums_url() -> String {
    asset_url(CHECKSUMS_ASSET)
}

fn checksums_signature_url() -> String {
    asset_url(CHECKSUMS_SIGNATURE_ASSET)
}

fn release_json(
    tag: &str,
    prerelease: bool,
    draft: bool,
    body: &str,
    assets: &[(&str, &str, Option<u64>)],
) -> Vec<u8> {
    let assets: Vec<serde_json::Value> = assets
        .iter()
        .map(|(name, url, size)| {
            let mut value = serde_json::json!({
                "name": name,
                "browser_download_url": url,
            });
            if let Some(size) = size {
                value["size"] = serde_json::json!(size);
            }
            value
        })
        .collect();
    serde_json::json!({
        "tag_name": tag,
        "name": format!("RustyTerm {tag}"),
        "body": body,
        "html_url": format!("https://github.com/systemEDOM/rustyterm/releases/tag/{tag}"),
        "prerelease": prerelease,
        "draft": draft,
        "assets": assets,
    })
    .to_string()
    .into_bytes()
}

fn standard_assets() -> Vec<(String, String, Option<u64>)> {
    vec![
        (WINDOWS_ASSET.to_owned(), asset_url(WINDOWS_ASSET), Some(3)),
        (
            LINUX_X64_ASSET.to_owned(),
            asset_url(LINUX_X64_ASSET),
            Some(3),
        ),
        (
            LINUX_ARM64_ASSET.to_owned(),
            asset_url(LINUX_ARM64_ASSET),
            Some(3),
        ),
        (CHECKSUMS_ASSET.to_owned(), checksums_url(), Some(200)),
        (
            CHECKSUMS_SIGNATURE_ASSET.to_owned(),
            checksums_signature_url(),
            Some(64),
        ),
    ]
}

fn standard_release(assets: &[(String, String, Option<u64>)], body: &str) -> Vec<u8> {
    let assets: Vec<(&str, &str, Option<u64>)> = assets
        .iter()
        .map(|(name, url, size)| (name.as_str(), url.as_str(), *size))
        .collect();
    release_json(TAG, false, false, body, &assets)
}

fn standard_checksums() -> String {
    format!(
        "{PAYLOAD_SHA256}  {WINDOWS_ASSET}\n{PAYLOAD_SHA256}  {LINUX_X64_ASSET}\n{PAYLOAD_SHA256}  {LINUX_ARM64_ASSET}\n"
    )
}

fn standard_mock() -> MockHttp {
    MockHttp::new([
        (
            API_URL.to_owned(),
            standard_release(&standard_assets(), "Release notes"),
        ),
        (checksums_url(), standard_checksums().into_bytes()),
        (checksums_signature_url(), vec![0u8; 64]),
        (asset_url(WINDOWS_ASSET), PAYLOAD.to_vec()),
        (asset_url(LINUX_X64_ASSET), PAYLOAD.to_vec()),
        (asset_url(LINUX_ARM64_ASSET), PAYLOAD.to_vec()),
    ])
}

fn config() -> UpdaterConfig {
    UpdaterConfig::new("0.2.0")
}

fn sample_candidate() -> UpdateCandidate {
    UpdateCandidate {
        version: VERSION.to_owned(),
        tag: TAG.to_owned(),
        notes: "Release notes".to_owned(),
        html_url: format!("https://github.com/systemEDOM/rustyterm/releases/tag/{TAG}"),
        asset_name: WINDOWS_ASSET.to_owned(),
        asset_url: asset_url(WINDOWS_ASSET),
        checksums_url: checksums_url(),
        checksums_signature_url: checksums_signature_url(),
        size: Some(3),
    }
}

#[test]
fn config_new_uses_release_contract() {
    let config = UpdaterConfig::new("0.2.0");
    assert_eq!(config.api_url, API_URL);
    assert_eq!(config.checksums_asset, "SHA256SUMS.txt");
    assert_eq!(CHECKSUMS_SIGNATURE_ASSET, "SHA256SUMS.txt.sig");
}

#[test]
fn happy_path_selects_asset_per_target() {
    for (target, expected_asset) in [
        (WINDOWS, WINDOWS_ASSET),
        (LINUX_X64, LINUX_X64_ASSET),
        (LINUX_ARM64, LINUX_ARM64_ASSET),
    ] {
        let http = standard_mock();
        let candidate = check_for_update(&config(), target, &http)
            .expect("check succeeds")
            .expect("update available");
        assert_eq!(candidate.version, VERSION);
        assert_eq!(candidate.tag, TAG);
        assert_eq!(candidate.notes, "Release notes");
        assert_eq!(
            candidate.html_url,
            "https://github.com/systemEDOM/rustyterm/releases/tag/v0.3.0"
        );
        assert_eq!(candidate.asset_name, expected_asset);
        assert_eq!(candidate.asset_url, asset_url(expected_asset));
        assert_eq!(candidate.checksums_url, checksums_url());
        assert_eq!(candidate.checksums_signature_url, checksums_signature_url());
        assert_eq!(candidate.size, Some(3));

        let calls = http.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].url, API_URL);
        assert_eq!(calls[0].accept, ACCEPT_API);
        assert_eq!(calls[0].max_bytes, API_MAX_BYTES);
        assert_eq!(calls[0].timeout_secs, METADATA_TIMEOUT_SECS);
    }
}

#[test]
fn unsupported_platforms_fail_before_any_network_call() {
    for target in [
        MACOS,
        Target {
            os: TargetOs::MacOs,
            arch: Arch::Arm64,
        },
        WINDOWS_ARM,
    ] {
        let http = standard_mock();
        let result = check_for_update(&config(), target, &http);
        assert!(matches!(result, Err(UpdateError::UnsupportedPlatform)));
        assert!(http.calls().is_empty());
    }
}

#[test]
fn drafts_and_prereleases_are_skipped() {
    for (prerelease, draft) in [(false, true), (true, false), (true, true)] {
        let http = MockHttp::new([(
            API_URL.to_owned(),
            release_json("not-even-a-version", prerelease, draft, "", &[]),
        )]);
        let result = check_for_update(&config(), WINDOWS, &http);
        assert!(matches!(result, Ok(None)));
        assert_eq!(http.calls().len(), 1);
    }
}

#[test]
fn same_or_older_release_is_not_an_update() {
    for tag in ["v0.2.0", "v0.1.9"] {
        let http = MockHttp::new([(API_URL.to_owned(), release_json(tag, false, false, "", &[]))]);
        let result = check_for_update(&config(), WINDOWS, &http);
        assert!(matches!(result, Ok(None)), "tag {tag} should not be newer");
    }
    let rc_config = UpdaterConfig::new("0.3.0-rc.1");
    let http = MockHttp::new([(
        API_URL.to_owned(),
        release_json("v0.3.0", false, false, "", &[]),
    )]);
    // Stable supersedes the release candidate, but then the missing Windows
    // asset is reported (proving the version comparison passed).
    let result = check_for_update(&rc_config, WINDOWS, &http);
    assert!(matches!(result, Err(UpdateError::AssetNotFound(name)) if name == WINDOWS_ASSET));
}

#[test]
fn non_stable_release_tags_are_rejected() {
    for tag in ["0.3.0", "v0.3.0-rc.1", "v0.3.0+build.1", "v0.3", "v0.3.0.1"] {
        let http = MockHttp::new([(API_URL.to_owned(), release_json(tag, false, false, "", &[]))]);
        let result = check_for_update(&config(), WINDOWS, &http);
        match result {
            Err(UpdateError::InvalidRelease(message)) => assert_eq!(
                message, "release tag is not a stable vMAJOR.MINOR.PATCH version",
                "tag {tag}"
            ),
            other => panic!("expected `{tag}` to be rejected, got {other:?}"),
        }
    }
}

#[test]
fn malformed_releases_are_rejected() {
    // Malformed tag.
    let http = MockHttp::new([(
        API_URL.to_owned(),
        release_json("release-0.3.0", false, false, "", &[]),
    )]);
    assert!(matches!(
        check_for_update(&config(), WINDOWS, &http),
        Err(UpdateError::InvalidRelease(_))
    ));

    // Malformed JSON.
    let http = MockHttp::new([(API_URL.to_owned(), b"{ not json".to_vec())]);
    assert!(matches!(
        check_for_update(&config(), WINDOWS, &http),
        Err(UpdateError::InvalidRelease(_))
    ));

    // Missing tag_name.
    let http = MockHttp::new([(API_URL.to_owned(), br#"{"assets":[]}"#.to_vec())]);
    assert!(matches!(
        check_for_update(&config(), WINDOWS, &http),
        Err(UpdateError::InvalidRelease(_))
    ));

    // Bad html_url.
    let assets = standard_assets();
    let assets_ref: Vec<(&str, &str, Option<u64>)> = assets
        .iter()
        .map(|(name, url, size)| (name.as_str(), url.as_str(), *size))
        .collect();
    let mut json: serde_json::Value =
        serde_json::from_slice(&release_json(TAG, false, false, "", &assets_ref)).expect("fixture");
    json["html_url"] = serde_json::json!("https://evil.example/releases/v0.3.0");
    let http = MockHttp::new([(API_URL.to_owned(), json.to_string().into_bytes())]);
    assert!(matches!(
        check_for_update(&config(), WINDOWS, &http),
        Err(UpdateError::InvalidRelease(_))
    ));

    // Malformed current version in config.
    let http = standard_mock();
    let bad_config = UpdaterConfig::new("not-a-version");
    assert!(matches!(
        check_for_update(&bad_config, WINDOWS, &http),
        Err(UpdateError::InvalidRelease(_))
    ));
    assert!(http.calls().is_empty());
}

#[test]
fn missing_payload_checksums_or_signature_asset_is_reported() {
    // Release only carries Linux assets.
    let linux_only = vec![
        (
            LINUX_X64_ASSET.to_owned(),
            asset_url(LINUX_X64_ASSET),
            Some(3),
        ),
        (CHECKSUMS_ASSET.to_owned(), checksums_url(), Some(200)),
        (
            CHECKSUMS_SIGNATURE_ASSET.to_owned(),
            checksums_signature_url(),
            Some(64),
        ),
    ];
    let http = MockHttp::new([(API_URL.to_owned(), standard_release(&linux_only, ""))]);
    let result = check_for_update(&config(), WINDOWS, &http);
    assert!(matches!(result, Err(UpdateError::AssetNotFound(name)) if name == WINDOWS_ASSET));

    // Windows payload present, checksums missing.
    let no_checksums = vec![
        (WINDOWS_ASSET.to_owned(), asset_url(WINDOWS_ASSET), Some(3)),
        (
            CHECKSUMS_SIGNATURE_ASSET.to_owned(),
            checksums_signature_url(),
            Some(64),
        ),
    ];
    let http = MockHttp::new([(API_URL.to_owned(), standard_release(&no_checksums, ""))]);
    let result = check_for_update(&config(), WINDOWS, &http);
    assert!(matches!(result, Err(UpdateError::AssetNotFound(name)) if name == CHECKSUMS_ASSET));

    // Windows payload and checksums present, signature missing.
    let no_signature = vec![
        (WINDOWS_ASSET.to_owned(), asset_url(WINDOWS_ASSET), Some(3)),
        (CHECKSUMS_ASSET.to_owned(), checksums_url(), Some(200)),
    ];
    let http = MockHttp::new([(API_URL.to_owned(), standard_release(&no_signature, ""))]);
    let result = check_for_update(&config(), WINDOWS, &http);
    assert!(
        matches!(result, Err(UpdateError::AssetNotFound(name)) if name == CHECKSUMS_SIGNATURE_ASSET)
    );
}

#[test]
fn asset_urls_must_use_the_rustyterm_release_prefix() {
    for bad_url in [
        "http://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/rustyterm-0.3.0-windows-x64.exe",
        "https://evil.example/rustyterm-0.3.0-windows-x64.exe",
        "https://github.com/systemEDOM/other/releases/download/v0.3.0/rustyterm-0.3.0-windows-x64.exe",
        "https://github.com/systemEDOM/rustyterm/releases/tag/v0.3.0",
    ] {
        let assets = vec![
            (WINDOWS_ASSET.to_owned(), bad_url.to_owned(), Some(3)),
            (CHECKSUMS_ASSET.to_owned(), checksums_url(), Some(200)),
            (
                CHECKSUMS_SIGNATURE_ASSET.to_owned(),
                checksums_signature_url(),
                Some(64),
            ),
        ];
        let http = MockHttp::new([(API_URL.to_owned(), standard_release(&assets, ""))]);
        let result = check_for_update(&config(), WINDOWS, &http);
        assert!(
            matches!(result, Err(UpdateError::InvalidUrl)),
            "expected InvalidUrl for {bad_url}"
        );
    }

    // Bad checksums asset URL.
    let assets = vec![
        (WINDOWS_ASSET.to_owned(), asset_url(WINDOWS_ASSET), Some(3)),
        (
            CHECKSUMS_ASSET.to_owned(),
            "https://evil.example/SHA256SUMS.txt".to_owned(),
            Some(200),
        ),
        (
            CHECKSUMS_SIGNATURE_ASSET.to_owned(),
            checksums_signature_url(),
            Some(64),
        ),
    ];
    let http = MockHttp::new([(API_URL.to_owned(), standard_release(&assets, ""))]);
    assert!(matches!(
        check_for_update(&config(), WINDOWS, &http),
        Err(UpdateError::InvalidUrl)
    ));

    // Bad signature asset URL.
    let assets = vec![
        (WINDOWS_ASSET.to_owned(), asset_url(WINDOWS_ASSET), Some(3)),
        (CHECKSUMS_ASSET.to_owned(), checksums_url(), Some(200)),
        (
            CHECKSUMS_SIGNATURE_ASSET.to_owned(),
            "http://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/SHA256SUMS.txt.sig"
                .to_owned(),
            Some(64),
        ),
    ];
    let http = MockHttp::new([(API_URL.to_owned(), standard_release(&assets, ""))]);
    assert!(matches!(
        check_for_update(&config(), WINDOWS, &http),
        Err(UpdateError::InvalidUrl)
    ));
}

#[test]
fn api_url_must_point_to_github_api_and_response_is_capped() {
    let transport = CurlTransport::default();
    let mut bad_config = config();
    bad_config.api_url = "https://github.com/systemEDOM/rustyterm/releases/latest".to_owned();
    let http = standard_mock();
    assert!(matches!(
        check_for_update(&bad_config, WINDOWS, &http),
        Err(UpdateError::InvalidUrl)
    ));
    assert!(http.calls().is_empty());

    let oversized = MockHttp::new([(API_URL.to_owned(), vec![b' '; API_MAX_BYTES + 1])]);
    assert!(matches!(
        check_for_update(&config(), WINDOWS, &oversized),
        Err(UpdateError::TooLarge)
    ));
    // Silence unused warning for the transport in non-spawning tests.
    assert!(transport.user_agent.starts_with("RustyTerm-Updater/"));
}

#[test]
fn notes_are_sanitized_and_capped() {
    let body = format!(
        "line1\u{0007}\r\nline2\t{}",
        "x".repeat(MAX_NOTES_BYTES * 2)
    );
    let http = MockHttp::new([
        (
            API_URL.to_owned(),
            standard_release(&standard_assets(), &body),
        ),
        (checksums_url(), standard_checksums().into_bytes()),
    ]);
    let candidate = check_for_update(&config(), WINDOWS, &http)
        .expect("check succeeds")
        .expect("update available");
    assert!(candidate.notes.starts_with("line1\nline2\t"));
    assert!(candidate.notes.len() <= MAX_NOTES_BYTES);
    assert!(!candidate.notes.contains('\u{0007}'));
    assert!(!candidate.notes.contains('\r'));
}

#[test]
fn public_download_rejects_signature_from_unknown_key() {
    let candidate = sample_candidate();
    let checksums = standard_checksums();
    let signing_key = SigningKey::from_bytes(&[7u8; 32]);
    let signature = signing_key.sign(checksums.as_bytes()).to_bytes().to_vec();
    assert_eq!(signature.len(), 64);

    let http = MockHttp::new([
        (checksums_url(), checksums.into_bytes()),
        (checksums_signature_url(), signature),
        (asset_url(WINDOWS_ASSET), PAYLOAD.to_vec()),
    ]);
    let result = download_and_verify(&candidate, &http);
    assert!(matches!(result, Err(UpdateError::InvalidSignature)));

    // Checksums and signature were fetched; the payload was never requested.
    let calls = http.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].url, checksums_url());
    assert_eq!(calls[0].accept, ACCEPT_ASSET);
    assert_eq!(calls[0].max_bytes, CHECKSUMS_MAX_BYTES);
    assert_eq!(calls[0].timeout_secs, METADATA_TIMEOUT_SECS);
    assert_eq!(calls[1].url, checksums_signature_url());
    assert_eq!(calls[1].accept, ACCEPT_ASSET);
    assert_eq!(calls[1].max_bytes, 64);
    assert_eq!(calls[1].timeout_secs, METADATA_TIMEOUT_SECS);
}

#[test]
fn download_rejects_oversized_declared_size_before_any_request() {
    let http = MockHttp::new([]);
    let mut candidate = sample_candidate();
    candidate.size = Some(ASSET_MAX_BYTES + 1);
    assert!(matches!(
        download_and_verify(&candidate, &http),
        Err(UpdateError::TooLarge)
    ));
    assert!(http.calls().is_empty());
}

#[test]
fn download_validates_urls_and_asset_name_from_candidate() {
    let http = MockHttp::new([]);

    let mut candidate = sample_candidate();
    candidate.checksums_url =
        "http://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/SHA256SUMS.txt".to_owned();
    assert!(matches!(
        download_and_verify(&candidate, &http),
        Err(UpdateError::InvalidUrl)
    ));

    let mut candidate = sample_candidate();
    candidate.checksums_signature_url = "https://evil.example/SHA256SUMS.txt.sig".to_owned();
    assert!(matches!(
        download_and_verify(&candidate, &http),
        Err(UpdateError::InvalidUrl)
    ));

    let mut candidate = sample_candidate();
    candidate.asset_url = "https://evil.example/rustyterm-0.3.0-windows-x64.exe".to_owned();
    assert!(matches!(
        download_and_verify(&candidate, &http),
        Err(UpdateError::InvalidUrl)
    ));

    let mut candidate = sample_candidate();
    candidate.asset_name = "../rustyterm.exe".to_owned();
    assert!(matches!(
        download_and_verify(&candidate, &http),
        Err(UpdateError::InvalidRelease(_))
    ));
    assert!(http.calls().is_empty());
}

#[test]
fn oversized_checksums_hit_cap_before_signature_fetch() {
    let candidate = sample_candidate();
    let http = MockHttp::new([(checksums_url(), vec![b'a'; CHECKSUMS_MAX_BYTES + 1])]);
    assert!(matches!(
        download_and_verify(&candidate, &http),
        Err(UpdateError::TooLarge)
    ));
    assert_eq!(http.calls().len(), 1);
}

#[test]
fn parse_checksums_accepts_txt_asset_format() {
    let text = format!("{PAYLOAD_SHA256}  {WINDOWS_ASSET}\n{PAYLOAD_SHA256} *{LINUX_X64_ASSET}\n");
    let entries = parse_checksums(&text).expect("parse");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].sha256_hex(), PAYLOAD_SHA256);
    assert_eq!(entries[1].filename, LINUX_X64_ASSET);
}
