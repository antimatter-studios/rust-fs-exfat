#![allow(dead_code)]

//! Synthetic volumes for the reader tests, built on disk.
//!
//! A volume is a sparse file (`fs_core::test_support::FileVolume`), never a
//! buffer: disk images belong on disk, and a test holds only the structure it
//! is working on. [`Patch`] is what may be patched: an entry set, a sector or
//! a region in memory, or a volume on disk. The `put` and `seal` helpers take
//! either, so a test edits a volume the same way it edits a structure.

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use fs_core::test_support::{self, ImageDevice, ImageFork};
use fs_core::{BlockDevice, BlockRead};
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use std::path::{Path, PathBuf};

/// A volume on disk a test reads and patches a structure at a time.
///
/// `fs_core::test_support::FileVolume` owns the image and hands out a leased
/// `ImageDevice`; it deliberately has no `read`/`write` of its own, because
/// patching bytes is a test's business rather than a driver's. This type is
/// that business: it keeps the image alive and opens one device per access, so
/// every `put`, `seal` and `fill` helper works the same way as it does over a
/// buffer.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[derive(Clone)]
pub struct FileVolume(test_support::FileVolume);

/// The directory the volumes live under. The released API insists the root is
/// a disk-backed filesystem, so it is the platform's temporary directory
/// rather than a directory inside a tmpfs.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn scratch_root() -> PathBuf {
    let root = std::env::temp_dir().join("rust-fs-exfat-test-images");
    std::fs::create_dir_all(&root).expect("create the test image directory");
    root
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
impl FileVolume {
    /// A new image of `len` bytes, reading as zeros. `tag` names the volume
    /// in a failure message.
    pub fn new(tag: &str, len: u64) -> Self {
        Self::in_dir(&scratch_root(), tag, len)
    }

    pub fn in_dir(root: &Path, tag: &str, len: u64) -> Self {
        Self(
            test_support::FileVolume::new_sparse(root, len)
                .unwrap_or_else(|error| panic!("{tag}: cannot create the image: {error}")),
        )
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    pub fn len(&self) -> u64 {
        self.read_only().size_bytes()
    }

    /// A volume always has its layout's length, so this is never true.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A read-only device over the image.
    pub fn read_only(&self) -> ImageDevice {
        self.0.open_read().expect("open the image for reading")
    }

    /// A writable device over the image.
    pub fn device(&self) -> ImageDevice {
        self.0.open_device().expect("open the image for writing")
    }

    pub fn durable_device(&self) -> ImageDevice {
        self.0
            .open_durable_device()
            .expect("open the image for durable writes")
    }

    /// The `length` bytes at `offset`.
    pub fn read(&self, offset: u64, length: usize) -> Vec<u8> {
        let mut bytes = vec![0; length];
        self.read_only()
            .read_at(offset, &mut bytes)
            .unwrap_or_else(|error| panic!("read {length} bytes at {offset}: {error}"));
        bytes
    }

    /// Replace the bytes at `offset` with `bytes`.
    pub fn write(&self, offset: u64, bytes: &[u8]) {
        self.device()
            .write_at(offset, bytes)
            .unwrap_or_else(|error| panic!("write {} bytes at {offset}: {error}", bytes.len()));
    }

    /// The volume as it is now, copied on disk.
    pub fn snapshot(&self) -> Self {
        Self(
            test_support::FileVolume::snapshot_from(&scratch_root(), self.path())
                .expect("snapshot the image"),
        )
    }

    /// An independent writable case over this image while it is frozen.
    pub fn fork(&self) -> ImageFork {
        self.0.fork().expect("fork the image")
    }

    /// The offsets of the `unit`-byte regions that differ, an empty list when
    /// the two volumes hold the same bytes.
    pub fn differences(&self, other: &Self, unit: usize) -> Vec<u64> {
        let (left, right) = (self.read_only(), other.read_only());
        let (left_len, right_len) = (left.size_bytes(), right.size_bytes());
        let size = left_len.min(right_len);
        let (mut a, mut b) = (vec![0; unit], vec![0; unit]);
        let mut at = 0;
        let mut differing = Vec::new();
        while at < size {
            let length = (size - at).min(unit as u64) as usize;
            left.read_at(at, &mut a[..length]).expect("read the image");
            right.read_at(at, &mut b[..length]).expect("read the image");
            if a[..length] != b[..length] {
                differing.push(at);
            }
            at += length as u64;
        }
        if left_len != right_len {
            differing.push(size);
        }
        differing
    }

    /// The first byte that differs from another image or device.
    pub fn first_difference(&self, other: &dyn BlockRead) -> Option<u64> {
        test_support::first_difference(&self.read_only(), other).expect("compare the images")
    }
}

/// The largest transfer a test compares at a time: the chunk the released
/// helpers read, and a mebibyte stays under it.
pub const CHUNK: usize = 64 * 1024;

/// The two volume sizes [`volume`] builds.
pub const VOLUME_BYTES: u64 = 2 * 1024 * 1024;

/// Bytes a test may read and patch in place: a buffer in memory, or a volume
/// on disk read and written a structure at a time.
pub trait Patch {
    /// The `length` bytes at `offset`.
    fn get(&self, offset: usize, length: usize) -> Vec<u8>;
    /// Replace the bytes at `offset` with `bytes`.
    fn set(&mut self, offset: usize, bytes: &[u8]);
}

impl Patch for [u8] {
    fn get(&self, offset: usize, length: usize) -> Vec<u8> {
        self[offset..offset + length].to_vec()
    }

    fn set(&mut self, offset: usize, bytes: &[u8]) {
        self[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
}

impl Patch for Vec<u8> {
    fn get(&self, offset: usize, length: usize) -> Vec<u8> {
        self[offset..offset + length].to_vec()
    }

    fn set(&mut self, offset: usize, bytes: &[u8]) {
        self[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
}

impl<const N: usize> Patch for [u8; N] {
    fn get(&self, offset: usize, length: usize) -> Vec<u8> {
        self[offset..offset + length].to_vec()
    }

    fn set(&mut self, offset: usize, bytes: &[u8]) {
        self[offset..offset + bytes.len()].copy_from_slice(bytes);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
impl Patch for FileVolume {
    fn get(&self, offset: usize, length: usize) -> Vec<u8> {
        self.read(offset as u64, length)
    }

    fn set(&mut self, offset: usize, bytes: &[u8]) {
        self.write(offset as u64, bytes);
    }
}

/// The byte at `offset`.
pub fn byte<T: Patch + ?Sized>(data: &T, offset: usize) -> u8 {
    data.get(offset, 1)[0]
}

/// Set the byte at `offset`.
pub fn put8<T: Patch + ?Sized>(data: &mut T, offset: usize, value: u8) {
    data.set(offset, &[value]);
}

/// Change the byte at `offset` with `change`.
pub fn edit8<T: Patch + ?Sized>(data: &mut T, offset: usize, change: impl FnOnce(u8) -> u8) {
    let value = change(byte(data, offset));
    data.set(offset, &[value]);
}

/// Fill `length` bytes from `offset` with `value`.
pub fn fill<T: Patch + ?Sized>(data: &mut T, offset: usize, length: usize, value: u8) {
    data.set(offset, &vec![value; length]);
}

pub fn get16<T: Patch + ?Sized>(data: &T, offset: usize) -> u16 {
    u16::from_le_bytes(data.get(offset, 2).try_into().unwrap())
}

pub fn get32<T: Patch + ?Sized>(data: &T, offset: usize) -> u32 {
    u32::from_le_bytes(data.get(offset, 4).try_into().unwrap())
}

pub fn get64<T: Patch + ?Sized>(data: &T, offset: usize) -> u64 {
    u64::from_le_bytes(data.get(offset, 8).try_into().unwrap())
}

pub fn put16<T: Patch + ?Sized>(data: &mut T, offset: usize, value: u16) {
    data.set(offset, &value.to_le_bytes());
}

pub fn put32<T: Patch + ?Sized>(data: &mut T, offset: usize, value: u32) {
    data.set(offset, &value.to_le_bytes());
}

pub fn put64<T: Patch + ?Sized>(data: &mut T, offset: usize, value: u64) {
    data.set(offset, &value.to_le_bytes());
}

/// Recompute the main boot region's checksum sector over its first eleven
/// sectors.
pub fn seal_boot<T: Patch + ?Sized>(data: &mut T, sector: usize) {
    let region = data.get(0, sector * 11);
    let mut checksum = 0u32;
    for (index, byte) in region.iter().enumerate() {
        if ![106, 107, 112].contains(&index) {
            checksum = checksum.rotate_right(1).wrapping_add(u32::from(*byte));
        }
    }
    let words: Vec<u8> = (0..sector / 4)
        .flat_map(|_| checksum.to_le_bytes())
        .collect();
    data.set(sector * 11, &words);
}

/// A new volume on disk of `length` bytes reading as zeros.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn blank(tag: &str, length: u64) -> FileVolume {
    FileVolume::new(tag, length)
}

/// A volume on disk holding `bytes`: a small synthetic structure a test
/// built in memory and hands to a reader. Only the chunks that are not zero
/// are written, so the file stays sparse.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn on_disk(tag: &str, bytes: &[u8]) -> FileVolume {
    let volume = FileVolume::new(tag, bytes.len() as u64);
    for (index, chunk) in bytes.chunks(4096).enumerate() {
        if chunk.iter().any(|byte| *byte != 0) {
            volume.write((index * 4096) as u64, chunk);
        }
    }
    volume
}

/// The 2 MiB volume with `1 << shift`-byte sectors that the boot tests
/// damage: both boot regions and nothing else. Only the two boot regions are
/// built in memory, then written to the volume's file.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn volume(shift: u8) -> FileVolume {
    let mut volume = FileVolume::new("volume", VOLUME_BYTES);
    build_volume(&mut volume, shift);
    volume
}

/// [`volume`]'s boot regions, written to `volume`: a blank volume of
/// [`VOLUME_BYTES`] on disk, or, where there are no files (the browser
/// build), a buffer of that length.
pub fn build_volume<T: Patch + ?Sized>(volume: &mut T, shift: u8) {
    let sector = 1usize << shift;
    let mut data = vec![0; sector * 12];
    data[..3].copy_from_slice(&[0xeb, 0x76, 0x90]);
    data[3..11].copy_from_slice(b"EXFAT   ");
    put64(&mut data, 72, VOLUME_BYTES / sector as u64);
    put32(&mut data, 80, 24);
    put32(&mut data, 84, 8);
    put32(&mut data, 88, 32);
    put32(&mut data, 92, 100);
    put32(&mut data, 96, 2);
    put16(&mut data, 104, 0x100);
    data[108] = shift;
    data[109] = 0;
    data[110] = 1;
    put16(&mut data, 510, 0xaa55);
    for index in 1..=8 {
        put32(&mut data, (index + 1) * sector - 4, 0xaa55_0000);
    }
    seal_boot(&mut data, sector);
    volume.set(0, &data);
    volume.set(sector * 12, &data);
}

pub fn upcase_bytes() -> Vec<u8> {
    let mut words = vec![0xffff, 97];
    words.extend(65..=90);
    words.extend([0xffff, 65413]);
    words.into_iter().flat_map(u16::to_le_bytes).collect()
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn metadata_volume() -> FileVolume {
    let mut volume = FileVolume::new("metadata", VOLUME_BYTES);
    build_metadata(&mut volume);
    volume
}

/// [`metadata_volume`]'s structures, written to `data`, as
/// [`build_volume`] writes.
pub fn build_metadata<T: Patch + ?Sized>(data: &mut T) {
    build_volume(data, 9);
    for (cluster, value) in [
        (0, 0xffff_fff8),
        (1, 0xffff_ffff),
        (2, 0xffff_ffff),
        (3, 0xffff_ffff),
        (4, 0xffff_ffff),
    ] {
        put32(data, 24 * 512 + cluster * 4, value);
    }
    // The root directory's first cluster, built in memory and written whole.
    let mut root = vec![0u8; 512];
    root[0] = 0x81;
    put32(&mut root, 20, 3);
    put64(&mut root, 24, 13);
    let upcase = upcase_bytes();
    root[32] = 0x82;
    put32(&mut root, 36, fs_exfat::metadata::checksum32(&upcase));
    put32(&mut root, 52, 4);
    put64(&mut root, 56, upcase.len() as u64);
    root[64] = 0x83;
    root[65] = 6;
    for (index, unit) in "M1TEST".encode_utf16().enumerate() {
        put16(&mut root, 66 + index * 2, unit);
    }
    data.set(32 * 512, &root);
    put8(data, 33 * 512, 7);
    data.set(34 * 512, &upcase);
}

pub fn file_set(name: &str, attributes: u16, first: u32, length: u64, contiguous: bool) -> Vec<u8> {
    let name: Vec<_> = name.encode_utf16().collect();
    let count = name.len().div_ceil(15);
    let mut set = vec![0; (count + 2) * 32];
    set[0] = 0x85;
    set[1] = (count + 1) as u8;
    put16(&mut set, 4, attributes);
    for offset in [8, 12, 16] {
        put32(&mut set, offset, (46 << 25) | (11 << 21) | (4 << 16));
    }
    set[22..25].fill(0x80);
    set[32] = 0xc0;
    set[33] = if contiguous { 3 } else { 1 };
    set[35] = name.len() as u8;
    let upcase = upcase_bytes();
    let table =
        fs_exfat::metadata::UpcaseTable::parse(&upcase, fs_exfat::metadata::checksum32(&upcase))
            .unwrap();
    put16(&mut set, 36, table.name_hash(&name));
    put64(&mut set, 40, length);
    put32(&mut set, 52, first);
    put64(&mut set, 56, length);
    for (index, chunk) in name.chunks(15).enumerate() {
        set[(index + 2) * 32] = 0xc1;
        for (position, unit) in chunk.iter().enumerate() {
            put16(&mut set, (index + 2) * 32 + 2 + position * 2, *unit);
        }
    }
    seal_set(&mut set);
    set
}

pub fn seal_set(set: &mut [u8]) {
    let checksum = fs_exfat::metadata::set_checksum(set);
    put16(set, 2, checksum);
}
