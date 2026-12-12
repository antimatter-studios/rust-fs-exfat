//! Which clusters damaged structures claim, found before the first change.
//!
//! An allocation trusts the Allocation Bitmap, and freeing a stream trusts
//! that nothing else holds its clusters. On a damaged volume either can be
//! wrong, and a change that succeeds then destroys another file. So the
//! first operation of a mount walks every directory once and records the
//! clusters a stream holds but the bitmap calls free, and those two streams
//! hold. The first are never allocated; a stream with any of the second is
//! never written or freed. No later change adds to either, so the walk is
//! not repeated. A part that cannot be read claims nothing. Each cluster
//! can be seen once, plus a bounded number of repeat visits across the scan.

use super::WriteVolume;
use crate::primitives::{
    self, FatChainStep, FatEntryReport, FatValue, FatWindow, RawEntrySet, ENTRY_SIZE,
};
use crate::Result;
use fs_core::BlockDevice;
use std::collections::{HashSet, VecDeque};

#[derive(Default)]
pub(crate) struct Claims {
    /// Held by a stream, free in the Allocation Bitmap.
    lost: Vec<u8>,
    /// Held by two streams, or twice by one.
    shared: Vec<u8>,
}

impl Claims {
    pub(crate) fn lost(&self, cluster: u32) -> bool {
        primitives::checked_bitmap_bit(&self.lost, cluster)
    }

    pub(crate) fn shared(&self, cluster: u32) -> bool {
        primitives::checked_bitmap_bit(&self.shared, cluster)
    }
}

/// Each damage bitmap stays empty until the scan finds the first instance.
fn mark_damage(bitmap: &mut Vec<u8>, len: usize, cluster: u32) -> bool {
    if bitmap.is_empty() {
        bitmap.resize(len, 0);
    }
    primitives::claim_bitmap_cluster(bitmap, cluster).expect("a heap cluster")
}

/// Keep the FAT windows a fragmented chain jumps between. Boxes let the
/// recency list move windows without copying their 64 KiB buffers.
struct ClaimFat {
    start: u64,
    length: u64,
    cluster_count: u32,
    windows: VecDeque<Box<FatWindow>>,
}

impl ClaimFat {
    fn new(start: u64, length: u64, cluster_count: u32) -> Self {
        Self {
            start,
            length,
            cluster_count,
            windows: VecDeque::new(),
        }
    }

    fn entry(
        &mut self,
        cluster: u32,
        read: impl FnMut(u64, &mut [u8]) -> Result<()>,
    ) -> Result<FatEntryReport> {
        const WINDOWS: usize = 8;
        let found = self
            .windows
            .iter()
            .position(|window| window.covers(cluster));
        let mut window = match found {
            Some(index) => self.windows.remove(index).expect("window found above"),
            None if self.windows.len() == WINDOWS => self.windows.pop_back().expect("windows full"),
            None => Box::new(FatWindow::new(self.start, self.length, self.cluster_count)),
        };
        let entry = window.entry(cluster, read);
        self.windows.push_front(window);
        entry
    }
}

struct Walk {
    claims: Claims,
    seen: Vec<u8>,
    repeats_left: u32,
    fat: ClaimFat,
    /// The first clusters of the directories met, so each is walked once.
    directories: HashSet<u32>,
}

impl<Device: BlockDevice> WriteVolume<Device> {
    pub(crate) fn find_claims(&self) -> Option<Claims> {
        let boot = self.volume.boot();
        let sector = boot.bytes_per_sector();
        let mut walk = Walk {
            claims: Claims::default(),
            seen: vec![0; u64::from(boot.cluster_count).div_ceil(8) as usize],
            repeats_left: boot.cluster_count.min(1 << 20),
            fat: ClaimFat::new(
                self.fats[usize::from(boot.volume_flags & 1)],
                u64::from(boot.fat_length) * sector,
                boot.cluster_count,
            ),
            directories: HashSet::from([boot.root_cluster]),
        };
        let metadata = self.volume.metadata();
        let bitmaps = metadata.bitmaps.iter().take(self.fats.len()).flatten();
        for stream in bitmaps.chain([&metadata.upcase]) {
            self.claim(
                &mut walk,
                (stream.first_cluster, stream.length, false),
                false,
            )?;
        }
        let root = self.claim(&mut walk, (boot.root_cluster, u64::MAX, false), true)?;
        let mut directories = vec![root];
        while let Some(clusters) = directories.pop() {
            let Some(bytes) = self.directory_bytes(&clusters) else {
                continue;
            };
            let mut position = 0;
            while let Some(record) = primitives::directory_record(&bytes[position..]) {
                if record.entry_type.value == 0 {
                    break;
                }
                let set = bytes.get(position..position + record.length);
                position = (position + record.length).min(bytes.len());
                let Some(set) = set
                    .filter(|set| set[0] == 0x85)
                    .and_then(RawEntrySet::parse)
                else {
                    continue;
                };
                // A set that fails its checksum says nothing reliable.
                let Some(stream) = set.stream.as_ref().filter(|_| set.checksum_ok) else {
                    continue;
                };
                let directory = set.primary.attributes & super::dir::ATTRIBUTE_DIRECTORY != 0
                    && stream.data_length <= super::dir::MAX_DIRECTORY_BYTES;
                let clusters = self.claim(
                    &mut walk,
                    (
                        stream.first_cluster,
                        stream.data_length,
                        stream.no_fat_chain,
                    ),
                    directory,
                )?;
                if directory && walk.directories.insert(stream.first_cluster) {
                    directories.push(clusters);
                }
                // Other secondaries may hold clusters of their own (Section
                // 7.9); a Vendor Extension (Section 7.8) does not.
                for entry in set.bytes.chunks_exact(ENTRY_SIZE).skip(2 + set.names.len()) {
                    if entry[0] & 0xa0 == 0xa0 && entry[0] != 0xe0 && entry[1] & 1 != 0 {
                        let (first, length) =
                            (primitives::u32_at(entry, 20), primitives::u64_at(entry, 24));
                        self.claim(&mut walk, (first, length, entry[1] & 2 != 0), false)?;
                    }
                }
            }
        }
        Some(walk.claims)
    }

    /// Claims a stream's clusters, as far as they can be followed. Returns
    /// them if they are a directory's.
    fn claim(
        &self,
        walk: &mut Walk,
        (first, length, contiguous): (u32, u64, bool),
        directory: bool,
    ) -> Option<Vec<u32>> {
        let boot = self.volume.boot();
        let count = length.div_ceil(boot.cluster_size());
        let mut clusters = Vec::new();
        let mut done = 0;
        let Walk {
            claims,
            seen,
            repeats_left,
            fat,
            ..
        } = walk;
        for step in primitives::walk_allocation(
            first,
            boot.cluster_count,
            contiguous.then_some(count),
            |cluster| fat.entry(cluster, |offset, output| self.cache.read(offset, output)),
        ) {
            match step {
                Ok(FatChainStep::Cluster(at)) if at.valid && done < count => {
                    done += 1;
                    let cluster = at.cluster;
                    if primitives::claim_bitmap_cluster(seen, cluster) != Some(false) {
                        *repeats_left = repeats_left.checked_sub(1)?;
                        // Met a third time, a chain is a cycle, or goes where
                        // another has been followed already.
                        if mark_damage(&mut claims.shared, seen.len(), cluster) && !contiguous {
                            break;
                        }
                    }
                    if !self.volume.bitmap().allocated(cluster).unwrap_or(true) {
                        mark_damage(&mut claims.lost, seen.len(), cluster);
                    }
                    if directory {
                        clusters.push(cluster);
                    }
                }
                Ok(FatChainStep::Entry { entry, .. })
                    if matches!(entry.kind, FatValue::Next(_)) => {}
                _ => break,
            }
        }
        Some(clusters)
    }

    /// A directory's bytes; `None` when they cannot be read.
    fn directory_bytes(&self, clusters: &[u32]) -> Option<Vec<u8>> {
        let boot = self.volume.boot();
        let cluster = boot.cluster_size() as usize;
        let length = clusters.len().checked_mul(cluster)?;
        if length as u64 > super::dir::MAX_DIRECTORY_BYTES {
            return None;
        }
        let mut bytes = vec![0; length];
        for (at, output) in clusters.iter().zip(bytes.chunks_exact_mut(cluster)) {
            let offset = boot.cluster_offset(*at).ok()?;
            self.cache.read(offset, output).ok()?;
        }
        Some(bytes)
    }
}

#[cfg(test)]
#[path = "../tests/write_support/mod.rs"]
mod test_support;

#[cfg(test)]
#[test]
fn damaged_claims_take_one_bit_per_heap_cluster_each() {
    use test_support::{format, Disk, Layout};

    let (device, geometry) = format(&Layout::default());
    let mut volume = WriteVolume::mount(device.clone()).unwrap();
    let count = geometry.cluster_count / 2;
    volume.create("/a").unwrap();
    volume
        .truncate("/a", u64::from(count) * geometry.cluster as u64)
        .unwrap();
    volume.create("/b").unwrap();
    let first = volume
        .reader()
        .lookup("/a")
        .unwrap()
        .entry()
        .unwrap()
        .stream()
        .first_cluster();
    volume.unmount().unwrap();

    let mut bytes = device.snapshot();
    // Three system entries precede the two 96-byte file sets.
    let a = geometry.cluster_offset(geometry.root) + 3 * ENTRY_SIZE;
    let b = a + 96;
    let attributes = bytes.read((a + 33) as u64, 1);
    bytes.write((b + 33) as u64, &attributes);
    let name = bytes.read((a + 40) as u64, 24);
    bytes.write((b + 40) as u64, &name);
    let set = bytes.read(b as u64, 96);
    let checksum = primitives::entry_set_checksum(&set);
    bytes.write((b + 2) as u64, &checksum.to_le_bytes());
    let bitmap = geometry.cluster_offset(geometry.bitmaps[0]);
    for cluster in first..first + count {
        let index = (cluster - 2) as usize;
        let at = bitmap + index / 8;
        let byte = bytes.read(at as u64, 1)[0] & !(1 << (index % 8));
        bytes.write(at as u64, &[byte]);
    }
    let volume = WriteVolume::mount(Disk::new(bytes)).unwrap();
    let claims = volume.find_claims().unwrap();
    let limit = (geometry.cluster_count as usize).div_ceil(8);
    assert!(
        (1..=limit).contains(&claims.lost.capacity()),
        "lost storage exceeds {limit}"
    );
    assert!(
        (1..=limit).contains(&claims.shared.capacity()),
        "shared storage exceeds {limit}"
    );
}
