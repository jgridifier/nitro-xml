// SPDX-License-Identifier: MIT
//! Table cells whose text holds line breaks and fields, formats on several cells at once, and what a row added after
//! another takes from it (#1269).
mod common;

use common::{cells, deck_with, painted, slide_xml, table};
use nitro_xml_pptx::editor::PptxEditor;
use serde_json::{json, Value};

const RPR: &str = r#"<a:rPr lang="en-US" sz="1200"/>"#;

fn cell(body: &str) -> String {
    format!(r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>{body}</a:txBody><a:tcPr/></a:tc>"#)
}

fn plain(text: &str) -> String {
    cell(&format!(r#"<a:p><a:r>{RPR}<a:t>{text}</a:t></a:r></a:p>"#))
}

fn empty() -> String {
    cell(r#"<a:p><a:endParaRPr lang="en-US" sz="1200"/></a:p>"#)
}

fn row(cells: &[String]) -> String {
    format!(r#"<a:tr h="370840">{}</a:tr>"#, cells.concat())
}

fn open(tbl_pr: &str, rows: &[String]) -> (PptxEditor, String) {
    let ed = PptxEditor::open(&deck_with(&table(tbl_pr, &rows.concat()))).expect("open");
    let id = ed.session.host.slides[0].elements[0].id.clone();
    let mut ed = ed;
    ed.select_elements([id.clone()]);
    (ed, id)
}

fn run(ed: &mut PptxEditor, id: &str, args: Value) {
    ed.dispatch_command(id, &args)
        .unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// "one", a line break, a slide number field, " two".
fn rich() -> String {
    cell(&format!(
        r#"<a:p><a:r>{RPR}<a:t>one</a:t></a:r><a:br>{RPR}</a:br><a:fld id="{{F1}}" type="slidenum">{RPR}<a:t>12</a:t></a:fld><a:r>{RPR}<a:t> two</a:t></a:r></a:p>"#
    ))
}

fn text_of(ed: &PptxEditor, r: usize, c: usize) -> String {
    let table = ed.session.host.slides[0].elements[0].table.as_ref();
    table.expect("table").rows[r].cells[c].text.clone()
}

#[test]
fn catches_a_cell_with_a_line_break_or_a_field_refusing_formats_and_typing() {
    // Catches: Bold, a size or typing in a table cell that holds an a:br or an a:fld refused (`table_cell_rich`), and an
    // edit there that turns the break into text or the slide number into plain digits.
    let (mut ed, id) = open("<a:tblPr/>", &[row(&[rich(), plain("x")])]);
    assert_eq!(text_of(&ed, 0, 0), "one\u{b}\u{fffc} two");
    run(
        &mut ed,
        "home.bold",
        json!({ "cellRow": 0, "cellCol": 0, "rangeFrom": 1, "rangeTo": 7 }),
    );
    let saved = ed.save().expect("save");
    let tc = &cells(&saved)[0];
    // "o" stays plain; "ne", the break, the field and " t" are bold; "wo" stays plain.
    assert_eq!(tc.matches(r#"b="1""#).count(), 4, "{tc}");
    assert!(
        tc.contains("<a:t>o</a:t>") && tc.contains("<a:t>wo</a:t>"),
        "{tc}"
    );
    assert!(
        tc.contains(r#"type="slidenum""#) && tc.contains("<a:t>12</a:t>"),
        "{tc}"
    );

    // Typing after the field, and a line break typed at the end.
    host_text(&mut ed, &id, "one\u{b}\u{fffc}! two\u{b}");
    let saved = ed.save().expect("save");
    let tc = &cells(&saved)[0];
    assert_eq!(tc.matches("<a:br>").count(), 2, "{tc}");
    assert_eq!(tc.matches("<a:fld ").count(), 1, "{tc}");
    assert!(!tc.contains('\u{b}') && !tc.contains('\u{fffc}'), "{tc}");
    let again = PptxEditor::open(&saved).expect("reopen");
    assert_eq!(text_of(&again, 0, 0), "one\u{b}\u{fffc}! two\u{b}");

    // Deleting the field and the first break takes them out of the file.
    host_text(&mut ed, &id, "one two");
    let tc = cells(&ed.save().expect("save"))[0].clone();
    assert!(!tc.contains("<a:br") && !tc.contains("<a:fld"), "{tc}");
}

fn host_text(ed: &mut PptxEditor, id: &str, text: &str) {
    host_text_at(ed, id, 0, text);
}

fn host_text_at(ed: &mut PptxEditor, id: &str, col: u32, text: &str) {
    ed.session
        .host
        .set_slide_cell_text(0, Some(id), None, 0, col, text)
        .expect("type");
}

#[test]
fn catches_the_caret_losing_count_in_a_cell_with_a_break_or_a_field() {
    // Catches: a field in a cell painted like ordinary text, so the caret walks inside its digits; and no line drawn
    // after a break that ends the cell, or one the caret counts as a second break.
    let ending = cell(&format!(
        r#"<a:p><a:r>{RPR}<a:t>Four</a:t></a:r><a:br>{RPR}</a:br></a:p>"#
    ));
    let all = painted(&deck_with(&table("<a:tblPr/>", &row(&[rich(), ending]))));
    let field = all.iter().find(|e| e.text == "12").expect("the field");
    assert_eq!(field.attr("data-pptx-field"), Some("1"));
    let breaks: Vec<bool> = all
        .iter()
        .filter(|e| e.tag == "br")
        .map(|e| e.attr("data-pptx-eol").is_some())
        .collect();
    assert_eq!(breaks, [false, false, true]);
}

#[test]
fn catches_a_format_on_a_whole_table_refused_or_taking_an_undo_step_per_cell() {
    // Catches: Bold, a size, alignment or bullets with the table selected and no cell picked refused, reaching only one
    // cell, toggled cell by cell (bold ones off, others on), or needing one Undo for each cell.
    let bold = cell(r#"<a:p><a:r><a:rPr lang="en-US" sz="1200" b="1"/><a:t>b</a:t></a:r></a:p>"#);
    let (mut ed, _) = open(
        "<a:tblPr/>",
        &[row(&[plain("a"), bold]), row(&[rich(), empty()])],
    );
    let all = json!({ "fromRow": 0, "fromCol": 0, "toRow": 1, "toCol": 1 });
    let steps = |ed: &PptxEditor| ed.session.history.done().len();
    let before = steps(&ed);
    run(&mut ed, "home.bold", all.clone());
    assert_eq!(steps(&ed), before + 1, "one undo step");
    let tcs = cells(&ed.save().expect("save"));
    assert!(tcs.iter().all(|tc| tc.contains(r#"b="1""#)), "{tcs:?}");
    // Text typed into the empty cell takes it.
    assert!(tcs[3].contains("endParaRPr"), "{}", tcs[3]);
    // Pressed again it goes off everywhere.
    run(&mut ed, "home.bold", all.clone());
    let tcs = cells(&ed.save().expect("save"));
    assert!(tcs.iter().all(|tc| !tc.contains(r#"b="1""#)), "{tcs:?}");

    run(&mut ed, "home.align-center", all.clone());
    run(&mut ed, "home.bullets", all.clone());
    let mut size = all.clone();
    size["size"] = json!(20.0);
    run(&mut ed, "home.font-size", size);
    let tcs = cells(&ed.save().expect("save"));
    for tc in &tcs {
        assert!(
            tc.contains(r#"algn="ctr""#) && tc.contains("<a:buChar"),
            "{tc}"
        );
        assert!(
            tc.contains(r#"sz="2000""#) && !tc.contains(r#"sz="1200""#),
            "{tc}"
        );
    }
}

#[test]
fn catches_a_new_row_forgetting_the_formats_of_the_row_above() {
    // Catches: Tab in the last cell adding a row whose text is not bold, coloured or centred though the row above was
    // made so in this session; the same for Insert Below.
    let (mut ed, id) = open("<a:tblPr/>", &[row(&[plain("a"), plain("b")])]);
    let all = json!({ "fromRow": 0, "fromCol": 0, "toRow": 0, "toCol": 1 });
    run(&mut ed, "home.bold", all.clone());
    run(&mut ed, "home.align-center", all);
    for (row, like) in [(0, true), (1, false)] {
        let host = &mut ed.session.host;
        if like {
            host.insert_slide_row(0, Some(&id), None, row, "below", true)
                .expect("Tab");
        } else {
            host.insert_slide_row_copying(0, Some(&id), row, "below")
                .expect("Insert Below");
        }
        host.set_slide_cell_text(0, Some(&id), None, row + 1, 0, "new")
            .expect("type");
    }
    let tcs = cells(&ed.save().expect("save"));
    assert_eq!(tcs.len(), 6);
    for tc in [&tcs[2], &tcs[4]] {
        assert!(tc.contains("<a:t>new</a:t>"), "{tc}");
        assert!(
            tc.contains(r#"b="1""#) && tc.contains(r#"algn="ctr""#),
            "{tc}"
        );
    }
    // The cell nothing was typed into holds them for what will be.
    assert!(
        tcs[3].contains("<a:endParaRPr") && tcs[3].contains(r#"b="1""#),
        "{}",
        tcs[3]
    );
}

#[test]
fn catches_a_cell_losing_its_format_when_its_text_is_deleted_and_typed_again() {
    // Catches: a cell made bold in this session, emptied and typed into again coming out plain, and pasted text moving the
    // formats of the cell off the words they were on.
    let (mut ed, id) = open("<a:tblPr/>", &[row(&[plain("alpha beta"), plain("b")])]);
    let word = json!({ "cellRow": 0, "cellCol": 0, "rangeFrom": 0, "rangeTo": 5 });
    run(&mut ed, "home.bold", word);
    ed.dispatch_command(
        "pasteText",
        &json!({ "slideIndex": 0, "elementId": id, "row": 0, "col": 0, "offset": 0, "text": ">> " }),
    )
    .expect("paste");
    let tc = cells(&ed.save().expect("save"))[0].clone();
    assert!(tc.contains("<a:t>&gt;&gt; alpha</a:t>"), "{tc}");
    host_text(&mut ed, &id, "");
    host_text(&mut ed, &id, "again");
    let tc = cells(&ed.save().expect("save"))[0].clone();
    assert!(
        tc.contains(r#"b="1""#) && tc.contains("<a:t>again</a:t>"),
        "{tc}"
    );
}

#[test]
fn catches_a_header_cell_staying_bold_when_bold_is_turned_off() {
    // Catches: Bold on a header cell (bold through the table style alone) writing nothing that turns it off, or the
    // painter keeping the style's bold over the text's own `b="0"`.
    let style = r#"<a:tblPr firstRow="1"><a:tableStyleId>{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}</a:tableStyleId></a:tblPr>"#;
    let (mut ed, _) = open(
        style,
        &[
            row(&[plain("Head"), plain("b")]),
            row(&[plain("c"), plain("d")]),
        ],
    );
    run(
        &mut ed,
        "home.bold",
        json!({ "cellRow": 0, "cellCol": 0, "rangeFrom": 0, "rangeTo": 4 }),
    );
    let saved = ed.save().expect("save");
    assert!(slide_xml(&saved).contains(r#"b="0""#));
    let all = painted(&saved);
    let run_of = |text: &str| {
        let run = all.iter().find(|e| e.text == text).expect("the run");
        let td = all.iter().find(|e| e.id == run.parent).expect("its cell");
        run.style("font-weight")
            .or(td.style("font-weight"))
            .map(str::to_owned)
    };
    assert_eq!(run_of("Head").as_deref(), Some("normal"));
    assert_eq!(run_of("b").as_deref(), Some("700"));
}

#[test]
fn catches_an_empty_paragraph_of_a_table_cell_drawn_with_no_line() {
    // Catches: Enter in a table cell (or an empty paragraph from the file) drawing no line, so the caret stays on the line
    // above, the row does not grow and the text after it moves up; and the empty line at another size than the file's.
    let lines = cell(&format!(
        r#"<a:p><a:r>{RPR}<a:t>One</a:t></a:r></a:p><a:p><a:endParaRPr sz="3000"/></a:p><a:p><a:r>{RPR}<a:t>Two</a:t></a:r></a:p>"#
    ));
    let (mut ed, id) = open("<a:tblPr/>", &[row(&[lines, plain("x")])]);
    host_text_at(&mut ed, &id, 1, "x\n");
    let all = painted(&ed.save().expect("save"));
    let empty: Vec<Option<&str>> = all
        .iter()
        .filter(|p| p.attr("class") == Some("pptxv-table-para"))
        .filter(|p| {
            let mut children = all.iter().filter(|c| c.parent == p.id);
            children.next().is_some_and(|c| c.tag == "br") && children.next().is_none()
        })
        .map(|p| p.style("font-size"))
        .collect();
    assert_eq!(empty.len(), 2, "one in each cell");
    assert_eq!(empty[0], Some("30pt"));
}
