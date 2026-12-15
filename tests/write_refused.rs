//! A change that is refused leaves the volume as it was. Each test compares
//! the whole image before and after, so contents, names, bitmap, FAT, entry
//! sets and checksums are all covered.

use crate::write_support;

use fs_core::test_support::ImageFork;
use fs_core::BlockDevice;
use fs_exfat::volume::{ReadLimits, Volume};
use fs_exfat::write::{NewEntry, SetTimes, WriteVolume};
use fs_exfat::{check, mkfs, Error, Result};
use write_support::{format, Disk, FileVolume, Geometry, Layout};

type Writer = WriteVolume<Disk>;
type ForkWriter = WriteVolume<Disk<ImageFork>>;
type Change = fn(&mut ForkWriter) -> Result<()>;

const FILE_KEPT: [u8; 9000] = [7; 9000];

/// 512-byte clusters, 2 MiB.
const SMALL: Layout = Layout {
    sector_shift: 9,
    cluster_shift: 0,
    bytes: 2 << 20,
    fats: 1,
};

/// The clean image `build` leaves behind, on disk.
fn image(layout: &Layout, build: impl FnOnce(&mut Writer)) -> (FileVolume, Geometry) {
    let (device, geometry) = format(layout);
    let mut volume = WriteVolume::mount(device.clone()).unwrap();
    build(&mut volume);
    volume.unmount().unwrap();
    (device.into_volume(), geometry)
}

#[track_caller]
fn same(before: &FileVolume, after: &Disk<impl BlockDevice>, what: &str) {
    if let Some(at) = after.first_difference(before) {
        panic!("{what}: the image changed, first at byte {at:#x}");
    }
}

/// `change` is refused, the mount closes clean and no byte has changed.
#[track_caller]
fn refused(
    image: &FileVolume,
    what: &str,
    change: impl FnOnce(&mut ForkWriter) -> Result<()>,
) -> Error {
    let device = Disk::fork(image);
    let mut volume = WriteVolume::mount(device.clone()).unwrap();
    let error = change(&mut volume).expect_err(what);
    let closed = volume.unmount();
    same(image, &device, what);
    closed.expect(what);
    error
}

#[track_caller]
fn no_space(image: &FileVolume, what: &str, change: impl FnOnce(&mut ForkWriter) -> Result<()>) {
    let error = refused(image, what, change);
    assert!(matches!(error, Error::NoSpace), "{what}: {error:?}");
}

/// Takes every free cluster but `left`, as a file that ends up contiguous or
/// a FAT chain, whichever the free space allows.
fn fill(volume: &mut Writer, left: u64) {
    volume.create("/filler").unwrap();
    let cluster = volume.reader().boot().cluster_size();
    let room = volume.free_clusters() - left;
    volume.truncate("/filler", room * cluster).unwrap();
    assert_eq!(volume.free_clusters(), left);
}

/// Adds files with one-entry names to `directory` until `free` slots are left
/// in its last cluster.
fn crowd(volume: &mut Writer, directory: &str, used: usize, slots: usize, free: usize) {
    for index in 0..(slots - used - free) / 3 {
        volume.create(&format!("{directory}/f{index}")).unwrap();
    }
}

/// `/kept` (contiguous or a FAT chain), `/dir/file`, `/empty`, and no room.
fn furnished(layout: &Layout, chained: bool, left: u64) -> (FileVolume, Geometry) {
    image(layout, |volume| {
        volume.mkdir("/dir").unwrap();
        volume.create("/dir/file").unwrap();
        volume.mkdir("/empty").unwrap();
        volume.write_file("/kept", &FILE_KEPT[..4096]).unwrap();
        if chained {
            volume.write_file("/between", &[1; 4096]).unwrap();
        }
        volume.pwrite("/kept", 4096, &FILE_KEPT[4096..]).unwrap();
        fill(volume, left);
        let stream = volume.reader().lookup("/kept").unwrap();
        assert_eq!(stream.entry().unwrap().stream().no_fat_chain(), !chained);
    })
}

#[test]
fn refusals_known_at_once_change_nothing() {
    let long = "n".repeat(256);
    for (chained, layout) in [(false, Layout::default()), (true, SMALL)] {
        let (image, _) = furnished(&layout, chained, 0);
        let changes: [(&str, Change); 14] = [
            ("create an existing name", |v| v.create("/KEPT")),
            ("mkdir an existing name", |v| v.mkdir("/kept")),
            ("bad name", |v| v.write_file("/a:b", b"x")),
            ("no parent", |v| v.write_file("/none/x", b"x")),
            ("write to a directory", |v| v.write_file("/dir", b"x")),
            ("overflow", |v| v.pwrite("/kept", u64::MAX, b"xx")),
            ("a file as a directory", |v| v.rmdir("/kept")),
            ("not empty", |v| v.rmdir("/dir")),
            ("a directory as a file", |v| v.unlink("/dir")),
            ("rename over a directory", |v| v.rename("/kept", "/dir")),
            ("rename over not empty", |v| v.rename("/empty", "/dir")),
            ("rename below itself", |v| v.rename("/dir", "/dir/in")),
            ("attributes", |v| v.set_attributes("/kept", 0x10)),
            ("label", |v| v.set_label("a label too long")),
        ];
        for (what, change) in changes {
            refused(&image, what, change);
        }
        refused(&image, "long name", |v| v.rename("/kept", &long));
        refused(&image, "new attributes", |v| {
            v.mkdir_with(
                "/new",
                NewEntry {
                    attributes: 0x40,
                    times: None,
                },
            )
        });
        refused(&image, "times", |v| {
            let mut time = fs_exfat::timestamp::Timestamp::now()?;
            time.month = 13;
            v.set_times(
                "/kept",
                SetTimes {
                    created: Some(fs_exfat::timestamp::Timestamp::now()?),
                    modified: Some(time),
                    accessed: None,
                },
            )
        });
        for (what, change) in [
            ("mkdir", (|v| v.mkdir("/new")) as Change),
            ("append", |v| v.pwrite("/kept", 9000, &[1; 9000])),
            ("write past the end", |v| v.pwrite("/kept", 1 << 40, b"x")),
            ("truncate up", |v| v.truncate("/kept", 1 << 20)),
            ("truncate far up", |v| v.truncate("/kept", u64::MAX)),
            ("replace", |v| v.write_file("/kept", &[1; 1 << 20])),
        ] {
            no_space(&image, what, change);
        }
    }
}

#[test]
fn a_new_file_there_is_no_room_for_is_not_created() {
    for (left, chained) in [(0, true), (1, false), (3, true)] {
        let (image, _) = furnished(&Layout::default(), chained, left);
        let data = vec![9; left as usize * 4096 + 1];
        no_space(&image, "new file", |v| v.write_file("/new", &data));
        no_space(&image, "in a directory", |v| v.write_file("/dir/n", &data));
    }
    // The data alone fits; the cluster the directory needs does not.
    let (full, _) = image(&Layout::default(), |volume| {
        crowd(volume, "", 3 + 3, 128, 2);
        fill(volume, 2);
    });
    no_space(&full, "directory must grow", |v| {
        v.write_file("/new", &[9; 8192])
    });
}

#[test]
fn a_directory_whose_parent_cannot_grow_is_not_made() {
    for chained in [false, true] {
        let (image, _) = image(&Layout::default(), |volume| {
            volume.mkdir("/sub").unwrap();
            if chained {
                volume.write_file("/wall", &[1; 4096]).unwrap();
                crowd(volume, "/sub", 0, 256, 1);
            } else {
                crowd(volume, "/sub", 0, 128, 2);
            }
            fill(volume, 1);
            let sub = volume.reader().lookup("/sub").unwrap();
            assert_eq!(sub.entry().unwrap().stream().no_fat_chain(), !chained);
        });
        no_space(&image, "mkdir", |v| v.mkdir("/sub/new"));
    }
}

#[test]
fn a_set_that_needs_two_more_clusters_takes_neither_when_one_is_left() {
    let long = format!("/{}", "n".repeat(255));
    let (image, _) = image(&SMALL, |volume| {
        volume.create("/kept").unwrap();
        crowd(volume, "", 3 + 3 + 3, 16, 1);
        fill(volume, 1);
    });
    no_space(&image, "create", |v| v.create(&long));
    no_space(&image, "rename", |v| v.rename("/kept", &long));
}

#[test]
fn the_root_directory_grows_no_longer_than_the_mount_can_read() {
    let limits = ReadLimits {
        max_metadata_bytes: 8192,
        ..ReadLimits::default()
    };
    let (device, _) = format(&Layout::default());
    let mut volume = WriteVolume::mount_with_limits(device.clone(), limits).unwrap();
    let error = (0..200)
        .find_map(|index| volume.create(&format!("/f{index}")).err())
        .expect("the root directory has a limit");
    assert!(matches!(error, Error::NoSpace), "{error:?}");
    volume.set_label("STILL").unwrap();
    volume.unmount().unwrap();
    Volume::open_with_limits(device, limits).unwrap();
}

// Damaged volumes.

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

fn seal(raw: &mut [u8]) {
    let mut sum = 0u16;
    for (index, byte) in raw.iter().enumerate() {
        if index != 2 && index != 3 {
            sum = sum.rotate_right(1).wrapping_add(u16::from(*byte));
        }
    }
    raw[2..4].copy_from_slice(&sum.to_le_bytes());
}

/// The root directory's clusters, read through the FAT, and the offset of the
/// first. The root holds three system entries before any test file, so a set
/// this many files deep crosses the first cluster and the search cannot stop
/// there. The bytes are the run from the first cluster, and the FAT is asserted
/// to keep that run contiguous rather than the search reading it clusterwise.
fn root_directory(image: &FileVolume, geometry: &Geometry) -> (usize, Vec<u8>) {
    let mut at = geometry.root;
    let mut directory = Vec::new();
    loop {
        directory
            .extend_from_slice(&image.read(geometry.cluster_offset(at) as u64, geometry.cluster));
        let next = geometry.fat(image, 0, at);
        if next >= 0xFFFF_FFF8 {
            break;
        }
        assert_eq!(next, at + 1, "the root directory is not one contiguous run");
        at = next;
    }
    (geometry.cluster_offset(geometry.root), directory)
}

/// Where the set named `name` (15 units or fewer) lies, and its bytes, in the
/// root directory.
fn set_of(image: &FileVolume, geometry: &Geometry, name: &str) -> (usize, Vec<u8>) {
    let (root, directory) = root_directory(image, geometry);
    let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for at in (0..directory.len()).step_by(32) {
        if directory[at] == 0x85
            && directory.len() > at + 35
            && usize::from(directory[at + 35]) * 2 == units.len()
            && directory.get(at + 66..at + 66 + units.len()) == Some(&units[..])
        {
            let length = (1 + usize::from(directory[at + 1])) * 32;
            return (root + at, directory[at..at + length].to_vec());
        }
    }
    panic!("no {name}");
}

fn first_cluster(image: &FileVolume, geometry: &Geometry, name: &str) -> u32 {
    let (_, raw) = set_of(image, geometry, name);
    u32::from_le_bytes(raw[52..56].try_into().unwrap())
}

/// Points `name`'s stream at `clusters` clusters from `first`.
fn point(
    image: &mut FileVolume,
    geometry: &Geometry,
    name: &str,
    first: u32,
    clusters: usize,
    contiguous: bool,
) {
    let (at, mut raw) = set_of(image, geometry, name);
    raw[33] = if contiguous { 3 } else { 1 };
    let length = (clusters * geometry.cluster) as u64;
    put64(&mut raw, 40, length);
    put32(&mut raw, 52, first);
    put64(&mut raw, 56, length);
    seal(&mut raw);
    image.write(at as u64, &raw);
}

fn set_fat(image: &mut FileVolume, geometry: &Geometry, cluster: u32, value: u32) {
    let mut raw = [0; 4];
    put32(&mut raw, 0, value);
    for copy in 0..usize::from(geometry.fats) {
        let fat = (geometry.fat_offset + copy * geometry.fat_length) * geometry.sector;
        image.write((fat + cluster as usize * 4) as u64, &raw);
    }
}

fn mark(image: &mut FileVolume, geometry: &Geometry, cluster: u32, allocated: bool) {
    let index = cluster as usize - 2;
    for bitmap in &geometry.bitmaps {
        let at = geometry.cluster_offset(*bitmap) + index / 8;
        let byte = image.read(at as u64, 1)[0];
        let byte = byte & !(1 << (index % 8)) | u8::from(allocated) << (index % 8);
        image.write(at as u64, &[byte]);
    }
}

/// `raw` with `count` Vendor Extension entries after its name.
fn with_vendor_entries(raw: &[u8], count: usize) -> Vec<u8> {
    let mut raw = raw.to_vec();
    raw[1] += count as u8;
    for _ in 0..count {
        let mut entry = [0x11; 32];
        entry[..2].copy_from_slice(&[0xe0, 0]);
        raw.extend_from_slice(&entry);
    }
    seal(&mut raw);
    raw
}

/// The set of a file called `name`, as this layout's volume holds it.
fn plain_set(name: &str) -> Vec<u8> {
    let (image, geometry) = image(&Layout::default(), |v| {
        v.create(&format!("/{name}")).unwrap();
    });
    set_of(&image, &geometry, name).1
}

#[test]
fn a_rename_that_cannot_fit_keeps_the_file_it_would_replace() {
    let (image, geometry) = image(&Layout::default(), |volume| {
        // Two name entries, so that its slots hold the set made below.
        volume.create("/sixteen-units-nm").unwrap();
        volume.write_file("/dst", &FILE_KEPT).unwrap();
        crowd(volume, "", 3 + 4 + 3 + 3, 128, 1);
        fill(volume, 0);
    });
    let at = geometry.cluster_offset(geometry.root) + 3 * 32;
    let occupier = image.read(at as u64, 2);
    assert_eq!((occupier[0], occupier[1]), (0x85, 3));
    let raw = with_vendor_entries(&plain_set("src"), 1);
    image.write(at as u64, &raw);
    no_space(&image, "rename over", |v| v.rename("/src", "/dst"));
}

#[test]
fn a_rename_past_the_most_secondary_entries_a_set_holds_is_refused() {
    let layout = Layout {
        cluster_shift: 5,
        ..Layout::default()
    };
    let (image, geometry) = image(&layout, |volume| volume.create("/src").unwrap());
    let (at, raw) = set_of(&image, &geometry, "src");
    let raw = with_vendor_entries(&raw, 253);
    image.write(at as u64, &raw);
    refused(&image, "rename", |v| v.rename("/src", "/sixteen-units-nm"));
}

/// Every change to the clusters of `/b`, each refused.
fn every_change_to_b_is_refused(image: &FileVolume, what: &str) {
    let changes: [(&str, Change); 6] = [
        ("overwrite", |v| v.pwrite("/b", 0, &[1; 4096])),
        ("replace", |v| v.write_file("/b", b"new")),
        ("truncate", |v| v.truncate("/b", 1)),
        ("append", |v| v.pwrite("/b", 1 << 18, b"x")),
        ("unlink", |v| v.unlink("/b")),
        ("rename over", |v| v.rename("/other", "/b")),
    ];
    for (change, body) in changes {
        refused(image, &format!("{what}: {change}"), body);
    }
}

#[test]
fn a_stream_over_system_clusters_is_never_written_or_freed() {
    for fats in [1, 2] {
        let layout = Layout {
            fats,
            ..Layout::default()
        };
        let (image, geometry) = image(&layout, |volume| {
            volume.create("/b").unwrap();
            volume.create("/other").unwrap();
        });
        let mut system = vec![geometry.upcase, geometry.root];
        system.extend(&geometry.bitmaps);
        for cluster in system {
            for contiguous in [true, false] {
                let mut image = image.snapshot();
                point(&mut image, &geometry, "b", cluster, 1, contiguous);
                let what = format!("{fats} FATs, cluster {cluster}, contiguous {contiguous}");
                every_change_to_b_is_refused(&image, &what);
            }
        }
    }
}

#[test]
fn a_second_bitmap_shorter_than_the_heap_is_refused_at_mount() {
    let layout = Layout {
        fats: 2,
        bytes: 4 << 20,
        ..SMALL
    };
    let (disk, geometry) = format(&layout);
    let mut image = disk.snapshot();
    let bitmap = geometry.bitmaps[1];
    set_fat(&mut image, &geometry, bitmap, 0xffff_ffff);
    let device = Disk::new(image.snapshot());
    let mounted = WriteVolume::mount(device.clone()).map(drop);
    assert!(mounted.is_err(), "the second bitmap is too short");
    same(&image, &device, "mount");
}

#[test]
fn entries_left_after_the_end_of_a_directory_do_not_come_back() {
    let ghost = plain_set("ghost");
    let (clean, geometry) = image(&Layout::default(), |volume| {
        volume.create("/kept").unwrap();
    });
    let root = geometry.cluster_offset(geometry.root);
    let end = root + (3 + 3) * 32;
    // The slots fill exactly, or a later run of free slots is past the end.
    for gap in [2, 3] {
        let image = clean.snapshot();
        for at in (end + gap * 32..root + geometry.cluster).step_by(96) {
            let room = (root + geometry.cluster - at).min(96);
            image.write(at as u64, &ghost[..room]);
        }
        refused(&image, "create", |v| v.create("/new"));
        refused(&image, "mkdir", |v| v.mkdir("/new"));
        refused(&image, "write", |v| v.write_file("/new", b"x"));
        refused(&image, "rename", |v| {
            v.rename("/kept", "/a-name-of-more-than-15-units")
        });
    }
    // A slot freed before the end is still good.
    let image = clean.snapshot();
    image.write((end + 96) as u64, &ghost);
    let device = Disk::new(image);
    let mut volume = WriteVolume::mount(device).unwrap();
    volume.unlink("/kept").unwrap();
    volume.create("/new").unwrap();
    volume.unmount().unwrap();
}

#[test]
fn a_file_whose_clusters_are_marked_free_is_not_written_over() {
    for chained in [false, true] {
        let (mut image, geometry) = image(&SMALL, |volume| {
            volume.mkdir("/dir").unwrap();
            volume.write_file("/dir/a", &[7; 1024]).unwrap();
            if chained {
                volume.create("/wall").unwrap();
                volume.write_file("/wall", &[1; 512]).unwrap();
            }
            volume.pwrite("/dir/a", 1024, &[7; 1024]).unwrap();
        });
        let file = Volume::open(image.read_only()).unwrap();
        let a = file.lookup("/dir/a").unwrap().entry().unwrap().clone();
        assert_eq!(a.stream().no_fat_chain(), !chained);
        let first = a.stream().first_cluster();
        let clusters = if chained {
            file.cluster_chain(first).unwrap()
        } else {
            (first..first + 4).collect()
        };
        for cluster in &clusters {
            mark(&mut image, &geometry, *cluster, false);
        }
        let device = Disk::new(image.snapshot());
        let mut volume = WriteVolume::mount(device.clone()).unwrap();
        let room = volume.free_clusters() as usize;
        assert!(matches!(
            volume.write_file("/new", &vec![9; room * 512]),
            Err(Error::NoSpace)
        ));
        volume
            .write_file("/new", &vec![9; (room - 4) * 512])
            .unwrap();
        volume.unmount().unwrap();
        let after = device.snapshot();
        for cluster in clusters {
            let at = geometry.cluster_offset(cluster);
            assert_eq!(
                after.read(at as u64, 512),
                [7; 512],
                "cluster {cluster} of /dir/a"
            );
        }
    }
}

#[test]
fn a_cross_linked_stream_is_never_written_or_freed() {
    let (clean, geometry) = image(&Layout::default(), |volume| {
        volume.mkdir("/a").unwrap();
        volume.write_file("/b", &[1; 8192]).unwrap();
        volume.write_file("/other", &[2; 8192]).unwrap();
        volume.create("/fine").unwrap();
        volume.write_file("/fine", &[3; 4096]).unwrap();
    });
    let (a, b, other) = (
        first_cluster(&clean, &geometry, "a"),
        first_cluster(&clean, &geometry, "b"),
        first_cluster(&clean, &geometry, "other"),
    );
    // With a directory, as a contiguous stream.
    let mut first = clean.snapshot();
    point(&mut first, &geometry, "b", a, 1, true);
    // With a file, as a FAT chain that runs into it.
    let mut second = clean.snapshot();
    point(&mut second, &geometry, "b", b, 2, false);
    set_fat(&mut second, &geometry, b, other + 1);
    set_fat(&mut second, &geometry, other + 1, 0xffff_ffff);
    for image in [first, second] {
        let checked = check::check(&Volume::open(image.read_only()).unwrap());
        assert!(checked.is_err(), "the volume is cross-linked");
        let changes: [(&str, Change); 5] = [
            ("overwrite", |v| v.pwrite("/b", 0, &[1; 4096])),
            ("replace", |v| v.write_file("/b", b"new")),
            ("truncate", |v| v.truncate("/b", 1)),
            ("unlink", |v| v.unlink("/b")),
            ("rename over", |v| v.rename("/fine", "/b")),
        ];
        for (what, change) in changes {
            refused(&image, what, change);
        }
        // What shares nothing still takes changes.
        let mut volume = WriteVolume::mount(Disk::new(image.snapshot())).unwrap();
        volume.write_file("/fine", b"new").unwrap();
        volume.unlink("/fine").unwrap();
        volume.unmount().unwrap();
    }
}

#[test]
fn a_format_the_device_s_blocks_cannot_take_leaves_the_old_volume() {
    let (image, _) = furnished(&Layout::default(), false, 10);
    let device = Disk::new(image.snapshot()).with_block(4096);
    let options = mkfs::FormatOptions {
        bytes_per_sector: Some(512),
        ..Default::default()
    };
    assert!(mkfs::format(&device, &options).is_err());
    same(&image, &device, "format");
    let options = mkfs::FormatOptions {
        size_bytes: Some(image.len() * 2),
        ..Default::default()
    };
    let device = Disk::new(image.snapshot());
    assert!(mkfs::format(&device, &options).is_err());
    same(&image, &device, "format past the end");
    WriteVolume::mount(device).unwrap().unmount().unwrap();
}

#[test]
fn too_many_overlapping_claims_refuse_further_changes() {
    let (mut bytes, geometry) = image(&SMALL, |volume| {
        for index in 0..5 {
            volume.create(&format!("/overlap{index}")).unwrap();
        }
    });
    let count = geometry.cluster_count as usize / 2;
    for index in 0..5 {
        point(
            &mut bytes,
            &geometry,
            &format!("overlap{index}"),
            geometry.cluster_count / 4,
            count,
            true,
        );
    }
    let device = Disk::new(bytes.snapshot());
    let mut volume = WriteVolume::mount(device.clone()).unwrap();
    for path in ["/new", "/another"] {
        assert!(matches!(
            volume.create(path),
            Err(Error::Unsupported(
                "write allocation scan exceeded its work limit"
            ))
        ));
    }
    volume.unmount().unwrap();
    same(&bytes, &device, "claim scan refusal");
}

#[test]
fn a_claim_scan_reuses_fat_windows_across_fragmented_files() {
    let layout = Layout {
        bytes: 32 << 20,
        ..SMALL
    };
    let (mut bytes, geometry) = image(&layout, |volume| {
        for index in 0..4 {
            volume.create(&format!("/fragment{index}")).unwrap();
        }
    });
    for index in 0..4 {
        let start = 100 + index;
        let end = start + (1 << 15);
        point(
            &mut bytes,
            &geometry,
            &format!("fragment{index}"),
            start,
            2,
            false,
        );
        set_fat(&mut bytes, &geometry, start, end);
        set_fat(&mut bytes, &geometry, end, u32::MAX);
        mark(&mut bytes, &geometry, start, true);
        mark(&mut bytes, &geometry, end, true);
    }
    let device = Disk::new(bytes);
    let mut volume = WriteVolume::mount(device.clone()).unwrap();
    let before = device.read_count().1;
    volume.check_room("/new", None, 0).unwrap();
    let read = device.read_count().1 - before;
    // Four 64 KiB windows plus directory and bitmap sectors.
    assert!(read < 320 * 1024, "claim scan read {read} bytes");
}

#[test]
fn a_failed_flush_of_root_growth_keeps_the_replaced_name() {
    use fs_core::BlockRead;

    struct FlushFails {
        disk: Disk,
        root_fat: usize,
    }

    impl BlockRead for FlushFails {
        fn size_bytes(&self) -> u64 {
            self.disk.size_bytes()
        }

        fn read_at(&self, offset: u64, output: &mut [u8]) -> fs_core::Result<()> {
            self.disk.read_at(offset, output)
        }
    }

    impl BlockDevice for FlushFails {
        fn is_writable(&self) -> bool {
            true
        }

        fn write_at(&self, offset: u64, data: &[u8]) -> fs_core::Result<()> {
            self.disk.write_at(offset, data)
        }

        fn flush(&self) -> fs_core::Result<()> {
            // Mounting is allowed. Refuse the flush once the root has
            // grown and its first FAT entry points to another cluster.
            let entry = self.disk.read(self.root_fat as u64, 4);
            if u32::from_le_bytes(entry.try_into().unwrap()) < 0xffff_fff8 {
                return Err(fs_core::Error::Custom(
                    "injected growth flush failure".into(),
                ));
            }
            Ok(())
        }
    }

    let (bytes, geometry) = image(&SMALL, |volume| {
        volume.write_file("/dst", b"destination").unwrap();
        volume.create("/fill0").unwrap();
        volume.create("/fill1").unwrap();
        volume.write_file("/src", b"source").unwrap();
    });
    let (at, raw) = set_of(&bytes, &geometry, "src");
    let raw = with_vendor_entries(&raw, 1);
    bytes.write(at as u64, &raw);
    let (target, original) = set_of(&bytes, &geometry, "dst");
    let disk = Disk::new(bytes);
    let root_fat = geometry.fat_offset * geometry.sector + 4 * geometry.root as usize;
    let mut volume = WriteVolume::mount(FlushFails {
        disk: disk.clone(),
        root_fat,
    })
    .unwrap();
    assert!(matches!(
        volume.rename("/src", "/dst"),
        Err(Error::Device(_))
    ));
    assert_eq!(disk.read(target as u64, original.len()), original);
}
