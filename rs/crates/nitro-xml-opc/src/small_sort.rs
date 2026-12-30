// SPDX-License-Identifier: MIT
//! Stable sorts that share one compiled sort.
//!
//! The standard sort is compiled again for every element type and comparison, at about 6 KB of WASM each; with a
//! hundred call sites that was over a megabyte of the engine's download. These sort a list of positions through one
//! shared sort and then move the items, so a call site costs a few hundred bytes. The order is the standard stable
//! sort's. Use the standard one where the list can hold a sheet's worth of numbers and the sort itself is the work.

use std::cmp::Ordering;

/// The standard `sort`, `sort_by` and `sort_by_key`, without a compiled copy each.
pub trait SmallSort<T> {
    fn small_sort(&mut self)
    where
        T: Ord;
    fn small_sort_by(&mut self, compare: impl FnMut(&T, &T) -> Ordering);
    fn small_sort_by_key<K: Ord>(&mut self, key: impl FnMut(&T) -> K);
}

impl<T> SmallSort<T> for [T] {
    fn small_sort(&mut self)
    where
        T: Ord,
    {
        self.small_sort_by(T::cmp);
    }

    fn small_sort_by(&mut self, mut compare: impl FnMut(&T, &T) -> Ordering) {
        if self.len() < 2 {
            return;
        }
        let mut order = positions(self.len(), &mut |a, b| compare(&self[a], &self[b]));
        // Each place takes the item from the position listed for it, one cycle of moves at a time.
        for start in 0..order.len() {
            let mut at = start;
            while order[at] != start {
                let from = std::mem::replace(&mut order[at], at);
                self.swap(at, from);
                at = from;
            }
            order[at] = at;
        }
    }

    fn small_sort_by_key<K: Ord>(&mut self, mut key: impl FnMut(&T) -> K) {
        self.small_sort_by(|a, b| key(a).cmp(&key(b)));
    }
}

#[inline(never)]
fn positions(len: usize, compare: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<usize> {
    let mut order: Vec<usize> = (0..len).collect();
    order.sort_by(|&a, &b| compare(a, b));
    order
}

#[cfg(test)]
mod tests {
    use super::SmallSort;

    #[test]
    fn sorts_as_the_standard_stable_sort_does() {
        // Catches: items landing in the wrong place when the moves form several cycles, or equal keys changing order.
        let mut seed = 7u64;
        for len in [0usize, 1, 2, 3, 19, 21, 64, 1000] {
            for keys in [2u64, 5, 1 << 40] {
                let items: Vec<(u64, String)> = (0..len)
                    .map(|i| {
                        seed = seed
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        ((seed >> 20) % keys, i.to_string())
                    })
                    .collect();
                let (mut ours, mut std) = (items.clone(), items);
                ours.small_sort_by_key(|x| x.0);
                std.sort_by_key(|x| x.0);
                assert_eq!(ours, std, "{len} items, {keys} keys");
                ours.small_sort_by(|a, b| b.0.cmp(&a.0));
                std.sort_by_key(|x| std::cmp::Reverse(x.0));
                assert_eq!(ours, std, "{len} items, {keys} keys, downwards");
                ours.small_sort();
                std.sort();
                assert_eq!(ours, std, "{len} items, {keys} keys, whole");
            }
        }
    }
}
