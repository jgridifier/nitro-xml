// SPDX-License-Identifier: MIT
//! The Layout tab: page setup of the section the caret is in.

use serde_json::{json, Value};

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::{esc, OfficeEffect};

pub(super) const ITEMS: &[Item] = &[
    ("layout.margins", "Margins"),
    ("layout.orientation", "Orientation"),
    ("layout.size", "Size"),
    ("layout.columns", "Columns"),
];

/// Word's Margins gallery, `(name, top, right, bottom, left)` in twips.
const MARGINS: &[(&str, i64, i64, i64, i64)] = &[
    ("normal", 1440, 1440, 1440, 1440),
    ("narrow", 720, 720, 720, 720),
    ("moderate", 1440, 1080, 1440, 1080),
    ("wide", 1440, 2880, 1440, 2880),
];

/// The papers in Word's Size gallery, upright, in twips.
const PAPERS: &[(&str, i64, i64)] = &[
    ("letter", 12240, 15840),
    ("tabloid", 15840, 24480),
    ("legal", 12240, 20160),
    ("executive", 10440, 15120),
    ("a3", 16838, 23811),
    ("a4", 11906, 16838),
    ("a5", 8391, 11906),
    ("b4", 14570, 20636),
    ("b5", 10318, 14570),
];

/// Twips the printed page may measure on a side (`ST_TwipsMeasure` as Word limits it: 22 inches).
const PAGE_MAX: i64 = 31680;

impl DocxState {
    /// The section the caret is in: what a package op names it by (the `paraId` of the paragraph that ends it, `null`
    /// for the last one) and its properties as the page was laid out.
    pub(crate) fn caret_section(&self) -> Option<(Value, &Value)> {
        if let Some(index) = self.story_section() {
            let sections = self.session.model.sections.as_ref()?;
            let here = sections.get(index)?;
            let end = here
                .get("endsAtBlockId")
                .filter(|_| index + 1 < sections.len());
            let mut blocks = self.session.model.blocks.iter();
            let anchor = end.and_then(|id| blocks.find(|b| b.get("id") == Some(id))?.get("paraId"));
            return Some((anchor.cloned().unwrap_or(Value::Null), here));
        }
        let host = &self.edit.as_ref()?.session.host;
        let caret = host.top_level_block_of(self.caret_block()?)?;
        let model = &self.session.model;
        let sections = model.sections.as_ref()?;
        let last = sections.len().checked_sub(1)?;
        for (i, section) in sections.iter().enumerate() {
            if i == last {
                return Some((Value::Null, section));
            }
            let id = section.get("endsAtBlockId")?;
            let end = model.blocks.iter().position(|b| b.get("id") == Some(id))?;
            if caret <= end {
                let anchor = model.blocks[end].get("paraId").cloned();
                return Some((anchor.unwrap_or(Value::Null), section));
            }
        }
        None
    }

    /// Host index of the caret's paragraph.
    pub(super) fn caret_block(&self) -> Option<usize> {
        Some(self.edit.as_ref()?.caret().block_index)
    }

    fn section_change(&mut self, label: &str, change: Value) -> Result<OfficeEffect, String> {
        let at = self.caret_section().map_or(Value::Null, |(at, _)| at);
        let mut op = change;
        op["op"] = json!("section");
        op["at"] = at;
        self.push_package_op(label, op)
    }

    pub(super) fn layout_command(
        &mut self,
        name: &str,
        arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        let arg = arg.unwrap_or("");
        Some(match name {
            "layout.margins" => match margins_arg(arg) {
                Ok((top, right, bottom, left)) => self.section_change(
                    "margins",
                    json!({ "margins": { "top": top, "right": right, "bottom": bottom, "left": left } }),
                ),
                Err(e) => Err(e),
            },
            "layout.orientation" => match arg {
                "portrait" | "landscape" => {
                    self.section_change("orientation", json!({ "orient": arg }))
                }
                _ => Err("page_setup_invalid: orientation is portrait or landscape".into()),
            },
            "layout.size" => match paper_arg(arg) {
                Ok((w, h)) => {
                    self.section_change("paper size", json!({ "size": { "w": w, "h": h } }))
                }
                Err(e) => Err(e),
            },
            "layout.columns" => match self.columns_arg(arg) {
                Ok(columns) => self.section_change("columns", json!({ "columns": columns })),
                Err(e) => Err(e),
            },
            _ => return None,
        })
    }

    /// `1`, `2`, `3`, or `left` / `right`: two columns, that one half as wide as the other.
    fn columns_arg(&self, arg: &str) -> Result<Value, String> {
        const SPACE: i64 = 720;
        match arg {
            "1" => Ok(json!({ "count": 1 })),
            "2" | "3" => Ok(json!({ "count": arg.parse::<i64>().unwrap_or(1), "space": SPACE })),
            "left" | "right" => {
                let section = self.caret_section().map(|(_, s)| s);
                let read = |key: &str, or: i64| {
                    section
                        .and_then(|s| s.get(key))
                        .and_then(Value::as_i64)
                        .unwrap_or(or)
                };
                let text = read("pageWidthTwips", 12240)
                    - read("marginLeftTwips", 1440)
                    - read("marginRightTwips", 1440);
                let narrow = ((text - SPACE) / 3).max(360);
                let wide = (text - SPACE - narrow).max(360);
                let (a, b) = if arg == "left" {
                    (narrow, wide)
                } else {
                    (wide, narrow)
                };
                Ok(json!({ "count": 2, "space": SPACE, "widths": [[a, SPACE], [b, 0]] }))
            }
            _ => Err("page_setup_invalid: columns is 1, 2, 3, left or right".into()),
        }
    }

    /// `data-wsect`: the caret's section as the Layout tab's menus check it (JSON: paper, orientation, margins, columns).
    pub(super) fn layout_state(&self) -> String {
        let Some((_, s)) = self.caret_section() else {
            return String::new();
        };
        let n = |key: &str| s.get(key).and_then(Value::as_i64).unwrap_or(0);
        let landscape = s.get("orientation").and_then(Value::as_str) == Some("landscape");
        let (w, h) = (n("pageWidthTwips"), n("pageHeightTwips"));
        let (w, h) = if landscape { (h, w) } else { (w, h) };
        let near = |a: i64, b: i64| (a - b).abs() <= 20;
        let paper = PAPERS
            .iter()
            .find(|(_, pw, ph)| near(*pw, w) && near(*ph, h))
            .map_or("", |p| p.0);
        let sides = (
            n("marginTopTwips"),
            n("marginRightTwips"),
            n("marginBottomTwips"),
            n("marginLeftTwips"),
        );
        let margins = MARGINS
            .iter()
            .find(|(_, t, r, b, l)| (*t, *r, *b, *l) == sides)
            .map_or("", |m| m.0);
        let columns = s.get("columns");
        let count = columns
            .and_then(|c| c.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(1);
        let widths = columns
            .and_then(|c| c.get("widths"))
            .and_then(Value::as_array);
        let width = |i: usize| widths?.get(i)?.get("widthTwips")?.as_i64();
        let columns = match (width(0), width(1)) {
            (Some(a), Some(b)) if count == 2 && a < b => "left".to_owned(),
            (Some(a), Some(b)) if count == 2 && a > b => "right".to_owned(),
            _ => count.to_string(),
        };
        let state = json!({
            "margins": margins,
            "sides": [sides.0, sides.1, sides.2, sides.3],
            "orientation": if landscape { "landscape" } else { "portrait" },
            "size": paper,
            "paper": [w, h],
            "columns": columns,
        });
        format!(
            "<span hidden data-wsect=\"{}\"></span>",
            esc(&state.to_string())
        )
    }
}

/// A gallery name, or `top,right,bottom,left` in inches (Custom Margins).
fn margins_arg(arg: &str) -> Result<(i64, i64, i64, i64), String> {
    if let Some((_, t, r, b, l)) = MARGINS.iter().find(|m| m.0 == arg) {
        return Ok((*t, *r, *b, *l));
    }
    match inches(arg)[..] {
        [t, r, b, l] if [t, r, b, l].iter().all(|v| (0..=PAGE_MAX).contains(v)) => Ok((t, r, b, l)),
        _ => Err(
            "page_setup_invalid: margins are a preset or four sizes in inches from 0 to 22".into(),
        ),
    }
}

/// A gallery name, or `width,height` in inches (More Paper Sizes).
fn paper_arg(arg: &str) -> Result<(i64, i64), String> {
    if let Some((_, w, h)) = PAPERS.iter().find(|p| p.0 == arg) {
        return Ok((*w, *h));
    }
    match inches(arg)[..] {
        [w, h] if [w, h].iter().all(|v| (144..=PAGE_MAX).contains(v)) => Ok((w, h)),
        _ => Err("page_setup_invalid: a paper size is a name or a width and height in inches from 0.1 to 22".into()),
    }
}

/// Comma-separated inches as twips; empty when one of them is not a number.
fn inches(arg: &str) -> Vec<i64> {
    arg.split(',')
        .map(|v| v.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect::<Option<Vec<f64>>>()
        .unwrap_or_default()
        .into_iter()
        .map(|n| (n * 1440.0).round() as i64)
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::docx::DocxState;

    const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");

    fn state() -> DocxState {
        let mut s = DocxState::open(NOTES).expect("open");
        s.ensure_edit(NOTES).expect("edit");
        s
    }

    fn run(s: &mut DocxState, id: &str) {
        s.dispatch_chrome(id)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        s.refresh_view(NOTES).expect("refresh");
    }

    #[test]
    fn page_setup_menus_change_the_caret_section_and_show_it() {
        // Catches: a Layout menu that changes nothing on screen, checks the wrong entry, or cannot be undone.
        let mut s = state();
        let before = s.layout_state();
        run(&mut s, "layout.margins=narrow");
        run(&mut s, "layout.size=a4");
        run(&mut s, "layout.orientation=landscape");
        run(&mut s, "layout.columns=left");
        let shown = s.layout_state();
        for part in ["narrow", "a4", "landscape", "left"] {
            assert!(
                shown.contains(&format!("&quot;{part}&quot;")),
                "{part} not shown: {shown}"
            );
        }
        for _ in 0..4 {
            run(&mut s, "edit.undo");
        }
        assert_eq!(s.layout_state(), before);
        assert_eq!(s.save_bytes(NOTES).expect("save"), NOTES);
    }

    #[test]
    fn a_custom_size_or_margin_out_of_range_is_refused() {
        // Catches: a typed page setup the file format cannot hold being written.
        let mut s = state();
        for bad in [
            "layout.margins=1,2,3",
            "layout.margins=a,b,c,d",
            "layout.size=0,11",
            "layout.size=99,11",
            "layout.columns=9",
        ] {
            let e = s.dispatch_chrome(bad).expect_err(bad);
            assert!(e.starts_with("page_setup_invalid: "), "{e}");
        }
        run(&mut s, "layout.margins=0.5,0.75,1,1.25");
        assert!(s.layout_state().contains("[720,1080,1440,1800]"));
    }
}
