//! Hashes sorted with the indices of the items they are the hashes of, so that the checks a plugin's build evaluates as
//! constants find the items that share a hash, and an item by its hash, in a time that grows with the items' count
//! rather than with its square: comparing every pair of a few hundred parameters' ids takes the compiler longer than
//! its `long_running_const_eval` lint allows.

use crate::parameter::Parameter;

/// The most items `Hashes` holds, more parameters or presets than any plugin has. A check compares the items of a
/// longer list pairwise instead, which takes the compiler longer than its `long_running_const_eval` lint allows: such a
/// plugin builds only with the lint allowed, slowly.
pub(crate) const CAPACITY: usize = 16_384;

/// Up to `CAPACITY` hashes, each with the index of its item: in the order they were added until `sort` sorts them.
pub(crate) struct Hashes {
    /// Each item's hash in the upper 32 bits, its index in the lower.
    keys: [u64; CAPACITY],
    len: usize,
}

impl Hashes {
    /// No hashes.
    pub(crate) const fn new() -> Self {
        Self {
            keys: [0; CAPACITY],
            len: 0,
        }
    }

    /// The numeric ids of the parameters of `list`, sorted; none for a list of more than `CAPACITY`.
    pub(crate) const fn ids(list: &[Parameter]) -> Self {
        let mut ids = Self::new();
        if list.len() <= CAPACITY {
            let mut index = 0;
            while index < list.len() {
                ids.add(list[index].numeric_id());
                index += 1;
            }
            ids.sort();
        }
        ids
    }

    /// Adds `hash` as that of the item whose index is the count of the hashes added before.
    ///
    /// # Panics
    ///
    /// Past `CAPACITY` hashes.
    pub(crate) const fn add(&mut self, hash: u32) {
        self.keys[self.len] = ((hash as u64) << 32) | self.len as u64;
        self.len += 1;
    }

    /// How many hashes there are.
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// Sorts the hashes, those of one value by their items' indices, in a time linear in their count: a radix sort, a
    /// byte of the hash a pass.
    pub(crate) const fn sort(&mut self) {
        let mut spare = [0; CAPACITY];
        scatter(&self.keys, &mut spare, self.len, 32);
        scatter(&spare, &mut self.keys, self.len, 40);
        scatter(&self.keys, &mut spare, self.len, 48);
        scatter(&spare, &mut self.keys, self.len, 56);
    }

    /// The hash at `at`.
    pub(crate) const fn hash(&self, at: usize) -> u32 {
        (self.keys[at] >> 32) as u32
    }

    /// The index of the item whose hash is at `at`.
    pub(crate) const fn index(&self, at: usize) -> usize {
        self.keys[at] as u32 as usize
    }

    /// Where the first hash not below `hash` is, once sorted; `len` if all are below.
    pub(crate) const fn first(&self, hash: u32) -> usize {
        let key = (hash as u64) << 32;
        let (mut low, mut high) = (0, self.len);
        while low < high {
            let middle = (low + high) / 2;
            if self.keys[middle] < key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }
}

/// Moves the first `len` keys of `from` into `to`, ordered by their byte at `shift`, those of one byte in the order
/// they were in.
const fn scatter(from: &[u64; CAPACITY], to: &mut [u64; CAPACITY], len: usize, shift: u32) {
    // Each byte's count, then where its first key goes.
    let mut starts = [0usize; 256];
    let mut at = 0;
    while at < len {
        starts[(from[at] >> shift) as usize & 0xFF] += 1;
        at += 1;
    }
    let (mut byte, mut start) = (0, 0);
    while byte < starts.len() {
        let count = starts[byte];
        starts[byte] = start;
        start += count;
        byte += 1;
    }
    at = 0;
    while at < len {
        let byte = (from[at] >> shift) as usize & 0xFF;
        to[starts[byte]] = from[at];
        starts[byte] += 1;
        at += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted_hashes_keep_the_order_of_the_items_of_one_hash() {
        let mut hashes = Hashes::new();
        for hash in [0x7FFF_FFFF, 3, 0x0100_0000, 3, 0, 0x7FFF_FFFF, 0x0000_0100] {
            hashes.add(hash);
        }
        hashes.sort();
        let sorted: Vec<(u32, usize)> = (0..hashes.len())
            .map(|at| (hashes.hash(at), hashes.index(at)))
            .collect();
        assert_eq!(
            sorted,
            [
                (0, 4),
                (3, 1),
                (3, 3),
                (0x0000_0100, 6),
                (0x0100_0000, 2),
                (0x7FFF_FFFF, 0),
                (0x7FFF_FFFF, 5)
            ]
        );
        assert_eq!(hashes.first(3), 1);
        assert_eq!(hashes.first(4), 3);
        assert_eq!(hashes.first(0x7FFF_FFFF), 5);
        assert_eq!(hashes.first(u32::MAX), 7);
    }
}
