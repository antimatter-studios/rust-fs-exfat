#[path = "check/deviations.rs"]
mod deviations;
use crate::interface_support;
#[path = "check/scale.rs"]
mod scale;
#[path = "check/uninterpreted.rs"]
mod uninterpreted;
use interface_support::base as support;
use support::{edit8, FileVolume, Patch};

use fs_exfat::check::check;
use fs_exfat::interface;
use fs_exfat::volume::{ReadLimits, Volume};

/// `volume` copied on disk after `gap` zero bytes, a mebibyte at a time;
/// chunks of zeros are left unwritten.
fn after_gap(volume: &FileVolume, gap: u64) -> FileVolume {
    let whole = support::blank("partitioned", gap + volume.len());
    let chunk = fs_core::test_support::CHUNK as u64;
    let mut offset = 0;
    while offset < volume.len() {
        let count = chunk.min(volume.len() - offset);
        let bytes = volume.read(offset, count as usize);
        if bytes.iter().any(|byte| *byte != 0) {
            whole.write(gap + offset, &bytes);
        }
        offset += count;
    }
    whole
}

#[test]
fn complete_tree_allocation_audit_accepts_only_block_read() {
    let image = interface_support::image();
    let volume = Volume::open(image.read_only()).unwrap();
    let report = check(&volume).unwrap();
    assert!(report.healthy());
    assert_eq!((report.files, report.directories), (3, 2));
    assert_eq!(
        (report.allocated_clusters, report.referenced_clusters),
        (8, 8)
    );
    assert!(report.boot_differences.is_empty());
}

#[test]
fn cross_linked_files_are_rejected() {
    let mut bytes = interface_support::image();
    let root = 32 * 512 + 96;
    let duplicate = support::file_set("Other.bin", 0x20, 5, 1030, true);
    bytes.set(root + 96, &duplicate);
    let volume = Volume::open(bytes.read_only()).unwrap();
    assert!(check(&volume)
        .unwrap_err()
        .to_string()
        .contains("cross-linked"));
}

#[test]
fn lost_allocations_and_dirty_flags_are_reported_without_writes() {
    let mut bytes = interface_support::image();
    edit8(&mut bytes, 33 * 512 + 1, |byte| byte | 1);
    support::put16(&mut bytes, 106, 2);
    let volume = Volume::open(bytes.read_only()).unwrap();
    let report = check(&volume).unwrap();
    assert!(!report.healthy());
    assert!(report.dirty);
    assert_eq!(report.unreferenced_clusters, 1);
    assert!(!report.boot_differences.is_empty());
}

#[test]
fn allocated_clusters_the_fat_marks_bad_are_not_unreferenced() {
    // Section 7.1.5.1: a set bitmap bit may mean the active FAT describes the
    // cluster as bad (FFFFFFF7h, section 4.1.3) rather than that an
    // allocation consumes it. macOS fsck_exfat accepts such a volume.
    let mut bytes = interface_support::image();
    edit8(&mut bytes, 33 * 512 + 1, |byte| byte | 1);
    bytes.set(24 * 512 + 10 * 4, &[0xf7, 0xff, 0xff, 0xff]);
    let volume = Volume::open(bytes.read_only()).unwrap();
    let report = check(&volume).unwrap();
    assert_eq!(report.unreferenced_clusters, 0);
    assert_eq!(report.bad_clusters, 1);
    assert!(report.healthy());
}

#[test]
fn clusters_a_vendor_allocation_owns_are_not_unreferenced() {
    // Section 7.9: a Vendor Allocation (E1h) secondary has a cluster
    // allocation of its own, which section 8.2 says implementations keep.
    // macOS fsck_exfat accepts such a volume.
    let mut bytes = interface_support::image();
    let mut file = support::file_set("Example.txt", 0x20, 5, 1030, true);
    support::put64(&mut file, 40, 513);
    file[1] += 1;
    let mut vendor = [0u8; 32];
    vendor[0] = 0xe1;
    vendor[1] = 1;
    support::put32(&mut vendor[..], 20, 10);
    support::put64(&mut vendor[..], 24, 512);
    file.extend_from_slice(&vendor);
    support::seal_set(&mut file);
    let empty = support::file_set("Empty.bin", 0x20, 0, 0, false);
    let directory = support::file_set("Sub", 0x10, 8, 512, true);
    let root = 32 * 512 + 96;
    let entries = [file, empty, directory].concat();
    bytes.set(root, &entries);
    edit8(&mut bytes, 33 * 512 + 1, |byte| byte | 1);
    support::put32(&mut bytes, 24 * 512 + 10 * 4, 0xffff_ffff);
    let volume = Volume::open(bytes.read_only()).unwrap();
    let report = check(&volume).unwrap();
    assert_eq!(report.unreferenced_clusters, 0);
    assert_eq!(report.referenced_clusters, 9);
    assert!(report.healthy());
}

#[test]
fn media_failure_alone_is_not_reported_clean() {
    let mut bytes = interface_support::image();
    support::put16(&mut bytes, 106, 4);
    let volume = Volume::open(bytes.read_only()).unwrap();
    let report = check(&volume).unwrap();
    assert!(report.media_failure);
    assert!(!report.dirty);
    assert_eq!(report.unreferenced_clusters, 0);
    assert!(!report.healthy());
}

#[test]
fn extraction_chain_limits_do_not_limit_complete_audits() {
    let image = interface_support::image();
    let volume = Volume::open_with_limits(
        image.read_only(),
        ReadLimits {
            max_metadata_bytes: 65536,
            max_chain_clusters: 10,
        },
    )
    .unwrap();
    assert!(check(&volume).unwrap().healthy());
}

#[test]
fn aligned_partition_offsets_work_and_unaligned_offsets_are_refused() {
    let bytes = interface_support::image();
    let whole = after_gap(&bytes, 4096);
    let volume = interface::open_device(whole.read_only(), 4096).unwrap();
    assert!(volume.lookup("example.txt").is_ok());
    assert!(interface::open_device(bytes.read_only(), 1).is_err());
    let short = support::blank("short", 512);
    assert!(interface::open_device(short.read_only(), 512).is_err());
}

#[test]
fn streaming_audits_reject_invalid_system_streams_before_reporting() {
    let root = 32 * 512;
    let mutations: &[(usize, &[u8], &str)] = &[
        (24 * 512 + 8, &[0, 0, 0, 0], "free or bad cluster"),
        (
            24 * 512 + 8,
            &[0xf7, 0xff, 0xff, 0xff],
            "free or bad cluster",
        ),
        (24 * 512 + 8, &[2, 0, 0, 0], "FAT chain cycle"),
        (
            24 * 512 + 8,
            &[0xf8, 0xff, 0xff, 0xff],
            "reserved or out-of-range",
        ),
        (24 * 512 + 12, &[3, 0, 0, 0], "chain length differs"),
        (
            root + 24,
            &[12, 0, 0, 0, 0, 0, 0, 0],
            "bitmap stream length",
        ),
        (33 * 512, &[0xfe], "system stream uses a free cluster"),
        (33 * 512, &[0xfb], "stream uses a free cluster"),
        (root + 32, &[0x81], "bitmap identity or duplicate"),
        (root + 56, &[0, 0, 0, 0, 0, 0, 0, 0], "upcase stream length"),
        (root + 64, &[0x84], "critical root directory entry"),
        (root + 96 + 2, &[0, 0], "directory set checksum"),
    ];
    for (offset, replacement, diagnostic) in mutations {
        let mut bytes = interface_support::image();
        bytes.set(*offset, replacement);
        let failure = fs_exfat::check::check_device(bytes.read_only()).unwrap_err();
        assert!(
            failure.to_string().contains(diagnostic),
            "{offset}: {failure}"
        );
    }
}

#[test]
fn streaming_audits_reject_truncated_sets_and_wrong_file_chain_lengths() {
    let mut bytes = interface_support::image();
    let root = 32 * 512;
    for position in (384..480).step_by(32) {
        support::put8(&mut bytes, root + position, 5);
    }
    support::put8(&mut bytes, root + 480, 0x85);
    support::put8(&mut bytes, root + 481, 2);
    assert!(fs_exfat::check::check_device(bytes.read_only())
        .unwrap_err()
        .to_string()
        .contains("short allocation audit stream"));
    let mut bytes = interface_support::image();
    let mut file = bytes.get(root + 96, 96);
    file[33] = 1;
    support::seal_set(&mut file);
    bytes.set(root + 96, &file);
    support::put32(&mut bytes, 24 * 512 + 5 * 4, u32::MAX);
    assert!(fs_exfat::check::check_device(bytes.read_only())
        .unwrap_err()
        .to_string()
        .contains("chain length differs"));
    let mut bytes = interface_support::image();
    let label = bytes.get(root + 64, 32);
    for position in [96, 128, 160] {
        bytes.set(root + position, &label);
    }
    assert!(fs_exfat::check::check_device(bytes.read_only())
        .unwrap_err()
        .to_string()
        .contains("duplicate root system metadata"));
}

#[cfg(test)]
mod issue_73_red {
    use super::interface_support::{self, base as support};
    use fs_exfat::check::check_device;
    use fs_exfat::volume::Volume;
    use support::{FileVolume, Patch};

    const SECTOR: usize = 512;
    const ROOT: usize = 32 * SECTOR;

    fn revision_1_01() -> FileVolume {
        let mut bytes = interface_support::image();
        for base in [0, 12 * SECTOR] {
            let mut region = bytes.get(base, 12 * SECTOR);
            support::put16(&mut region, 104, 0x0101);
            support::seal_boot(&mut region, SECTOR);
            bytes.set(base, &region);
        }
        bytes
    }

    fn longer_bitmap() -> FileVolume {
        let mut bytes = interface_support::image();
        // ClusterCount 100 needs 13 bytes; 14 still fits the one-cluster stream.
        support::put64(&mut bytes, ROOT + 24, 14);
        bytes
    }

    #[test]
    fn red_revision_1_01_opens() {
        let image = revision_1_01();
        Volume::open(image.read_only()).unwrap();
    }

    #[test]
    fn red_revision_1_01_checks() {
        let image = revision_1_01();
        check_device(image.read_only()).unwrap();
    }

    #[test]
    fn red_longer_bitmap_opens() {
        let image = longer_bitmap();
        Volume::open(image.read_only()).unwrap();
    }

    #[test]
    fn red_longer_bitmap_checks() {
        let image = longer_bitmap();
        check_device(image.read_only()).unwrap();
    }
}
