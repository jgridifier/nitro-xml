// SPDX-License-Identifier: MIT
//! The cells a session changed ([`CellMarks`]): a set that undo steps can hold without copying it.
//!
//! Every undo step remembers which cells were marked before and after it. A paste of 100,000 rows marks them all, and as a
//! copy in each step that made every keystroke after it cost half a second and megabytes. The marks are kept as a chain
//! instead: a step holds a link of it, which names the cells marked since the link before.

use std::collections::BTreeSet;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

/// Sheet index, row, column.
pub type CellKey = (u32, u32, u32);

/// One link: the cells marked since its parent. A cell is in one link of a chain at most.
#[derive(Debug, Default)]
pub struct Link {
    parent: Option<Arc<Link>>,
    depth: usize,
    cells: Vec<CellKey>,
}

impl Drop for Link {
    /// One link after the other: dropping a long chain from within itself would run out of stack.
    fn drop(&mut self) {
        let mut next = self.parent.take();
        while let Some(link) = next {
            next = Arc::try_unwrap(link).ok().and_then(|mut l| l.parent.take());
        }
    }
}

/// The marked cells, in order. Reads as a `BTreeSet`.
#[derive(Debug, Default)]
pub struct CellMarks {
    all: BTreeSet<CellKey>,
    /// The last link, and the cells marked since.
    tail: Mutex<(Arc<Link>, Vec<CellKey>)>,
}

impl CellMarks {
    pub fn insert(&mut self, cell: CellKey) {
        if self.all.insert(cell) {
            self.tail_mut().1.push(cell);
        }
    }

    fn tail_mut(&mut self) -> &mut (Arc<Link>, Vec<CellKey>) {
        self.tail.get_mut().unwrap_or_else(|e| e.into_inner())
    }

    /// The marks as they are now, for an undo step.
    pub fn link(&self) -> Arc<Link> {
        let mut tail = self.tail.lock().unwrap_or_else(|e| e.into_inner());
        if !tail.1.is_empty() {
            let cells = std::mem::take(&mut tail.1);
            tail.0 = Arc::new(Link {
                depth: tail.0.depth + 1,
                parent: Some(Arc::clone(&tail.0)),
                cells,
            });
        }
        Arc::clone(&tail.0)
    }

    /// Back (or forward) to the marks `to` stands for. Costs what differs.
    pub fn go_to(&mut self, to: &Arc<Link>) {
        let now = self.link();
        let (mut a, mut b) = (Some(&now), Some(to));
        let mut add = Vec::new();
        // Up both chains to the link they share; what is only on this side goes, what is only on the other comes.
        while let (Some(x), Some(y)) = (a, b) {
            if Arc::ptr_eq(x, y) {
                break;
            }
            if x.depth >= y.depth {
                for cell in &x.cells {
                    self.all.remove(cell);
                }
                a = x.parent.as_ref();
            }
            if y.depth >= x.depth {
                add.push(y);
                b = y.parent.as_ref();
            }
        }
        // No link in common: the rest of both.
        if a.is_none() || b.is_none() {
            while let Some(x) = a {
                x.cells.iter().for_each(|c| {
                    self.all.remove(c);
                });
                a = x.parent.as_ref();
            }
            while let Some(y) = b {
                add.push(y);
                b = y.parent.as_ref();
            }
        }
        for link in add {
            self.all.extend(link.cells.iter().copied());
        }
        *self.tail_mut() = (Arc::clone(to), Vec::new());
    }
}

impl Clone for CellMarks {
    fn clone(&self) -> Self {
        let link = self.link();
        Self {
            all: self.all.clone(),
            tail: Mutex::new((link, Vec::new())),
        }
    }
}

impl Deref for CellMarks {
    type Target = BTreeSet<CellKey>;

    fn deref(&self) -> &Self::Target {
        &self.all
    }
}

impl FromIterator<CellKey> for CellMarks {
    fn from_iter<T: IntoIterator<Item = CellKey>>(cells: T) -> Self {
        let all: BTreeSet<CellKey> = cells.into_iter().collect();
        let first = all.iter().copied().collect();
        Self {
            all,
            tail: Mutex::new((Arc::default(), first)),
        }
    }
}

impl<'a> IntoIterator for &'a CellMarks {
    type Item = &'a CellKey;
    type IntoIter = std::collections::btree_set::Iter<'a, CellKey>;

    fn into_iter(self) -> Self::IntoIter {
        self.all.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: an undo that leaves a cell marked or loses one marked before, a redo after another branch was taken that
    // mixes the two, and marks replaced as a whole (a moved sheet) that no longer lead back to an older step.
    #[test]
    fn a_step_goes_back_and_forward_to_exactly_its_cells() {
        let mut m = CellMarks::default();
        let cells = |m: &CellMarks| m.iter().map(|c| c.1).collect::<Vec<_>>();
        let none = m.link();
        m.insert((0, 1, 0));
        m.insert((0, 2, 0));
        let two = m.link();
        m.insert((0, 2, 0));
        assert!(Arc::ptr_eq(&two, &m.link()), "nothing new was marked");
        m.insert((0, 3, 0));
        let three = m.link();
        m.go_to(&none);
        assert!(m.is_empty());
        m.go_to(&three);
        assert_eq!(cells(&m), [1, 2, 3]);

        m.go_to(&two);
        m.insert((0, 9, 0));
        let nine = m.link();
        m.go_to(&three);
        assert_eq!(cells(&m), [1, 2, 3]);
        m.go_to(&nine);
        assert_eq!(cells(&m), [1, 2, 9]);

        let mut moved: CellMarks = m.iter().map(|(s, r, c)| (s + 1, *r, *c)).collect();
        assert_eq!(moved.len(), 3);
        moved.go_to(&two);
        assert_eq!(
            moved.iter().copied().collect::<Vec<_>>(),
            [(0, 1, 0), (0, 2, 0)]
        );
    }

    // Catches: a long session's marks overflowing the stack when they are dropped.
    #[test]
    fn a_long_chain_drops() {
        let mut m = CellMarks::default();
        for row in 0..200_000 {
            m.insert((0, row, 0));
            m.link();
        }
        drop(m);
    }
}
