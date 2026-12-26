//! Minimal filesystem-backed SFTP subsystem used by the in-process test server.
//!
//! Remote paths are resolved inside a local root directory (the server's SFTP
//! root); `..` never escapes the root. It implements the subset the SFTP client
//! needs: realpath, stat/lstat/fstat, open/close/read/write, opendir/readdir,
//! remove, mkdir, rmdir and rename.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use russh_sftp::protocol::{
    Attrs, Data, File as SftpFile, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle,
    Status, StatusCode, Version,
};
use russh_sftp::server::Handler as SftpHandler;

enum SftpOpen {
    File { path: PathBuf, file: File },
    Dir { entries: Vec<String>, sent: bool },
}

pub(crate) struct TestSftpHandler {
    root: PathBuf,
    strict_v3_rename: bool,
    next_handle: u64,
    handles: HashMap<Vec<u8>, SftpOpen>,
}

impl TestSftpHandler {
    pub(crate) fn new(root: PathBuf, strict_v3_rename: bool) -> Self {
        Self {
            root,
            strict_v3_rename,
            next_handle: 0,
            handles: HashMap::new(),
        }
    }

    fn alloc_handle(&mut self, state: SftpOpen) -> SftpHandle {
        self.next_handle += 1;
        let handle = format!("h{}", self.next_handle);
        self.handles.insert(handle.as_bytes().to_vec(), state);
        SftpHandle::from(handle)
    }

    fn resolve(&self, remote: &str) -> PathBuf {
        resolve_remote(&self.root, remote)
    }
}

fn ok_status(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

fn io_status(error: std::io::Error) -> StatusCode {
    match error.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

/// Maps a remote absolute or relative path to a local path under `root`.
fn resolve_remote(root: &Path, remote: &str) -> PathBuf {
    let mut full = root.to_path_buf();
    for component in remote.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if full != root {
                    full.pop();
                }
            }
            other => full.push(other),
        }
    }
    full
}

/// Normalizes a remote path into an absolute virtual path rooted at `/`.
fn normalize_virtual(remote: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for component in remote.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    format!("/{}", parts.join("/"))
}

fn attributes_from(metadata: &std::fs::Metadata) -> FileAttributes {
    let mtime = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as u32);
    let mut attrs = FileAttributes {
        size: Some(metadata.len()),
        permissions: Some(if metadata.is_dir() { 0o755 } else { 0o644 }),
        mtime,
        atime: mtime,
        ..FileAttributes::default()
    };
    let file_type = metadata.file_type();
    if file_type.is_dir() {
        attrs.set_dir(true);
    } else if file_type.is_symlink() {
        attrs.set_symlink(true);
    } else if file_type.is_file() {
        attrs.set_regular(true);
    }
    attrs
}

impl SftpHandler for TestSftpHandler {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, StatusCode> {
        Ok(Version::new())
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        Ok(Name {
            id,
            files: vec![SftpFile::dummy(normalize_virtual(&path))],
        })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        let full = self.resolve(&path);
        let metadata = std::fs::metadata(&full).map_err(io_status)?;
        Ok(Attrs {
            id,
            attrs: attributes_from(&metadata),
        })
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        let full = self.resolve(&path);
        let metadata = std::fs::symlink_metadata(&full).map_err(io_status)?;
        Ok(Attrs {
            id,
            attrs: attributes_from(&metadata),
        })
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, StatusCode> {
        let full = self.resolve(&path);
        let metadata = std::fs::metadata(&full).map_err(io_status)?;
        if !metadata.is_dir() {
            return Err(StatusCode::Failure);
        }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&full).map_err(io_status)? {
            let entry = entry.map_err(io_status)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            // Encode the parent directory alongside the name so `readdir` can
            // read attributes without keeping another map entry.
            entries.push(format!("{}\u{0}{name}", full.display()));
        }
        entries.sort();
        let handle = self.alloc_handle(SftpOpen::Dir {
            entries,
            sent: false,
        });
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, StatusCode> {
        let Some(state) = self.handles.get_mut(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        let SftpOpen::Dir { entries, sent } = state else {
            return Err(StatusCode::Failure);
        };
        if *sent {
            return Err(StatusCode::Eof);
        }
        *sent = true;
        let files = entries
            .iter()
            .filter_map(|entry| {
                // `entry` is encoded as "<dir>\0<name>" so attributes can be read.
                let (dir, name) = entry.split_once('\u{0}')?;
                let metadata = std::fs::symlink_metadata(Path::new(dir).join(name)).ok()?;
                Some(SftpFile::new(name.to_owned(), attributes_from(&metadata)))
            })
            .collect();
        Ok(Name { id, files })
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let full = self.resolve(&filename);
        let mut options = OpenOptions::new();
        options.read(pflags.contains(OpenFlags::READ));
        options.write(pflags.contains(OpenFlags::WRITE));
        if pflags.contains(OpenFlags::APPEND) {
            options.append(true);
        }
        if pflags.contains(OpenFlags::CREATE) {
            if pflags.contains(OpenFlags::EXCLUDE) {
                options.create_new(true);
            } else {
                options.create(true);
            }
        }
        if pflags.contains(OpenFlags::TRUNCATE) {
            options.truncate(true);
        }
        let file = options.open(&full).map_err(io_status)?;
        let handle = self.alloc_handle(SftpOpen::File { path: full, file });
        Ok(Handle { id, handle })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, StatusCode> {
        if self.handles.remove(handle.as_bytes()).is_some() {
            Ok(ok_status(id))
        } else {
            Ok(Status {
                id,
                status_code: StatusCode::Failure,
                error_message: "unknown handle".into(),
                language_tag: "en-US".into(),
            })
        }
    }

    async fn read(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let Some(SftpOpen::File { file, .. }) = self.handles.get_mut(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_status)?;
        let mut buffer = vec![0u8; len as usize];
        let read = file.read(&mut buffer).map_err(io_status)?;
        if read == 0 {
            return Err(StatusCode::Eof);
        }
        buffer.truncate(read);
        Ok(Data { id, data: buffer })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: SftpHandle,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        let Some(SftpOpen::File { file, .. }) = self.handles.get_mut(handle.as_bytes()) else {
            return Err(StatusCode::Failure);
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_status)?;
        file.write_all(&data).map_err(io_status)?;
        Ok(ok_status(id))
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, StatusCode> {
        let path = match self.handles.get(handle.as_bytes()) {
            Some(SftpOpen::File { path, .. }) => path.clone(),
            _ => return Err(StatusCode::Failure),
        };
        let metadata = std::fs::metadata(&path).map_err(io_status)?;
        Ok(Attrs {
            id,
            attrs: attributes_from(&metadata),
        })
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, StatusCode> {
        std::fs::remove_file(self.resolve(&filename)).map_err(io_status)?;
        Ok(ok_status(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        std::fs::create_dir(self.resolve(&path)).map_err(io_status)?;
        Ok(ok_status(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        std::fs::remove_dir(self.resolve(&path)).map_err(io_status)?;
        Ok(ok_status(id))
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, StatusCode> {
        let from = self.resolve(&oldpath);
        let to = self.resolve(&newpath);
        if self.strict_v3_rename && to.exists() {
            return Err(StatusCode::Failure);
        }
        std::fs::rename(from, to).map_err(io_status)?;
        Ok(ok_status(id))
    }

    async fn setstat(
        &mut self,
        id: u32,
        _path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        Ok(ok_status(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        _handle: SftpHandle,
        _attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        Ok(ok_status(id))
    }

    async fn extended(
        &mut self,
        _id: u32,
        _request: String,
        _data: Vec<u8>,
    ) -> Result<Packet, StatusCode> {
        Err(StatusCode::OpUnsupported)
    }
}
