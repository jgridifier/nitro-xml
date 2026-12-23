// SPDX-License-Identifier: MIT
//! Insert > Link (#558) starts from the link that is already there, as PowerPoint's Edit Link does: the link on the
//! text the caret is in, or the selected shape's own link, read from the file or from an edit made this session.
use nitro_xml_pptx::editor::{shape_link_state, PptxEditor};
use serde_json::{json, Value};

const DECK: &[u8] = include_bytes!("../../../../fixtures/agent-generated/python-pptx.pptx");
const TEXT_URL: &str = "https://www.example.com/q?a=1&b=2";
const PIC_URL: &str = "https://example.com/logo";

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id} {args}: {e}"));
}

fn ids(ed: &PptxEditor) -> (String, String) {
    let els = &ed.session.host.slides[0].elements;
    let text = els
        .iter()
        .rev()
        .find(|e| e.text.as_deref() == Some("See the report now"))
        .expect("the text box")
        .id
        .clone();
    let pic = els
        .iter()
        .find(|e| e.type_ == "picture")
        .expect("a picture")
        .id
        .clone();
    (text, pic)
}

fn link(ed: &PptxEditor, id: &str, range: Option<(usize, usize)>) -> Option<String> {
    shape_link_state(&ed.session, 0, &[id], range)
}

#[test]
fn catches_insert_link_starting_blank_over_a_link_the_file_or_an_edit_already_has() {
    // Catches: the Insert Hyperlink dialog opening empty with the caret in linked text or a linked shape selected
    // (so Edit Link means typing the address again), reading the neighbouring plain run at the link's edge, a mixed
    // selection showing one of its links, or a removed link (or its undo) shown wrong.
    let mut ed = PptxEditor::open(DECK).expect("open");
    run(
        &mut ed,
        "insert.text-box",
        json!({ "text": "See the report now" }),
    );
    run(
        &mut ed,
        "insert.link",
        json!({ "url": "www.example.com/q?a=1&b=2", "rangeFrom": 8, "rangeTo": 14 }),
    );
    let (_, pic) = ids(&ed);
    ed.select_elements([pic]);
    run(&mut ed, "insert.link", json!({ "url": PIC_URL }));
    let saved = ed.save().expect("save");

    // Reopened: every link here comes from the file.
    let mut ed = PptxEditor::open(&saved).expect("reopen");
    let (text, pic) = ids(&ed);
    assert_eq!(link(&ed, &text, Some((10, 10))).as_deref(), Some(TEXT_URL));
    assert_eq!(
        link(&ed, &text, Some((14, 14))).as_deref(),
        Some(TEXT_URL),
        "caret just after the link"
    );
    assert_eq!(
        link(&ed, &text, Some((8, 8))),
        None,
        "caret just before the link reads See the"
    );
    assert_eq!(link(&ed, &text, Some((8, 14))).as_deref(), Some(TEXT_URL));
    assert_eq!(
        link(&ed, &text, Some((0, 14))),
        None,
        "plain and linked text"
    );
    assert_eq!(
        link(&ed, &text, None),
        None,
        "the text box itself links nowhere"
    );
    assert_eq!(link(&ed, &pic, None).as_deref(), Some(PIC_URL));
    assert_eq!(
        shape_link_state(&ed.session, 0, &[&text, &pic], None),
        None,
        "two shapes"
    );

    // An edit this session wins over the file's link.
    ed.select_elements([pic.clone()]);
    run(&mut ed, "insert.link", json!({ "remove": true }));
    assert_eq!(link(&ed, &pic, None), None);
    ed.dispatch_command("edit.undo", &Value::Null)
        .expect("undo");
    assert_eq!(
        link(&ed, &pic, None).as_deref(),
        Some(PIC_URL),
        "undo brings the file's link back"
    );

    ed.select_elements([text.clone()]);
    run(
        &mut ed,
        "insert.link",
        json!({ "url": "https://example.org/new", "rangeFrom": 10, "rangeTo": 12 }),
    );
    assert_eq!(
        link(&ed, &text, Some((11, 11))).as_deref(),
        Some("https://example.org/new")
    );
    assert_eq!(
        link(&ed, &text, Some((9, 9))).as_deref(),
        Some(TEXT_URL),
        "the rest of the file's link"
    );
}
