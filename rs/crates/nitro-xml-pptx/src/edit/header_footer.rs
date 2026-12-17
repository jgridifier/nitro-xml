// SPDX-License-Identifier: MIT
//! Insert > Header & Footer (#1428): the date, slide number and footer placeholders of a slide.
//!
//! Turning one on puts the slide's layout placeholder on the slide, as PowerPoint does: a slide number, and a date that
//! updates, copy the layout's shape (with its `a:fld`), so the number and the date stay live; a fixed date and the
//! footer text are written as text in a placeholder of the same type. Turning one off removes it from the slide.

use super::host::{
    unused_element_id, CloneOrigin, EditableElement, LoadedPh, PlaceholderSnap, PptxHost,
};

/// What the date placeholder shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderFooterDate {
    /// The layout's date field, which PowerPoint updates.
    Auto,
    /// This text, as typed.
    Fixed(String),
}

/// The Header & Footer dialog's choices for a slide. `None` (or `false`) turns the placeholder off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderFooter {
    pub date: Option<HeaderFooterDate>,
    pub slide_number: bool,
    pub footer: Option<String>,
}

/// What a slide shows now: the state the dialog opens with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderFooterState {
    pub date: Option<HeaderFooterDate>,
    pub slide_number: bool,
    pub footer: Option<String>,
}

/// The header/footer placeholder kind `el` is (`dt`, `ftr`, `sldnum`), lower case.
fn kind_of(el: &EditableElement) -> Option<String> {
    let t = el
        .placeholder
        .as_ref()
        .map(|p| p.type_.clone())
        .or_else(|| el.loaded_ph.as_ref().and_then(|p| p.type_.clone()))?
        .to_ascii_lowercase();
    matches!(t.as_str(), "dt" | "ftr" | "sldnum").then_some(t)
}

/// The element shows a field (a slide number or a date that updates): it holds a field segment.
fn shows_field(el: &EditableElement) -> bool {
    el.text_segments.iter().any(|s| s.field.is_some())
}

impl PptxHost {
    /// What slide `slide_index` shows of the date, slide number and footer.
    pub fn header_footer_state(&self, slide_index: u32) -> Result<HeaderFooterState, String> {
        let slide = self.slide(slide_index)?;
        let mut out = HeaderFooterState::default();
        for el in &slide.elements {
            match kind_of(el).as_deref() {
                Some("sldnum") => out.slide_number = true,
                Some("ftr") => out.footer = Some(el.text.clone().unwrap_or_default()),
                Some("dt") => {
                    out.date = Some(if shows_field(el) {
                        HeaderFooterDate::Auto
                    } else {
                        HeaderFooterDate::Fixed(el.text.clone().unwrap_or_default())
                    })
                }
                _ => {}
            }
        }
        Ok(out)
    }

    /// Whether `slide_index` uses a Title Slide layout (Don't show on title slide skips it).
    pub fn is_title_slide(&self, slide_index: u32) -> bool {
        self.layout_index_of(slide_index)
            .and_then(|i| self.catalog.layouts.get(i))
            .is_some_and(|l| l.type_.as_deref() == Some("title"))
    }

    /// Set the date, slide number and footer of slide `slide_index` (#1428). A placeholder the slide's layout does not
    /// have is skipped, as in PowerPoint; returns how many of the three the slide could take.
    pub fn set_header_footer(
        &mut self,
        slide_index: u32,
        hf: &HeaderFooter,
    ) -> Result<usize, String> {
        let decorations = self
            .layout_index_of(slide_index)
            .and_then(|i| self.catalog.layouts.get(i))
            .map(|l| l.decorations.clone())
            .unwrap_or_default();
        let slide = self.slide_mut(slide_index)?;
        let mut placed = 0;
        // Text to set once the slide is no longer borrowed: (element id, text).
        let mut texts: Vec<(String, String)> = Vec::new();
        for (kind, layout_type) in [("dt", "dt"), ("ftr", "ftr"), ("sldnum", "sldNum")] {
            // What the slide should hold: (copy the layout's field shape, text).
            let want: Option<(bool, Option<String>)> = match kind {
                "dt" => hf.date.as_ref().map(|d| match d {
                    HeaderFooterDate::Auto => (true, None),
                    HeaderFooterDate::Fixed(t) => (false, Some(t.clone())),
                }),
                "ftr" => hf.footer.as_ref().map(|t| (false, Some(t.clone()))),
                _ => hf.slide_number.then_some((true, None)),
            };
            let at = slide
                .elements
                .iter()
                .position(|e| kind_of(e).as_deref() == Some(kind));
            let Some((field, text)) = want else {
                if let Some(at) = at {
                    slide.elements.remove(at);
                }
                continue;
            };
            // A placeholder that already shows what is wanted keeps its shape: the footer and a fixed date take the
            // new text, a field stays as it is.
            if let Some(at) = at {
                if shows_field(&slide.elements[at]) == field {
                    placed += 1;
                    if let Some(text) = text {
                        texts.push((slide.elements[at].id.clone(), text));
                    }
                    continue;
                }
            }
            let Some(deco) = decorations.iter().find(|d| d.type_ == layout_type) else {
                if let Some(at) = at {
                    slide.elements.remove(at);
                }
                continue;
            };
            let base = match kind {
                "dt" => "date",
                "ftr" => "footer",
                _ => "slide-number",
            };
            let id = unused_element_id(&slide.elements, &format!("{}-{base}", slide.id));
            let mut el = EditableElement::blank(id.clone(), "text");
            el.set_box(deco.x, deco.y, deco.width, deco.height, 0.0);
            if field {
                // The layout's shape, field and all; only its box is the model's.
                el.clone_origin = Some(CloneOrigin {
                    part: deco.part.clone(),
                    index: deco.shape_index,
                });
                el.clone_xml = true;
                // Its runs as the layout has them, as the baseline, so the save keeps them as they are.
                el.text_segments = deco.segments.clone();
                let summary =
                    super::shapes::summary_text_of(&el.text_segments, &el.level_bullet_info);
                el.text = Some(summary.clone());
                el.orig_text = Some(summary);
                el.orig_stored_text = Some(super::shapes::stored_text_of(&el.text_segments));
                el.loaded_ph = Some(LoadedPh {
                    type_: Some(kind.to_owned()),
                    idx: deco.idx.clone(),
                });
            } else {
                el.placeholder = Some(PlaceholderSnap {
                    type_: layout_type.to_owned(),
                    idx: deco.idx.clone(),
                    name: Some(
                        match kind {
                            "dt" => "Date Placeholder",
                            _ => "Footer Placeholder",
                        }
                        .to_owned(),
                    ),
                });
                el.text = Some(String::new());
                el.text_segments
                    .push(crate::edit::shapes::TextSegmentSnap::default());
            }
            match at {
                Some(at) => slide.elements[at] = el,
                None => slide.elements.push(el),
            }
            placed += 1;
            if let Some(text) = text {
                texts.push((id, text));
            }
        }
        for (id, text) in texts {
            self.set_shape_text(slide_index, Some(&id), None, &text)?;
        }
        self.touch(slide_index)?;
        Ok(placed)
    }

    /// A slide just added at `new_index` shows the date, slide number and footer the deck shows, as PowerPoint's New
    /// Slide does after Header & Footer > Apply to All: it takes them from the nearest other slide of its own kind
    /// (a title slide from a title slide, so Don't show on title slide carries over), else from the nearest slide.
    /// A deck that shows none of them leaves the slide as its layout made it. Returns how many it placed.
    pub fn follow_header_footer(&mut self, new_index: u32) -> Result<usize, String> {
        let n = self.slides.len() as u32;
        let title = self.is_title_slide(new_index);
        // Nearest first: the slide before, the slide after, then further out.
        let mut order: Vec<u32> = Vec::new();
        for d in 1..n {
            if let Some(i) = new_index.checked_sub(d) {
                order.push(i);
            }
            if new_index + d < n {
                order.push(new_index + d);
            }
        }
        let from = order
            .iter()
            .copied()
            .find(|&i| self.is_title_slide(i) == title)
            .or_else(|| order.first().copied());
        let Some(from) = from else {
            return Ok(0);
        };
        let state = self.header_footer_state(from)?;
        if state == HeaderFooterState::default() {
            return Ok(0);
        }
        self.set_header_footer(
            new_index,
            &HeaderFooter {
                date: state.date,
                slide_number: state.slide_number,
                footer: state.footer,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::editor::PptxEditor;
    use serde_json::json;

    const DECK: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/python-pptx.pptx");

    // Catches: New Slide after Header & Footer > Apply to All coming up without the slide number and footer every
    // other slide shows (PowerPoint's new slides follow the deck), and a deck with no footers gaining any.
    #[test]
    fn catches_new_slide_without_the_decks_footer() {
        let mut ed = PptxEditor::open(DECK).expect("open");
        let n = ed.session.host.slides.len();
        ed.dispatch_command("insert.slide", &json!({}))
            .expect("plain new slide");
        let plain = ed.session.host.header_footer_state(1).expect("state");
        assert_eq!(
            plain,
            super::HeaderFooterState::default(),
            "a deck without footers gains none"
        );
        ed.dispatch_command("edit.undo", &json!(null))
            .expect("undo");
        assert_eq!(ed.session.host.slides.len(), n);
        ed.dispatch_command(
            "insert.header-footer",
            &json!({ "applyTo": "all", "slideNumber": true, "footer": "Q3 review" }),
        )
        .expect("apply to all");
        let want = ed.session.host.header_footer_state(0).expect("state");
        assert!(want.slide_number && want.footer.is_some(), "{want:?}");
        ed.dispatch_command("insert.slide", &json!({}))
            .expect("new slide");
        let got = ed.session.host.header_footer_state(1).expect("state");
        assert_eq!(got, want);
        // One undo takes the slide away, footers and all.
        ed.dispatch_command("edit.undo", &json!(null))
            .expect("undo");
        assert_eq!(ed.session.host.slides.len(), n);
    }
}
