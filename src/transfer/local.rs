//! Native desktop filesystem. WSL never translates or opens a local path.
use super::{Entry, Info, Kind};
#[cfg(windows)]
use anyhow::Context;
use anyhow::{Result, ensure};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::time::UNIX_EPOCH;

pub fn metadata(m: &fs::Metadata) -> Info {
    #[cfg(windows)]
    let link = {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT != 0
    };
    #[cfg(not(windows))]
    let link = m.is_symlink();
    let kind = if link {
        Kind::Link
    } else if m.is_dir() {
        Kind::Folder
    } else if m.is_file() {
        Kind::File
    } else {
        Kind::Other
    };
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        m.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    Info {
        kind,
        size: Some(m.len()),
        modified: m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()),
        executable,
    }
}

pub fn stat(path: &str) -> Result<Option<Info>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(metadata(&m))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn entries(path: &str, mut visit: impl FnMut(Entry) -> Result<()>) -> Result<()> {
    for item in fs::read_dir(path)? {
        let item = item?;
        let name =
            item.file_name().into_string().map_err(|_| anyhow::anyhow!("A local file name cannot be displayed as UTF-8."))?;
        let info = match item.metadata() {
            Ok(m) => metadata(&m),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => Info { kind: Kind::Other, size: None, modified: None, executable: false },
        };
        visit(Entry { name, info })?;
    }
    Ok(())
}

pub fn open(path: &str, expected: &Info) -> Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.read(true).open(path)?;
    ensure!(
        expected.kind == Kind::File && metadata(&file.metadata()?) == *expected,
        "Local file changed. Refresh and try again."
    );
    Ok(file)
}

pub fn create(path: &str, executable: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if executable { 0o700 } else { 0o600 });
    }
    #[cfg(not(unix))]
    let _ = executable;
    Ok(options.create_new(true).write(true).open(path)?)
}

#[cfg(windows)]
fn local_drive(root: &str) -> bool {
    let path: Vec<_> = root.encode_utf16().chain([0]).collect();
    // SAFETY: path is a NUL-terminated UTF-16 drive root for this synchronous call.
    let ty = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(path.as_ptr()) };
    matches!(ty, 2 | 3 | 5 | 6) // removable, fixed, CD-ROM, RAM disk
}

pub fn drives() -> Vec<String> {
    #[cfg(windows)]
    return ('A'..='Z').map(|c| format!("{c}:\\")).filter(|d| local_drive(d)).collect();
    #[cfg(not(windows))]
    vec!["/".to_string()]
}

pub fn check_drive(path: &str) -> Result<()> {
    #[cfg(windows)]
    ensure!(
        local_drive(path.get(..3).context("Invalid drive root")?),
        "Choose a local drive. Mapped network drives are unavailable."
    );
    #[cfg(not(windows))]
    let _ = path;
    Ok(())
}

pub fn rename(old: &str, new: &str, replace: bool) -> Result<()> {
    if replace {
        return Ok(fs::rename(old, new)?);
    }
    // Rust's ordinary rename may replace a file created after the existence check.
    #[cfg(windows)]
    {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
        let (old, new) = (wide(old), wide(new));
        // SAFETY: both inputs were validated and remain NUL-terminated during the call.
        if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileExW(old.as_ptr(), new.as_ptr(), 0) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    #[cfg(unix)]
    {
        let old = std::ffi::CString::new(old)?;
        let new = std::ffi::CString::new(new)?;
        // SAFETY: both paths are valid C strings, the operation is synchronous.
        #[cfg(target_os = "macos")]
        let rc = unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(target_os = "linux")]
        let rc =
            unsafe { libc::renameat2(libc::AT_FDCWD, old.as_ptr(), libc::AT_FDCWD, new.as_ptr(), libc::RENAME_NOREPLACE) };
        if rc != 0 {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}
