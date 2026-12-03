//! One bit per cluster for the audit and the deviation scan, held in pages.
//!
//! A volume may have 4,294,967,285 clusters, so a flat bitmap takes 512 MiB
//! however little of the volume is used, and the count may come from a damaged
//! boot sector. A page whose bytes are all equal is held as that byte, so the
//! memory follows the pages that mix used and free clusters.

use crate::primitives::{self, FIRST_CLUSTER};

pub(super) const PAGE: usize = 64 * 1024;

enum Page {
    Same(u8),
    /// The page's bytes, zero past the bitmap's end, and its count of set bits.
    Mixed(Vec<u8>, usize),
}

/// A heap allocation the machine refused.
#[derive(Debug)]
pub(super) struct Refused;

#[derive(Default)]
pub(super) struct ClusterBits {
    pages: Vec<Page>,
    length: usize,
}

impl ClusterBits {
    /// An empty bitmap with its page table ready for `length` bytes.
    pub(super) fn with_capacity(length: usize) -> Result<Self, Refused> {
        let mut pages = Vec::new();
        pages
            .try_reserve_exact(length.div_ceil(PAGE))
            .map_err(|_| Refused)?;
        Ok(Self { pages, length: 0 })
    }

    /// `length` bytes of zeros.
    pub(super) fn zeroed(length: usize) -> Result<Self, Refused> {
        let mut bits = Self::with_capacity(length)?;
        bits.pages
            .resize_with(length.div_ceil(PAGE), || Page::Same(0));
        bits.length = length;
        Ok(bits)
    }

    pub(super) fn len(&self) -> usize {
        self.length
    }

    /// Adds bytes at the end. A page stays packed while its bytes are equal.
    pub(super) fn append(&mut self, mut bytes: &[u8]) -> Result<(), Refused> {
        while !bytes.is_empty() {
            let index = self.length / PAGE;
            let within = self.length % PAGE;
            if index == self.pages.len() {
                self.pages.try_reserve(1).map_err(|_| Refused)?;
            }
            if within == 0 {
                self.pages.push(Page::Same(bytes[0]));
            }
            let count = bytes.len().min(PAGE - within);
            let (added, rest) = bytes.split_at(count);
            let page = &mut self.pages[index];
            let packed =
                matches!(page, Page::Same(value) if added.iter().all(|byte| byte == value));
            if !packed {
                let (held, set) = page.mixed(within)?;
                held[within..within + count].copy_from_slice(added);
                *set += added
                    .iter()
                    .map(|byte| byte.count_ones() as usize)
                    .sum::<usize>();
            }
            self.length += count;
            bytes = rest;
        }
        Ok(())
    }

    /// Whether the cluster's bit is set; a cluster past the end has none.
    pub(super) fn contains(&self, cluster: u32) -> bool {
        let Some((index, mask)) = self.place(cluster) else {
            return false;
        };
        self.byte(index) & mask != 0
    }

    /// Sets the cluster's bit and returns whether it was set before, or `None`
    /// for a cluster past the end.
    pub(super) fn claim(&mut self, cluster: u32) -> Result<Option<bool>, Refused> {
        let Some((index, mask)) = self.place(cluster) else {
            return Ok(None);
        };
        if self.byte(index) & mask != 0 {
            return Ok(Some(true));
        }
        let length = self.page_length(index / PAGE);
        let page = &mut self.pages[index / PAGE];
        let (bytes, set) = page.mixed(length)?;
        bytes[index % PAGE] |= mask;
        *set += 1;
        if *set == length * 8 {
            *page = Page::Same(0xff);
        }
        Ok(Some(false))
    }

    /// Whether every bit of `claimed` is set here too.
    pub(super) fn contains_all(&self, claimed: &Self) -> bool {
        claimed.unmatched(self).next().is_none()
    }

    /// Counts set bits, not those past `cluster_count`.
    pub(super) fn count(&self, cluster_count: u32) -> u64 {
        let mut remaining = cluster_count as usize;
        let mut total = 0;
        for (index, page) in self.pages.iter().enumerate() {
            let length = self.page_length(index);
            let clusters = remaining.min(PAGE * 8);
            remaining -= clusters;
            total += match page {
                Page::Mixed(bytes, _) => {
                    primitives::bitmap_count(&bytes[..length], clusters as u32)
                }
                Page::Same(value) => {
                    let tail = if clusters / 8 < length {
                        primitives::bitmap_count(&[*value], (clusters % 8) as u32)
                    } else {
                        0
                    };
                    (length.min(clusters / 8) as u64) * u64::from(value.count_ones()) + tail
                }
            };
        }
        total
    }

    /// The first non-zero byte past `cluster_count`'s bits, and its value.
    pub(super) fn reserved_byte(&self, cluster_count: u32) -> Option<(usize, u8)> {
        let first = cluster_count as usize / 8;
        (first..self.length).find_map(|index| {
            let value = self.byte(index);
            // The first byte also holds the last clusters' bits.
            let clusters = if index == first { cluster_count % 8 } else { 0 };
            primitives::bitmap_reserved_byte(&[value], clusters).map(|_| (index, value))
        })
    }

    /// Clusters set here and not in `owned`, lowest first. The walk stops at
    /// the first error.
    pub(super) fn each_unowned<Failure>(
        &self,
        owned: &Self,
        mut found: impl FnMut(u32) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        for (index, mut unowned) in self.unmatched(owned) {
            while unowned != 0 {
                let bit = unowned.trailing_zeros();
                unowned &= unowned - 1;
                let Some(cluster) = u32::try_from(index * 8)
                    .ok()
                    .and_then(|offset| offset.checked_add(bit + FIRST_CLUSTER))
                else {
                    return Ok(());
                };
                found(cluster)?;
            }
        }
        Ok(())
    }

    /// Each byte with bits set here and not in `other`: its position and those
    /// bits. Nothing is copied, and two packed pages compare as two bytes.
    fn unmatched<'bits>(
        &'bits self,
        other: &'bits Self,
    ) -> impl Iterator<Item = (usize, u8)> + 'bits {
        self.pages
            .iter()
            .enumerate()
            .filter(|(index, page)| match (page, other.pages.get(*index)) {
                (Page::Same(0), _) => false,
                // Their bytes past a shorter bitmap's end differ from these.
                (Page::Same(held), Some(Page::Same(value))) => {
                    held & !value != 0 || other.page_length(*index) < self.page_length(*index)
                }
                _ => true,
            })
            .flat_map(move |(index, _)| {
                let start = index * PAGE;
                start..start + self.page_length(index)
            })
            .filter_map(move |position| {
                let matched = if position < other.length {
                    other.byte(position)
                } else {
                    0
                };
                let bits = self.byte(position) & !matched;
                (bits != 0).then_some((position, bits))
            })
    }

    /// How many of the page's bytes the bitmap has.
    fn page_length(&self, index: usize) -> usize {
        self.length.saturating_sub(index * PAGE).min(PAGE)
    }

    fn place(&self, cluster: u32) -> Option<(usize, u8)> {
        let bit = cluster.checked_sub(FIRST_CLUSTER)? as usize;
        (bit / 8 < self.length).then_some((bit / 8, 1 << (bit % 8)))
    }

    fn byte(&self, index: usize) -> u8 {
        match &self.pages[index / PAGE] {
            Page::Same(value) => *value,
            Page::Mixed(bytes, _) => bytes[index % PAGE],
        }
    }
}

impl Page {
    /// The page's bytes, held in full from now on, and its count of set bits.
    /// `length` of them belong to the bitmap so far.
    fn mixed(&mut self, length: usize) -> Result<(&mut Vec<u8>, &mut usize), Refused> {
        if let Self::Same(value) = *self {
            let mut bytes = Vec::new();
            bytes.try_reserve_exact(PAGE).map_err(|_| Refused)?;
            bytes.resize(length, value);
            bytes.resize(PAGE, 0);
            *self = Self::Mixed(bytes, length * value.count_ones() as usize);
        }
        match self {
            Self::Mixed(bytes, set) => Ok((bytes, set)),
            Self::Same(_) => Err(Refused),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every answer is the flat bitmap's, over empty, full, mixed and partial
    /// last pages, and the uniform pages hold no bytes.
    #[test]
    fn paged_bits_answer_as_a_flat_bitmap_does() {
        let length = 4 * PAGE + 77;
        let clusters = (length * 8 - 3) as u32;
        let mut flat = vec![0u8; length];
        flat[PAGE..2 * PAGE].fill(0xff);
        flat[2 * PAGE + 5] = 0x5a;
        flat[length - 1] = 0xc1;
        let mut bits = ClusterBits::with_capacity(length).unwrap();
        for piece in flat.chunks(700) {
            bits.append(piece).unwrap();
        }
        assert_eq!(bits.len(), length);
        let mixed = |bits: &ClusterBits| {
            let held = bits
                .pages
                .iter()
                .filter(|page| !matches!(page, Page::Same(_)));
            held.count()
        };
        assert_eq!(mixed(&bits), 2);
        assert_eq!(
            bits.count(clusters),
            primitives::bitmap_count(&flat, clusters)
        );
        assert_eq!(
            bits.reserved_byte(clusters),
            primitives::bitmap_reserved_byte(&flat, clusters).map(|at| (at, flat[at]))
        );
        assert_eq!(bits.reserved_byte(clusters), Some((length - 1, 0xc1)));
        let mut owned = ClusterBits::zeroed(length).unwrap();
        let mut flat_owned = vec![0u8; length];
        let ends = [0, 1, 2, 9, u32::MAX, (length * 8) as u32 + 2];
        let run = (PAGE * 8) as u32 + 2..(2 * PAGE * 8) as u32 + 50;
        for cluster in ends
            .into_iter()
            .chain(run)
            .chain([9, (length * 8) as u32 + 1])
        {
            assert_eq!(
                bits.contains(cluster),
                primitives::checked_bitmap_bit(&flat, cluster)
            );
            assert_eq!(
                owned.claim(cluster).unwrap(),
                primitives::claim_bitmap_cluster(&mut flat_owned, cluster)
            );
        }
        assert_eq!(mixed(&owned), 3);
        assert!(!bits.contains_all(&owned));
        assert!(bits.contains_all(&bits));
        assert!(owned.contains_all(&ClusterBits::zeroed(length).unwrap()));
        let mut unowned = Vec::new();
        bits.each_unowned(&owned, |cluster| {
            unowned.push(cluster);
            Ok::<(), ()>(())
        })
        .unwrap();
        let expected: Vec<u32> = (2..(length * 8) as u32 + 2)
            .filter(|cluster| {
                primitives::checked_bitmap_bit(&flat, *cluster)
                    && !primitives::checked_bitmap_bit(&flat_owned, *cluster)
            })
            .collect();
        assert!(!expected.is_empty());
        assert_eq!(unowned, expected);

        // A page packs whichever of its clusters is claimed last, and so does
        // a partial last page, claimed or read.
        let end = (length * 8) as u32 + 2;
        let last_page = end - 77 * 8;
        let mut filled = ClusterBits::zeroed(length).unwrap();
        for cluster in (2..(PAGE * 8) as u32 + 2)
            .rev()
            .chain((last_page..end).rev())
        {
            assert_eq!(filled.claim(cluster).unwrap(), Some(false));
        }
        assert_eq!(mixed(&filled), 0);
        assert_eq!(filled.count((length * 8) as u32), ((PAGE + 77) * 8) as u64);
        let mut read = ClusterBits::with_capacity(length).unwrap();
        let mut flat = vec![0; 4 * PAGE];
        flat.extend([0xff; 77]);
        for piece in flat.chunks(700) {
            read.append(piece).unwrap();
        }
        assert_eq!(mixed(&read), 0);
        let mut read = ClusterBits::with_capacity(length).unwrap();
        for piece in flat.chunks(PAGE) {
            read.append(piece).unwrap();
        }
        assert_eq!(mixed(&read), 0);
        assert_eq!(read.byte(length - 1), 0xff);
        assert_eq!(read.reserved_byte(8), Some((4 * PAGE, 0xff)));
    }
}
