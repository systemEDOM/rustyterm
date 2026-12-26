//! SFTP client: browse, upload, download, rename and delete remote files.
//!
//! The client opens its own SSH connection (through the same jump chain and
//! host-key verification as an interactive session) and requests the `sftp`
//! subsystem on the target. Files are streamed in 64 KiB chunks; uploads never
//! buffer a whole file in memory and downloads are written to a sibling
//! `<name>.part` file that is renamed into place only after the transfer
//! completed.
//!
//! Remote paths are POSIX paths sent as UTF-8. Names returned by the server are
//! decoded lossily for display in [`SftpEntry`]; non-UTF-8 names are therefore
//! shown with replacement characters in v0.2.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use russh::ChannelMsg;
use russh_sftp::client::SftpSession;
use russh_sftp::client::error::Error as SftpLibError;
use russh_sftp::protocol::{FileType, OpenFlags, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::cancel::CancelToken;
use crate::error::{SftpErrorKind, SshError};
use crate::session::ConnectRequest;
use crate::transport::{ConnectionChain, connect_chain, hop_label};

/// Size of the local read/write buffer used for uploads and downloads.
pub const SFTP_CHUNK_SIZE: usize = 64 * 1024;

/// How long to wait for the server to accept the `sftp` subsystem request.
const SUBSYSTEM_START_TIMEOUT: Duration = Duration::from_secs(15);

/// Kind of an SFTP directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SftpKind {
    /// Regular file.
    File,
    /// Directory.
    Dir,
    /// Symbolic link.
    Symlink,
    /// Anything else (socket, FIFO, device, unknown).
    Other,
}

/// One entry returned by [`SftpClient::list_dir`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpEntry {
    /// File name (last path component), lossily decoded as UTF-8.
    pub name: String,
    /// Full path as joined with the listed directory (POSIX `/` separator).
    pub path: String,
    /// Entry type.
    pub kind: SftpKind,
    /// File size in bytes (`0` when the server did not report one).
    pub size: u64,
    /// Last modification time in seconds since the Unix epoch, when reported.
    pub modified: Option<i64>,
    /// Unix permission bits (`mode & 0o7777`), when reported.
    pub permissions: Option<u32>,
}

/// Progress snapshot passed to a [`ProgressSink`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SftpProgress {
    /// Bytes transferred so far.
    pub transferred: u64,
    /// Total bytes expected, when known (local metadata for uploads, remote
    /// metadata for downloads).
    pub total: Option<u64>,
}

/// Callback invoked after every transferred chunk (starting with 0 bytes).
///
/// The callback runs inline on the transfer task: keep it cheap (for example
/// forward the value through a channel or store it in an atomic).
pub type ProgressSink = Arc<dyn Fn(SftpProgress) + Send + Sync + 'static>;

/// SFTP client bound to one SSH connection chain.
///
/// Dropping the client closes the SFTP session and the target and jump
/// connections.
pub struct SftpClient {
    sftp: SftpSession,
    chain: std::sync::Mutex<Option<ConnectionChain>>,
    target_label: String,
}

impl std::fmt::Debug for SftpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SftpClient")
            .field("target", &self.target_label)
            .finish_non_exhaustive()
    }
}

impl SftpClient {
    /// Connects to the target (through `request.jumps`), verifies every host
    /// key, authenticates every hop, and starts the `sftp` subsystem.
    ///
    /// Host-key failures are reported exactly like in
    /// [`connect`](crate::connect): structured [`SshError::HostKeyUnknown`] /
    /// [`SshError::HostKeyMismatch`] with the failing hop index.
    pub async fn connect(request: ConnectRequest) -> Result<Self, SshError> {
        let target_index = request.jumps.len();
        let target_label = hop_label(&request.target);
        let chain = connect_chain(
            &request.jumps,
            &request.target,
            &request.known_hosts,
            request.keepalive_secs,
        )
        .await?;

        match open_sftp(&chain, target_index, &target_label).await {
            Ok(sftp) => Ok(Self {
                sftp,
                chain: std::sync::Mutex::new(Some(chain)),
                target_label,
            }),
            Err(error) => {
                chain.disconnect().await;
                Err(error)
            }
        }
    }

    /// Closes the SFTP session on the server. The SSH connections are torn
    /// down when the client is dropped.
    pub async fn close(&self) -> Result<(), SshError> {
        self.sftp
            .close()
            .await
            .map_err(|error| map_lib_error("close", &error))
    }

    /// Returns the remote user's home directory (`realpath(".")`).
    pub async fn home_dir(&self) -> Result<String, SshError> {
        self.sftp
            .canonicalize(".")
            .await
            .map_err(|error| map_lib_error("home_dir", &error))
    }

    /// Lists a remote directory.
    ///
    /// Entries are sorted case-insensitively by name for stable presentation.
    pub async fn list_dir(&self, path: &str) -> Result<Vec<SftpEntry>, SshError> {
        let iterator = self
            .sftp
            .read_dir(path)
            .await
            .map_err(|error| map_lib_error("list_dir", &error))?;
        let mut entries = Vec::new();
        for entry in iterator {
            let metadata = entry.metadata();
            let kind = match entry.file_type() {
                FileType::File => SftpKind::File,
                FileType::Dir => SftpKind::Dir,
                FileType::Symlink => SftpKind::Symlink,
                FileType::Other => SftpKind::Other,
            };
            entries.push(SftpEntry {
                name: entry.file_name(),
                path: entry.path(),
                kind,
                size: metadata.size.unwrap_or(0),
                modified: metadata.mtime.map(i64::from),
                permissions: metadata.permissions.map(|mode| mode & 0o7777),
            });
        }
        entries.sort_by(|left, right| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
                .then_with(|| left.name.cmp(&right.name))
        });
        Ok(entries)
    }

    /// Creates a directory (parents must exist; use [`SftpClient::create_dir_all`]
    /// to create missing parents).
    pub async fn create_dir(&self, path: &str) -> Result<(), SshError> {
        self.sftp
            .create_dir(path)
            .await
            .map_err(|error| map_lib_error("create_dir", &error))
    }

    /// Creates a directory and any missing parents, similar to `mkdir -p`.
    ///
    /// Succeeds without doing anything when the path already exists as a
    /// directory.
    pub async fn create_dir_all(&self, path: &str) -> Result<(), SshError> {
        let mut current = String::new();
        if path.starts_with('/') {
            current.push('/');
        }
        for component in path
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
        {
            if current.is_empty() || current == "/" {
                current.push_str(component);
            } else {
                current.push('/');
                current.push_str(component);
            }
            if let Err(error) = self.sftp.create_dir(current.as_str()).await {
                match self.sftp.metadata(current.as_str()).await {
                    Ok(attributes) if attributes.is_dir() => {}
                    _ => return Err(map_lib_error("create_dir_all", &error)),
                }
            }
        }
        Ok(())
    }

    /// Removes a file.
    pub async fn remove_file(&self, path: &str) -> Result<(), SshError> {
        self.sftp
            .remove_file(path)
            .await
            .map_err(|error| map_lib_error("remove_file", &error))
    }

    /// Removes an empty directory.
    pub async fn remove_dir(&self, path: &str) -> Result<(), SshError> {
        self.sftp
            .remove_dir(path)
            .await
            .map_err(|error| map_lib_error("remove_dir", &error))
    }

    /// Renames (moves) a remote file or directory.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), SshError> {
        self.sftp
            .rename(from, to)
            .await
            .map_err(|error| map_lib_error("rename", &error))
    }

    /// Uploads a local file to `remote`, creating missing remote parent
    /// directories as needed.
    ///
    /// The local file is streamed in 64 KiB chunks into `<remote>.part` in the
    /// destination directory. Only after the whole file was written and closed
    /// is the `.part` file renamed to `remote` (replacing an existing
    /// destination, which the caller is expected to have confirmed). Returns
    /// the number of bytes uploaded.
    ///
    /// On cancellation or failure the destination is left untouched and the
    /// `.part` file is deleted; if that cleanup fails, the returned error names
    /// the leftover `.part` path.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        progress: Option<ProgressSink>,
        cancel: Option<CancelToken>,
    ) -> Result<u64, SshError> {
        check_cancelled(cancel.as_ref())?;

        let local_display = local.display().to_string();
        let mut local_file = tokio::fs::File::open(local).await.map_err(|error| {
            local_io(
                "open local file for upload",
                format!("{local_display}: {error}"),
            )
        })?;
        let total = local_file.metadata().await.ok().map(|meta| meta.len());

        if let Some(parent) = remote_parent(remote) {
            // Best effort: if the server refuses mkdir but the directory already
            // exists, the open below still succeeds.
            let _ = self.create_dir_all(&parent).await;
        }
        check_cancelled(cancel.as_ref())?;

        // Stream into a sibling `.part` file so the destination is only
        // replaced once the whole upload succeeded.
        let part_remote = remote_part_path(remote);
        let mut remote_file = self
            .sftp
            .open_with_flags(
                part_remote.as_str(),
                OpenFlags::CREATE | OpenFlags::TRUNCATE | OpenFlags::WRITE,
            )
            .await
            .map_err(|error| map_lib_error("upload", &error))?;

        report_progress(progress.as_ref(), 0, total);

        let mut buffer = vec![0u8; SFTP_CHUNK_SIZE];
        let mut transferred: u64 = 0;
        let outcome: Result<(), SshError> = async {
            loop {
                check_cancelled(cancel.as_ref())?;
                let read = local_file.read(&mut buffer);
                let read = cancellable(read, cancel.as_ref()).await?.map_err(|error| {
                    local_io(
                        "read local file for upload",
                        format!("{local_display}: {error}"),
                    )
                })?;
                if read == 0 {
                    break;
                }
                let write = remote_file.write_all(&buffer[..read]);
                cancellable(write, cancel.as_ref())
                    .await?
                    .map_err(|error| map_io_error("upload", error))?;
                transferred += read as u64;
                report_progress(progress.as_ref(), transferred, total);
            }
            remote_file
                .flush()
                .await
                .map_err(|error| map_io_error("upload", error))?;
            Ok(())
        }
        .await;

        // Wait for all writes and the close before touching the destination.
        let written = match outcome {
            Ok(()) => match remote_file.close().await {
                Ok(()) => Ok(()),
                Err(error) => Err(map_io_error("upload", error)),
            },
            Err(error) => {
                drop(remote_file);
                Err(error)
            }
        };

        let finalized = match written {
            Ok(()) => match check_cancelled(cancel.as_ref()) {
                Ok(()) => self.finalize_upload_rename(&part_remote, remote).await,
                Err(error) => Err(error),
            },
            Err(error) => Err(error),
        };

        match finalized {
            Ok(()) => Ok(transferred),
            Err(error) => Err(self.cleanup_failed_upload(&part_remote, error).await),
        }
    }

    /// Renames a fully written `.part` file to its final remote path.
    ///
    /// Prefers OpenSSH's `posix-rename@openssh.com` extension (atomic replace of
    /// an existing destination). Otherwise falls back to the standard SFTP
    /// rename; strict SFTP v3 servers refuse to rename over an existing file,
    /// so when that rename fails with a generic failure and the destination
    /// exists, the destination is removed and the rename retried once (the
    /// caller already confirmed replacement).
    async fn finalize_upload_rename(&self, part: &str, destination: &str) -> Result<(), SshError> {
        match self.sftp.posix_rename(part, destination).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(SftpLibError::Status(status))
                if status.status_code == StatusCode::OpUnsupported => {}
            Err(error) => return Err(map_lib_error("upload", &error)),
        }

        match self.sftp.rename(part, destination).await {
            Ok(()) => Ok(()),
            Err(first_error) => {
                let destination_conflict = matches!(
                    &first_error,
                    SftpLibError::Status(status) if status.status_code == StatusCode::Failure
                );
                if destination_conflict && self.sftp.metadata(destination).await.is_ok() {
                    self.sftp
                        .remove_file(destination)
                        .await
                        .map_err(|error| map_lib_error("upload", &error))?;
                    self.sftp
                        .rename(part, destination)
                        .await
                        .map_err(|error| map_lib_error("upload", &error))
                } else {
                    Err(map_lib_error("upload", &first_error))
                }
            }
        }
    }

    /// Deletes the `.part` file after a cancelled or failed upload.
    ///
    /// Cleanup is bounded by [`CLEANUP_TIMEOUT`] and ignores the cancel token so
    /// it still runs after cancellation. Returns the original error when the
    /// temporary file was removed, or an error naming the leftover `.part` path
    /// when cleanup failed.
    async fn cleanup_failed_upload(&self, part: &str, original: SshError) -> SshError {
        let removal = tokio::time::timeout(CLEANUP_TIMEOUT, self.sftp.remove_file(part)).await;
        match removal {
            Ok(Ok(())) => original,
            Ok(Err(error)) => {
                let detail = map_lib_error("upload cleanup", &error).to_string();
                leftover_part_error(part, &original, &detail)
            }
            Err(_) => leftover_part_error(part, &original, "timed out removing the temporary file"),
        }
    }

    /// Downloads `remote` into the local file `local`.
    ///
    /// Data is written to `<local>.part` in the same directory and renamed over
    /// `local` only after the whole file was received and closed. Missing local
    /// parent directories are created. Returns the number of bytes downloaded.
    /// On cancellation or failure the `.part` file is removed.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        progress: Option<ProgressSink>,
        cancel: Option<CancelToken>,
    ) -> Result<u64, SshError> {
        check_cancelled(cancel.as_ref())?;

        let total = self
            .sftp
            .metadata(remote)
            .await
            .ok()
            .and_then(|attributes| attributes.size);

        // Open the remote file before touching the local filesystem so a
        // missing remote path does not create local directories.
        let mut remote_file = self
            .sftp
            .open(remote)
            .await
            .map_err(|error| map_lib_error("download", &error))?;

        if let Some(parent) = local.parent()
            && !parent.as_os_str().is_empty()
            && let Err(error) = tokio::fs::create_dir_all(parent).await
        {
            drop(remote_file);
            return Err(local_io(
                "create local directory for download",
                format!("{}: {error}", parent.display()),
            ));
        }

        let part_path = part_path_for(local);
        let part_display = part_path.display().to_string();
        let mut part_file = match tokio::fs::File::create(&part_path).await {
            Ok(file) => file,
            Err(error) => {
                drop(remote_file);
                return Err(local_io(
                    "create temporary download file",
                    format!("{part_display}: {error}"),
                ));
            }
        };

        report_progress(progress.as_ref(), 0, total);

        let mut buffer = vec![0u8; SFTP_CHUNK_SIZE];
        let mut transferred: u64 = 0;
        let outcome: Result<(), SshError> = async {
            loop {
                check_cancelled(cancel.as_ref())?;
                let read = remote_file.read(&mut buffer);
                let read = cancellable(read, cancel.as_ref())
                    .await?
                    .map_err(|error| map_io_error("download", error))?;
                if read == 0 {
                    break;
                }
                let write = part_file.write_all(&buffer[..read]);
                cancellable(write, cancel.as_ref())
                    .await?
                    .map_err(|error| {
                        local_io(
                            "write temporary download file",
                            format!("{part_display}: {error}"),
                        )
                    })?;
                transferred += read as u64;
                report_progress(progress.as_ref(), transferred, total);
            }
            part_file.flush().await.map_err(|error| {
                local_io(
                    "flush temporary download file",
                    format!("{part_display}: {error}"),
                )
            })?;
            Ok(())
        }
        .await;

        match outcome {
            Ok(()) => {
                remote_file
                    .close()
                    .await
                    .map_err(|error| map_io_error("download", error))?;
                drop(part_file);
                tokio::fs::rename(&part_path, local)
                    .await
                    .map_err(|error| {
                        let _ = std::fs::remove_file(&part_path);
                        local_io(
                            "move completed download into place",
                            format!("{}: {error}", local.display()),
                        )
                    })?;
                Ok(transferred)
            }
            Err(error) => {
                drop(remote_file);
                drop(part_file);
                let _ = tokio::fs::remove_file(&part_path).await;
                Err(error)
            }
        }
    }
}

impl Drop for SftpClient {
    fn drop(&mut self) {
        // Dropping the connection chain closes the jump hosts and the target
        // session, which also ends the SFTP channel and its background tasks.
        if let Ok(mut chain) = self.chain.lock() {
            chain.take();
        }
    }
}

async fn open_sftp(
    chain: &ConnectionChain,
    hop_index: usize,
    label: &str,
) -> Result<SftpSession, SshError> {
    let channel_error = |message: String| SshError::Channel {
        hop_index,
        hop_label: label.to_owned(),
        message,
    };

    let mut channel = chain
        .target()
        .channel_open_session()
        .await
        .map_err(|error| channel_error(format!("could not open a session channel: {error}")))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|error| channel_error(format!("could not request the sftp subsystem: {error}")))?;

    let deadline = tokio::time::Instant::now() + SUBSYSTEM_START_TIMEOUT;
    loop {
        match tokio::time::timeout_at(deadline, channel.wait()).await {
            Err(_) => {
                return Err(channel_error(
                    "timed out waiting for the sftp subsystem to start".into(),
                ));
            }
            Ok(None) => {
                return Err(channel_error(
                    "the connection closed before the sftp subsystem started".into(),
                ));
            }
            Ok(Some(ChannelMsg::Success)) => break,
            Ok(Some(ChannelMsg::Failure)) => {
                return Err(channel_error(
                    "the server refused the sftp subsystem".into(),
                ));
            }
            Ok(Some(ChannelMsg::Close | ChannelMsg::Eof)) => {
                return Err(channel_error(
                    "the sftp subsystem closed during startup".into(),
                ));
            }
            Ok(Some(_)) => {}
        }
    }

    SftpSession::new(channel.into_stream())
        .await
        .map_err(|error| map_lib_error("connect", &error))
}

/// Runs `future` unless the token is cancelled first.
async fn cancellable<T>(
    future: impl Future<Output = T>,
    cancel: Option<&CancelToken>,
) -> Result<T, SshError> {
    match cancel {
        Some(token) => {
            tokio::select! {
                biased;
                () = token.cancelled() => Err(SshError::Cancelled),
                value = future => Ok(value),
            }
        }
        None => Ok(future.await),
    }
}

fn check_cancelled(cancel: Option<&CancelToken>) -> Result<(), SshError> {
    match cancel {
        Some(token) if token.is_cancelled() => Err(SshError::Cancelled),
        _ => Ok(()),
    }
}

fn report_progress(sink: Option<&ProgressSink>, transferred: u64, total: Option<u64>) {
    if let Some(sink) = sink {
        sink(SftpProgress { transferred, total });
    }
}

/// `<local>.part`, keeping the exact original file name bytes.
fn part_path_for(local: &Path) -> PathBuf {
    let mut part = local.as_os_str().to_os_string();
    part.push(".part");
    PathBuf::from(part)
}

/// Parent directory of a POSIX remote path, or `None` for a bare file name.
///
/// `/a/b.txt` -> `/a`, `/b.txt` -> `/`, `a/b.txt` -> `a`, `b.txt` -> `None`.
pub(crate) fn remote_parent(path: &str) -> Option<String> {
    let (parent, _) = path.rsplit_once('/')?;
    if parent.is_empty() {
        Some("/".to_owned())
    } else {
        Some(parent.to_owned())
    }
}

/// Joins a remote directory and a child name using POSIX `/` separators.
#[cfg(test)]
pub(crate) fn remote_join(directory: &str, name: &str) -> String {
    if directory.is_empty() {
        name.to_owned()
    } else if directory == "/" {
        format!("/{name}")
    } else if directory.ends_with('/') {
        format!("{directory}{name}")
    } else {
        format!("{directory}/{name}")
    }
}

/// Upper bound for removing a temporary file after a failed upload, so a dead
/// SFTP session cannot delay reporting the result.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);

/// Remote temporary path for an upload: `<remote>.part`, a sibling of the
/// destination in the same directory.
pub(crate) fn remote_part_path(remote: &str) -> String {
    format!("{remote}.part")
}

/// Error returned when a cancelled/failed upload could not delete its `.part`
/// file. The message names the leftover path so the user can clean it up.
fn leftover_part_error(part: &str, original: &SshError, detail: &str) -> SshError {
    let original_text = match original {
        SshError::Cancelled => "cancelled".to_owned(),
        other => other.to_string(),
    };
    SshError::Sftp {
        operation: "upload",
        kind: SftpErrorKind::Other,
        message: format!(
            "upload failed ({original_text}); the temporary file {part} could not be removed: {detail}"
        ),
    }
}

fn local_io(operation: &'static str, message: String) -> SshError {
    SshError::LocalIo { operation, message }
}

fn map_io_error(operation: &'static str, error: std::io::Error) -> SshError {
    if let Some(inner) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<SftpLibError>())
    {
        return map_lib_error(operation, inner);
    }
    SshError::Sftp {
        operation,
        kind: SftpErrorKind::Io,
        message: error.to_string(),
    }
}

fn map_lib_error(operation: &'static str, error: &SftpLibError) -> SshError {
    let kind = match error {
        SftpLibError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => SftpErrorKind::NotFound,
            StatusCode::PermissionDenied => SftpErrorKind::PermissionDenied,
            StatusCode::OpUnsupported => SftpErrorKind::Unsupported,
            StatusCode::ConnectionLost | StatusCode::NoConnection => SftpErrorKind::ConnectionLost,
            _ => SftpErrorKind::Other,
        },
        SftpLibError::Timeout => SftpErrorKind::Timeout,
        SftpLibError::IO(_) => SftpErrorKind::Io,
        SftpLibError::UnexpectedPacket
        | SftpLibError::UnexpectedBehavior(_)
        | SftpLibError::Limited(_) => SftpErrorKind::Protocol,
    };
    SshError::Sftp {
        operation,
        kind,
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_parent_handles_absolute_and_relative_paths() {
        assert_eq!(remote_parent("/a/b.txt").as_deref(), Some("/a"));
        assert_eq!(remote_parent("/b.txt").as_deref(), Some("/"));
        assert_eq!(remote_parent("a/b.txt").as_deref(), Some("a"));
        assert_eq!(remote_parent("a/b/c.txt").as_deref(), Some("a/b"));
        assert_eq!(remote_parent("b.txt"), None);
        assert_eq!(remote_parent("/dir/").as_deref(), Some("/dir"));
    }

    #[test]
    fn remote_join_uses_single_slashes() {
        assert_eq!(remote_join("/", "file.txt"), "/file.txt");
        assert_eq!(remote_join("/docs", "file.txt"), "/docs/file.txt");
        assert_eq!(remote_join("/docs/", "file.txt"), "/docs/file.txt");
        assert_eq!(remote_join("docs", "file.txt"), "docs/file.txt");
        assert_eq!(remote_join("", "file.txt"), "file.txt");
    }

    #[test]
    fn part_path_is_a_sibling_with_part_suffix() {
        let part = part_path_for(Path::new("/tmp/downloads/report.bin"));
        assert_eq!(part, PathBuf::from("/tmp/downloads/report.bin.part"));
        let relative = part_path_for(Path::new("report.bin"));
        assert_eq!(relative, PathBuf::from("report.bin.part"));
    }

    #[test]
    fn remote_part_path_is_a_sibling_of_the_destination() {
        assert_eq!(remote_part_path("/docs/data.bin"), "/docs/data.bin.part");
        assert_eq!(remote_part_path("rel/notes.txt"), "rel/notes.txt.part");
        assert_eq!(remote_part_path("file.txt"), "file.txt.part");
    }

    #[test]
    fn leftover_part_error_names_the_temporary_path() {
        let cancelled = leftover_part_error(
            "/docs/data.bin.part",
            &SshError::Cancelled,
            "SFTP upload cleanup failed: permission denied",
        );
        let message = cancelled.to_string();
        assert!(message.contains("/docs/data.bin.part"), "{message}");
        assert!(message.contains("cancelled"), "{message}");
        assert!(message.contains("permission denied"), "{message}");
        assert!(
            matches!(
                cancelled,
                SshError::Sftp {
                    operation: "upload",
                    kind: SftpErrorKind::Other,
                    ..
                }
            ),
            "{cancelled:?}"
        );

        let failed = leftover_part_error(
            "rel/out.bin.part",
            &SshError::Sftp {
                operation: "upload",
                kind: SftpErrorKind::ConnectionLost,
                message: "connection lost".into(),
            },
            "timed out removing the temporary file",
        );
        let message = failed.to_string();
        assert!(message.contains("rel/out.bin.part"), "{message}");
        assert!(message.contains("connection lost"), "{message}");
        assert!(message.contains("timed out"), "{message}");
    }
}
