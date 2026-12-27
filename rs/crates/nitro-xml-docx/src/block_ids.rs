// SPDX-License-Identifier: MIT
//! Block ids of an opened document are positions: the nth top-level block is `p<n>` or `t<n>`, and a
//! table cell's paragraphs start with their table's id (`t<n>-r0c1-p0`). When an edit adds or removes a
//! paragraph, every later block's id moves.

use serde_json::Value;

/// `removed` blocks before block `from` became `inserted` blocks: what the later ids turn into.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockIdShift {
    pub(crate) from: usize,
    pub(crate) removed: usize,
    pub(crate) inserted: usize,
}

impl BlockIdShift {
    /// The new id of the block (or cell paragraph) called `id`, when it moves.
    pub(crate) fn shifted(&self, id: &str) -> Option<String> {
        if self.removed == self.inserted {
            return None;
        }
        let digits = id
            .strip_prefix('p')
            .or_else(|| id.strip_prefix('t'))?
            .split('-')
            .next()?;
        let n: usize = digits.parse().ok()?;
        if n < self.from {
            return None;
        }
        Some(format!(
            "{}{}{}",
            &id[..1],
            n - self.removed + self.inserted,
            &id[1 + digits.len()..]
        ))
    }

    /// Move the block ids inside a block of the model, the layout input or a laid-out page. Runs and
    /// lines hold none, so they are skipped.
    pub(crate) fn apply(&self, value: &mut Value) {
        match value {
            Value::Object(o) => {
                for (key, v) in o.iter_mut() {
                    match (key.as_str(), v) {
                        ("runs" | "lines", _) => {}
                        ("id" | "blockId" | "endsAtBlockId", Value::String(id)) => {
                            if let Some(new) = self.shifted(id) {
                                *id = new;
                            }
                        }
                        (_, v @ (Value::Array(_) | Value::Object(_))) => self.apply(v),
                        _ => {}
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|v| self.apply(v)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ids_of_later_blocks_move() {
        // Catches: Enter leaving the ids of the paragraphs after it on their old positions, or moving
        // an id that is not a position (a comment, a bookmark called "p-value").
        let shift = BlockIdShift {
            from: 4,
            removed: 1,
            inserted: 2,
        };
        assert_eq!(shift.shifted("p4").as_deref(), Some("p5"));
        assert_eq!(shift.shifted("t10-r0c1-p0").as_deref(), Some("t11-r0c1-p0"));
        assert_eq!(shift.shifted("p3"), None);
        for other in ["p-value", "7", "", "pp5", "p5x"] {
            assert_eq!(shift.shifted(other), None, "{other}");
        }
    }
}
