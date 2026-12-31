// SPDX-License-Identifier: MIT
//! Word's References tab on the model: a table of contents, footnotes and endnotes, captions. Each is what Word writes (a TOC
//! field, a note reference, a SEQ field), so Word's own Update Field goes on working.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Value};

use super::home::paragraph_value;
use super::host::DocxHost;
use super::table_format::shift_touched;
use super::text::{insert_atom_run, split_paragraph_runs};

/// Heading levels a table of contents lists, as Word's automatic tables do.
const LEVELS: i64 = 3;
const TOC_CODE: &str = " TOC \\o \"1-3\" \\u ";

fn other(message: impl Into<String>) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

/// The text of a paragraph.
fn text_of(p: &Value) -> String {
    let runs = p.get("runs").and_then(Value::as_array);
    runs.into_iter()
        .flatten()
        .filter(|r| r.get("revision").and_then(|v| v.get("kind")?.as_str()) != Some("delete"))
        .filter_map(|r| r.get("text")?.as_str())
        .collect()
}

/// A heading of the document: its block, level (from 1) and text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub block: usize,
    pub level: i64,
    pub text: String,
}

/// What a table of contents can list: the body's paragraphs with an outline level of 1 to 9, by their style or their own.
pub fn headings(host: &DocxHost) -> Vec<Heading> {
    (0..host.blocks.len())
        .filter(|&i| host.blocks[i].get("type").and_then(Value::as_str) == Some("paragraph"))
        // The contents' own title and lines are no headings.
        .filter(|&i| {
            let style = host.blocks[i].get("style").and_then(Value::as_str);
            !style.is_some_and(|s| s.starts_with("TOC"))
        })
        .filter_map(|block| {
            let level = paragraph_value(host, block, "outlineLevel", false)?.as_i64()? + 1;
            let text = text_of(&host.blocks[block]).replace(['\t', '\n'], " ");
            let text = text.trim().to_owned();
            ((1..=9).contains(&level) && !text.is_empty()).then_some(Heading { block, level, text })
        })
        .collect()
}

fn created(key: &str, value: Value) -> Value {
    let mut run = json!({ "text": "", "created": true });
    run[key] = value;
    run
}

/// The blocks of the first table of contents: from the paragraph its field starts in to the one it ends in.
pub fn find_toc(host: &DocxHost) -> Option<(usize, usize)> {
    let runs = |i: usize| {
        let runs = host.blocks[i].get("runs").and_then(Value::as_array);
        runs.map_or(&[][..], Vec::as_slice)
    };
    let from = (0..host.blocks.len()).find(|&i| {
        runs(i).iter().any(|r| {
            let code = r.get("fieldCode").and_then(Value::as_str);
            code.is_some_and(|c| c.trim_start().starts_with("TOC ") || c.trim() == "TOC")
        })
    })?;
    let mut depth = 0i32;
    for to in from..host.blocks.len() {
        for run in runs(to) {
            match run.get("fieldChar").and_then(Value::as_str) {
                Some("begin") => depth += 1,
                Some("end") => {
                    depth -= 1;
                    if depth == 0 {
                        return Some((from, to));
                    }
                }
                _ => {}
            }
        }
    }
    None
}

/// One paragraph an entry: its text, a tab with dots, its page. `width` is the text column's in twips.
fn toc_lines(entries: &[(Heading, String)], width: i64, code: &str) -> Vec<Value> {
    let mut lines: Vec<Value> = entries
        .iter()
        .enumerate()
        .map(|(i, (h, page))| {
            json!({
                "type": "paragraph",
                "id": format!("toc-entry-{i}"),
                "style": format!("TOC{}", h.level),
                "tabStops": [{ "align": "right", "leader": "dot", "posTwips": width }],
                "runs": [{ "text": format!("{}\t", h.text) }, { "text": page }],
            })
        })
        .collect();
    if lines.is_empty() {
        // Word's own words for it.
        lines.push(json!({ "type": "paragraph", "id": "toc-entry-0",
            "runs": [{ "text": "No table of contents entries found." }] }));
    }
    if let Some(runs) = lines[0]["runs"].as_array_mut() {
        runs.splice(
            0..0,
            [
                created("fieldChar", json!("begin")),
                created("fieldCode", json!(code)),
                created("fieldChar", json!("separate")),
            ],
        );
    }
    let last = lines.len() - 1;
    if let Some(runs) = lines[last]["runs"].as_array_mut() {
        runs.push(created("fieldChar", json!("end")));
    }
    lines
}

/// Put a table of contents at the caret, under the title Contents. `page` is the number of the page a block is on. The first
/// table there is is written anew in place of a second one. Returns the block after it, where the caret goes.
pub fn insert_toc(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    width: i64,
    page: &dyn Fn(usize) -> String,
) -> Result<usize, EditError> {
    if let Some((from, _)) = find_toc(host) {
        update_toc(host, width, page)?;
        return Ok(from);
    }
    if host.cell_path(block).is_some() {
        return Err(EditError::refused(
            "toc_in_table",
            "Put the cursor outside the table first",
        ));
    }
    let entries = entries(host, page, (1, LEVELS));
    let mut at = block;
    if offset > 0 {
        split_paragraph_runs(host, block, offset)?;
        at += 1;
    }
    let mut lines = vec![
        json!({ "type": "paragraph", "id": "toc-title", "style": "TOCHeading",
        "runs": [{ "text": "Contents" }] }),
    ];
    lines.extend(toc_lines(&entries, width, TOC_CODE));
    let count = lines.len();
    host.blocks.splice(at..at, lines);
    shift_touched(host, at, count);
    Ok(at + count)
}

/// The heading levels a TOC field lists: `\o "1-2"`.
fn listed_levels(code: &str) -> (i64, i64) {
    let range = code.split_once("\\o").and_then(|(_, rest)| {
        let (a, b) = rest.split('"').nth(1)?.split_once('-')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    });
    range.unwrap_or((1, LEVELS))
}

fn entries(
    host: &DocxHost,
    page: &dyn Fn(usize) -> String,
    (first, last): (i64, i64),
) -> Vec<(Heading, String)> {
    headings(host)
        .into_iter()
        .filter(|h| (first..=last).contains(&h.level))
        .map(|h| {
            let p = page(h.block);
            (h, p)
        })
        .collect()
}

/// Write the entries and pages anew. Whether anything changed.
pub fn update_toc(
    host: &mut DocxHost,
    width: i64,
    page: &dyn Fn(usize) -> String,
) -> Result<bool, EditError> {
    let (from, to) = find_toc(host).ok_or_else(|| {
        EditError::refused("toc_missing", "This document has no table of contents yet")
    })?;
    // It goes on listing the levels it was made for.
    let code = host.blocks[from]["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|r| r.get("fieldCode")?.as_str())
        .unwrap_or(TOC_CODE)
        .to_owned();
    let lines = toc_lines(&entries(host, page, listed_levels(&code)), width, &code);
    let same = host.blocks[from..=to].len() == lines.len()
        && host.blocks[from..=to]
            .iter()
            .zip(&lines)
            .all(|(a, b)| text_of(a) == text_of(b) && a.get("style") == b.get("style"));
    if same {
        return Ok(false);
    }
    let (was, now) = (to - from + 1, lines.len());
    host.blocks.splice(from..=to, lines);
    if now > was {
        shift_touched(host, from + was, now - was);
    } else {
        host.touched = host
            .touched
            .iter()
            .filter_map(|&i| match i {
                i if i < from + now => Some(i),
                i if i >= from + was => Some(i + now - was),
                _ => None,
            })
            .collect();
    }
    for i in from..from + now {
        host.mark_touched(i);
    }
    Ok(true)
}

/// Take the table of contents away, its title with it.
pub fn remove_toc(host: &mut DocxHost) -> Result<usize, EditError> {
    let (mut from, to) = find_toc(host).ok_or_else(|| {
        EditError::refused("toc_missing", "This document has no table of contents")
    })?;
    let style = |i: usize| host.blocks[i].get("style").and_then(Value::as_str);
    if from > 0 && style(from - 1) == Some("TOCHeading") {
        from -= 1;
    }
    let count = to - from + 1;
    if count == host.blocks.len() {
        host.blocks
            .push(json!({ "type": "paragraph", "id": "after-toc", "runs": [{ "text": "" }] }));
    }
    host.blocks.drain(from..=to);
    host.touched = host
        .touched
        .iter()
        .filter_map(|&i| match i {
            i if i < from => Some(i),
            i if i > to => Some(i - count),
            _ => None,
        })
        .collect();
    let at = from.min(host.blocks.len() - 1);
    host.mark_touched(at);
    Ok(at)
}

/// A footnote or endnote reference at the caret. Returns the note's id; its text is a package op.
pub fn insert_note(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    kind: &str,
    taken: i64,
) -> Result<String, EditError> {
    let mut max = taken.max(0);
    each_reference(host, &mut |k, id| {
        if k == kind {
            max = max.max(id.parse().unwrap_or(0));
        }
    });
    let id = (max + 1).to_string();
    let at = insert_atom_run(
        host,
        block,
        offset,
        "noteReference",
        json!({ "kind": kind, "id": id }),
    )?;
    let p = host.paragraph_mut(block).map_err(other)?;
    p["runs"][at]["created"] = json!(true);
    // Its style adds nothing to this, and may not be in the document yet.
    p["runs"][at]["verticalAlign"] = json!("superscript");
    Ok(id)
}

fn each_reference(host: &DocxHost, f: &mut dyn FnMut(&str, &str)) {
    fn walk(v: &Value, f: &mut dyn FnMut(&str, &str)) {
        match v {
            Value::Object(o) => {
                if let Some(r) = o.get("noteReference") {
                    if let (Some(k), Some(id)) = (r["kind"].as_str(), r["id"].as_str()) {
                        f(k, id);
                    }
                }
                o.values().for_each(|v| walk(v, f));
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, f)),
            _ => {}
        }
    }
    host.blocks.iter().for_each(|b| walk(b, f));
}

/// The note reference right before (or after) the caret: `(kind, id)`.
pub fn note_at(host: &DocxHost, block: usize, offset: usize) -> Option<(String, String)> {
    let mut pos = 0;
    for run in host.paragraph(block).ok()?.get("runs")?.as_array()? {
        if let Some(r) = run.get("noteReference").filter(|_| pos == offset) {
            return Some((r["kind"].as_str()?.to_owned(), r["id"].as_str()?.to_owned()));
        }
        pos += run.get("text").and_then(Value::as_str).map_or(0, str::len);
        if pos > offset {
            break;
        }
    }
    None
}

/// Put a field in the text at a byte `offset`, showing `shown` until it is worked out: `code` is its instruction (`PAGE`,
/// `DATE \@ "M/d/yyyy"`). Returns the offset after it.
pub fn insert_field(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    code: &str,
    shown: &str,
) -> Result<usize, EditError> {
    let at = insert_atom_run(host, block, offset, "fieldChar", json!("begin"))?;
    let runs = host
        .paragraph_mut(block)
        .map_err(other)?
        .get_mut("runs")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| other("the paragraph has no text"))?;
    runs[at]["created"] = json!(true);
    let like = runs[at].clone();
    let run = |key: &str, value: Value| {
        let mut run = like.clone();
        if let Some(o) = run.as_object_mut() {
            o.remove("fieldChar");
            o.insert("created".to_owned(), json!(true));
            o.insert(key.to_owned(), value);
        }
        run
    };
    let mut result = run("text", json!(shown));
    if let Some(o) = result.as_object_mut() {
        o.remove("created");
    }
    let rest = [
        run("fieldCode", json!(format!(" {code} "))),
        run("fieldChar", json!("separate")),
        result,
        run("fieldChar", json!("end")),
    ];
    runs.splice(at + 1..at + 1, rest);
    Ok(offset + shown.len())
}

/// `label` and its number on a line of its own: under the caret's paragraph, or over the table the caret is in. Later
/// captions of the label count on. Returns the caption's block.
pub fn insert_caption(
    host: &mut DocxHost,
    block: usize,
    label: &str,
    text: &str,
) -> Result<usize, EditError> {
    let table = host.cell_path(block).map(|c| c.block);
    let at = table.unwrap_or(block + 1).min(host.blocks.len());
    let mut n = 1;
    let mut id = String::new();
    while id.is_empty() || host.blocks.iter().any(|b| b["id"].as_str() == Some(&id)) {
        id = format!("caption-{n}");
        n += 1;
    }
    let mut runs = vec![
        json!({ "text": format!("{label} ") }),
        created("fieldChar", json!("begin")),
        created("fieldCode", json!(format!(" SEQ {label} \\* ARABIC "))),
        created("fieldChar", json!("separate")),
        json!({ "text": "1" }),
        created("fieldChar", json!("end")),
    ];
    let text = text.trim();
    if !text.is_empty() {
        runs.push(json!({ "text": format!(": {text}") }));
    }
    let caption = json!({ "type": "paragraph", "id": id, "style": "Caption", "runs": runs });
    host.blocks.insert(at, caption);
    shift_touched(host, at, 1);
    number_captions(host, label);
    Ok(at)
}

/// Give every caption of `label` its place in the order of the document.
fn number_captions(host: &mut DocxHost, label: &str) {
    let mut count = 0;
    let mut touched = Vec::new();
    for (i, block) in host.blocks.iter_mut().enumerate() {
        let Some(runs) = block.get_mut("runs").and_then(Value::as_array_mut) else {
            continue;
        };
        let code = |r: &Value| {
            let code = r.get("fieldCode").and_then(Value::as_str).unwrap_or("");
            let mut words = code.split_whitespace();
            words.next() == Some("SEQ") && words.next() == Some(label)
        };
        let Some(field) = runs.iter().position(code) else {
            continue;
        };
        count += 1;
        let shown = runs[field..].iter().position(|r| {
            let text = r.get("text").and_then(Value::as_str).unwrap_or("");
            !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
        });
        if let Some(run) = shown.and_then(|k| runs.get_mut(field + k)) {
            let number = json!(count.to_string());
            if run["text"] != number {
                run["text"] = number;
                touched.push(i);
            }
        }
    }
    for i in touched {
        host.mark_touched(i);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::save_docx;

    const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");

    fn open(bytes: &[u8]) -> DocxHost {
        let mut host = DocxHost::open(bytes).expect("open");
        host.ensure_base_blocks();
        host
    }

    #[test]
    fn catches_a_table_of_contents_word_cannot_update_or_that_lists_the_wrong_lines() {
        // Catches: contents written as plain text (Word has no field to update), body text listed, a page number missing, or a second table on a second press.
        let mut host = open(NOTES);
        let found = headings(&host);
        assert!(!found.is_empty(), "the sample has headings");
        let end = insert_toc(&mut host, 0, 0, 9360, &|_| "1".into()).expect("insert");
        assert_eq!(end, found.len() + 1);
        assert!(update_toc(&mut host, 9360, &|_| "2".into()).expect("update"));
        assert!(!update_toc(&mut host, 9360, &|_| "2".into()).expect("again"));
        let saved = save_docx(&host, NOTES).expect("save");
        let mut again = open(&saved);
        let (from, to) = find_toc(&again).expect("a TOC field");
        assert_eq!((from, to), (1, found.len()));
        assert_eq!(
            text_of(&again.blocks[from]),
            format!("{}\t2", found[0].text)
        );
        assert_eq!(again.blocks[from]["tabStops"][0]["leader"], "dot");
        // The saved one is the one a later press updates, and Remove takes it away whole.
        insert_toc(&mut again, 0, 0, 9360, &|_| "3".into()).expect("update the saved one");
        assert_eq!(
            text_of(&again.blocks[from]),
            format!("{}\t3", found[0].text)
        );
        let twice = save_docx(&again, &saved).expect("save again");
        let mut last = open(&twice);
        remove_toc(&mut last).expect("remove");
        let gone = open(&save_docx(&last, &twice).expect("save"));
        assert!(find_toc(&gone).is_none());
        assert_eq!(gone.blocks.len(), open(NOTES).blocks.len());
    }

    /// NOTES with the table of contents Word's own gallery puts in: in a content control, each line a link with a page field.
    fn word_made() -> Vec<u8> {
        let line = |first: &str, text: &str| {
            format!(
                r#"<w:p><w:pPr><w:pStyle w:val="TOC1"/><w:tabs><w:tab w:val="right" w:leader="dot" w:pos="9350"/></w:tabs></w:pPr>{first}<w:hyperlink w:anchor="_Toc1" w:history="1"><w:r><w:t>{text}</w:t></w:r><w:r><w:tab/></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGEREF _Toc1 \\h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:hyperlink></w:p>"#
            )
        };
        let start = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h \z \u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
        let table = format!(
            r#"<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent><w:p><w:pPr><w:pStyle w:val="TOCHeading"/></w:pPr><w:r><w:t>Contents</w:t></w:r></w:p>{}{}<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:sdtContent></w:sdt>"#,
            line(start, "An old heading"),
            line("", "Another old one")
        );
        let mut package = nitro_xml_opc::opc::Package::open(NOTES).expect("open");
        let xml = package
            .text("word/document.xml")
            .expect("xml")
            .expect("part");
        let xml = xml.replacen("<w:body>", &format!("<w:body>{table}"), 1);
        let mut writer = nitro_xml_opc::write::PackageWriter::open(NOTES).expect("writer");
        writer.replace("word/document.xml", xml.into_bytes());
        writer.finish().expect("zip")
    }

    #[test]
    fn a_table_of_contents_made_in_word_can_be_updated_and_removed() {
        // Catches: Update Table refused, or saving a broken field, on the contents nearly every Word report starts with.
        assert_eq!(listed_levels(r#" TOC \o "1-2" \h "#), (1, 2));
        let bytes = word_made();
        let mut host = open(&bytes);
        let found = headings(&host);
        assert!(update_toc(&mut host, 9350, &|_| "4".into()).expect("update"));
        let saved = save_docx(&host, &bytes).expect("save");
        let again = open(&saved);
        let (from, to) = find_toc(&again).expect("still a field");
        assert_eq!(to - from + 1, found.len());
        assert_eq!(
            text_of(&again.blocks[from]),
            format!("{}\t4", found[0].text)
        );
        let all: String = again.blocks.iter().map(text_of).collect();
        assert!(!all.contains("An old heading") && !all.contains("Another old one"));

        let mut host = open(&bytes);
        remove_toc(&mut host).expect("remove");
        let gone = open(&save_docx(&host, &bytes).expect("save"));
        assert!(find_toc(&gone).is_none());
        assert_eq!(gone.blocks.len(), open(NOTES).blocks.len());
    }

    #[test]
    fn catches_captions_out_of_order_after_one_goes_in_between() {
        // Catches: a caption put above another keeping its number, so that two figures are Figure 1.
        let mut host = open(NOTES);
        insert_caption(&mut host, 2, "Figure", "second").expect("caption");
        insert_caption(&mut host, 0, "Figure", "first").expect("caption");
        insert_caption(&mut host, 0, "Table", "").expect("caption");
        let saved = open(&save_docx(&host, NOTES).expect("save"));
        let captions: Vec<String> = saved
            .blocks
            .iter()
            .filter(|b| b["style"] == "Caption")
            .map(text_of)
            .collect();
        assert_eq!(captions, ["Table 1", "Figure 1: first", "Figure 2: second"]);
    }
}
