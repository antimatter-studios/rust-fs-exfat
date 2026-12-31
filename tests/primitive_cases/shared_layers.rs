//! rust-fs-core's three shared layers over `fs_exfat::layers::ExfatVolume`:
//! the core conformance helpers on volumes this crate formats and fills, at
//! 512 and 4096 bytes per sector, and the volume layer's verdicts on copies
//! with a damaged main boot region and with VolumeDirty set. These prove the
//! layers keep the shared contracts over this crate's own layout;
//! `tests/images.rs` compares the same layers with the Linux kernel's
//! listing of kernel-made volumes.

use crate::write_support::{Disk, FileVolume};
use fs_core::layers::conformance::salvage::Overlay;
use fs_core::layers::conformance::{self, Expected, Limits};
use fs_core::layers::salvage::{DamageKind, Integrity};
use fs_core::layers::{
    AlternateCopy, AlternateCopySource, Extent, FileAPI, HealthState, OpenVolume, PrimitiveAPI,
    Recognition, Structure, StructureRole, VolumeAPI,
};
use fs_core::BlockRead;
use fs_exfat::layers::ExfatVolume;
use fs_exfat::mkfs::{self, FormatOptions};
use fs_exfat::write::WriteVolume;
use std::sync::Arc;

const VOLUME_BYTES: u64 = 8 << 20;

fn content(seed: u32, length: usize) -> Vec<u8> {
    (0..length as u32)
        .map(|index| (index.wrapping_mul(2_654_435_761).wrapping_add(seed) >> 13) as u8)
        .collect()
}

/// Files in the root and two levels down, one of them empty, at `sector`
/// bytes per sector and 4 KiB clusters, on disk.
fn volume(sector: u32) -> Disk {
    let device = Disk::blank("layers", VOLUME_BYTES);
    mkfs::format(
        &device,
        &FormatOptions {
            bytes_per_sector: Some(sector),
            cluster_size: Some(4096),
            volume_serial: Some(0x1234_5678),
            label: Some("LAYERS".into()),
            ..FormatOptions::default()
        },
    )
    .unwrap();
    let mut mounted = WriteVolume::mount(device.clone()).unwrap();
    mounted.write_file("/Hello.txt", &content(1, 100)).unwrap();
    mounted.write_file("/big.bin", &content(2, 70_000)).unwrap();
    mounted.write_file("/empty", b"").unwrap();
    mounted.mkdir("/dir").unwrap();
    mounted.mkdir("/dir/deeper").unwrap();
    mounted
        .write_file("/dir/deeper/inner.bin", &content(3, 9_000))
        .unwrap();
    mounted.unmount().unwrap();
    device
}

/// The volume's file, read-only. The test keeps the volume alive while the
/// source is open.
fn source(image: &FileVolume) -> Arc<dyn BlockRead> {
    Arc::new(image.read_only())
}

fn expected() -> Vec<Expected> {
    vec![
        Expected::file("/Hello.txt", &content(1, 100)),
        // exFAT names compare through the up-case table.
        Expected::file("/HELLO.TXT", &content(1, 100)),
        Expected::file("/big.bin", &content(2, 70_000)),
        Expected::file("/empty", b""),
        Expected::file("/dir/deeper/inner.bin", &content(3, 9_000)),
        Expected::directory("/dir"),
        Expected::directory("/DIR/Deeper"),
        Expected::absent("/dir/missing"),
    ]
}

#[test]
fn every_layer_conforms_at_512_and_4096_bytes_per_sector() {
    for sector in [512, 4096] {
        let image = volume(sector);
        let volume =
            ExfatVolume::open(source(&image)).unwrap_or_else(|error| panic!("{sector}: {error}"));
        assert_eq!(volume.format(), "exfat");
        let geometry = volume.geometry().unwrap();
        assert_eq!(geometry.sector_size, sector);
        assert_eq!(geometry.allocation_unit, 4096);
        assert_eq!(geometry.declared_bytes, VOLUME_BYTES);
        assert_eq!(geometry.label.as_deref(), Some("LAYERS"));
        assert_eq!(geometry.serial.as_deref(), Some("1234-5678"));
        conformance::check_healthy(&volume, &expected(), &Limits::default()).assert_passed();
        conformance::check_files_against_candidates(&volume, &Limits::default()).assert_passed();
    }
}

#[test]
fn probe_tells_a_healthy_volume_from_a_damaged_one_and_from_none() {
    let healthy = volume(4096);
    let probe = ExfatVolume::probe(&*source(&healthy)).unwrap();
    assert_eq!(probe.recognition, Recognition::Yes, "{probe:?}");
    assert_eq!(probe.declared_bytes, Some(VOLUME_BYTES));
    let probe = ExfatVolume::probe(&*damaged_main(&healthy)).unwrap();
    assert_eq!(probe.recognition, Recognition::Damaged, "{probe:?}");
    let zeros = FileVolume::new("zeros", 1 << 20);
    let probe = ExfatVolume::probe(&*source(&zeros)).unwrap();
    assert_eq!(probe.recognition, Recognition::No, "{probe:?}");
}

/// One byte of the main boot region's first extended boot sector changed,
/// so its checksum fails and its fields still decode: the volume with that
/// one byte patched over it.
fn damaged_main(image: &FileVolume) -> Arc<dyn BlockRead> {
    let sector = 1u64 << image.read(108, 1)[0];
    let byte = image.read(sector + 7, 1)[0] ^ 0x5a;
    Arc::new(Overlay::new(source(image)).patch(sector + 7, vec![byte]))
}

#[test]
fn a_damaged_main_boot_region_opens_for_salvage_only_and_conforms() {
    for sector in [512, 4096] {
        let healthy = volume(sector);
        let image = damaged_main(&healthy);
        assert!(ExfatVolume::open(image.clone()).is_err());
        let volume = ExfatVolume::open_for_salvage(image).unwrap();
        let copies = volume.superblocks().unwrap();
        assert_eq!(copies.len(), 2);
        assert_eq!(copies[0].integrity, Integrity::Failed);
        assert_eq!(copies[1].integrity, Integrity::Verified);
        assert!(copies.iter().all(|copy| copy.superblock.is_some()));
        assert_eq!(copies[1].location.offset, 12 * u64::from(sector));
        let health = volume.health().unwrap();
        assert_eq!(health.state, HealthState::Damaged, "{health:?}");
        assert!(
            health
                .findings
                .iter()
                .any(|f| f.kind == DamageKind::Checksum && f.structure == "main boot region"),
            "{health:?}"
        );
        assert!(!volume.support().unwrap().files);
        assert!(volume.root().is_err());
        let structures = volume.structures().unwrap();
        assert_eq!(structures[0].integrity, Integrity::Failed);
        assert_eq!(structures[1].integrity, Integrity::Verified);
        conformance::check_damaged(&volume, &Limits::default()).assert_passed();
    }
}

/// Files in the root at `sector` bytes per sector and 4 KiB clusters, on a
/// TexFAT volume with both FATs and both Allocation Bitmaps.
fn two_fat_volume(sector: u32) -> Disk {
    let device = Disk::blank("alternate-copies", VOLUME_BYTES);
    mkfs::format(
        &device,
        &FormatOptions {
            bytes_per_sector: Some(sector),
            cluster_size: Some(4096),
            number_of_fats: 2,
            volume_serial: Some(0x1234_5678),
            label: Some("LAYERS".into()),
            ..FormatOptions::default()
        },
    )
    .unwrap();
    let mut mounted = WriteVolume::mount(device.clone()).unwrap();
    mounted.write_file("/Hello.txt", &content(1, 100)).unwrap();
    mounted.write_file("/big.bin", &content(2, 70_000)).unwrap();
    mounted.unmount().unwrap();
    device
}

/// The byte offset and length of each structure, read from the boot sector
/// by the specification's arithmetic (sections 3.1.6, 3.1.7, 3.1.9,
/// 3.1.14, 3.1.16 and Table 3) rather than from the crate's layout helpers.
struct Layout {
    sector: u64,
    main_boot: Extent,
    backup_boot: Extent,
    first_fat: Extent,
    second_fat: Extent,
    cluster_count: u32,
}

fn layout(image: &FileVolume) -> Layout {
    let sector = 1u64 << image.read(108, 1)[0];
    let u32_at =
        |offset| u32::from_le_bytes(image.read(offset, 4).try_into().expect("four boot bytes"));
    let fat_offset = u64::from(u32_at(80));
    let fat_length = u64::from(u32_at(84));
    let cluster_count = u32_at(92);
    assert_eq!(image.read(110, 1)[0], 2, "the test volume has two FATs");
    let boot_bytes = 12 * sector;
    let fat_bytes = fat_length * sector;
    Layout {
        sector,
        main_boot: Extent::new(0, boot_bytes),
        backup_boot: Extent::new(boot_bytes, boot_bytes),
        first_fat: Extent::new(fat_offset * sector, fat_bytes),
        second_fat: Extent::new((fat_offset + fat_length) * sector, fat_bytes),
        cluster_count,
    }
}

fn mirror(location: Extent) -> AlternateCopy {
    AlternateCopy {
        location,
        source: AlternateCopySource::Mirror,
        sequence: None,
        recorded_at: None,
    }
}

#[test]
fn a_two_fat_volume_lists_each_fat_and_boot_region_as_a_mirror_copy() {
    let image = two_fat_volume(512);
    let expected_layout = layout(&image);
    let opened = ExfatVolume::open(source(&image)).unwrap();
    let structures = opened.structures().unwrap();
    let fat1 = structures
        .iter()
        .find(|structure| structure.name == "FAT 1")
        .expect("FAT 1 structure");
    let fat2 = structures
        .iter()
        .find(|structure| structure.name == "FAT 2")
        .expect("FAT 2 structure");
    assert_eq!(fat1.location, expected_layout.first_fat);
    assert_eq!(fat2.location, expected_layout.second_fat);

    assert_eq!(
        opened.alternate_copies(fat1).unwrap(),
        vec![mirror(expected_layout.second_fat)]
    );
    assert_eq!(
        opened.alternate_copies(fat2).unwrap(),
        vec![mirror(expected_layout.first_fat)]
    );
    assert_eq!(
        opened.alternate_copies(&structures[0]).unwrap(),
        vec![mirror(expected_layout.backup_boot)]
    );
    assert_eq!(
        opened.alternate_copies(&structures[1]).unwrap(),
        vec![mirror(expected_layout.main_boot)]
    );
    let root = structures
        .iter()
        .find(|structure| structure.name == "root directory")
        .expect("root directory structure");
    assert!(opened.alternate_copies(root).unwrap().is_empty());

    // A FAT entry is a range inside the FAT and maps to the same entry of the
    // other FAT; a boot sector maps into the backup boot region.
    let entry = Structure {
        name: "FAT entry for a cluster".to_owned(),
        role: StructureRole::AllocationMap,
        location: Extent::new(expected_layout.first_fat.offset + 5 * 4, 4),
        copy: 0,
        integrity: Integrity::Unchecked,
    };
    assert_eq!(
        opened.alternate_copies(&entry).unwrap(),
        vec![mirror(Extent::new(
            expected_layout.second_fat.offset + 5 * 4,
            4
        ))]
    );
    let boot_sector = Structure {
        name: "main boot sector".to_owned(),
        role: StructureRole::Boot,
        location: Extent::new(0, expected_layout.sector),
        copy: 0,
        integrity: Integrity::Verified,
    };
    assert_eq!(
        opened.alternate_copies(&boot_sector).unwrap(),
        vec![mirror(Extent::new(
            expected_layout.backup_boot.offset,
            expected_layout.sector
        ))]
    );

    // Every listed copy reads as stored through the salvage verb and equals
    // the source's bytes.
    let salvage = opened.salvage().unwrap();
    for structure in [fat1, fat2, &structures[0], &structures[1]] {
        for copy in opened.alternate_copies(structure).unwrap() {
            let mut through_extent = vec![0u8; copy.location.length as usize];
            let read = salvage
                .read_extent(copy.location, 0, &mut through_extent)
                .unwrap();
            assert_eq!(read, through_extent.len());
            let mut stored = vec![0u8; copy.location.length as usize];
            opened
                .source()
                .read_at(copy.location.offset, &mut stored)
                .unwrap();
            assert_eq!(through_extent, stored);
        }
    }

    // A one-FAT volume has no FAT mirror; its boot region still has the
    // backup.
    let single_image = volume(512);
    let single = ExfatVolume::open(source(&single_image)).unwrap();
    let single_structures = single.structures().unwrap();
    let single_fat = single_structures
        .iter()
        .find(|structure| structure.name == "FAT 1")
        .unwrap();
    assert!(single.alternate_copies(single_fat).unwrap().is_empty());
    let region = 12 * (1u64 << single_image.read(108, 1)[0]);
    assert_eq!(
        single.alternate_copies(&single_structures[0]).unwrap(),
        vec![mirror(Extent::new(region, region))]
    );
}

#[test]
fn a_damaged_fat_entry_is_recovered_from_the_mirror_and_conforms() {
    let image = two_fat_volume(512);
    let expected_layout = layout(&image);
    let cluster = expected_layout.cluster_count - 1;
    let source_entry = expected_layout.second_fat.offset + u64::from(cluster) * 4;
    let mirrored_bytes = image.read(source_entry, 4);
    let damaged_offset = expected_layout.first_fat.offset + u64::from(cluster) * 4;
    let patched: Arc<dyn BlockRead> =
        Arc::new(Overlay::new(source(&image)).patch(damaged_offset, vec![0x5a, 0xa5, 0x5a, 0xa5]));
    let opened = ExfatVolume::open_for_salvage(patched).unwrap();
    let structures = opened.structures().unwrap();
    let fat1 = structures
        .iter()
        .find(|structure| structure.name == "FAT 1")
        .expect("FAT 1 structure");
    let copies = opened.alternate_copies(fat1).unwrap();
    assert_eq!(copies, vec![mirror(expected_layout.second_fat)]);
    assert_eq!(copies[0].source, AlternateCopySource::Mirror);
    assert_eq!((copies[0].sequence, copies[0].recorded_at), (None, None));

    // The mirrored entry reads the Second FAT's untouched bytes at the same
    // relative offset.
    let salvage = opened.salvage().unwrap();
    let mut entry = [0u8; 4];
    let read = salvage
        .read_extent(copies[0].location, u64::from(cluster) * 4, &mut entry)
        .unwrap();
    assert_eq!(read, 4);
    assert_eq!(entry.to_vec(), mirrored_bytes);

    let report = conformance::check_damaged(&opened, &Limits::default());
    report.assert_passed();
    assert!(
        report
            .checks
            .iter()
            .any(|check| check.name == "primitive.alternate-copy-reads" && check.passed),
        "{report}"
    );
}

#[test]
fn volume_dirty_reads_as_needing_recovery() {
    let image = volume(512);
    let flags = image.read(106, 1)[0] | 0b10;
    image.write(106, &[flags]);
    let volume = ExfatVolume::open(source(&image)).unwrap();
    let health = volume.health().unwrap();
    assert_eq!(health.state, HealthState::NeedsRecovery, "{health:?}");
    assert_eq!(health.findings.len(), 1, "{health:?}");
}
