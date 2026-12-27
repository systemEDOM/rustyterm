//! HTTP transport backed by the system `curl` executable.
//!
//! The updater deliberately does not link a TLS stack. Instead it runs the
//! system `curl` binary — `%SystemRoot%\System32\curl.exe` on Windows and
//! `/usr/bin/curl` on Linux/macOS — with a fixed argument list (never through
//! a shell), restricted to HTTPS for both the initial request and redirects,
//! with tight timeouts, a redirect limit and a byte cap enforced while
//! streaming stdout. Tests use the [`HttpTransport`] trait with an in-memory
//! mock and never spawn `curl`.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use crate::error::UpdateError;
use crate::text::clean_text;

/// Allowed hosts for updater HTTP requests.
const ALLOWED_HOSTS: [&str; 4] = [
    "api.github.com",
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// Maximum accepted URL length.
const MAX_URL_LEN: usize = 2048;

/// Prefix every release asset download URL must start with.
pub const RELEASE_DOWNLOAD_PREFIX: &str =
    "https://github.com/systemEDOM/rustyterm/releases/download/";

/// `curl --connect-timeout` for every request (seconds).
pub const CONNECT_TIMEOUT_SECS: u64 = 10;
/// `curl --max-time` for API, checksums and signature requests (seconds).
pub const METADATA_TIMEOUT_SECS: u64 = 60;
/// `curl --max-time` for payload downloads (seconds).
pub const ASSET_TIMEOUT_SECS: u64 = 600;
/// `curl --max-redirs`: maximum number of HTTPS redirects followed.
pub const MAX_REDIRECTS: u32 = 5;

/// `curl --speed-limit` for payload downloads (bytes/second).
const ASSET_SPEED_LIMIT_BYTES_PER_SEC: u32 = 1024;
/// `curl --speed-time` for payload downloads (seconds below the speed limit).
const ASSET_SPEED_TIME_SECS: u32 = 30;
/// Chunk size used while reading `curl` stdout.
const READ_CHUNK_BYTES: usize = 64 * 1024;
/// Maximum stderr bytes kept from `curl`.
const STDERR_CAP_BYTES: usize = 4096;
/// Maximum cleaned stderr characters included in a [`UpdateError::Transport`].
const STDERR_EXCERPT_BYTES: usize = 512;

/// Minimal HTTP GET interface used by the updater.
///
/// Implementations must only fetch `https://` URLs on the GitHub hosts
/// accepted by [`validate_github_url`], must never send credentials, and must
/// return [`UpdateError::TooLarge`] instead of buffering more than `max_bytes`.
pub trait HttpTransport {
    /// Performs a `GET` request for `url` with the given `Accept` header and
    /// returns the response body, capped at `max_bytes`.
    ///
    /// This is used for short metadata requests (API, checksums, signature).
    fn get(&self, url: &str, accept: &str, max_bytes: usize) -> Result<Vec<u8>, UpdateError>;

    /// Like [`Self::get`], with an explicit total timeout in seconds.
    ///
    /// Used for payload downloads, which may take longer than metadata
    /// requests. The default implementation ignores `timeout_secs` and
    /// delegates to [`Self::get`], so simple mocks only need to implement
    /// `get`.
    fn get_with_timeout(
        &self,
        url: &str,
        accept: &str,
        max_bytes: usize,
        timeout_secs: u64,
    ) -> Result<Vec<u8>, UpdateError> {
        let _ = timeout_secs;
        self.get(url, accept, max_bytes)
    }
}

/// [`HttpTransport`] implementation that invokes the system `curl` binary.
///
/// `curl` ships with Windows 10+ and is available on Linux and macOS. The
/// invocation uses `-q` (ignore any `~/.curlrc`), `--globoff`, `--proto =https`
/// and `--proto-redir =https`, so neither the request nor any redirect can
/// downgrade to plain HTTP, and `--` before the URL so it is always parsed as
/// a URL. Payload downloads (`timeout_secs >= ASSET_TIMEOUT_SECS`) also get
/// `--speed-limit 1024 --speed-time 30`.
#[derive(Clone, Debug)]
pub struct CurlTransport {
    /// Value sent as the `User-Agent` header.
    pub user_agent: String,
}

impl Default for CurlTransport {
    fn default() -> Self {
        Self {
            user_agent: format!("RustyTerm-Updater/{}", env!("CARGO_PKG_VERSION")),
        }
    }
}

impl CurlTransport {
    /// Creates a transport with the default
    /// `RustyTerm-Updater/<version>` user agent.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds the fixed `curl` argument list after validating the URL and
    /// header values.
    fn curl_args(
        &self,
        url: &str,
        accept: &str,
        max_bytes: usize,
        timeout_secs: u64,
    ) -> Result<Vec<String>, UpdateError> {
        validate_github_url(url)?;
        validate_header(&self.user_agent, "user agent")?;
        validate_header(accept, "Accept header")?;
        let mut args = vec![
            "-q".to_owned(),
            "--fail".to_owned(),
            "--silent".to_owned(),
            "--show-error".to_owned(),
            "--location".to_owned(),
            "--globoff".to_owned(),
            "--proto".to_owned(),
            "=https".to_owned(),
            "--proto-redir".to_owned(),
            "=https".to_owned(),
            "--connect-timeout".to_owned(),
            CONNECT_TIMEOUT_SECS.to_string(),
            "--max-time".to_owned(),
            timeout_secs.to_string(),
            "--max-redirs".to_owned(),
            MAX_REDIRECTS.to_string(),
        ];
        if timeout_secs >= ASSET_TIMEOUT_SECS {
            args.extend([
                "--speed-limit".to_owned(),
                ASSET_SPEED_LIMIT_BYTES_PER_SEC.to_string(),
                "--speed-time".to_owned(),
                ASSET_SPEED_TIME_SECS.to_string(),
            ]);
        }
        args.extend([
            "--max-filesize".to_owned(),
            max_bytes.to_string(),
            "-A".to_owned(),
            self.user_agent.clone(),
            "-H".to_owned(),
            format!("Accept: {accept}"),
            "--".to_owned(),
            url.to_owned(),
        ]);
        Ok(args)
    }
}

impl HttpTransport for CurlTransport {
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
        let args = self.curl_args(url, accept, max_bytes, timeout_secs)?;
        let program = curl_program()?;
        let mut child = curl_command(&program, &args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| spawn_error(&program, &error))?;
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UpdateError::Transport(format!(
                "failed to capture `{}` output pipes",
                program.display()
            )));
        };
        // Drain stderr on a separate thread so a chatty `curl` can never block
        // on a full pipe while we read stdout.
        let stderr_handle = thread::spawn(move || drain_capped(stderr, STDERR_CAP_BYTES));
        match read_capped(stdout, max_bytes) {
            Ok(stdout_bytes) => {
                let status = child.wait();
                let stderr_bytes = stderr_handle.join().unwrap_or_default();
                match status {
                    Ok(status) if status.success() => Ok(stdout_bytes),
                    Ok(status) => Err(classify_curl_failure(status.code(), &stderr_bytes)),
                    Err(error) => Err(UpdateError::Transport(format!(
                        "failed to wait for `{}`: {error}",
                        program.display()
                    ))),
                }
            }
            Err(error) => {
                // Cap exceeded (or stdout read failure): stop `curl`, reap it
                // and wait for the stderr drain thread to finish.
                let _ = child.kill();
                let _ = child.wait();
                let _ = stderr_handle.join();
                Err(error)
            }
        }
    }
}

/// Builds the `curl` command without ever showing a console window.
///
/// RustyTerm is a Windows GUI-subsystem executable; spawning a console child such as
/// `curl.exe` would otherwise flash or open a terminal window. `CREATE_NO_WINDOW` creates the
/// console child with no console window while its piped stdout/stderr remain readable.
fn curl_command(program: &Path, args: &[String]) -> Command {
    let mut command = Command::new(program);
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn spawn_error(program: &Path, error: &io::Error) -> UpdateError {
    if error.kind() == io::ErrorKind::NotFound {
        UpdateError::Transport(format!(
            "`curl` executable not found at `{}`; install curl and make sure it is available",
            program.display()
        ))
    } else {
        UpdateError::Transport(format!("failed to launch `{}`: {error}", program.display()))
    }
}

/// Reads `reader` to EOF in [`READ_CHUNK_BYTES`] chunks, failing with
/// [`UpdateError::TooLarge`] as soon as more than `max_bytes` arrive.
fn read_capped<R: Read>(mut reader: R, max_bytes: usize) -> Result<Vec<u8>, UpdateError> {
    let mut out = Vec::new();
    let mut chunk = [0u8; READ_CHUNK_BYTES];
    loop {
        let read = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                return Err(UpdateError::Transport(format!(
                    "failed to read `curl` output: {error}"
                )));
            }
        };
        if read > max_bytes.saturating_sub(out.len()) {
            return Err(UpdateError::TooLarge);
        }
        out.extend_from_slice(&chunk[..read]);
    }
    Ok(out)
}

/// Reads `reader` to EOF, keeping at most `cap` bytes and discarding the rest
/// so the pipe is always drained.
fn drain_capped<R: Read>(mut reader: R, cap: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                let remaining = cap.saturating_sub(out.len());
                if remaining > 0 {
                    out.extend_from_slice(&chunk[..read.min(remaining)]);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    out
}

/// Maps a non-zero `curl` exit to an [`UpdateError`].
///
/// Exit code 63 (`--max-filesize` exceeded) becomes [`UpdateError::TooLarge`].
/// Exit code 22 (`--fail` HTTP error) whose stderr reports HTTP 403 or 429
/// becomes [`UpdateError::RateLimited`]. Everything else is a
/// [`UpdateError::Transport`] carrying the exit status and a cleaned,
/// truncated stderr excerpt.
fn classify_curl_failure(exit_code: Option<i32>, stderr: &[u8]) -> UpdateError {
    if exit_code == Some(63) {
        return UpdateError::TooLarge;
    }
    let excerpt = clean_text(
        &String::from_utf8_lossy(stderr),
        STDERR_EXCERPT_BYTES,
        false,
    );
    if exit_code == Some(22)
        && (excerpt.contains("returned error: 403") || excerpt.contains("returned error: 429"))
    {
        return UpdateError::RateLimited;
    }
    let status = exit_code.map_or_else(
        || "terminated by signal".to_owned(),
        |code| format!("exit code {code}"),
    );
    UpdateError::Transport(if excerpt.is_empty() {
        format!("`curl` failed ({status})")
    } else {
        format!("`curl` failed ({status}): {excerpt}")
    })
}

/// Resolves the trusted system `curl` executable.
///
/// Windows uses `%SystemRoot%\System32\curl.exe` (shipped with Windows 10+)
/// instead of searching `PATH`, so a writable directory earlier on `PATH`
/// cannot shadow it. Linux and macOS use `/usr/bin/curl`.
#[cfg(windows)]
fn curl_program() -> Result<PathBuf, UpdateError> {
    let system_root = std::env::var_os("SystemRoot")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            UpdateError::Transport(
                "`SystemRoot` is not set; cannot locate `System32\\curl.exe`".to_owned(),
            )
        })?;
    Ok(PathBuf::from(system_root).join("System32").join("curl.exe"))
}

/// Resolves the trusted system `curl` executable (`/usr/bin/curl`).
#[cfg(not(windows))]
fn curl_program() -> Result<PathBuf, UpdateError> {
    Ok(PathBuf::from("/usr/bin/curl"))
}

fn validate_header(value: &str, what: &str) -> Result<(), UpdateError> {
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        return Err(UpdateError::Transport(format!("invalid curl {what} value")));
    }
    Ok(())
}

/// Validates that `url` is an absolute `https://` URL on one of the allowed
/// GitHub hosts (`api.github.com`, `github.com`, `objects.githubusercontent.com`,
/// `release-assets.githubusercontent.com`).
///
/// Rejects userinfo (`@`), whitespace, control characters, backslashes, any
/// explicit port other than `443` and any other scheme or host.
///
/// # Errors
///
/// Returns [`UpdateError::InvalidUrl`] when the URL is not acceptable.
pub fn validate_github_url(url: &str) -> Result<(), UpdateError> {
    github_host(url).map(|_| ())
}

/// Validates that `url` is an `https://api.github.com/...` URL.
///
/// # Errors
///
/// Returns [`UpdateError::InvalidUrl`] when the URL is not acceptable.
pub fn validate_api_url(url: &str) -> Result<(), UpdateError> {
    let host = github_host(url)?;
    if !host.eq_ignore_ascii_case("api.github.com") {
        return Err(UpdateError::InvalidUrl);
    }
    Ok(())
}

/// Validates a release asset `browser_download_url`.
///
/// In addition to the generic HTTPS/host rules, the URL must start with
/// `https://github.com/systemEDOM/rustyterm/releases/download/`.
///
/// # Errors
///
/// Returns [`UpdateError::InvalidUrl`] when the URL is not acceptable.
pub fn validate_download_url(url: &str) -> Result<(), UpdateError> {
    github_host(url)?;
    let rest = url
        .strip_prefix(RELEASE_DOWNLOAD_PREFIX)
        .ok_or(UpdateError::InvalidUrl)?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err(UpdateError::InvalidUrl);
    }
    Ok(())
}

/// Returns the host portion of an allowed HTTPS GitHub URL.
fn github_host(url: &str) -> Result<&str, UpdateError> {
    if url.is_empty() || url.len() > MAX_URL_LEN {
        return Err(UpdateError::InvalidUrl);
    }
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(UpdateError::InvalidUrl);
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or(UpdateError::InvalidUrl)?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err(UpdateError::InvalidUrl);
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    if host.is_empty() {
        return Err(UpdateError::InvalidUrl);
    }
    if let Some(port) = port
        && (port.is_empty()
            || port.len() > 5
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().ok() != Some(443))
    {
        return Err(UpdateError::InvalidUrl);
    }
    if !ALLOWED_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        return Err(UpdateError::InvalidUrl);
    }
    Ok(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_github_hosts() {
        for url in [
            "https://api.github.com/repos/systemEDOM/rustyterm/releases/latest",
            "https://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/SHA256SUMS.txt",
            "https://objects.githubusercontent.com/github-production-release-asset/1/2?x=1",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1/2",
            "https://api.github.com:443/repos/systemEDOM/rustyterm/releases/latest",
            "https://release-assets.githubusercontent.com:443/asset",
            "https://GitHub.com/systemEDOM/rustyterm",
        ] {
            assert!(
                validate_github_url(url).is_ok(),
                "expected `{url}` to be accepted"
            );
        }
    }

    #[test]
    fn rejects_non_https_disallowed_hosts_userinfo_and_other_ports() {
        for url in [
            "",
            "http://api.github.com/repos/systemEDOM/rustyterm/releases/latest",
            "ftp://github.com/file",
            "file:///etc/passwd",
            "//api.github.com/repos",
            "https://",
            "https:///repos",
            "https://evil.example/repos",
            "https://api.github.com.evil.example/repos",
            "https://evil.example/api.github.com",
            "https://release-assets.githubusercontent.com.evil.example/x",
            "https://user@api.github.com/repos",
            "https://user:pass@api.github.com/repos",
            "https://api.github.com@evil.example/repos",
            "https://api.github.com\\@evil.example/",
            "https://api.github.com/repos with space",
            "https://api.github.com/repos\n",
            "https://api.github.com:8080/repos/systemEDOM/rustyterm/releases/latest",
            "https://api.github.com:80/repos/systemEDOM/rustyterm/releases/latest",
            "https://github.com:8443/systemEDOM/rustyterm/releases/download/v0.3.0/file",
            "https://release-assets.githubusercontent.com:444/asset",
            "https://api.github.com:abc/repos",
            "https://api.github.com:/repos",
            "https://api.github.com:0/repos",
            "https://api.github.com:99999/repos",
            "https://api.github.com:443:443/repos",
            "https://[::1]/repos",
        ] {
            assert!(
                matches!(validate_github_url(url), Err(UpdateError::InvalidUrl)),
                "expected `{url}` to be rejected"
            );
        }
    }

    #[test]
    fn api_and_download_urls_are_scoped() {
        assert!(
            validate_api_url("https://api.github.com/repos/systemEDOM/rustyterm/releases/latest")
                .is_ok()
        );
        assert!(matches!(
            validate_api_url("https://github.com/systemEDOM/rustyterm/releases/latest"),
            Err(UpdateError::InvalidUrl)
        ));

        assert!(
            validate_download_url(
                "https://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/SHA256SUMS.txt"
            )
            .is_ok()
        );
        for url in [
            "https://github.com/systemEDOM/rustyterm/releases/download/",
            "https://github.com/systemEDOM/rustyterm/releases/download",
            "https://github.com/systemEDOM/other/releases/download/v0.3.0/SHA256SUMS.txt",
            "https://github.com/systemEDOM/rustyterm/releases/tag/v0.3.0",
            "https://github.com/systemEDOM/rustyterm/releases/download//etc/passwd",
            "http://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/file",
            "https://github.com:8080/systemEDOM/rustyterm/releases/download/v0.3.0/file",
            "https://objects.githubusercontent.com/systemEDOM/rustyterm/releases/download/v0.3.0/file",
        ] {
            assert!(
                matches!(validate_download_url(url), Err(UpdateError::InvalidUrl)),
                "expected `{url}` to be rejected"
            );
        }
    }

    #[test]
    fn curl_args_are_fixed_and_validated() {
        let transport = CurlTransport {
            user_agent: "RustyTerm-Updater/test".to_owned(),
        };
        let url = "https://api.github.com/repos/systemEDOM/rustyterm/releases/latest";
        let args = transport
            .curl_args(url, "application/vnd.github+json", 1024, 60)
            .expect("valid args");
        assert_eq!(
            args,
            vec![
                "-q",
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--globoff",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "10",
                "--max-time",
                "60",
                "--max-redirs",
                "5",
                "--max-filesize",
                "1024",
                "-A",
                "RustyTerm-Updater/test",
                "-H",
                "Accept: application/vnd.github+json",
                "--",
                url,
            ]
        );
        // Metadata calls never carry the asset speed limit.
        assert!(!args.iter().any(|arg| arg == "--speed-limit"));
        assert!(!args.iter().any(|arg| arg == "--speed-time"));

        let asset_args = transport
            .curl_args(
                "https://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/a",
                "application/octet-stream",
                268435456,
                ASSET_TIMEOUT_SECS,
            )
            .expect("valid asset args");
        assert_eq!(asset_args.iter().filter(|arg| *arg == "-q").count(), 1);
        assert_eq!(asset_args.first().map(String::as_str), Some("-q"));
        assert_eq!(
            asset_args.get(asset_args.len() - 2).map(String::as_str),
            Some("--")
        );
        let max_time = asset_args
            .windows(2)
            .find(|pair| pair[0] == "--max-time")
            .map(|pair| pair[1].as_str());
        assert_eq!(max_time, Some("600"));
        let speed_limit = asset_args
            .windows(2)
            .find(|pair| pair[0] == "--speed-limit")
            .map(|pair| pair[1].as_str());
        assert_eq!(speed_limit, Some("1024"));
        let speed_time = asset_args
            .windows(2)
            .find(|pair| pair[0] == "--speed-time")
            .map(|pair| pair[1].as_str());
        assert_eq!(speed_time, Some("30"));

        // Just below the asset timeout stays a metadata call.
        let below_asset = transport
            .curl_args(
                "https://github.com/systemEDOM/rustyterm/releases/download/v0.3.0/a",
                "application/octet-stream",
                1024,
                ASSET_TIMEOUT_SECS - 1,
            )
            .expect("valid metadata-like args");
        assert!(!below_asset.iter().any(|arg| arg == "--speed-limit"));

        assert!(matches!(
            transport.curl_args("http://api.github.com/x", "application/json", 10, 60),
            Err(UpdateError::InvalidUrl)
        ));
        assert!(matches!(
            transport.curl_args("https://api.github.com:8080/x", "application/json", 10, 60),
            Err(UpdateError::InvalidUrl)
        ));
        assert!(matches!(
            transport.curl_args(
                "https://api.github.com/x",
                "application/json\r\nX: y",
                10,
                60
            ),
            Err(UpdateError::Transport(_))
        ));
        let bad_agent = CurlTransport {
            user_agent: "bad\r\nagent".to_owned(),
        };
        assert!(matches!(
            bad_agent.curl_args("https://api.github.com/x", "application/json", 10, 60),
            Err(UpdateError::Transport(_))
        ));
    }

    #[test]
    fn curl_program_uses_trusted_absolute_path() {
        let program = curl_program().expect("curl path");
        assert!(program.is_absolute());
        #[cfg(windows)]
        {
            let root = std::env::var_os("SystemRoot").expect("SystemRoot is set on Windows");
            assert_eq!(
                program,
                PathBuf::from(root).join("System32").join("curl.exe")
            );
        }
        #[cfg(not(windows))]
        assert_eq!(program, PathBuf::from("/usr/bin/curl"));
    }

    #[test]
    fn default_transport_uses_rustyterm_updater_user_agent() {
        let transport = CurlTransport::default();
        assert_eq!(
            transport.user_agent,
            format!("RustyTerm-Updater/{}", env!("CARGO_PKG_VERSION"))
        );
        assert!(!transport.user_agent.chars().any(char::is_control));
        assert_eq!(CurlTransport::new().user_agent, transport.user_agent);
    }

    #[test]
    fn read_capped_enforces_limit_chunk_by_chunk() {
        assert_eq!(read_capped(&b"hello"[..], 5).expect("at limit"), b"hello");
        assert_eq!(
            read_capped(&b"hello"[..], 10).expect("under limit"),
            b"hello"
        );
        assert_eq!(read_capped(&b""[..], 0).expect("empty"), b"");
        assert!(matches!(
            read_capped(&b"hello!"[..], 5),
            Err(UpdateError::TooLarge)
        ));
        assert!(matches!(
            read_capped(&b"x"[..], 0),
            Err(UpdateError::TooLarge)
        ));

        // More than one 64 KiB chunk: the cap is checked across reads.
        let large = vec![b'x'; READ_CHUNK_BYTES + 10];
        assert_eq!(
            read_capped(&large[..], READ_CHUNK_BYTES + 10)
                .expect("at limit across chunks")
                .len(),
            READ_CHUNK_BYTES + 10
        );
        assert!(matches!(
            read_capped(&large[..], READ_CHUNK_BYTES + 9),
            Err(UpdateError::TooLarge)
        ));
        assert!(matches!(
            read_capped(&large[..], READ_CHUNK_BYTES),
            Err(UpdateError::TooLarge)
        ));
    }

    #[test]
    fn drain_capped_keeps_prefix_and_drains_rest() {
        let input = vec![b'a'; 8192];
        let kept = drain_capped(&input[..], 8);
        assert_eq!(kept, b"aaaaaaaa");
        assert!(drain_capped(&b""[..], 8).is_empty());
    }

    #[test]
    fn classifies_curl_failures_rate_limits_and_size_cap() {
        assert!(matches!(
            classify_curl_failure(Some(63), b""),
            UpdateError::TooLarge
        ));
        assert!(matches!(
            classify_curl_failure(
                Some(22),
                b"curl: (22) The requested URL returned error: 403"
            ),
            UpdateError::RateLimited
        ));
        assert!(matches!(
            classify_curl_failure(
                Some(22),
                b"curl: (22) The requested URL returned error: 429"
            ),
            UpdateError::RateLimited
        ));
        // ANSI/control characters are stripped before matching and reporting.
        assert!(matches!(
            classify_curl_failure(
                Some(22),
                b"curl: \x1b[31m(22) The requested URL returned error: 429\x1b[0m"
            ),
            UpdateError::RateLimited
        ));
        assert_eq!(
            UpdateError::RateLimited.to_string(),
            "GitHub rate limit reached; try again later"
        );

        match classify_curl_failure(
            Some(22),
            b"curl: (22) The requested URL returned error: 500",
        ) {
            UpdateError::Transport(message) => {
                assert!(message.contains("exit code 22"), "{message}");
                assert!(message.contains("returned error: 500"), "{message}");
            }
            other => panic!("unexpected error: {other:?}"),
        }
        match classify_curl_failure(Some(28), b"curl: (28) Operation timed out\x07") {
            UpdateError::Transport(message) => {
                assert!(message.contains("exit code 28"), "{message}");
                assert!(message.contains("timed out"), "{message}");
                assert!(!message.contains('\u{0007}'), "{message}");
            }
            other => panic!("unexpected error: {other:?}"),
        }
        match classify_curl_failure(None, b"") {
            UpdateError::Transport(message) => {
                assert!(message.contains("terminated by signal"), "{message}");
            }
            other => panic!("unexpected error: {other:?}"),
        }
        // 403 text without exit code 22 is not a rate limit.
        assert!(matches!(
            classify_curl_failure(Some(7), b"returned error: 403"),
            UpdateError::Transport(_)
        ));
        // Long stderr is truncated in the transport error.
        let long = vec![b'e'; 4000];
        match classify_curl_failure(Some(1), &long) {
            UpdateError::Transport(message) => assert!(message.len() < 700, "{}", message.len()),
            other => panic!("unexpected error: {other:?}"),
        }
    }
}
