// SPDX-License-Identifier: MIT
//! The Paragraph dialog (#1426): spacing before and after, exact or multiple line spacing, indentation before text and
//! a first-line or hanging indent. One undo step; saved as `a:spcBef` / `a:spcAft` / `a:lnSpc` / `@marL` / `@indent`
//! in schema order; what the edit did not name keeps the file's value.
use nitro_xml_opc::opc::Package;
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

/// Slide 1's "Content Placeholder 2" has three plain paragraphs.
const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");

fn run(ed: &mut PptxEditor, id: &str, args: Value) -> Result<(), String> {
    ed.dispatch_command(id, &args).map_err(|e| e.to_string())
}

/// Each `a:pPr` of the `p:sp` named `name` in slide 1 of `bytes` (empty when a paragraph has none).
fn pprs(bytes: &[u8], name: &str) -> Vec<String> {
    let mut pkg = Package::open(bytes).expect("package");
    let xml = pkg
        .text("ppt/slides/slide1.xml")
        .expect("read")
        .expect("slide part")
        .to_owned();
    let at = xml.find(&format!("name=\"{name}\"")).expect(name);
    let sp = &xml[at..at + xml[at..].find("</p:sp>").expect("end")];
    sp.split("<a:p>")
        .skip(1)
        .map(|p| match (p.find("<a:pPr"), p.find("<a:r>")) {
            (Some(s), Some(r)) if s < r => {
                let end = p[s..]
                    .find("</a:pPr>")
                    .map(|e| s + e + "</a:pPr>".len())
                    .unwrap_or_else(|| s + p[s..].find("/>").expect("end") + 2);
                p[s..end].to_owned()
            }
            _ => String::new(),
        })
        .collect()
}

fn content(ed: &mut PptxEditor) {
    let id = ed.session.host.slides[0].elements[1].id.clone();
    ed.select_elements([id]);
}

#[test]
fn catches_paragraph_settings_not_saving_in_schema_order_or_touching_other_paragraphs() {
    // Catches: spacing written out of schema order (PowerPoint repairs the file), an exact line spacing and a multiple
    // both written, a hanging indent without its indent, the setting reaching paragraphs outside the range, or more
    // than one undo step.
    let mut ed = PptxEditor::open(DECK).expect("open");
    content(&mut ed);
    run(
        &mut ed,
        "home.paragraph",
        json!({ "spaceBefore": 6, "spaceAfter": 12, "lineExact": 24, "fromParagraph": 0, "toParagraph": 1 }),
    )
    .expect("spacing");
    run(
        &mut ed,
        "home.paragraph",
        json!({ "indentBefore": 36, "firstLine": -18, "fromParagraph": 1, "toParagraph": 1 }),
    )
    .expect("hanging");
    let saved = ed.save().expect("save");
    let p = pprs(&saved, "Content Placeholder 2");
    assert_eq!(p.len(), 3);
    assert!(
        p[0].contains(r#"<a:lnSpc><a:spcPts val="2400"/></a:lnSpc><a:spcBef><a:spcPts val="600"/></a:spcBef><a:spcAft><a:spcPts val="1200"/></a:spcAft>"#),
        "{}",
        p[0]
    );
    assert!(
        p[1].contains(r#"marL="457200""#) && p[1].contains(r#"indent="-228600""#),
        "{}",
        p[1]
    );
    assert!(p[1].contains("<a:spcBef>"), "{}", p[1]);
    assert!(
        !p[2].contains("spc"),
        "the third paragraph is untouched: {}",
        p[2]
    );

    // A multiple replaces the exact spacing (one lnSpc); one undo takes it back.
    content(&mut ed);
    run(&mut ed, "home.paragraph", json!({ "lineMultiple": 1.5 })).expect("multiple");
    let p = pprs(&ed.save().expect("save"), "Content Placeholder 2");
    assert!(p.iter().all(|pp| pp.matches("<a:lnSpc>").count() == 1 && pp.contains(r#"spcPct val="150000""#)), "{p:?}");
    run(&mut ed, "edit.undo", Value::Null).expect("undo");
    let p = pprs(&ed.save().expect("save"), "Content Placeholder 2");
    assert!(
        p[0].contains(r#"<a:spcPts val="2400"/></a:lnSpc>"#),
        "{}",
        p[0]
    );

    // Reopened, the values read back and a second edit changes only what it names.
    let mut again = PptxEditor::open(&saved).expect("reopen");
    content(&mut again);
    run(
        &mut again,
        "home.paragraph",
        json!({ "spaceAfter": 0, "fromParagraph": 0, "toParagraph": 0 }),
    )
    .expect("after 0");
    let p = pprs(&again.save().expect("save"), "Content Placeholder 2");
    assert!(
        p[0].contains(
            r#"<a:spcBef><a:spcPts val="600"/></a:spcBef><a:spcAft><a:spcPts val="0"/></a:spcAft>"#
        ),
        "{}",
        p[0]
    );
}

#[test]
fn catches_a_paragraph_value_powerpoint_would_not_take_changing_anything() {
    // Catches: negative spacing, both line spacing kinds at once, a hanging indent deeper than the indent, an empty
    // change or a non-number being written or recorded.
    let mut ed = PptxEditor::open(DECK).expect("open");
    content(&mut ed);
    let before = ed.session.host.slides[0].elements[1].text_segments.clone();
    for args in [
        json!({ "spaceBefore": -1 }),
        json!({ "lineExact": 12, "lineMultiple": 1.0 }),
        json!({ "indentBefore": 10, "firstLine": -20 }),
        json!({}),
        json!({ "spaceAfter": "6pt" }),
        json!({ "spaceBefore": 6, "fromParagraph": 5, "toParagraph": 6 }),
    ] {
        assert!(
            run(&mut ed, "home.paragraph", args.clone()).is_err(),
            "{args}"
        );
    }
    assert_eq!(ed.session.host.slides[0].elements[1].text_segments, before);
}

#[test]
fn catches_paragraph_dialog_opening_blank_or_with_a_mixed_value() {
    // Catches: the dialog opening empty after the text was given spacing (so OK with no change resets nothing but the
    // user cannot see the current values), or showing one paragraph's value when the paragraphs differ.
    let mut ed = PptxEditor::open(DECK).expect("open");
    content(&mut ed);
    let id = ed.session.host.slides[0].elements[1].id.clone();
    let shown = |ed: &PptxEditor, range| {
        nitro_xml_pptx::editor::shape_paragraph_state(&ed.session, 0, &[id.as_str()], range)
            .expect("text")
    };
    assert_eq!(
        shown(&ed, None).before_pt,
        None,
        "inherited spacing stays blank"
    );
    run(
        &mut ed,
        "home.paragraph",
        json!({ "spaceBefore": 6, "spaceAfter": 12, "lineExact": 18, "indentBefore": 36, "firstLine": -18 }),
    )
    .expect("all paragraphs");
    let all = shown(&ed, None);
    assert_eq!(all.before_pt, Some(6.0));
    assert_eq!(all.after_pt, Some(12.0));
    assert_eq!(all.line_exact_pt, Some(18.0));
    assert_eq!(all.line_multiple, None);
    assert_eq!(all.indent_pt, Some(36.0));
    assert_eq!(all.first_line_pt, Some(-18.0));
    run(
        &mut ed,
        "home.paragraph",
        json!({ "spaceBefore": 24, "lineMultiple": 1.5, "fromParagraph": 0, "toParagraph": 0 }),
    )
    .expect("first paragraph");
    let mixed = shown(&ed, None);
    assert_eq!(mixed.before_pt, None, "the paragraphs differ");
    assert_eq!(mixed.line_exact_pt, None);
    assert_eq!(mixed.after_pt, Some(12.0), "what they share still shows");
    let first = shown(&ed, Some((0, 0)));
    assert_eq!(first.before_pt, Some(24.0));
    assert_eq!(first.line_multiple, Some(1.5));
}
