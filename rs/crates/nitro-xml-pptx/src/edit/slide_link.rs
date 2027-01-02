// SPDX-License-Identifier: MIT
//! Links to a slide of the same deck, as the file writes them (`ppaction://hlinkshowjump` for the next, previous,
//! first and last slide, `ppaction://hlinksldjump` with a slide relationship for a picked one) and as the rest of the
//! editor names them, in the same field as a web address:
//! - `#next`, `#previous`, `#first`, `#last` and `#end` (End Show);
//! - `#slide=3`, the slide by its number, to and from the user and on the painted link;
//! - `#slide:<slide id>` in the edit session, so the link keeps to its slide when slides move.

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::xml::Element;
use serde_json::{json, Value};

use super::host::{EditableElement, EditableSlide};
use crate::inheritance::attr;

const JUMPS: &[(&str, &str)] = &[
    ("#next", "nextslide"),
    ("#previous", "previousslide"),
    ("#first", "firstslide"),
    ("#last", "lastslide"),
    ("#end", "endshow"),
];
const SHOW_JUMP: &str = "ppaction://hlinkshowjump?jump=";
/// The action of a link to a picked slide; its `r:id` names the slide part.
pub const SLIDE_JUMP: &str = "ppaction://hlinksldjump";
const BY_ID: &str = "#slide:";
const BY_NUMBER: &str = "#slide=";

/// What an `a:hlinkClick` points at while a slide is parsed: a jump (`#next`), else its relationship id.
pub(crate) fn link_ref(click: &Element) -> Option<String> {
    let jump = attr(click, "action").and_then(|a| a.strip_prefix(SHOW_JUMP));
    if let Some(jump) = jump {
        let known = JUMPS.iter().find(|(_, file)| *file == jump)?;
        return Some(known.0.to_owned());
    }
    click
        .attrs
        .iter()
        .find(|a| a.local == "id" && a.ns.as_deref() == Some(nitro_xml_opc::xml::ns::R))
        .map(|a| a.value.clone())
        .filter(|id| !id.is_empty())
}

/// The `action` a link to `address` is written with; `None` for a web or mail address.
pub(crate) fn action_of(address: &str) -> Option<String> {
    if address.starts_with(BY_ID) {
        return Some(SLIDE_JUMP.to_owned());
    }
    let (_, file) = JUMPS.iter().find(|(name, _)| *name == address)?;
    Some(format!("{SHOW_JUMP}{file}"))
}

/// The address of slide `index` of the deck by its number.
pub(crate) fn numbered(index: usize) -> String {
    format!("{BY_NUMBER}{}", index + 1)
}

/// The slide id a `#slide:` address names.
pub(crate) fn slide_id(address: &str) -> Option<&str> {
    address.strip_prefix(BY_ID)
}

/// `address` as the user sees it: a link to a slide by the number it has now, `None` when that slide is gone.
pub fn shown(address: &str, slides: &[EditableSlide]) -> Option<String> {
    match slide_id(address) {
        Some(id) => slides.iter().position(|s| s.id == id).map(numbered),
        None => Some(address.to_owned()),
    }
}

/// Links read from the file name their slide by number: from here on by id (`ids`, in deck order).
pub(crate) fn name_linked_slides(el: &mut EditableElement, ids: &[String]) {
    let links = std::iter::once(&mut el.orig_shape_link)
        .chain(el.text_segments.iter_mut().map(|s| &mut s.file_link));
    for link in links {
        let id = link
            .as_deref()
            .and_then(|l| l.strip_prefix(BY_NUMBER)?.parse::<usize>().ok())
            .and_then(|n| ids.get(n.checked_sub(1)?));
        if let Some(id) = id {
            *link = Some(format!("{BY_ID}{id}"));
        }
    }
    for child in &mut el.children {
        name_linked_slides(child, ids);
    }
}

/// The args of an `insert.link` to a slide (`slide`: `next`, `previous`, `first`, `last`, `end` or a slide number from
/// 1; or the same as an address, `#next`, `#slide=3`) with the address the session keeps. `None` for any other link.
pub(crate) fn resolve_args(
    id: &str,
    args: &Value,
    slides: &[EditableSlide],
) -> Result<Option<Value>, EditError> {
    let address = match args.get("slide") {
        Some(Value::String(name)) => format!("#{name}"),
        Some(number) => format!("{BY_NUMBER}{number}"),
        None => ["url", "address", "value"]
            .iter()
            .find_map(|k| args.get(*k).and_then(Value::as_str))
            .unwrap_or_default()
            .trim()
            .to_owned(),
    };
    if !address.starts_with('#') {
        return Ok(None);
    }
    let address = if let Some(number) = address.strip_prefix(BY_NUMBER) {
        let slide = number
            .parse::<usize>()
            .ok()
            .and_then(|n| slides.get(n.checked_sub(1)?));
        let slide = slide.ok_or_else(|| {
            EditError::refused(
                "link_slide_missing",
                format!(
                    "{id}: there is no slide {number}; the presentation has {}",
                    slides.len()
                ),
            )
        })?;
        format!("{BY_ID}{}", slide.id)
    } else if action_of(&address).is_some() {
        address
    } else {
        return Err(EditError::refused(
            "link_slide_unknown",
            format!("{id}: a link in the deck goes to the next, previous, first or last slide, to end, or to a slide number"),
        ));
    };
    let mut out = match args {
        Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    for key in ["slide", "address", "value"] {
        out.remove(key);
    }
    out.insert("url".into(), json!(address));
    Ok(Some(Value::Object(out)))
}

/// Every address an edit of this session put on a shape or a run of `slide`.
pub(crate) fn new_links(slide: &EditableSlide) -> Vec<&str> {
    crate::edit::host::walk_elements(&slide.elements)
        .into_iter()
        .flat_map(|el| {
            std::iter::once(el.shape_link.as_deref())
                .chain(el.text_segments.iter().map(|seg| seg.link.as_deref()))
        })
        .flatten()
        .filter(|address| !address.is_empty())
        .collect()
}

/// The relationship id and painted address of every link put on `slide` this session. The view shows an edit before
/// the package holds its relationships, so it looks the ids up here.
pub fn session_links(slide: &EditableSlide, slides: &[EditableSlide]) -> Vec<(String, String)> {
    new_links(slide)
        .into_iter()
        .filter_map(|address| Some((crate::write::link_rel_id(address), shown(address, slides)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::PptxEditor;
    use crate::write::{link_rel_id, save_pptx};

    const DECK: &[u8] = include_bytes!("../../../../../fixtures/generated/pptx/slides_10.pptx");

    fn part(saved: &[u8], name: &str) -> String {
        let mut pkg = nitro_xml_opc::opc::Package::open(saved).expect("reopen");
        pkg.text(name).expect("read").unwrap_or_default().to_owned()
    }

    /// The deck with the first shape of slide 1 selected.
    fn editor() -> PptxEditor {
        let mut editor = PptxEditor::open(DECK).expect("open");
        let id = editor.session.host.slides[0].elements[0].id.clone();
        editor.select_elements([id]);
        editor
    }

    fn save(editor: &PptxEditor) -> Vec<u8> {
        save_pptx(&editor.session.host, DECK).expect("save")
    }

    #[test]
    fn catches_a_link_to_a_slide_saved_as_a_web_address_or_lost_on_reopen() {
        // Catches: Insert > Link to a slide refused or written as an external hyperlink, the jump to the next slide
        // written without its action, or either read back as no link (or as a file called slide3.xml).
        let mut editor = editor();
        editor
            .dispatch_command("insert.link", &json!({ "slide": 3 }))
            .expect("shape link");
        editor
            .dispatch_command(
                "insert.link",
                &json!({ "value": "#next", "rangeFrom": 0, "rangeTo": 2 }),
            )
            .expect("text link");
        let saved = save(&editor);
        let xml = part(&saved, "ppt/slides/slide1.xml");
        let rels = part(&saved, "ppt/slides/_rels/slide1.xml.rels");
        let id = link_rel_id("#slide:ppt/slides/slide3.xml");
        assert!(
            xml.contains(&format!(
                r#"<a:hlinkClick r:id="{id}" action="ppaction://hlinksldjump"/>"#
            )),
            "{xml}"
        );
        assert!(
            xml.contains(
                r#"<a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=nextslide"/>"#
            ),
            "{xml}"
        );
        let rel = rels.split("<Relationship ").find(|r| r.contains(&id));
        let rel = rel.unwrap_or_else(|| panic!("no rel {id} in {rels}"));
        assert!(
            rel.contains("/relationships/slide\"")
                && rel.contains(r#"Target="slide3.xml""#)
                && !rel.contains("External"),
            "{rel}"
        );
        // Painted by number, kept by slide.
        let mut pres = crate::Presentation::open(&saved).expect("reopen");
        let el = pres.slide(0).expect("slide").own_elements().next().cloned();
        assert_eq!(el.expect("shape").shape_link.as_deref(), Some("#slide=3"));
        let host = crate::edit::host::PptxHost::open(&saved).expect("host");
        let el = &host.slides[0].elements[0];
        assert_eq!(
            el.orig_shape_link.as_deref(),
            Some("#slide:ppt/slides/slide3.xml")
        );
        assert_eq!(el.text_segments[0].file_link.as_deref(), Some("#next"));
    }

    #[test]
    fn catches_a_deleted_slide_leaving_a_link_to_a_part_that_is_gone() {
        // Catches: deleting a slide another one links to (this session or in the file) saving a relationship to the
        // missing part, which PowerPoint offers to repair.
        let mut first = editor();
        first
            .dispatch_command("insert.link", &json!({ "slide": 3 }))
            .expect("link");
        let linked = save(&first);
        let delete = |editor: &mut PptxEditor| {
            editor.set_slide(2).expect("slide 3");
            editor
                .dispatch_command("home.delete-slide", &Value::Null)
                .expect("delete");
        };
        let mut reopened = PptxEditor::open(&linked).expect("reopen");
        delete(&mut first);
        delete(&mut reopened);
        let from_file = save_pptx(&reopened.session.host, &linked).expect("save");
        for saved in [save(&first), from_file] {
            let rels = part(&saved, "ppt/slides/_rels/slide1.xml.rels");
            assert!(!rels.contains("slide3.xml"), "{rels}");
            assert!(rels.contains(r#"Target="slide1.xml""#), "{rels}");
        }
        assert_eq!(
            shown("#slide:ppt/slides/slide3.xml", &first.session.host.slides),
            None
        );
    }

    #[test]
    fn catches_a_link_to_a_slide_that_does_not_exist() {
        // Catches: a link to slide 99 of a ten-slide deck, or to a jump PowerPoint has no name for, taken and saved.
        let mut editor = editor();
        for args in [
            json!({ "slide": 99 }),
            json!({ "slide": 0 }),
            json!({ "value": "#top" }),
        ] {
            assert!(
                editor.dispatch_command("insert.link", &args).is_err(),
                "{args}"
            );
        }
        assert!(!editor.can_undo());
    }
}
