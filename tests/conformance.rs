//! The driver conformance set, run against the exFAT salvage adapter and the
//! strict volume API. Images are synthetic; healthy forms of their structures
//! are checked against macOS by the oracle tests.
//!
//! The healthy volume is a file, and each damaged case an overlay of its
//! damage on that file: no image is held in memory.

#![allow(deprecated)]

use fs_core::layers::conformance::salvage::{self as shared, Overlay};
use fs_core::BlockRead;
use fs_exfat::conformance::{self, DamagedSource, Evidence};
use fs_exfat::salvage::{DamageKind, ExfatSalvage, Extent, StaleEnd};
use fs_exfat::volume::Volume;
use std::sync::Arc;

use crate::support;

use support::{file_set, metadata_volume, put32, put64, put8, seal_set, FileVolume, Patch};

const SECTOR: usize = 512;
/// Clusters are one sector in the support volume.
const CLUSTER: usize = SECTOR;
const FAT: usize = 24 * SECTOR;
const ROOT: usize = 32 * SECTOR;
const BITMAP: usize = 33 * SECTOR;

fn cluster(index: u32) -> usize {
    ROOT + (index as usize - 2) * CLUSTER
}

/// A strict-valid volume: a contiguous file with a valid-data tail, an empty
/// file and a directory in the root; in that directory a small file, a
/// FAT-chained file and a deleted FAT-chained file whose entry stayed.
fn healthy() -> FileVolume {
    let mut volume = metadata_volume();
    let mut example = file_set("Example.txt", 0x20, 5, 1030, true);
    put64(&mut example, 40, 513);
    seal_set(&mut example);
    let root = [
        example,
        file_set("Empty.bin", 0x20, 0, 0, false),
        file_set("Sub", 0x10, 8, CLUSTER as u64, true),
    ]
    .concat();
    volume.set(ROOT + 96, &root);

    // Deletion clears the in-use bits and keeps the live checksum.
    let mut old = file_set("Old.txt", 0x20, 12, 100, false);
    for slot in (0..old.len()).step_by(32) {
        old[slot] &= 0x7f;
    }
    let sub = [
        file_set("Child.bin", 0x20, 9, 7, true),
        file_set("Chained.bin", 0x20, 10, 2 * CLUSTER as u64, false),
        old,
    ]
    .concat();
    volume.set(cluster(8), &sub);

    // Clusters 2 to 11 are in use; 12 held the deleted file. Its FAT entry
    // stays: only the bitmap records allocation (specification section 7.1),
    // so a free cluster's non-zero entry is legal, not damage.
    put8(&mut volume, BITMAP, 0xff);
    put8(&mut volume, BITMAP + 1, 0x03);
    put32(&mut volume, FAT + 10 * 4, 11);
    put32(&mut volume, FAT + 11 * 4, 0xffff_ffff);
    put32(&mut volume, FAT + 12 * 4, 0xffff_ffff);
    let letters: Vec<u8> = (0..cluster(8) - cluster(5))
        .map(|index| b'a' + (index % 26) as u8)
        .collect();
    volume.set(cluster(5), &letters);
    volume.set(cluster(9), b"nested\n");
    let letters: Vec<u8> = (0..cluster(13) - cluster(10))
        .map(|index| b'A' + (index % 26) as u8)
        .collect();
    volume.set(cluster(10), &letters);
    volume
}

/// The healthy volume's byte at `offset`.
fn byte(source: &Arc<dyn BlockRead>, offset: usize) -> u8 {
    let mut value = [0];
    source.read_at(offset as u64, &mut value).unwrap();
    value[0]
}

/// One damaged case: the healthy volume with `damage` laid over it.
fn damaged(name: &str, evidence: Evidence, damage: Overlay) -> DamagedSource {
    DamagedSource::new(name, Arc::new(damage), evidence)
}

/// Opens the volume, then lists every directory and reads every file.
fn strict(source: &dyn BlockRead) -> Result<(), fs_exfat::Error> {
    let volume = Volume::open(source)?;
    let mut pending = volume.root_directory()?;
    let mut buffer = vec![0; 4096];
    while let Some(entry) = pending.pop() {
        if entry.is_directory() {
            pending.extend(volume.read_directory(&entry)?);
            continue;
        }
        let file = volume.open_file(&entry)?;
        let mut offset = 0;
        while offset < file.len() {
            offset += file.read_at(offset, &mut buffer)? as u64;
        }
    }
    Ok(())
}

struct Exfat {
    healthy: FileVolume,
}

impl Exfat {
    fn new() -> Self {
        Self { healthy: healthy() }
    }

    fn cases(&self, healthy: &Arc<dyn BlockRead>) -> Vec<DamagedSource> {
        let over = || Overlay::new(healthy.clone());
        vec![
            damaged(
                "main boot checksum",
                Evidence::Damage(DamageKind::Checksum),
                over().patch((SECTOR + 16) as u64, [byte(healthy, SECTOR + 16) ^ 0xff]),
            ),
            damaged(
                "root directory chain",
                Evidence::Damage(DamageKind::Broken),
                over().patch((FAT + 2 * 4) as u64, 0u32.to_le_bytes()),
            ),
            damaged(
                "allocation bitmap length",
                Evidence::Damage(DamageKind::Mismatch),
                // Section 7.1.5, Table 22: a longer bitmap is valid; 12 bytes
                // are fewer than ClusterCount 100 needs.
                over().patch((ROOT + 24) as u64, 12u64.to_le_bytes()),
            ),
            damaged(
                "upcase table checksum",
                Evidence::Damage(DamageKind::Checksum),
                over().patch((ROOT + 36) as u64, [byte(healthy, ROOT + 36) ^ 0x01]),
            ),
            damaged(
                "entry set checksum",
                Evidence::FailedCandidate,
                over().patch(
                    (ROOT + 96 + 64 + 2) as u64,
                    [byte(healthy, ROOT + 96 + 64 + 2) ^ 0x01],
                ),
            ),
            damaged(
                "broken FAT chain",
                Evidence::BrokenWalk,
                over().patch((FAT + 10 * 4) as u64, 0u32.to_le_bytes()),
            ),
            DamagedSource::new(
                "unreadable root directory",
                healthy.clone(),
                Evidence::Damage(DamageKind::Unreadable),
            )
            .unreadable(Extent::new(ROOT as u64, CLUSTER as u64)),
        ]
    }
}

impl conformance::SourceDriver for Exfat {
    type Adapter = ExfatSalvage;
    type StrictError = fs_exfat::Error;

    fn salvage(&self, source: &dyn BlockRead) -> ExfatSalvage {
        ExfatSalvage::probe(source)
    }

    fn strict(&self, source: &dyn BlockRead) -> Result<(), fs_exfat::Error> {
        strict(source)
    }

    fn healthy(&self) -> Arc<dyn BlockRead> {
        Arc::new(self.healthy.read_only())
    }

    fn damaged(&self, healthy: &Arc<dyn BlockRead>) -> Vec<DamagedSource> {
        self.cases(healthy)
    }
}

impl shared::SourceDriver for Exfat {
    type Adapter = ExfatSalvage;
    type StrictError = fs_exfat::Error;

    fn salvage(&self, source: &dyn BlockRead) -> ExfatSalvage {
        ExfatSalvage::probe(source)
    }

    fn strict(&self, source: Arc<dyn BlockRead>) -> Result<(), fs_exfat::Error> {
        strict(source.as_ref())
    }

    fn healthy(&self) -> Arc<dyn BlockRead> {
        Arc::new(self.healthy.read_only())
    }

    fn damaged(&self, healthy: &Arc<dyn BlockRead>) -> Vec<shared::DamagedSource> {
        self.cases(healthy)
            .into_iter()
            .map(|case| shared::DamagedSource {
                name: case.name,
                source: case.source,
                unreadable: case.unreadable.into_iter().map(Into::into).collect(),
                evidence: case.evidence.into(),
            })
            .collect()
    }
}

#[test]
fn the_exfat_driver_conforms() {
    let exfat = Exfat::new();
    shared::run_sources(&exfat).assert_conforms();
    conformance::run_sources(&exfat).assert_conforms();
}

#[test]
fn the_healthy_image_keeps_a_stale_fat_entry() {
    let volume = healthy();
    let source = volume.read_only();
    let mut chains = Vec::new();
    let report = ExfatSalvage::probe(&source)
        .stale_chains(&source, &mut chains)
        .unwrap();
    assert_eq!(report.unclassified, 0);
    assert_eq!(chains.len(), 1);
    assert_eq!(chains[0].head(), Some(12));
    assert_eq!(chains[0].end, StaleEnd::End);
}
