use super::{Path, RepoPath, ReviewSourceError, fs};
#[cfg(unix)]
use super::{PathBuf, io};

#[cfg(unix)]
pub struct ConfinedRoot(pub fs::File);

#[cfg(unix)]
impl ConfinedRoot {
    pub fn open(root: &Path) -> Result<Self, ReviewSourceError> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        let expected = fs::metadata(root)?;
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(root)?;
        let opened = file.metadata()?;
        if !opened.is_dir() || opened.dev() != expected.dev() || opened.ino() != expected.ino() {
            return Err(ReviewSourceError::Escape(root.to_path_buf()));
        }
        Ok(Self(file))
    }

    pub fn open_regular(&self, path: &RepoPath) -> Result<fs::File, ReviewSourceError> {
        use std::ffi::CString;
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

        let mut parent: Option<OwnedFd> = None;
        let mut segments = path.as_str().split('/').peekable();
        while let Some(segment) = segments.next() {
            let name = CString::new(segment)
                .map_err(|_| ReviewSourceError::InvalidPath(path.as_str().to_owned()))?;
            let directory = parent
                .as_ref()
                .map_or_else(|| self.0.as_raw_fd(), std::os::fd::AsRawFd::as_raw_fd);
            let final_component = segments.peek().is_none();
            let flags = if final_component {
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK
            } else {
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_DIRECTORY
            };
            // SAFETY: `directory` is a live owned directory descriptor, `name`
            // is NUL-terminated, and the returned descriptor is immediately
            // transferred into `OwnedFd` for exactly-once close.
            let descriptor = unsafe { libc::openat(directory, name.as_ptr(), flags) };
            if descriptor == -1 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() == Some(libc::ELOOP) {
                    return Err(ReviewSourceError::SymlinkRejected(PathBuf::from(
                        path.as_str(),
                    )));
                }
                return Err(error.into());
            }
            // SAFETY: `openat` returned a new owned descriptor above.
            let opened = unsafe { OwnedFd::from_raw_fd(descriptor) };
            if final_component {
                let file = fs::File::from(opened);
                if !file.metadata()?.is_file() {
                    return Err(ReviewSourceError::InvalidMetadata("untracked regular file"));
                }
                return Ok(file);
            }
            parent = Some(opened);
        }
        Err(ReviewSourceError::InvalidPath(path.as_str().to_owned()))
    }
}

#[cfg(not(unix))]
pub struct ConfinedRoot;

#[cfg(not(unix))]
impl ConfinedRoot {
    pub const fn open(_root: &Path) -> Result<Self, ReviewSourceError> {
        Err(ReviewSourceError::UnsupportedPlatform(
            "confined process-tree source loading",
        ))
    }

    #[allow(clippy::unused_self)] // Kept for consistency with unix version
    pub const fn open_regular(&self, _path: &RepoPath) -> Result<fs::File, ReviewSourceError> {
        Err(ReviewSourceError::UnsupportedPlatform(
            "confined process-tree source loading",
        ))
    }
}
