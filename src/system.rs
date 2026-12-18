//! The operating system's calls that have no safe form, for `write_claim`.

#![allow(unsafe_code)]

/// A loop device's own answer: backing device, inode, device number, offset and
/// size limit, then the rest of struct loop_info64 (`LOOP_GET_STATUS64`).
#[cfg(target_os = "linux")]
pub(crate) fn loop_info(node: &std::fs::File) -> std::io::Result<[u64; 29]> {
    use std::os::fd::AsRawFd;
    use std::os::raw::{c_int, c_ulong};
    extern "C" {
        fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    }
    const LOOP_GET_STATUS64: c_ulong = 0x4c05;
    let mut info = [0u64; 29];
    // SAFETY: the request fills one loop_info64, 232 bytes, which `info` has
    // room for.
    if unsafe { ioctl(node.as_raw_fd(), LOOP_GET_STATUS64 as _, info.as_mut_ptr()) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(info)
}

/// Each mount's source and where it is.
#[cfg(target_os = "macos")]
pub(crate) fn mounts() -> std::io::Result<Vec<(String, String)>> {
    use std::ffi::{CStr, OsStr};
    use std::os::unix::ffi::OsStrExt;
    let text = |field: &[libc::c_char]| {
        // SAFETY: the kernel terminates both names within their arrays.
        let name = unsafe { CStr::from_ptr(field.as_ptr()) };
        OsStr::from_bytes(name.to_bytes())
            .to_string_lossy()
            .into_owned()
    };
    // SAFETY: a null buffer asks only for the count.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // Some room for a mount made in between.
    let room = usize::try_from(count).unwrap_or(0) + 16;
    let mut list: Vec<libc::statfs> = Vec::with_capacity(room);
    let bytes = room * std::mem::size_of::<libc::statfs>();
    // SAFETY: the buffer holds `bytes`, and the kernel fills as many whole
    // entries as it returns.
    unsafe {
        let got = libc::getfsstat(list.as_mut_ptr(), bytes as libc::c_int, libc::MNT_NOWAIT);
        if got < 0 {
            return Err(std::io::Error::last_os_error());
        }
        list.set_len(usize::try_from(got).unwrap_or(0).min(room));
    }
    Ok(list
        .iter()
        .map(|m| (text(&m.f_mntfromname), text(&m.f_mntonname)))
        .collect())
}

/// An exclusive lock on `file`, failing at once if another holder has it.
///
/// Windows file locks are MANDATORY for byte I/O, through every handle,
/// this process's own included. `File::try_lock` locks the whole file, so
/// the device handle then failed every read with "another process has locked
/// a portion of the file" (os error 33), and `fsck.xfs -y` could repair
/// nothing on Windows (found on its first Windows run, 2026-11-30). So the
/// lock covers only the last representable byte,
/// outside any image data, as rust-fs-core's transfer lock does
/// (`src/cli/transfer_lock.rs`): the device handle reads and writes
/// freely, a repair and an import or export still exclude each other, and
/// a whole-file lock taken by another program overlaps that byte too.
/// Closing the handle releases it.
#[cfg(windows)]
pub(crate) fn lock_last_byte(
    file: &std::fs::File,
) -> std::result::Result<(), std::fs::TryLockError> {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        event: *mut c_void,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LockFileEx(
            file: *mut c_void,
            flags: u32,
            reserved: u32,
            bytes_low: u32,
            bytes_high: u32,
            overlapped: *mut Overlapped,
        ) -> i32;
    }
    const LOCKFILE_FAIL_IMMEDIATELY: u32 = 1;
    const LOCKFILE_EXCLUSIVE_LOCK: u32 = 2;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: u32::MAX - 1,
        offset_high: u32::MAX,
        event: std::ptr::null_mut(),
    };
    // SAFETY: the live File supplies a valid synchronous handle, the
    // C-layout OVERLAPPED is initialised and outlives this synchronous
    // call, and one byte is locked without reading or writing any data.
    let locked = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_FAIL_IMMEDIATELY | LOCKFILE_EXCLUSIVE_LOCK,
            0,
            1,
            0,
            &mut overlapped,
        )
    };
    if locked != 0 {
        return Ok(());
    }
    let err = std::io::Error::last_os_error();
    if err.raw_os_error() == Some(ERROR_LOCK_VIOLATION) {
        Err(std::fs::TryLockError::WouldBlock)
    } else {
        Err(std::fs::TryLockError::Error(err))
    }
}
