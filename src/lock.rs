use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

pub const LOCK_FILE: &str = "trawoti.lock";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    AlreadyRunning,
    Io(String),
}

/// Holds an OS-level exclusive non-blocking lock on `trawoti.lock` for the lifetime
/// of the running process. The kernel automatically releases the lock on exit or crash.
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(path: &Path) -> Result<Self, LockError> {
        if let Ok(meta) = std::fs::metadata(path)
            && meta.is_dir()
        {
            return Err(LockError::Io(format!(
                "Cannot open lock file '{}': path is a directory",
                path.display()
            )));
        }

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if !parent.is_dir() {
            return Err(LockError::Io(format!(
                "Cannot open lock file '{}': parent directory does not exist",
                path.display()
            )));
        }

        acquire_platform_lock(path)
    }
}

#[cfg(unix)]
fn is_unsupported_fs_lock_err(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::Unsupported {
        return true;
    }
    matches!(
        err.raw_os_error(),
        Some(22 | 37 | 38 | 45 | 95) // EINVAL, ENOLCK, ENOSYS, ENOTSUP (macOS), EOPNOTSUPP (Linux)
    )
}

#[cfg(unix)]
fn fallback_temp_lock_path(target: &Path) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;

    let abs = std::fs::canonicalize(target)
        .or_else(|_| std::path::absolute(target))
        .unwrap_or_else(|_| target.to_path_buf());

    // Deterministic 64-bit FNV-1a hash of the target lock path
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in abs.as_os_str().as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }

    std::env::temp_dir().join(format!("trawoti-instance-{hash:016x}.lock"))
}

#[cfg(unix)]
fn acquire_temp_fallback_lock(original_target: &Path) -> Result<InstanceLock, LockError> {
    let tmp_lock = fallback_temp_lock_path(original_target);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&tmp_lock)
        .map_err(|e| {
            LockError::Io(format!(
                "Cannot open fallback lock file '{}': {e}",
                tmp_lock.display()
            ))
        })?;

    try_lock_exclusive(&file, &tmp_lock)?;
    Ok(InstanceLock { _file: file })
}

#[cfg(unix)]
fn acquire_platform_lock(path: &Path) -> Result<InstanceLock, LockError> {
    let open_res = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .or_else(|e| {
            // FUSE mounts such as gvfsd-smb may reject simultaneous O_RDWR
            if is_unsupported_fs_lock_err(&e) {
                OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(path)
            } else {
                Err(e)
            }
        });

    let file = match open_res {
        Ok(f) => f,
        Err(e) if is_unsupported_fs_lock_err(&e) => return acquire_temp_fallback_lock(path),
        Err(e) => {
            return Err(LockError::Io(format!(
                "Cannot open lock file '{}': {e}",
                path.display()
            )));
        }
    };

    match try_lock_exclusive(&file, path) {
        Ok(()) => Ok(InstanceLock { _file: file }),
        Err(LockError::AlreadyRunning) => Err(LockError::AlreadyRunning),
        Err(LockError::Io(_)) => acquire_temp_fallback_lock(path),
    }
}

#[cfg(not(unix))]
fn acquire_platform_lock(path: &Path) -> Result<InstanceLock, LockError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .map_err(|e| LockError::Io(format!("Cannot open lock file '{}': {e}", path.display())))?;

    try_lock_exclusive(&file, path)?;
    Ok(InstanceLock { _file: file })
}

#[cfg(unix)]
fn try_lock_exclusive(file: &File, path: &Path) -> Result<(), LockError> {
    use std::os::unix::io::AsRawFd;

    const LOCK_EX: std::ffi::c_int = 2;
    const LOCK_NB: std::ffi::c_int = 4;

    unsafe extern "C" {
        fn flock(fd: std::ffi::c_int, operation: std::ffi::c_int) -> std::ffi::c_int;
    }

    let rc = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if rc == 0 {
        return Ok(());
    }

    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock {
        Err(LockError::AlreadyRunning)
    } else {
        Err(LockError::Io(format!(
            "Cannot lock '{}': {err}",
            path.display()
        )))
    }
}

#[cfg(windows)]
fn try_lock_exclusive(file: &File, path: &Path) -> Result<(), LockError> {
    use std::os::windows::io::AsRawHandle;

    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    const ERROR_LOCK_VIOLATION: i32 = 33;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: *mut std::ffi::c_void,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LockFileEx(
            h_file: *mut std::ffi::c_void,
            dw_flags: u32,
            dw_reserved: u32,
            n_number_of_bytes_to_lock_low: u32,
            n_number_of_bytes_to_lock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
    }

    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };

    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if ok != 0 {
        return Ok(());
    }

    let err = io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_LOCK_VIOLATION) {
        Err(LockError::AlreadyRunning)
    } else {
        Err(LockError::Io(format!(
            "Cannot lock '{}': {err}",
            path.display()
        )))
    }
}

#[cfg(not(any(unix, windows)))]
fn try_lock_exclusive(_file: &File, _path: &Path) -> Result<(), LockError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn second_acquire_fails_until_first_is_dropped() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "trawoti_lock_test_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let lock_path = dir.join(LOCK_FILE);

        let first = InstanceLock::acquire(&lock_path).unwrap();
        assert_eq!(
            InstanceLock::acquire(&lock_path).err(),
            Some(LockError::AlreadyRunning)
        );

        drop(first);
        let third = InstanceLock::acquire(&lock_path);
        assert!(third.is_ok());

        drop(third);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn independent_lock_files_do_not_block_each_other() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "trawoti_lock_indep_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();

        let lock_a = dir.join("a.lock");
        let lock_b = dir.join("b.lock");

        let guard_a = InstanceLock::acquire(&lock_a).unwrap();
        let guard_b = InstanceLock::acquire(&lock_b).unwrap();
        assert_eq!(
            InstanceLock::acquire(&lock_a).err(),
            Some(LockError::AlreadyRunning)
        );
        assert_eq!(
            InstanceLock::acquire(&lock_b).err(),
            Some(LockError::AlreadyRunning)
        );

        drop(guard_a);
        drop(guard_b);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn acquiring_lock_on_directory_or_missing_parent_returns_io_error() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "trawoti_lock_ioerr_{}_{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();

        // `dir` itself is a directory, not a file
        assert!(matches!(
            InstanceLock::acquire(&dir),
            Err(LockError::Io(_))
        ));

        // Non-existent parent directory
        let missing = dir.join("no_such_subdir").join(LOCK_FILE);
        assert!(matches!(
            InstanceLock::acquire(&missing),
            Err(LockError::Io(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn fallback_temp_lock_enforces_singleton_for_same_samba_target() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let fake_smb_a = Path::new("/mnt/samba_share_test").join(format!("proj_a_{nanos}.lock"));
        let fake_smb_b = Path::new("/mnt/samba_share_test").join(format!("proj_b_{nanos}.lock"));

        let tmp_path_a = fallback_temp_lock_path(&fake_smb_a);
        let tmp_path_b = fallback_temp_lock_path(&fake_smb_b);

        let guard_a = acquire_temp_fallback_lock(&fake_smb_a).unwrap();
        assert_eq!(
            acquire_temp_fallback_lock(&fake_smb_a).err(),
            Some(LockError::AlreadyRunning)
        );
        let guard_b = acquire_temp_fallback_lock(&fake_smb_b).unwrap();

        drop(guard_a);
        drop(guard_b);
        let _ = fs::remove_file(&tmp_path_a);
        let _ = fs::remove_file(&tmp_path_b);
    }
}
