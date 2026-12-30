// SPDX-License-Identifier: MIT
//! Room for a chart's words, shared by the shared painter's live path and PowerPoint's chart view model: a legend that
//! takes the space its text needs, category labels that wrap or turn before they are cut, and data labels moved off each
//! other. Widths come from the caller; [`words_width`] is the one to use for whole words.
//!
//! What Office does by default is the target: a legend keeps its own space unless `c:overlay` is set, entries flow into
//! as many rows as they need, category labels wrap at spaces, else turn 45 degrees, else thin out.

/// A line box as a fraction of the font size.
use nitro_xml_opc::small_sort::SmallSort;

pub const LINE: f64 = 1.2;
/// The part of the chart a legend may take: across for a side legend, down for one above or below the plot.
pub const LEGEND_SHARE: f64 = 0.4;
/// Office breaks a category label into at most this many lines before it turns the labels.
const MAX_CATEGORY_LINES: usize = 3;
/// More labels than this are left where they are: moving them apart would only shuffle a solid block of text.
const MAX_SEPARATED: usize = 400;

/// Widths of the characters from space to `~` in Calibri, the font Office charts are set in, in thousandths of an em.
#[rustfmt::skip]
const CALIBRI: [u16; 95] = [
    226, 326, 401, 498, 507, 715, 682, 221, 303, 303, 498, 498, 250, 306, 252, 386,
    507, 507, 507, 507, 507, 507, 507, 507, 507, 507, 268, 268, 498, 498, 498, 463,
    894, 579, 544, 533, 615, 488, 459, 631, 623, 252, 319, 520, 420, 855, 646, 662,
    517, 673, 543, 459, 487, 642, 567, 890, 519, 487, 468, 307, 386, 307, 498, 498,
    291, 479, 525, 423, 525, 498, 305, 471, 525, 229, 239, 455, 229, 799, 525, 527,
    525, 525, 349, 391, 335, 525, 452, 715, 433, 453, 395, 314, 460, 314, 498,
];

/// How wide `text` is at `size`, to tell whether it fits: Calibri's own widths, a tenth more for another `family`
/// (Arial, Helvetica and Aptos all set wider). An average per letter is off by a quarter for a word like "Category".
pub fn words_width(text: &str, size: f64, family: Option<&str>) -> f64 {
    let em: f64 = text
        .chars()
        .map(|c| match c as u32 {
            code @ 0x20..=0x7e => f64::from(CALIBRI[code as usize - 0x20]) / 1000.0,
            0x300..=0x36f => 0.0,
            0x1100..=0x11ff
            | 0x2e80..=0xa4cf
            | 0xac00..=0xd7af
            | 0xf900..=0xfaff
            | 0xff00..=0xff60
            | 0x1f300..=0x1faff => 1.0,
            _ => 0.53,
        })
        .sum();
    let narrow = family.is_none_or(|f| {
        let f = f.trim_start_matches(['"', '\'']).to_ascii_lowercase();
        f.starts_with("calibri") || f.starts_with("carlito")
    });
    em * size * if narrow { 1.0 } else { 1.1 }
}

/// `text` broken at spaces into lines no wider than `max`; a longer word keeps a line to itself.
pub fn wrap_words(text: &str, max: f64, width: &mut dyn FnMut(&str) -> f64) -> Vec<String> {
    if width(text) <= max {
        return vec![text.to_owned()];
    }
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        if let Some(last) = lines.last_mut() {
            let joined = format!("{last} {word}");
            if width(&joined) <= max {
                *last = joined;
                continue;
            }
        }
        lines.push(word.to_owned());
    }
    if lines.is_empty() {
        lines.push(text.to_owned());
    }
    lines
}

/// `text` cut to `max` with an ellipsis, or as it is when it fits.
pub fn cut_to(text: &str, max: f64, width: &mut dyn FnMut(&str) -> f64) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let trial: String = chars[..mid].iter().chain(&['…']).collect();
        if width(&trial) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo.max(1).min(chars.len())]
        .iter()
        .chain(&['…'])
        .collect()
}

/// The rectangle a legend is laid out in: `(x, y, width, height)`.
pub type Area = (f64, f64, f64, f64);

/// One legend entry: where its key starts, and the baseline of its first line of text.
#[derive(Clone, Debug, PartialEq)]
pub struct LegendItem {
    /// The entry's place in the caller's list.
    pub index: usize,
    pub x: f64,
    pub baseline: f64,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LegendPlan {
    pub items: Vec<LegendItem>,
    /// Everything the legend draws.
    pub bounds: Area,
    /// What the plot area gives up on the legend's side.
    pub reserve: f64,
}

/// How a legend's text is drawn, and how much of the area it may take.
#[derive(Clone, Copy, Debug)]
pub struct LegendText {
    pub size: f64,
    /// The room from an entry's left edge to its text.
    pub key: f64,
    /// [`LEGEND_SHARE`], or 1 for a legend that has the area to itself.
    pub share: f64,
}

impl LegendText {
    pub fn new(size: f64, key: f64) -> Self {
        Self {
            size,
            key,
            share: LEGEND_SHARE,
        }
    }
}

/// Lay out a legend. `position` is `c:legendPos`.
pub fn legend_plan(
    labels: &[String],
    position: &str,
    (ax, ay, aw, ah): Area,
    LegendText { size, key, share }: LegendText,
    width: &mut dyn FnMut(&str) -> f64,
) -> LegendPlan {
    let line = size * LINE;
    let row_gap = size * 0.25;
    let pad = size * 0.3;
    let flat = matches!(position, "t" | "b");
    let text_cap = if flat {
        (aw - key - pad * 2.0).max(size)
    } else {
        (aw * share - key - pad).max(size)
    };
    // (lines, width of the entry with its key)
    let entries: Vec<(Vec<String>, f64)> = labels
        .iter()
        .map(|label| {
            let mut lines = wrap_words(label, text_cap, width);
            for l in &mut lines {
                *l = cut_to(l, text_cap, width);
            }
            let widest = lines.iter().map(|l| width(l)).fold(0.0, f64::max);
            (lines, key + widest)
        })
        .collect();
    let height = |lines: &[String]| lines.len() as f64 * line + row_gap;
    let first = size * 0.95 + row_gap / 2.0;
    let mut items: Vec<LegendItem> = Vec::new();
    if !flat {
        let widest = entries.iter().map(|e| e.1).fold(0.0, f64::max);
        // Entries that don't fit under each other are left out, as Office leaves them out.
        let mut total = 0.0;
        let shown = entries
            .iter()
            .take_while(|(lines, _)| {
                total += height(lines);
                total <= ah + row_gap
            })
            .count();
        let total: f64 = entries[..shown].iter().map(|e| height(&e.0)).sum();
        let x = if position == "l" {
            ax + pad
        } else {
            ax + aw - widest - pad
        };
        let top = if position == "tr" {
            ay
        } else {
            ay + (ah - total).max(0.0) / 2.0
        };
        let mut y = top;
        for (index, (lines, _)) in entries.into_iter().take(shown).enumerate() {
            let step = height(&lines);
            items.push(LegendItem {
                index,
                x,
                baseline: y + first,
                lines,
            });
            y += step;
        }
        return LegendPlan {
            items,
            bounds: (x, top, widest, total),
            reserve: widest + pad * 2.0 + 8.0,
        };
    }

    // Above or below the plot: one row when it fits, columns when they need no more rows than a free flow, else a flow.
    let gap = size;
    let n = entries.len();
    let mut rows: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut start, mut used) = (0, 0.0);
    for (i, (_, w)) in entries.iter().enumerate() {
        let with = if i == start { *w } else { used + gap + w };
        if i > start && with > aw {
            rows.push(start..i);
            (start, used) = (i, *w);
        } else {
            used = with;
        }
    }
    if start < n {
        rows.push(start..n);
    }
    let widest = entries.iter().map(|e| e.1).fold(0.0, f64::max);
    let columns = (((aw + gap) / (widest + gap)).floor() as usize).max(1);
    let grid = rows.len() > 1 && columns > 1 && n.div_ceil(columns) <= rows.len();
    if grid {
        rows = (0..n)
            .step_by(columns)
            .map(|s| s..(s + columns).min(n))
            .collect();
    }
    let row_height = |r: &std::ops::Range<usize>| {
        entries[r.clone()]
            .iter()
            .map(|e| height(&e.0))
            .fold(0.0, f64::max)
    };
    let mut total = 0.0;
    let mut shown = 0;
    for r in &rows {
        let h = row_height(r);
        if shown > 0 && total + h > ah * share {
            break;
        }
        total += h;
        shown += 1;
    }
    rows.truncate(shown);
    let top = if position == "t" { ay } else { ay + ah - total };
    let (mut left, mut right) = (ax + aw, ax);
    let mut y = top;
    for r in &rows {
        let row_w = if grid {
            columns as f64 * (widest + gap) - gap
        } else {
            entries[r.clone()].iter().map(|e| e.1 + gap).sum::<f64>() - gap
        };
        let mut x = ax + (aw - row_w).max(0.0) / 2.0;
        for index in r.clone() {
            let (lines, w) = &entries[index];
            items.push(LegendItem {
                index,
                x,
                baseline: y + first,
                lines: lines.clone(),
            });
            left = left.min(x);
            right = right.max(x + w);
            x += if grid { widest } else { *w } + gap;
        }
        y += row_height(r);
    }
    LegendPlan {
        items,
        bounds: (left.min(right), top, (right - left).max(0.0), total),
        reserve: total + pad,
    }
}

/// The most of a chart's height that its category labels may take.
pub const CATEGORY_SHARE: f64 = 0.45;

/// How the labels along the bottom (or top) of a chart are drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct CategoryPlan {
    /// Every label, broken into lines.
    pub lines: Vec<Vec<String>>,
    /// Degrees; 0 for upright text.
    pub angle: f64,
    /// Every n-th label is drawn.
    pub step: usize,
    /// How far the labels reach from the first line's top.
    pub height: f64,
}

/// What the file says of the labels.
#[derive(Clone, Copy, Debug, Default)]
pub struct CategoryAsk {
    /// `c:tickLblSkip`.
    pub skip: Option<usize>,
    /// The text's own rotation in degrees (`a:bodyPr rot`); `None` leaves it to the chart.
    pub angle: Option<f64>,
    /// How far the first and the last label may stand out of their own slots.
    pub ends: f64,
}

/// The rotation a `c:txPr` gives its text in degrees, or `None` when it leaves it to the chart (no `rot`, or Office's
/// -1000 degrees for "automatic").
pub fn text_turn(text: Option<&nitro_xml_opc::chart::ChartTextBody>) -> Option<f64> {
    let body = text?.source_xml.as_deref()?.split("bodyPr").nth(1)?;
    let rot = body.split('>').next()?.split(" rot=\"").nth(1)?;
    let degrees = rot.split('"').next()?.parse::<f64>().ok()? / 60_000.0;
    (degrees.abs() <= 90.0).then_some(degrees)
}

/// Fit category labels into slots `pitch` wide and at most `room` high.
pub fn category_plan(
    labels: &[String],
    pitch: f64,
    room: f64,
    size: f64,
    ask: CategoryAsk,
    width: &mut dyn FnMut(&str) -> f64,
) -> CategoryPlan {
    let line = size * LINE;
    let one = |labels: &[String]| labels.iter().map(|l| vec![l.clone()]).collect::<Vec<_>>();
    let widths: Vec<f64> = labels.iter().map(|l| width(l)).collect();
    let skip = ask.skip.unwrap_or(1).max(1);
    let clear = |step: usize| {
        let shown: Vec<f64> = widths.iter().copied().step_by(step).collect();
        let ends = [shown.first(), shown.last()];
        ends.into_iter()
            .flatten()
            .all(|w| w / 2.0 <= pitch / 2.0 + ask.ends)
            && shown
                .windows(2)
                .all(|w| (w[0] + w[1]) / 2.0 + size * 0.2 <= pitch * step as f64)
    };
    let forced = ask.angle.filter(|a| a.abs() > 1.0);
    if forced.is_none() {
        if clear(skip) {
            return CategoryPlan {
                lines: one(labels),
                angle: 0.0,
                step: skip,
                height: line,
            };
        }
        let slot = pitch * skip as f64 - size * 0.3;
        let lines: Vec<Vec<String>> = labels.iter().map(|l| wrap_words(l, slot, width)).collect();
        let tallest = lines.iter().step_by(skip).map(Vec::len).max().unwrap_or(1);
        let fits = lines
            .iter()
            .step_by(skip)
            .flatten()
            .all(|l| width(l) <= slot);
        if fits && tallest <= MAX_CATEGORY_LINES && tallest as f64 * line <= room.max(line) {
            return CategoryPlan {
                lines,
                angle: 0.0,
                step: skip,
                height: tallest as f64 * line,
            };
        }
        if ask.angle.is_some() {
            // Kept upright by the file: thin out until the ones left clear each other.
            let step = (skip..=labels.len().max(skip))
                .find(|s| clear(*s))
                .unwrap_or(labels.len().max(1));
            return CategoryPlan {
                lines: one(labels),
                angle: 0.0,
                step,
                height: line,
            };
        }
    }
    let angle = forced.unwrap_or(-45.0).clamp(-90.0, 90.0);
    let turn = angle.to_radians();
    let need = size * 1.4 * turn.sin().abs().max(0.2).recip() * std::f64::consts::FRAC_1_SQRT_2;
    let step = match ask.skip {
        Some(s) => s.max(1),
        None => ((need / pitch.max(0.1)).ceil() as usize).max(1),
    };
    let longest = widths.iter().copied().step_by(step).fold(0.0, f64::max);
    let rise = turn.sin().abs().max(0.05) * 1.018_234;
    let height = (longest * rise + size).min(room.max(size * 3.0));
    let cap = (height - size) / rise;
    let lines = labels
        .iter()
        .map(|l| vec![cut_to(l, cap + 0.5, width)])
        .collect();
    CategoryPlan {
        lines,
        angle,
        step,
        height,
    }
}

/// A data label's box, by its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl LabelBox {
    fn hits(&self, o: &LabelBox) -> bool {
        (self.x - o.x).abs() < (self.w + o.w) / 2.0 - 0.5
            && (self.y - o.y).abs() < (self.h + o.h) / 2.0 - 0.5
    }
}

/// Keep every label inside `bounds`, then move one that covers another up or down by the least
/// that clears it. A label with no free place within a few lines stays where the chart puts it: nothing is ever dropped.
pub fn separate(boxes: &mut [LabelBox], (left, top, w, h): Area) {
    for b in boxes.iter_mut() {
        if b.w < w {
            b.x = b.x.clamp(left + b.w / 2.0, left + w - b.w / 2.0);
        }
        if b.h < h {
            b.y = b.y.clamp(top + b.h / 2.0, top + h - b.h / 2.0);
        }
    }
    if boxes.len() > MAX_SEPARATED {
        return;
    }
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.small_sort_by(|a, b| boxes[*a].x.total_cmp(&boxes[*b].x).then(a.cmp(b)));
    let mut placed: Vec<LabelBox> = Vec::with_capacity(boxes.len());
    for i in order {
        let b = boxes[i];
        let near: Vec<LabelBox> = placed
            .iter()
            .filter(|p| (p.x - b.x).abs() < (p.w + b.w) / 2.0)
            .copied()
            .collect();
        if near.iter().any(|p| p.hits(&b)) {
            let best = near
                .iter()
                .flat_map(|p| {
                    let clear = (p.h + b.h) / 2.0;
                    [p.y - clear, p.y + clear]
                })
                .filter(|y| {
                    (y - b.y).abs() <= b.h * 3.0
                        && *y >= top + b.h / 2.0
                        && *y <= top + h - b.h / 2.0
                })
                .filter(|y| !near.iter().any(|p| p.hits(&LabelBox { y: *y, ..b })))
                // Up before down when both are as near.
                .min_by(|p, q| {
                    let far = |y: &f64| (y - b.y).abs() + if *y > b.y { 0.01 } else { 0.0 };
                    far(p).total_cmp(&far(q))
                });
            if let Some(y) = best {
                boxes[i].y = y;
            }
        }
        placed.push(boxes[i]);
    }
}

#[cfg(test)]
#[path = "label_fit_tests.rs"]
mod tests;
