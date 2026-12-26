//! Checksum parsing, signature verification and verified payload download.
//!
//! [`download_and_verify`] fetches `SHA256SUMS.txt` and its detached Ed25519
//! signature `SHA256SUMS.txt.sig` (64 raw bytes) from the same release,
//! verifies the signature with the embedded release signing key **before**
//! trusting or parsing any checksum, looks up the payload's entry, downloads
//! the payload (600 s timeout, hard 256 MiB cap), checks the optional
//! API-reported size and compares the SHA-256 digest of the bytes before
//! returning them.

use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::error::UpdateError;
use crate::http::{ASSET_TIMEOUT_SECS, HttpTransport, validate_download_url};
use crate::release::{UpdateCandidate, validate_asset_file_name};
use crate::text::truncate_utf8;

/// `Accept` header used for release asset downloads.
pub const ACCEPT_ASSET: &str = "application/octet-stream";
/// Hard cap for `SHA256SUMS.txt` (256 KiB).
pub const CHECKSUMS_MAX_BYTES: usize = 256 * 1024;
/// Exact size (and fetch cap) of `SHA256SUMS.txt.sig`: 64 raw Ed25519 bytes.
pub const SIGNATURE_MAX_BYTES: usize = 64;
/// Hard cap for the update payload (256 MiB).
pub const ASSET_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Hex-encoded Ed25519 public key embedded in the updater.
///
/// Every release must ship `SHA256SUMS.txt.sig` containing the 64 raw
/// Ed25519 signature bytes over the exact `SHA256SUMS.txt` bytes, produced
/// with the private half of this key. A signature that does not verify makes
/// the download fail with [`UpdateError::InvalidSignature`]; there is no
/// bypass and no configurable key.
pub const RELEASE_SIGNING_PUBKEY_HEX: &str =
    "6562df84e9921aafee1eb1d4a1362ffe0ab79462b73298c424bc0c0ef54cd028";

const MAX_CHECKSUM_LINE_LEN: usize = 512;

/// One `<sha256>  <filename>` entry from `SHA256SUMS.txt`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChecksumEntry {
    /// File name the digest applies to.
    pub filename: String,
    /// Raw 32-byte SHA-256 digest.
    pub digest: [u8; 32],
}

impl ChecksumEntry {
    /// Lowercase hex representation of [`Self::digest`].
    #[must_use]
    pub fn sha256_hex(&self) -> String {
        hex_encode(&self.digest)
    }
}

/// Parses a `SHA256SUMS.txt` document.
///
/// Lines are LF-separated (a trailing `\r` is tolerated) and formatted as
/// `<64 lowercase hex>  <filename>`; the binary-mode separator ` *` is also
/// accepted. Blank lines are skipped. Duplicate file names, uppercase or
/// malformed digests, control characters and over-long lines are rejected.
///
/// # Errors
///
/// Returns [`UpdateError::InvalidChecksumFormat`] on any malformed line.
pub fn parse_checksums(text: &str) -> Result<Vec<ChecksumEntry>, UpdateError> {
    let mut entries: Vec<ChecksumEntry> = Vec::new();
    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        let bytes = line.as_bytes();
        if bytes.len() < 64 + 2 + 1 || bytes.len() > MAX_CHECKSUM_LINE_LEN {
            return Err(UpdateError::InvalidChecksumFormat);
        }
        let digest = parse_digest_hex(&bytes[..64]).ok_or(UpdateError::InvalidChecksumFormat)?;
        let separator = &bytes[64..66];
        if separator != b"  " && separator != b" *" {
            return Err(UpdateError::InvalidChecksumFormat);
        }
        let filename =
            std::str::from_utf8(&bytes[66..]).map_err(|_| UpdateError::InvalidChecksumFormat)?;
        if filename.is_empty() || filename.chars().any(char::is_control) {
            return Err(UpdateError::InvalidChecksumFormat);
        }
        if entries.iter().any(|entry| entry.filename == filename) {
            return Err(UpdateError::InvalidChecksumFormat);
        }
        entries.push(ChecksumEntry {
            filename: filename.to_owned(),
            digest,
        });
    }
    Ok(entries)
}

/// Downloads the checksums and signature for `candidate`, verifies the
/// Ed25519 signature with the embedded release key, then downloads the
/// payload and verifies its size and SHA-256 digest.
///
/// Order of operations: validate URLs and asset name → reject a declared size
/// above [`ASSET_MAX_BYTES`] → fetch `SHA256SUMS.txt` (cap
/// [`CHECKSUMS_MAX_BYTES`], 60 s timeout) and `SHA256SUMS.txt.sig` (cap
/// [`SIGNATURE_MAX_BYTES`], 60 s timeout) → verify the signature before
/// parsing checksums → require an entry for `candidate.asset_name` → fetch the
/// payload (cap [`ASSET_MAX_BYTES`], 600 s timeout) → check the length against
/// [`ASSET_MAX_BYTES`] and `candidate.size` (when present) → compare SHA-256
/// in constant time. The payload bytes are returned only when every check
/// passes.
///
/// # Errors
///
/// - [`UpdateError::InvalidUrl`] if any of the three URLs is not an allowed
///   release download URL;
/// - [`UpdateError::TooLarge`] if a response exceeds its cap or the declared
///   payload size exceeds [`ASSET_MAX_BYTES`];
/// - [`UpdateError::InvalidSignature`] if the signature is not exactly 64
///   bytes or does not verify with the embedded release key;
/// - [`UpdateError::InvalidChecksumFormat`] if the signed `SHA256SUMS.txt` is
///   not UTF-8 or is malformed;
/// - [`UpdateError::AssetNotFound`] if `SHA256SUMS.txt` has no entry for
///   `candidate.asset_name`;
/// - [`UpdateError::ChecksumMismatch`] if the payload digest differs;
/// - [`UpdateError::InvalidRelease`] if the downloaded payload length differs
///   from `candidate.size` or the candidate carries an invalid asset name;
/// - transport errors from `http`.
pub fn download_and_verify(
    candidate: &UpdateCandidate,
    http: &dyn HttpTransport,
) -> Result<Vec<u8>, UpdateError> {
    let verifying_key = release_verifying_key()?;
    download_and_verify_with_key(candidate, http, &verifying_key)
}

/// Same as [`download_and_verify`] with an explicit verifying key. The public
/// function always passes the embedded release key; this seam exists so unit
/// tests can sign fixtures with a throwaway test key.
pub(crate) fn download_and_verify_with_key(
    candidate: &UpdateCandidate,
    http: &dyn HttpTransport,
    verifying_key: &VerifyingKey,
) -> Result<Vec<u8>, UpdateError> {
    validate_download_url(&candidate.checksums_url)?;
    validate_download_url(&candidate.checksums_signature_url)?;
    validate_download_url(&candidate.asset_url)?;
    validate_asset_file_name(&candidate.asset_name, "asset")?;
    if candidate.size.is_some_and(|size| size > ASSET_MAX_BYTES) {
        return Err(UpdateError::TooLarge);
    }

    let checksums_bytes = http.get(&candidate.checksums_url, ACCEPT_ASSET, CHECKSUMS_MAX_BYTES)?;
    let signature_bytes = http.get(
        &candidate.checksums_signature_url,
        ACCEPT_ASSET,
        SIGNATURE_MAX_BYTES,
    )?;
    verify_signature(verifying_key, &checksums_bytes, &signature_bytes)?;

    let checksums_text =
        std::str::from_utf8(&checksums_bytes).map_err(|_| UpdateError::InvalidChecksumFormat)?;
    let entries = parse_checksums(checksums_text)?;
    let expected = entries
        .into_iter()
        .find(|entry| entry.filename == candidate.asset_name)
        .ok_or_else(|| UpdateError::AssetNotFound(candidate.asset_name.clone()))?;

    let max_bytes = usize::try_from(ASSET_MAX_BYTES).unwrap_or(usize::MAX);
    let bytes = http.get_with_timeout(
        &candidate.asset_url,
        ACCEPT_ASSET,
        max_bytes,
        ASSET_TIMEOUT_SECS,
    )?;
    let actual_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual_len > ASSET_MAX_BYTES {
        return Err(UpdateError::TooLarge);
    }
    if let Some(expected_size) = candidate.size
        && actual_len != expected_size
    {
        return Err(UpdateError::InvalidRelease(format!(
            "asset `{}` size mismatch: release metadata says {expected_size} bytes, downloaded {actual_len}",
            truncate_utf8(&candidate.asset_name, 128)
        )));
    }

    let actual = Sha256::digest(&bytes);
    if !constant_time_eq(&expected.digest, actual.as_slice()) {
        return Err(UpdateError::ChecksumMismatch {
            asset: candidate.asset_name.clone(),
            expected: hex_encode(&expected.digest),
            actual: hex_encode(actual.as_slice()),
        });
    }
    Ok(bytes)
}

fn release_verifying_key() -> Result<VerifyingKey, UpdateError> {
    let bytes = parse_digest_hex(RELEASE_SIGNING_PUBKEY_HEX.as_bytes())
        .ok_or(UpdateError::InvalidSignature)?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| UpdateError::InvalidSignature)
}

/// Verifies a detached Ed25519 signature over `message` using strict
/// verification. The signature must be exactly 64 raw bytes.
fn verify_signature(
    verifying_key: &VerifyingKey,
    message: &[u8],
    signature_bytes: &[u8],
) -> Result<(), UpdateError> {
    let signature_bytes: &[u8; SIGNATURE_MAX_BYTES] = signature_bytes
        .try_into()
        .map_err(|_| UpdateError::InvalidSignature)?;
    let signature = Signature::from_bytes(signature_bytes);
    verifying_key
        .verify_strict(message, &signature)
        .map_err(|_| UpdateError::InvalidSignature)
}

/// Computes the lowercase hexadecimal SHA-256 digest of `bytes`.
///
/// Useful for callers that pass an expected digest to
/// [`crate::stage_update`] after [`download_and_verify`] returned the payload.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_encode(Sha256::digest(bytes).as_slice())
}

/// Parses a 64-character SHA-256 hex digest (ASCII, case-insensitive).
pub(crate) fn parse_sha256_hex(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut digest = [0u8; 32];
    for (index, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let high = hex_nibble_any_case(pair[0])?;
        let low = hex_nibble_any_case(pair[1])?;
        digest[index] = (high << 4) | low;
    }
    Some(digest)
}

/// Compares two digests without an early exit on the first differing byte.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in a.iter().zip(b.iter()) {
        difference |= left ^ right;
    }
    std::hint::black_box(difference) == 0
}

/// Parses a 64-character lowercase SHA-256 hex digest.
fn parse_digest_hex(bytes: &[u8]) -> Option<[u8; 32]> {
    if bytes.len() != 64 {
        return None;
    }
    let mut digest = [0u8; 32];
    for (index, pair) in bytes.as_chunks::<2>().0.iter().enumerate() {
        let high = hex_nibble(pair[0])?;
        let low = hex_nibble(pair[1])?;
        digest[index] = (high << 4) | low;
    }
    Some(digest)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn hex_nibble_any_case(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use ed25519_dalek::{Signer, SigningKey};

    use super::*;
    use crate::http::METADATA_TIMEOUT_SECS;

    const HASH_A: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const HASH_B: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const WINDOWS_ASSET: &str = "rustyterm-0.3.0-windows-x64.exe";
    const ASSET_BYTES: &[u8] = b"abc";
    const ASSET_SHA256: &str = HASH_A;
    const CHECKSUMS_URL: &str =
        "https://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/SHA256SUMS.txt";
    const SIGNATURE_URL: &str =
        "https://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/SHA256SUMS.txt.sig";
    const ASSET_URL: &str = "https://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/rustyterm-0.3.0-windows-x64.exe";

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

    fn test_signing_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn sign(signing_key: &SigningKey, message: &[u8]) -> Vec<u8> {
        signing_key.sign(message).to_bytes().to_vec()
    }

    fn checksums_for(asset_bytes: &[u8]) -> String {
        format!("{}  {WINDOWS_ASSET}\n", sha256_hex(asset_bytes))
    }

    fn candidate() -> UpdateCandidate {
        UpdateCandidate {
            version: "0.3.0".to_owned(),
            tag: "v0.3.0".to_owned(),
            notes: String::new(),
            html_url: "https://github.com/systemEDOM/rustyterm/releases/tag/v0.3.0".to_owned(),
            asset_name: WINDOWS_ASSET.to_owned(),
            asset_url: ASSET_URL.to_owned(),
            checksums_url: CHECKSUMS_URL.to_owned(),
            checksums_signature_url: SIGNATURE_URL.to_owned(),
            size: Some(3),
        }
    }

    fn signed_release(checksums: &[u8], signing_key: &SigningKey, asset: &[u8]) -> MockHttp {
        MockHttp::new([
            (CHECKSUMS_URL.to_owned(), checksums.to_vec()),
            (SIGNATURE_URL.to_owned(), sign(signing_key, checksums)),
            (ASSET_URL.to_owned(), asset.to_vec()),
        ])
    }

    #[test]
    fn verifies_signature_checksums_and_payload() {
        let signing_key = test_signing_key();
        let verifying_key = signing_key.verifying_key();
        let checksums = checksums_for(ASSET_BYTES);
        let http = signed_release(checksums.as_bytes(), &signing_key, ASSET_BYTES);

        let bytes = download_and_verify_with_key(&candidate(), &http, &verifying_key)
            .expect("verified download");
        assert_eq!(bytes, ASSET_BYTES);

        let calls = http.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].url, CHECKSUMS_URL);
        assert_eq!(calls[0].accept, ACCEPT_ASSET);
        assert_eq!(calls[0].max_bytes, CHECKSUMS_MAX_BYTES);
        assert_eq!(calls[0].timeout_secs, METADATA_TIMEOUT_SECS);
        assert_eq!(calls[1].url, SIGNATURE_URL);
        assert_eq!(calls[1].accept, ACCEPT_ASSET);
        assert_eq!(calls[1].max_bytes, SIGNATURE_MAX_BYTES);
        assert_eq!(calls[1].timeout_secs, METADATA_TIMEOUT_SECS);
        assert_eq!(calls[2].url, ASSET_URL);
        assert_eq!(calls[2].accept, ACCEPT_ASSET);
        assert_eq!(
            calls[2].max_bytes,
            usize::try_from(ASSET_MAX_BYTES).expect("fits usize")
        );
        assert_eq!(calls[2].timeout_secs, ASSET_TIMEOUT_SECS);
        assert_eq!(ASSET_TIMEOUT_SECS, 600);
        assert_eq!(SIGNATURE_MAX_BYTES, 64);
    }

    #[test]
    fn rejects_signature_from_another_key_without_fetching_payload() {
        let signing_key = test_signing_key();
        let other_key = SigningKey::from_bytes(&[9u8; 32]);
        let checksums = checksums_for(ASSET_BYTES);
        let http = signed_release(checksums.as_bytes(), &other_key, ASSET_BYTES);

        let result =
            download_and_verify_with_key(&candidate(), &http, &signing_key.verifying_key());
        assert!(matches!(result, Err(UpdateError::InvalidSignature)));
        assert_eq!(http.calls().len(), 2);
    }

    #[test]
    fn rejects_tampered_or_malformed_checksums_before_parsing_or_download() {
        let signing_key = test_signing_key();
        let verifying_key = signing_key.verifying_key();
        let signed_checksums = checksums_for(ASSET_BYTES);

        // Checksums swapped for a different (still well-formed) list after signing.
        let tampered = checksums_for(b"abd");
        let http = MockHttp::new([
            (CHECKSUMS_URL.to_owned(), tampered.into_bytes()),
            (
                SIGNATURE_URL.to_owned(),
                sign(&signing_key, signed_checksums.as_bytes()),
            ),
            (ASSET_URL.to_owned(), b"abd".to_vec()),
        ]);
        let result = download_and_verify_with_key(&candidate(), &http, &verifying_key);
        assert!(matches!(result, Err(UpdateError::InvalidSignature)));
        assert_eq!(http.calls().len(), 2);

        // Garbage checksums with a signature over different bytes: signature
        // verification wins over checksum-format parsing.
        let http = MockHttp::new([
            (CHECKSUMS_URL.to_owned(), b"garbage\n".to_vec()),
            (
                SIGNATURE_URL.to_owned(),
                sign(&signing_key, signed_checksums.as_bytes()),
            ),
            (ASSET_URL.to_owned(), b"abd".to_vec()),
        ]);
        let result = download_and_verify_with_key(&candidate(), &http, &verifying_key);
        assert!(matches!(result, Err(UpdateError::InvalidSignature)));
        assert_eq!(http.calls().len(), 2);
    }

    #[test]
    fn rejects_malformed_signature_lengths_and_bits() {
        let signing_key = test_signing_key();
        let verifying_key = signing_key.verifying_key();
        let checksums = checksums_for(ASSET_BYTES);
        let valid_signature = sign(&signing_key, checksums.as_bytes());

        // Wrong length (short) or empty.
        for bad in [valid_signature[..63].to_vec(), Vec::new()] {
            let http = MockHttp::new([
                (CHECKSUMS_URL.to_owned(), checksums.clone().into_bytes()),
                (SIGNATURE_URL.to_owned(), bad),
                (ASSET_URL.to_owned(), ASSET_BYTES.to_vec()),
            ]);
            let result = download_and_verify_with_key(&candidate(), &http, &verifying_key);
            assert!(matches!(result, Err(UpdateError::InvalidSignature)));
            assert_eq!(http.calls().len(), 2);
        }

        // Oversized signature file hits the 64-byte fetch cap.
        let mut too_long = valid_signature.clone();
        too_long.push(0);
        let http = MockHttp::new([
            (CHECKSUMS_URL.to_owned(), checksums.clone().into_bytes()),
            (SIGNATURE_URL.to_owned(), too_long),
            (ASSET_URL.to_owned(), ASSET_BYTES.to_vec()),
        ]);
        let result = download_and_verify_with_key(&candidate(), &http, &verifying_key);
        assert!(matches!(result, Err(UpdateError::TooLarge)));

        // 64 bytes with one flipped bit.
        let mut flipped = valid_signature;
        flipped[0] ^= 0x01;
        let http = MockHttp::new([
            (CHECKSUMS_URL.to_owned(), checksums.into_bytes()),
            (SIGNATURE_URL.to_owned(), flipped),
            (ASSET_URL.to_owned(), ASSET_BYTES.to_vec()),
        ]);
        let result = download_and_verify_with_key(&candidate(), &http, &verifying_key);
        assert!(matches!(result, Err(UpdateError::InvalidSignature)));
    }

    #[test]
    fn rejects_tampered_payload_after_valid_signature_and_bad_size() {
        let signing_key = test_signing_key();
        let verifying_key = signing_key.verifying_key();
        let checksums = checksums_for(ASSET_BYTES);

        // Signed checksums are for "abc"; server serves "abd".
        let http = signed_release(checksums.as_bytes(), &signing_key, b"abd");
        let error = download_and_verify_with_key(&candidate(), &http, &verifying_key)
            .expect_err("tampered payload");
        match error {
            UpdateError::ChecksumMismatch {
                asset,
                expected,
                actual,
            } => {
                assert_eq!(asset, WINDOWS_ASSET);
                assert_eq!(expected, ASSET_SHA256);
                assert_eq!(actual, sha256_hex(b"abd"));
                assert_ne!(expected, actual);
            }
            other => panic!("unexpected error: {other:?}"),
        }

        // Declared size does not match the downloaded length.
        let http = signed_release(checksums.as_bytes(), &signing_key, ASSET_BYTES);
        let mut wrong_size = candidate();
        wrong_size.size = Some(4);
        assert!(matches!(
            download_and_verify_with_key(&wrong_size, &http, &verifying_key),
            Err(UpdateError::InvalidRelease(_))
        ));

        // Missing size metadata skips the metadata check but still verifies SHA-256.
        let http = signed_release(checksums.as_bytes(), &signing_key, ASSET_BYTES);
        let mut no_size = candidate();
        no_size.size = None;
        assert_eq!(
            download_and_verify_with_key(&no_size, &http, &verifying_key)
                .expect("verify without size"),
            ASSET_BYTES
        );
    }

    #[test]
    fn rejects_oversized_declared_size_before_any_request() {
        let signing_key = test_signing_key();
        let verifying_key = signing_key.verifying_key();
        let http = MockHttp::new([]);
        let mut oversized = candidate();
        oversized.size = Some(ASSET_MAX_BYTES + 1);
        assert!(matches!(
            download_and_verify_with_key(&oversized, &http, &verifying_key),
            Err(UpdateError::TooLarge)
        ));
        assert!(http.calls().is_empty());
    }

    #[test]
    fn validates_urls_and_asset_name_before_any_request() {
        let signing_key = test_signing_key();
        let verifying_key = signing_key.verifying_key();
        let http = MockHttp::new([]);

        let mut bad_checksums = candidate();
        bad_checksums.checksums_url =
            "http://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/SHA256SUMS.txt"
                .to_owned();
        assert!(matches!(
            download_and_verify_with_key(&bad_checksums, &http, &verifying_key),
            Err(UpdateError::InvalidUrl)
        ));

        let mut bad_signature = candidate();
        bad_signature.checksums_signature_url =
            "https://evil.example/SHA256SUMS.txt.sig".to_owned();
        assert!(matches!(
            download_and_verify_with_key(&bad_signature, &http, &verifying_key),
            Err(UpdateError::InvalidUrl)
        ));

        let mut bad_asset = candidate();
        bad_asset.asset_url = "https://evil.example/rustyterm-0.3.0-windows-x64.exe".to_owned();
        assert!(matches!(
            download_and_verify_with_key(&bad_asset, &http, &verifying_key),
            Err(UpdateError::InvalidUrl)
        ));

        let mut bad_name = candidate();
        bad_name.asset_name = "../rustyterm.exe".to_owned();
        assert!(matches!(
            download_and_verify_with_key(&bad_name, &http, &verifying_key),
            Err(UpdateError::InvalidRelease(_))
        ));
        assert!(http.calls().is_empty());
    }

    #[test]
    fn signed_but_invalid_or_missing_checksums_are_rejected() {
        let signing_key = test_signing_key();
        let verifying_key = signing_key.verifying_key();

        // Validly signed checksums without an entry for the candidate asset:
        // the payload must not be fetched.
        let other = format!("{ASSET_SHA256}  rustyterm-0.3.0-linux-x64\n");
        let http = signed_release(other.as_bytes(), &signing_key, ASSET_BYTES);
        assert!(matches!(
            download_and_verify_with_key(&candidate(), &http, &verifying_key),
            Err(UpdateError::AssetNotFound(name)) if name == WINDOWS_ASSET
        ));
        assert_eq!(http.calls().len(), 2);

        // Validly signed garbage checksums.
        let http = signed_release(b"not checksums\n", &signing_key, ASSET_BYTES);
        assert!(matches!(
            download_and_verify_with_key(&candidate(), &http, &verifying_key),
            Err(UpdateError::InvalidChecksumFormat)
        ));
        assert_eq!(http.calls().len(), 2);

        // Validly signed non-UTF-8 checksums.
        let http = signed_release(&[0xff, 0xfe, 0xfd], &signing_key, ASSET_BYTES);
        assert!(matches!(
            download_and_verify_with_key(&candidate(), &http, &verifying_key),
            Err(UpdateError::InvalidChecksumFormat)
        ));

        // Oversized checksums hit the 256 KiB cap before the signature fetch.
        let oversized = vec![b'a'; CHECKSUMS_MAX_BYTES + 1];
        let http = MockHttp::new([(CHECKSUMS_URL.to_owned(), oversized)]);
        assert!(matches!(
            download_and_verify_with_key(&candidate(), &http, &verifying_key),
            Err(UpdateError::TooLarge)
        ));
        assert_eq!(http.calls().len(), 1);
    }

    #[test]
    fn public_entrypoint_uses_embedded_release_key() {
        let embedded = release_verifying_key().expect("embedded key parses");
        assert_eq!(RELEASE_SIGNING_PUBKEY_HEX.len(), 64);
        assert_eq!(hex_encode(&embedded.to_bytes()), RELEASE_SIGNING_PUBKEY_HEX);

        // A signature made with a throwaway test key must never be accepted by
        // the public entry point.
        let signing_key = test_signing_key();
        let checksums = checksums_for(ASSET_BYTES);
        let http = signed_release(checksums.as_bytes(), &signing_key, ASSET_BYTES);
        assert!(matches!(
            download_and_verify(&candidate(), &http),
            Err(UpdateError::InvalidSignature)
        ));
    }

    #[test]
    fn parses_valid_checksum_lines() {
        let text = format!(
            "{HASH_A}  rustyterm-0.3.0-windows-x64.exe\n{HASH_B} *rustyterm-0.3.0-linux-x64\n"
        );
        let entries = parse_checksums(&text).expect("valid checksums");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].filename, "rustyterm-0.3.0-windows-x64.exe");
        assert_eq!(entries[0].sha256_hex(), HASH_A);
        assert_eq!(entries[1].filename, "rustyterm-0.3.0-linux-x64");
        assert_eq!(entries[1].sha256_hex(), HASH_B);
        assert_eq!(entries[0].digest[0], 0xba);
        assert_eq!(entries[0].digest[31], 0xad);
    }

    #[test]
    fn tolerates_crlf_blank_lines_and_empty_document() {
        let text = format!("\n{HASH_A}  a.bin\r\n\n");
        let entries = parse_checksums(&text).expect("valid checksums");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].filename, "a.bin");
        assert!(parse_checksums("").expect("empty document").is_empty());
        assert!(parse_checksums("\n\n").expect("blank document").is_empty());
    }

    #[test]
    fn rejects_malformed_checksum_lines() {
        for bad in [
            HASH_A.to_owned(),
            format!("{HASH_A} a.bin"),
            format!("{HASH_A}\ta.bin"),
            format!("{}  a.bin", &HASH_A[..63]),
            format!("{}  a.bin", HASH_A.to_uppercase()),
            format!("{HASH_A}  "),
            format!("{HASH_A}  a\u{0007}b"),
            format!("{HASH_A}  \u{00e9}\n{HASH_A}  \u{00e9}"),
            "not-a-hash  a.bin".to_owned(),
            format!("{HASH_A}  {}", "x".repeat(600)),
            format!("{HASH_A}  a.bin\n{HASH_A}  a.bin"),
            format!("{HASH_A}  \u{0000}"),
            format!("{HASH_A}  a\u{0000}b"),
        ] {
            assert!(
                matches!(
                    parse_checksums(&bad),
                    Err(UpdateError::InvalidChecksumFormat)
                ),
                "expected `{bad}` to be rejected"
            );
        }
        // A multibyte character straddling the hash boundary must not panic.
        let multibyte = format!("{}é  a.bin", "a".repeat(60));
        assert!(matches!(
            parse_checksums(&multibyte),
            Err(UpdateError::InvalidChecksumFormat)
        ));
    }

    #[test]
    fn constant_time_compare_and_hex() {
        let a = [0x11u8; 32];
        let mut b = a;
        assert!(constant_time_eq(&a, &b));
        b[31] ^= 1;
        assert!(!constant_time_eq(&a, &b));
        assert!(!constant_time_eq(&a, &b[..31]));
        assert_eq!(hex_encode(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
        assert_eq!(
            parse_digest_hex(HASH_A.as_bytes())
                .map(|d| hex_encode(&d))
                .as_deref(),
            Some(HASH_A)
        );
        assert!(parse_digest_hex(b"abc").is_none());
    }
}
