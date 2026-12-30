// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/layout/axis-metrics.ts; changes listed in PROVENANCE.md.

use nitro_xml_opc::small_sort::SmallSort;

#[derive(Debug, Clone)]
pub struct AxisMetrics {
    default_size: i32,
    count: u32,
    indices: Vec<u32>,
    sizes: Vec<i32>,
    prefix: Vec<i32>,
    total_delta: i32,
    /// Leading indices scrolled out of view behind a frozen band: size 0, and the offsets start
    /// again at the first index after them. A count, so a deep band costs nothing.
    hidden: u32,
    /// Raw offset of index `hidden`, subtracted from every offset.
    base: i32,
    /// A span of indices `skip.0..skip.1` taken out of the axis (print titles: the rows between the repeated ones and
    /// the page's own). Size 0, and everything after it moves up by `skipped`. Empty when `skip.0 >= skip.1`.
    skip: (u32, u32),
    /// Raw extent of the skipped span.
    skipped: i32,
}

/// The longest an axis gets, in pixels: half of what fits, so positions can be added to.
const LENGTH_MAX: i32 = i32::MAX / 2;
/// The largest one row or column: over seven times Excel's tallest row at 400%.
const SIZE_MAX: i32 = 16_384;

impl AxisMetrics {
    pub fn new(
        default_size: i32,
        count: u32,
        overrides: impl IntoIterator<Item = (u32, i32)>,
    ) -> Self {
        // Pixel positions are 32-bit: a damaged file's row a billion points high must not run past them.
        let default_size = default_size.clamp(0, LENGTH_MAX / count.max(1) as i32);
        let mut room = LENGTH_MAX - default_size * count as i32;
        let mut sorted: Vec<(u32, i32)> = overrides
            .into_iter()
            .filter(|(index, size)| *index < count && *size != default_size)
            .collect();
        sorted.small_sort_by_key(|(a, _)| *a);
        let mut indices = Vec::new();
        let mut sizes = Vec::new();
        let mut prefix = Vec::new();
        let mut delta = 0i32;
        for (index, size) in sorted {
            if indices.last() == Some(&index) {
                continue;
            }
            let size = size.clamp(0, SIZE_MAX).min(default_size + room);
            room -= size - default_size;
            indices.push(index);
            sizes.push(size);
            prefix.push(delta);
            delta += size - default_size;
        }
        Self {
            default_size,
            count,
            indices,
            sizes,
            prefix,
            total_delta: delta,
            hidden: 0,
            base: 0,
            skip: (0, 0),
            skipped: 0,
        }
    }

    /// Hides the first `hidden` indices (clamped to the count) in O(1).
    pub fn with_hidden_prefix(mut self, hidden: u32) -> Self {
        self.hidden = hidden.min(self.count);
        self.base = self.raw_start(self.hidden);
        self
    }

    /// Takes the indices `from..to` out of the axis in O(1): they have size 0 and the indices after them start where
    /// `from` did. Applies after the hidden prefix, so `from` is raised to it.
    pub fn with_skipped_span(mut self, from: u32, to: u32) -> Self {
        let from = from.max(self.hidden).min(self.count);
        let to = to.min(self.count);
        if from < to {
            self.skip = (from, to);
            self.skipped = self.raw_start(to) - self.raw_start(from);
        }
        self
    }

    fn in_skip(&self, index: u32) -> bool {
        self.skip.0 <= index && index < self.skip.1
    }

    /// Number of override segments, which stays small however deep the hidden band is.
    pub fn override_count(&self) -> usize {
        self.indices.len()
    }

    pub fn size(&self, index: u32) -> i32 {
        if index < self.hidden || self.in_skip(index) {
            0
        } else {
            self.raw_size(index)
        }
    }

    pub fn start(&self, index: u32) -> i32 {
        if index <= self.hidden {
            0
        } else {
            let gone = if self.skip.0 < self.skip.1 {
                let at = index.clamp(self.skip.0, self.skip.1);
                self.raw_start(at) - self.raw_start(self.skip.0)
            } else {
                0
            };
            self.raw_start(index) - self.base - gone
        }
    }

    pub fn total(&self) -> i32 {
        self.start(self.count)
    }

    pub fn at(&self, offset: i32) -> u32 {
        if offset <= 0 {
            return self.first_visible(0);
        }
        let last = self.count.saturating_sub(1);
        if self.skip.0 < self.skip.1 && offset >= self.start(self.skip.0) {
            return self
                .raw_at(offset + self.base + self.skipped)
                .max(self.skip.1.min(last));
        }
        self.raw_at(offset + self.base).max(self.hidden.min(last))
    }

    pub fn first_visible(&self, index: u32) -> u32 {
        let first = self.raw_first_visible(index.max(self.hidden));
        if self.in_skip(first) {
            self.raw_first_visible(self.skip.1)
        } else {
            first
        }
    }

    pub fn last_visible(&self, index: u32) -> u32 {
        let floor = self.hidden.min(self.count.saturating_sub(1));
        let last = self.raw_last_visible(index).max(floor);
        if self.in_skip(last) {
            self.raw_last_visible(self.skip.0.saturating_sub(1))
                .max(floor)
        } else {
            last
        }
    }

    fn rank(&self, index: u32) -> usize {
        let mut lo = 0usize;
        let mut hi = self.indices.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.indices[mid] < index {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    fn raw_size(&self, index: u32) -> i32 {
        if index >= self.count {
            return 0;
        }
        let k = self.rank(index);
        if k < self.indices.len() && self.indices[k] == index {
            self.sizes[k]
        } else {
            self.default_size
        }
    }

    fn raw_start(&self, index: u32) -> i32 {
        let i = index.min(self.count);
        let k = self.rank(i);
        let before = if k < self.indices.len() {
            self.prefix[k]
        } else {
            self.total_delta
        };
        (i as i32) * self.default_size + before
    }

    fn raw_total(&self) -> i32 {
        self.raw_start(self.count)
    }

    fn raw_at(&self, offset: i32) -> u32 {
        if offset <= 0 {
            return self.raw_first_visible(0);
        }
        if offset >= self.raw_total() {
            return self.raw_last_visible(self.count - 1);
        }
        let mut lo = 0usize;
        let mut hi = self.indices.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            let idx = self.indices[mid];
            let top = (idx as i32) * self.default_size + self.prefix[mid];
            if top <= offset {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo == 0 {
            return if self.default_size > 0 {
                (offset / self.default_size) as u32
            } else {
                0
            };
        }
        let k = lo - 1;
        let idx = self.indices[k];
        let top = (idx as i32) * self.default_size + self.prefix[k];
        let size = self.sizes[k];
        if offset < top + size {
            return idx;
        }
        if self.default_size <= 0 {
            return self.raw_first_visible(idx + 1);
        }
        let line = idx + 1 + ((offset - top - size) / self.default_size) as u32;
        line.min(self.count - 1)
    }

    fn raw_first_visible(&self, index: u32) -> u32 {
        for i in index..self.count {
            if self.raw_size(i) > 0 {
                return i;
            }
        }
        self.count.saturating_sub(1)
    }

    fn raw_last_visible(&self, index: u32) -> u32 {
        for i in (0..=index.min(self.count - 1)).rev() {
            if self.raw_size(i) > 0 {
                return i;
            }
        }
        0
    }
}

#[cfg(test)]
mod tests {
    use super::AxisMetrics;

    #[test]
    fn sizes_from_a_damaged_file_stay_within_reach() {
        // Catches: `ht="4294967295"` or `defaultRowHeight="1e308"` running the pixel positions over, which stopped the
        // whole workbook from opening (#882).
        for default in [20, 0, -5, i32::MAX] {
            let rows = (0..200_000).map(|r| (r, if r == 0 { i32::MIN } else { i32::MAX }));
            let m = AxisMetrics::new(default, 1_048_576, rows);
            assert!(m.total() > 0);
            assert!(m.size(1) >= m.size(0));
            assert!(m.start(200_001) >= m.start(200_000));
            assert!(m.at(i32::MAX) < 1_048_576);
        }
    }

    #[test]
    fn deep_hidden_band_is_constant_size_and_starts_at_the_origin() {
        // Catches: a frozen band hidden behind a deep origin (row 1,000,000 / column 16,000) costing one
        // override per hidden row, or its first row not being at offset 0.
        for (origin, count) in [(1_000_000u32, 1_048_576u32), (16_000, 16_384)] {
            let m = AxisMetrics::new(20, count, [(origin + 2, 0), (origin + 5, 40)])
                .with_hidden_prefix(origin);
            assert!(m.override_count() <= 2, "{}", m.override_count());
            assert_eq!(m.start(origin), 0);
            assert_eq!(m.start(origin + 1), 20);
            assert_eq!(m.start(origin + 3), 40);
            assert_eq!(m.at(0), origin);
            assert_eq!(m.at(20), origin + 1);
            assert_eq!(m.at(40), origin + 3);
            assert_eq!(m.size(origin - 1), 0);
            assert_eq!(m.size(0), 0);
            assert_eq!(m.size(origin), 20);
            assert_eq!(m.first_visible(0), origin);
            assert_eq!(m.last_visible(origin - 1), origin);
            assert_eq!(m.total(), m.start(count));
        }
    }

    #[test]
    fn a_skipped_span_closes_up_and_maps_offsets_back() {
        // Catches: print titles painted with the rows between the title rows and the page's own still taking room (the
        // page showing a gap, or the wrong rows at an offset), or the skip leaving hidden rows' sizes counted.
        let m = AxisMetrics::new(20, 100, [(2, 30), (50, 0)])
            .with_hidden_prefix(1)
            .with_skipped_span(3, 40);
        assert_eq!((m.size(0), m.size(1), m.size(2)), (0, 20, 30));
        assert_eq!((m.size(3), m.size(39), m.size(40)), (0, 0, 20));
        assert_eq!((m.start(1), m.start(2), m.start(3)), (0, 20, 50));
        assert_eq!((m.start(40), m.start(41)), (50, 70));
        assert_eq!(m.at(0), 1);
        assert_eq!(m.at(25), 2);
        assert_eq!(m.at(50), 40);
        assert_eq!(m.at(70), 41);
        assert_eq!(m.first_visible(3), 40);
        assert_eq!(m.last_visible(39), 2);
        assert_eq!(m.total(), m.start(100));
    }
}
