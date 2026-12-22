use fs2::FileExt;
use std::{
    fs::{File, OpenOptions},
    path::Path,
};

/// Prevent two app instances from creating/replacing one secure identity or
/// mutating the same profile concurrently. The OS releases this lock on crash.
/// Never unlink the file: that would permit separate locks on different inodes.
pub(crate) struct ProfileLock {
    _file: File,
}

fn is_lock_contention(error: &std::io::Error) -> bool {
    if error.kind() == std::io::ErrorKind::WouldBlock {
        return true;
    }
    #[cfg(windows)]
    {
        // ERROR_SHARING_VIOLATION (32) and ERROR_LOCK_VIOLATION (33) are
        // returned by LockFileEx when another instance holds the profile lock.
        if matches!(error.raw_os_error(), Some(32 | 33)) {
            return true;
        }
    }
    false
}

impl ProfileLock {
    pub(crate) fn acquire(directory: &Path) -> Result<Self, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("profile.lock"))
            .map_err(|_| "Could not open the clipboard profile lock".to_string())?;
        match file.try_lock_exclusive() {
            Ok(()) => Ok(Self { _file: file }),
            Err(error) if is_lock_contention(&error) => Err("This clipboard profile is already open. Close the other instance or use a different data folder.".into()),
            Err(_) => Err("This filesystem cannot safely lock the clipboard profile".into()),
        }
    }
}

impl Drop for ProfileLock {
    fn drop(&mut self) {
        // Closing the file isn't enough while a copy of it is open, as in a program that is just being started.
        let _ = FileExt::unlock(&self._file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_open_is_rejected_and_drop_releases_lock() {
        let directory = tempfile::tempdir().unwrap();
        let first = ProfileLock::acquire(directory.path()).unwrap();
        let error = ProfileLock::acquire(directory.path()).err().unwrap();
        assert!(
            error.contains("already open"),
            "expected 'already open' error, got: {error}"
        );
        drop(first);
        assert!(ProfileLock::acquire(directory.path()).is_ok());
    }

    /// A program being started holds copies of this process's files until it runs its own code. The lock must not
    /// live on in such a copy, or reopening the profile says it is already open.
    #[test]
    fn drop_releases_the_lock_even_while_a_copy_of_the_file_is_open() {
        let directory = tempfile::tempdir().unwrap();
        let first = ProfileLock::acquire(directory.path()).unwrap();
        let _copy = first._file.try_clone().unwrap();
        drop(first);
        assert!(ProfileLock::acquire(directory.path()).is_ok());
    }

    #[test]
    fn independent_profiles_do_not_share_a_lock() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let _a = ProfileLock::acquire(a.path()).unwrap();
        let _b = ProfileLock::acquire(b.path()).unwrap();
    }
}
