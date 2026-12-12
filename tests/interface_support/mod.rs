#![allow(dead_code)]

pub use crate::support as base;

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub use base::FileVolume;
use base::Patch;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use std::path::PathBuf;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use std::sync::atomic::{AtomicU64, Ordering};

/// The sample volume the interface tests read, on disk.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn image() -> FileVolume {
    let mut volume = FileVolume::new("interface", base::VOLUME_BYTES);
    build_image(&mut volume);
    volume
}

/// The sample volume's structures, written to `data`: a blank volume of
/// `base::VOLUME_BYTES` on disk, or, where there are no files (the browser
/// build), a buffer of that length.
pub fn build_image<T: Patch + ?Sized>(data: &mut T) {
    base::build_metadata(data);
    build(data);
}

/// The sample volume, built in `volume`: the metadata volume's structures
/// and three entry sets, a file's 1.5 KiB of data and a directory.
fn build<T: Patch + ?Sized>(volume: &mut T) {
    let mut file = base::file_set("Example.txt", 0x20, 5, 1030, true);
    base::put64(&mut file, 40, 513);
    base::seal_set(&mut file);
    let empty = base::file_set("Empty.bin", 0x20, 0, 0, false);
    let directory = base::file_set("Sub", 0x10, 8, 512, true);
    let root = 32 * 512 + 96;
    for (index, entry) in [file, empty, directory].iter().enumerate() {
        volume.set(root + index * 96, entry);
    }
    base::put8(volume, 33 * 512, 0xff);
    let data: Vec<u8> = (0..3 * 512).map(|index| (index % 251) as u8).collect();
    volume.set(35 * 512, &data);
    let child = base::file_set("Child.bin", 0x20, 9, 7, true);
    volume.set(38 * 512, &child);
    volume.set(39 * 512, b"nested\n");
}

pub fn expected() -> Vec<u8> {
    (0..1030)
        .map(|index| if index < 513 { (index % 251) as u8 } else { 0 })
        .collect()
}

/// A directory of the test's own under the repository's `tmp/`, holding the
/// sample volume, built there, as `image`.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub struct Temp {
    pub directory: PathBuf,
    pub image: PathBuf,
    volume: FileVolume,
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tmp");
        std::fs::create_dir_all(&root).unwrap();
        let directory = root.join(format!(
            "interface-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        let mut volume = FileVolume::in_dir(&directory, "generated", base::VOLUME_BYTES);
        build_image(&mut volume);
        let image = volume.path().to_path_buf();
        Self {
            directory,
            image,
            volume,
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.directory).unwrap();
    }
}
