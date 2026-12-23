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

/// What Header & Footer > Apply to All turned on, for the slide masters' `p:hf` (#1428): PowerPoint's New Slide reads
/// it, so a slide added there after a save shows what the rest of the deck shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MasterHeaderFooter {
    pub date: bool,
    pub footer: bool,
    pub slide_number: bool,
}

impl MasterHeaderFooter {
    /// What `hf` turns on.
    pub fn of(hf: &HeaderFooter) -> Self {
        Self {
            date: hf.date.is_some(),
            footer: hf.footer.is_some(),
            slide_number: hf.slide_number,
        }
    }
}

/// The start of the first `<{prefix}{local}` element at or after `from`, and the end of the element.
fn element(xml: &str, prefix: &str, local: &str, from: usize) -> Option<(usize, usize)> {
    let open = format!("<{prefix}{local}");
    let mut at = from;
    let start = loop {
        let i = at + xml[at..].find(&open)?;
        match xml[i + open.len()..].chars().next() {
            Some(c) if c == '>' || c == '/' || c.is_whitespace() => break i,
            _ => at = i + open.len(),
        }
    };
    let tag_end = start + xml[start..].find('>')? + 1;
    if xml[..tag_end].ends_with("/>") {
        return Some((start, tag_end));
    }
    let close = format!("</{prefix}{local}>");
    Some((start, tag_end + xml[tag_end..].find(&close)? + close.len()))
}

/// A slide master part with its `p:hf` set to `hf`. The header flag (`hdr`, which only notes and handouts use) stays as
/// the part has it; an `hf` the part lacks goes where the schema puts it, before `p:txStyles` / `p:extLst`.
pub fn write_master_hf(xml: &str, hf: MasterHeaderFooter) -> String {
    let Some(root) = xml
        .match_indices('<')
        .map(|(i, _)| i)
        .find(|&i| !matches!(xml[i + 1..].chars().next(), Some('?' | '!')))
    else {
        return xml.to_owned();
    };
    let name_end = root
        + 1
        + xml[root + 1..]
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(0);
    let name = &xml[root + 1..name_end];
    let prefix = name
        .rsplit_once(':')
        .map(|(p, _)| format!("{p}:"))
        .unwrap_or_default();
    let Some(body) = xml[root..].find('>').map(|i| root + i + 1) else {
        return xml.to_owned();
    };
    let old = element(xml, &prefix, "hf", body);
    let hdr = old.and_then(|(s, e)| {
        let tag = &xml[s..e];
        let at = tag.find(" hdr=")? + 6;
        let q = tag[at - 1..].chars().next()?;
        let end = at + tag[at..].find(q)?;
        Some(tag[at..end].to_owned())
    });
    let mut new = format!("<{prefix}hf");
    if !hf.slide_number {
        new.push_str(r#" sldNum="0""#);
    }
    if let Some(h) = hdr {
        new.push_str(&format!(r#" hdr="{h}""#));
    }
    if !hf.footer {
        new.push_str(r#" ftr="0""#);
    }
    if !hf.date {
        new.push_str(r#" dt="0""#);
    }
    new.push_str("/>");
    let (start, end) = match old {
        Some(span) => span,
        None => {
            let at = element(xml, &prefix, "txStyles", body)
                .or_else(|| element(xml, &prefix, "extLst", body))
                .map(|(s, _)| s)
                .or_else(|| xml.rfind(&format!("</{name}>")))
                .unwrap_or(xml.len());
            (at, at)
        }
    };
    format!("{}{new}{}", &xml[..start], &xml[end..])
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
                    path: Vec::new(),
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
    use super::{write_master_hf, MasterHeaderFooter};
    use crate::editor::PptxEditor;
    use serde_json::json;

    // Catches: the master's p:hf rewritten in the wrong place (PowerPoint repairs a master whose hf comes after
    // txStyles), the header flag lost, or every flag written as on/off the wrong way round.
    #[test]
    fn catches_master_hf_in_the_wrong_place_or_sense() {
        let on = MasterHeaderFooter {
            date: false,
            footer: true,
            slide_number: true,
        };
        let had = r#"<?xml version="1.0"?><p:sldMaster xmlns:p="x"><p:cSld/><p:clrMap/><p:hf sldNum="0" hdr="0" ftr="0" dt="0"/><p:txStyles/></p:sldMaster>"#;
        assert_eq!(
            write_master_hf(had, on),
            r#"<?xml version="1.0"?><p:sldMaster xmlns:p="x"><p:cSld/><p:clrMap/><p:hf hdr="0" dt="0"/><p:txStyles/></p:sldMaster>"#
        );
        let none = r#"<p:sldMaster xmlns:p="x"><p:cSld/><p:clrMap/><p:timing/><p:txStyles><p:hfX/></p:txStyles></p:sldMaster>"#;
        assert_eq!(
            write_master_hf(none, MasterHeaderFooter::default()),
            r#"<p:sldMaster xmlns:p="x"><p:cSld/><p:clrMap/><p:timing/><p:hf sldNum="0" ftr="0" dt="0"/><p:txStyles><p:hfX/></p:txStyles></p:sldMaster>"#
        );
        let bare = r#"<sldMaster><cSld/><extLst/></sldMaster>"#;
        assert_eq!(
            write_master_hf(bare, on),
            r#"<sldMaster><cSld/><hf dt="0"/><extLst/></sldMaster>"#
        );
    }

    const DECK: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/python-pptx.pptx");

    // Catches: New Slide after Header & Footer > Apply to All coming up without the slide number and footer every
    // other slide shows (PowerPoint's new slides follow the deck), the save not telling the master so PowerPoint's own New
    // Slide forgets them, and a deck with no footers gaining any.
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
        // The save tells the master, so PowerPoint's New Slide follows the deck too: slide number and footer on,
        // date off.
        let saved = ed.save().expect("save");
        let mut pkg = nitro_xml_opc::opc::Package::open(&saved).expect("reopen");
        let master = pkg
            .text("ppt/slideMasters/slideMaster1.xml")
            .expect("read")
            .expect("master")
            .to_owned();
        let hf = master
            .find("<p:hf")
            .map(|i| &master[i..i + master[i..].find('>').unwrap() + 1]);
        assert_eq!(hf, Some(r#"<p:hf dt="0"/>"#), "master hf");
        assert!(master.find("<p:hf").unwrap() < master.find("<p:txStyles").unwrap());
        // One undo takes the slide away, footers and all.
        ed.dispatch_command("edit.undo", &json!(null))
            .expect("undo");
        assert_eq!(ed.session.host.slides.len(), n);
    }
}
