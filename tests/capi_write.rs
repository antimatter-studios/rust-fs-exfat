//! The writable mounts of the C ABI: by path and through callbacks.

use crate::write_support;

#[path = "support/image.rs"]
mod image_support;

use fs_core::{BlockDevice, BlockRead, FileDevice};
use fs_exfat::capi::*;
use std::ffi::{c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use write_support::{format, FileVolume, Layout};

/// A copy of a formatted volume, on disk, that the C ABI opens by path.
struct Scratch {
    directory: PathBuf,
    image: PathBuf,
}

impl Scratch {
    fn new(volume: &FileVolume) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tmp")
            .join(format!(
                "capi-write-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&directory).unwrap();
        let image = directory.join("volume.img");
        image_support::sparse_copy(volume.path(), &image);
        Self { directory, image }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).unwrap();
    }
}

fn last_error() -> String {
    let message = fs_exfat_last_error();
    if message.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(message) }
        .to_string_lossy()
        .into_owned()
}

fn volume_flags(handle: *const FsExfat) -> u16 {
    let mut information = std::mem::MaybeUninit::uninit();
    assert_eq!(
        unsafe { fs_exfat_get_volume_info(handle, information.as_mut_ptr()) },
        0
    );
    unsafe { information.assume_init() }.volume_flags
}

#[test]
fn a_path_mount_for_writing_is_dirty_until_a_checked_unmount() {
    let (image, _) = format(&Layout::default());
    let scratch = Scratch::new(&image);
    let path = CString::new(scratch.image.to_str().unwrap()).unwrap();
    unsafe {
        let handle = fs_exfat_mount_rw(path.as_ptr(), 0);
        assert!(!handle.is_null(), "{}", last_error());
        assert_eq!(volume_flags(handle), 2);
        assert_eq!(image_support::Image::open(&scratch.image).byte(106), 2);
        let root = CString::new("/").unwrap();
        let mut metadata = FsExfatStat::default();
        assert_eq!(fs_exfat_stat(handle, root.as_ptr(), &mut metadata), 0);
        assert_eq!(metadata.is_directory, 1);
        assert_eq!(fs_exfat_flush(handle), 0, "{}", last_error());
        assert_eq!(fs_exfat_umount_checked(handle), 0, "{}", last_error());
    }
    image_support::assert_equal(&scratch.image, image.path());
}

#[test]
fn a_read_only_mount_refuses_flush_and_closes_cleanly() {
    let (image, _) = format(&Layout::default());
    let scratch = Scratch::new(&image);
    let path = CString::new(scratch.image.to_str().unwrap()).unwrap();
    unsafe {
        let handle = fs_exfat_mount(path.as_ptr(), 0);
        assert!(!handle.is_null());
        assert_eq!(fs_exfat_flush(handle), -1);
        assert!(last_error().contains("read-only") || last_error().contains("ReadOnly"));
        assert_eq!(fs_exfat_flush(ptr::null()), -1);
        assert_eq!(fs_exfat_umount_checked(handle), 0);
        assert_eq!(fs_exfat_umount_checked(ptr::null_mut()), 0);
    }
}

#[test]
fn a_dirty_volume_and_an_unaligned_offset_are_refused() {
    let (image, _) = format(&Layout::default());
    image.write(106, &[2]);
    let scratch = Scratch::new(&image);
    let path = CString::new(scratch.image.to_str().unwrap()).unwrap();
    unsafe {
        assert!(fs_exfat_mount_rw(path.as_ptr(), 0).is_null());
        assert!(last_error().contains("dirty"), "{}", last_error());
        assert!(fs_exfat_mount_rw(path.as_ptr(), 1).is_null());
        assert!(fs_exfat_mount_rw(ptr::null(), 0).is_null());
    }
    image_support::assert_equal(&scratch.image, image.path());
}

/// The callbacks' disk: a volume on disk, read and written through a device
/// of its own.
struct Source {
    volume: FileVolume,
    device: Arc<FileDevice>,
    writes: AtomicUsize,
    flushes: AtomicUsize,
}

impl Source {
    fn new(volume: FileVolume) -> Self {
        let device = volume.device();
        Self {
            volume,
            device,
            writes: AtomicUsize::new(0),
            flushes: AtomicUsize::new(0),
        }
    }

    fn holds(&self, offset: u64, length: usize) -> bool {
        offset
            .checked_add(length as u64)
            .is_some_and(|end| end <= self.volume.len())
    }
}

/// `prefix` bytes of 0xee and then `image`, as a volume on disk: copied a
/// mebibyte at a time.
fn behind_a_prefix(prefix: usize, image: &FileVolume) -> FileVolume {
    let volume = FileVolume::new("callbacks", prefix as u64 + image.len());
    volume.write(0, &vec![0xee; prefix]);
    let chunk = 1 << 20;
    let mut at = 0u64;
    while at < image.len() {
        let count = (image.len() - at).min(chunk) as usize;
        let bytes = image.read(at, count);
        if bytes.iter().any(|byte| *byte != 0) {
            volume.write(prefix as u64 + at, &bytes);
        }
        at += count as u64;
    }
    volume
}

unsafe extern "C" fn read(
    context: *mut c_void,
    offset: u64,
    output: *mut u8,
    length: usize,
) -> c_int {
    let source = unsafe { &*(context.cast::<Source>()) };
    if !source.holds(offset, length) {
        return 5;
    }
    let output = unsafe { std::slice::from_raw_parts_mut(output, length) };
    if source.device.read_at(offset, output).is_err() {
        return 5;
    }
    0
}

unsafe extern "C" fn write(
    context: *mut c_void,
    offset: u64,
    data: *const u8,
    length: usize,
) -> c_int {
    let source = unsafe { &*(context.cast::<Source>()) };
    if !offset.is_multiple_of(512) || !length.is_multiple_of(512) {
        return 7;
    }
    if !source.holds(offset, length) {
        return 6;
    }
    let data = unsafe { std::slice::from_raw_parts(data, length) };
    if source.device.write_at(offset, data).is_err() {
        return 6;
    }
    source.writes.fetch_add(1, Ordering::SeqCst);
    0
}

unsafe extern "C" fn flush(context: *mut c_void) -> c_int {
    let source = unsafe { &*(context.cast::<Source>()) };
    source.flushes.fetch_add(1, Ordering::SeqCst);
    0
}

unsafe extern "C" fn failing_write(_: *mut c_void, _: u64, _: *const u8, _: usize) -> c_int {
    9
}

#[test]
fn callback_mounts_write_whole_sectors_and_flush_through_the_callbacks() {
    let (image, geometry) = format(&Layout::default());
    let offset = 4096u64;
    let bytes = behind_a_prefix(offset as usize, &image);
    let source = Source::new(bytes.snapshot());
    let config = FsExfatRwCallbacks {
        context: ptr::from_ref(&source).cast_mut().cast(),
        size_bytes: bytes.len(),
        read: Some(read),
        write: Some(write),
        flush: Some(flush),
    };
    unsafe {
        let handle = fs_exfat_mount_rw_with_callbacks(&config, offset);
        assert!(!handle.is_null(), "{}", last_error());
        assert_eq!(source.volume.read(offset + 106, 1)[0], 2);
        assert!(source.flushes.load(Ordering::SeqCst) >= 1);
        assert_eq!(fs_exfat_flush(handle), 0);
        assert_eq!(fs_exfat_umount_checked(handle), 0, "{}", last_error());
    }
    assert!(source.writes.load(Ordering::SeqCst) >= 2);
    assert_eq!(source.volume.differences(&bytes, 512), Vec::<u64>::new());
    let _ = geometry;

    let refusing = FsExfatRwCallbacks {
        write: Some(failing_write),
        ..config
    };
    unsafe {
        assert!(fs_exfat_mount_rw_with_callbacks(&refusing, offset).is_null());
        assert!(last_error().contains("status 9"), "{}", last_error());
        let missing = FsExfatRwCallbacks {
            write: None,
            ..config
        };
        assert!(fs_exfat_mount_rw_with_callbacks(&missing, offset).is_null());
        assert!(fs_exfat_mount_rw_with_callbacks(ptr::null(), 0).is_null());
    }
    assert_eq!(source.volume.differences(&bytes, 512), Vec::<u64>::new());
}

fn read_back(handle: *const FsExfat, path: &str, length: usize) -> Vec<u8> {
    let path = CString::new(path).unwrap();
    let mut output = vec![0xa5; length + 8];
    let count =
        unsafe { fs_exfat_read_file(handle, path.as_ptr(), 0, output.as_mut_ptr(), output.len()) };
    assert_eq!(count, length as i64, "{}", last_error());
    output.truncate(length);
    output
}

#[test]
fn create_mkdir_pwrite_and_write_file_set_errno_and_persist() {
    let (image, _) = format(&Layout::default());
    let scratch = Scratch::new(&image);
    let path = CString::new(scratch.image.to_str().unwrap()).unwrap();
    let directory = CString::new("/Docs").unwrap();
    let file = CString::new("/Docs/report.txt").unwrap();
    let whole = CString::new("/Docs/whole.bin").unwrap();
    let missing = CString::new("/absent/x").unwrap();
    unsafe {
        let handle = fs_exfat_mount_rw(path.as_ptr(), 0);
        assert!(!handle.is_null(), "{}", last_error());
        assert_eq!(
            fs_exfat_mkdir(handle, directory.as_ptr()),
            0,
            "{}",
            last_error()
        );
        assert_eq!(fs_exfat_last_errno(), 0);
        assert_eq!(fs_exfat_mkdir(handle, directory.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 17, "EEXIST");
        assert_eq!(fs_exfat_create(handle, missing.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 2, "ENOENT");
        assert_eq!(fs_exfat_create(handle, file.as_ptr()), 0);
        assert_eq!(
            fs_exfat_pwrite(handle, file.as_ptr(), 3, b"abc".as_ptr(), 3),
            3
        );
        assert_eq!(fs_exfat_pwrite(handle, file.as_ptr(), 0, ptr::null(), 0), 0);
        assert_eq!(
            fs_exfat_pwrite(handle, file.as_ptr(), 0, ptr::null(), 1),
            -1
        );
        assert_eq!(fs_exfat_last_errno(), 22, "EINVAL");
        assert_eq!(
            fs_exfat_pwrite(handle, directory.as_ptr(), 0, b"x".as_ptr(), 1),
            -1
        );
        assert_eq!(fs_exfat_last_errno(), 21, "EISDIR");
        let body = vec![7u8; 70_000];
        assert_eq!(
            fs_exfat_write_file(handle, whole.as_ptr(), body.as_ptr(), body.len()),
            70_000
        );
        assert_eq!(read_back(handle, "/Docs/report.txt", 6), b"\0\0\0abc");
        assert_eq!(read_back(handle, "/docs/WHOLE.bin", 70_000), body);
        assert_eq!(fs_exfat_umount_checked(handle), 0, "{}", last_error());
        let handle = fs_exfat_mount(path.as_ptr(), 0);
        assert_eq!(read_back(handle, "/Docs/whole.bin", 70_000), body);
        assert_eq!(fs_exfat_create(handle, file.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 30, "EROFS");
        fs_exfat_umount(handle);
    }
}

#[test]
fn truncate_unlink_and_rmdir_report_errno() {
    let (image, geometry) = format(&Layout::default());
    let scratch = Scratch::new(&image);
    let path = CString::new(scratch.image.to_str().unwrap()).unwrap();
    let directory = CString::new("/D").unwrap();
    let file = CString::new("/D/f").unwrap();
    unsafe {
        let handle = fs_exfat_mount_rw(path.as_ptr(), 0);
        assert!(!handle.is_null(), "{}", last_error());
        assert_eq!(fs_exfat_mkdir(handle, directory.as_ptr()), 0);
        let body = [4u8; 9000];
        assert_eq!(
            fs_exfat_write_file(handle, file.as_ptr(), body.as_ptr(), body.len()),
            9000
        );
        assert_eq!(
            fs_exfat_truncate(handle, file.as_ptr(), 10),
            0,
            "{}",
            last_error()
        );
        assert_eq!(read_back(handle, "/D/f", 10), [4u8; 10]);
        assert_eq!(fs_exfat_truncate(handle, file.as_ptr(), 20), 0);
        let mut expected = [4u8; 20];
        expected[10..].fill(0);
        assert_eq!(read_back(handle, "/D/f", 20), expected);
        assert_eq!(fs_exfat_truncate(handle, directory.as_ptr(), 0), -1);
        assert_eq!(fs_exfat_last_errno(), 21, "EISDIR");
        assert_eq!(fs_exfat_rmdir(handle, directory.as_ptr()), -1);
        let not_empty = if cfg!(target_os = "linux") { 39 } else { 66 };
        assert_eq!(fs_exfat_last_errno(), not_empty, "ENOTEMPTY");
        assert_eq!(fs_exfat_unlink(handle, directory.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 21, "EISDIR");
        assert_eq!(fs_exfat_rmdir(handle, file.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 20, "ENOTDIR");
        assert_eq!(fs_exfat_unlink(handle, file.as_ptr()), 0);
        assert_eq!(fs_exfat_unlink(handle, file.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 2, "ENOENT");
        assert_eq!(fs_exfat_rmdir(handle, directory.as_ptr()), 0);
        assert_eq!(fs_exfat_umount_checked(handle), 0, "{}", last_error());
    }
    let after = image_support::Image::open(&scratch.image);
    assert!(
        after.read(
            geometry.cluster_offset(geometry.bitmaps[0])
                ..geometry.cluster_offset(geometry.bitmaps[0])
                    + (geometry.cluster_count as usize).div_ceil(8)
        ) == geometry.bitmap_bytes(&image, 0)
            && after.read(
                geometry.fat_offset * geometry.sector
                    ..geometry.fat_offset * geometry.sector
                        + (geometry.cluster_count as usize + 2) * 4
            ) == geometry.fat_bytes(&image, 0),
        "every cluster made was freed"
    );
}

#[test]
fn rename_utimens_attributes_and_label() {
    let (image, _) = format(&Layout::default());
    let scratch = Scratch::new(&image);
    let path = CString::new(scratch.image.to_str().unwrap()).unwrap();
    let from = CString::new("/a.txt").unwrap();
    let to = CString::new("/dir/b.txt").unwrap();
    let directory = CString::new("/dir").unwrap();
    let label = CString::new("C LABEL").unwrap();
    let long_label = CString::new("much too long").unwrap();
    unsafe {
        let handle = fs_exfat_mount_rw(path.as_ptr(), 0);
        assert!(!handle.is_null(), "{}", last_error());
        assert_eq!(fs_exfat_mkdir(handle, directory.as_ptr()), 0);
        assert_eq!(
            fs_exfat_write_file(handle, from.as_ptr(), b"abc".as_ptr(), 3),
            3
        );
        assert_eq!(
            fs_exfat_rename(handle, from.as_ptr(), to.as_ptr()),
            0,
            "{}",
            last_error()
        );
        assert_eq!(fs_exfat_rename(handle, from.as_ptr(), to.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 2, "ENOENT");
        assert_eq!(fs_exfat_rename(handle, to.as_ptr(), directory.as_ptr()), -1);
        assert_eq!(fs_exfat_last_errno(), 21, "EISDIR");
        assert_eq!(read_back(handle, "/dir/b.txt", 3), b"abc");
        let modified = FsExfatTimestamp {
            unix_milliseconds: 1_700_000_000_120,
            utc_offset_minutes: 60,
            offset_known: 1,
            ..FsExfatTimestamp::default()
        };
        let created = FsExfatTimestamp {
            unix_milliseconds: 1_600_000_000_000,
            ..FsExfatTimestamp::default()
        };
        assert_eq!(
            fs_exfat_utimens(handle, to.as_ptr(), &created, &modified, ptr::null()),
            0,
            "{}",
            last_error()
        );
        let mut metadata = FsExfatStat::default();
        assert_eq!(fs_exfat_stat(handle, to.as_ptr(), &mut metadata), 0);
        assert_eq!(metadata.modified.unix_milliseconds, 1_700_000_000_120);
        assert_eq!(metadata.modified.utc_offset_minutes, 60);
        assert_eq!(metadata.created.unix_milliseconds, 1_600_000_000_000);
        assert_eq!(metadata.created.utc_offset_minutes, 0);
        assert_eq!(fs_exfat_set_attributes(handle, to.as_ptr(), 0x03), 0);
        assert_eq!(fs_exfat_stat(handle, to.as_ptr(), &mut metadata), 0);
        assert_eq!(metadata.attributes, 0x03);
        assert_eq!(fs_exfat_set_attributes(handle, to.as_ptr(), 0x10), -1);
        assert_eq!(fs_exfat_last_errno(), 22, "EINVAL");
        assert_eq!(fs_exfat_set_volume_label(handle, label.as_ptr()), 0);
        assert_eq!(fs_exfat_set_volume_label(handle, long_label.as_ptr()), -1);
        let mut information = std::mem::MaybeUninit::uninit();
        assert_eq!(
            fs_exfat_get_volume_info(handle, information.as_mut_ptr()),
            0
        );
        let information: FsExfatVolumeInfo = information.assume_init();
        assert_eq!(
            CStr::from_ptr(information.label.as_ptr()).to_str().unwrap(),
            "C LABEL"
        );
        assert_eq!(fs_exfat_umount_checked(handle), 0, "{}", last_error());
    }
}
