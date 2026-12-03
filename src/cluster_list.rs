//! An ordered list of clusters that packs the parts in consecutive order.
//!
//! A chain may have millions of clusters, and most chains are consecutive for
//! most of their length. The list holds runs of them while that takes no more
//! memory than one number per cluster would, and one number per cluster from
//! then on. It never holds more heap than the plain list of its maximum length.

/// Runs held in the list itself, so a scattered start costs no heap.
const INLINE: usize = 16;

/// A heap allocation the machine refused.
#[derive(Debug)]
pub(crate) struct Refused;

pub(crate) struct ClusterList {
    /// The first runs: the index of a run's first cluster, and that cluster.
    inline: [(u32, u32); INLINE],
    /// How many runs there are, here and in `words`. Not used once `plain`.
    runs: usize,
    /// Two numbers for each run past [`INLINE`], or each cluster if `plain`.
    words: Vec<u32>,
    plain: bool,
    length: usize,
    maximum: usize,
}

impl ClusterList {
    /// An empty list that will hold at most `maximum` clusters.
    pub(crate) fn new(maximum: usize) -> Self {
        Self {
            inline: [(0, 0); INLINE],
            runs: 0,
            words: Vec::new(),
            plain: false,
            length: 0,
            maximum,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.length
    }

    fn run(&self, index: usize) -> (u32, u32) {
        match index.checked_sub(INLINE) {
            None => self.inline[index],
            Some(index) => (self.words[index * 2], self.words[index * 2 + 1]),
        }
    }

    /// Makes room for `needed` numbers, and never for more than the maximum.
    fn reserve(&mut self, needed: usize) -> Result<(), Refused> {
        let capacity = self.words.capacity();
        if needed > self.maximum {
            return Err(Refused);
        }
        if needed > capacity {
            let wanted = capacity.saturating_mul(2).max(64).min(self.maximum);
            self.words
                .try_reserve_exact(wanted.max(needed) - self.words.len())
                .map_err(|_| Refused)?;
        }
        Ok(())
    }

    /// Adds a cluster, or refuses when there is no memory or no room left.
    pub(crate) fn push(&mut self, cluster: u32) -> Result<(), Refused> {
        if self.length >= self.maximum {
            return Err(Refused);
        }
        let index = u32::try_from(self.length).map_err(|_| Refused)?;
        if self.plain {
            self.reserve(self.length + 1)?;
            self.words.push(cluster);
        } else if !self.continues(index, cluster) {
            if self.runs < INLINE {
                self.inline[self.runs] = (index, cluster);
                self.runs += 1;
            } else {
                let start = (self.runs - INLINE) * 2;
                // A run whose place in `words` is past its first cluster's
                // index would be overwritten by `unpack` before it is read.
                if start > self.length || start + 2 > self.maximum {
                    self.unpack()?;
                    self.words.push(cluster);
                } else {
                    self.reserve(start + 2)?;
                    self.words.extend([index, cluster]);
                    self.runs += 1;
                }
            }
        }
        self.length += 1;
        Ok(())
    }

    /// Whether `cluster` at `index` is the next one of the last run.
    fn continues(&self, index: u32, cluster: u32) -> bool {
        self.runs.checked_sub(1).is_some_and(|last| {
            let (start, first) = self.run(last);
            first.checked_add(index - start) == Some(cluster)
        })
    }

    /// Writes every run out as clusters, in place, with room for one more.
    fn unpack(&mut self) -> Result<(), Refused> {
        self.reserve(self.length + 1)?;
        // The runs may take a little more than the clusters, until they are read.
        self.words.resize(self.length.max(self.words.len()), 0);
        let mut end = self.length;
        // Last run first: each is at or before the place it is written to.
        for index in (0..self.runs).rev() {
            let (start, first) = self.run(index);
            for place in (start as usize..end).rev() {
                self.words[place] = first + (place - start as usize) as u32;
            }
            end = start as usize;
        }
        self.words.truncate(self.length);
        self.plain = true;
        Ok(())
    }

    pub(crate) fn get(&self, index: usize) -> Option<u32> {
        if index >= self.length {
            return None;
        }
        if self.plain {
            return Some(self.words[index]);
        }
        let (mut low, mut high) = (0, self.runs);
        while high - low > 1 {
            let middle = low + (high - low) / 2;
            if self.run(middle).0 as usize <= index {
                low = middle;
            } else {
                high = middle;
            }
        }
        let (start, first) = self.run(low);
        Some(first + (index - start as usize) as u32)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let mut run = 0;
        (0..self.length).map(move |index| {
            if self.plain {
                return self.words[index];
            }
            if run + 1 < self.runs && self.run(run + 1).0 as usize == index {
                run += 1;
            }
            let (start, first) = self.run(run);
            first + (index - start as usize) as u32
        })
    }

    /// Keeps the first `length` clusters, or all of a shorter list. It needs
    /// no memory.
    pub(crate) fn truncate(&mut self, length: usize) {
        if length >= self.length {
            return;
        }
        self.length = length;
        if self.plain {
            self.words.truncate(length);
            return;
        }
        while self.runs > 0 && self.run(self.runs - 1).0 as usize >= length {
            self.runs -= 1;
        }
        self.words.truncate(self.runs.saturating_sub(INLINE) * 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs of every length from one, in order and scattered, at the start and
    /// after it, and the highest cluster numbers.
    fn samples() -> Vec<Vec<u32>> {
        let scattered = (0..3079).map(|index| (index * 7919) % 100_003 + 2);
        let pairs = (0..900u32).flat_map(|index| [index * 5 + 2, index * 5 + 3]);
        let late = (2..1500).chain((0..1200).map(|index| 90_000 - index * 2));
        let early = (0..200).map(|index| index * 3 + 2).chain(5000..9000);
        // Runs that shrink until they cost as much as a plain list.
        let shrinking = (1..60u32).rev().flat_map(|length| {
            let first = length * 1000;
            first..first + length
        });
        let mixed = (0..2000u32).map(|index| index * (1 + index / 7 % 3) + 2);
        vec![
            Vec::new(),
            vec![9],
            (5..1029).collect(),
            (2..4099).collect(),
            scattered.collect(),
            pairs.collect(),
            late.collect(),
            early.collect(),
            shrinking.chain((2..3000).rev()).collect(),
            mixed.collect(),
            (u32::MAX - 2048..=u32::MAX).collect(),
            (2..2050).rev().collect(),
        ]
    }

    fn list(clusters: &[u32], maximum: usize) -> ClusterList {
        let mut list = ClusterList::new(maximum);
        for cluster in clusters {
            list.push(*cluster).unwrap();
            assert!(list.words.capacity() <= maximum);
        }
        list
    }

    #[test]
    fn a_list_holds_what_a_plain_one_holds() {
        for clusters in samples() {
            for maximum in [clusters.len(), usize::MAX] {
                let mut list = list(&clusters, maximum);
                assert_eq!(list.len(), clusters.len());
                assert!(list.iter().eq(clusters.iter().copied()));
                for index in 0..clusters.len() + 2 {
                    assert_eq!(list.get(index), clusters.get(index).copied());
                }
                assert!(maximum == usize::MAX || list.push(7).is_err());
            }
        }
        a_cut_list_holds_its_start_and_grows_again();
        a_list_in_order_holds_no_heap();
    }

    fn a_cut_list_holds_its_start_and_grows_again() {
        for clusters in samples() {
            for cut in [0, 1, 15, 16, 17, 70, 1023, 1024, 2053] {
                let maximum = clusters.len() + 2048;
                let (mut list, mut plain) = (list(&clusters, maximum), clusters.clone());
                let capacity = list.words.capacity();
                list.truncate(cut);
                plain.truncate(cut);
                assert_eq!(list.words.capacity(), capacity);
                assert!(list.iter().eq(plain.iter().copied()), "cut at {cut}");
                for cluster in (40..1064).chain((2..1026).rev()) {
                    list.push(cluster).unwrap();
                    plain.push(cluster);
                }
                assert!(list.iter().eq(plain), "grown after {cut}");
            }
        }
    }

    fn a_list_in_order_holds_no_heap() {
        let list = list(&(2..9000).collect::<Vec<_>>(), usize::MAX);
        assert_eq!(list.words.capacity(), 0);
    }
}
