// SPDX-License-Identifier: MIT
//! What Word's Insert and Layout > Breaks put at the caret: page, column and section breaks, a table of a chosen size, and
//! links. Pictures are in [`super::drawing`], equations in [`super::equation`].

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Value};

use super::home::{merge_patch, Span};
use super::host::{CellPath, DocxHost};
use super::range_format::split_out_runs;
use super::text::{insert_break_run, insert_text, split_paragraph_runs};

/// Rows and columns the Insert Table dialog takes (Word's own column limit).
pub const TABLE_ROWS_MAX: usize = 500;
pub const TABLE_COLUMNS_MAX: usize = 63;

fn other(message: impl Into<String>) -> EditError {
    EditError::Other {
        message: message.into(),
    }
}

/// Host index of the paragraph after `block` once it was split.
fn after(host: &DocxHost, block: usize) -> usize {
    host.cell_path(block)
        .and_then(|p| {
            host.cell_index(CellPath {
                para: p.para + 1,
                ..p
            })
        })
        .unwrap_or(block + 1)
}

/// A page or column break at the caret; the text after it is a paragraph of its own, as in Word. Returns that paragraph,
/// where the caret goes. In a table cell the text stays in one paragraph (Word splits the table there, which this does
/// not).
pub fn insert_break(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    kind: &str,
) -> Result<usize, EditError> {
    if host.cell_path(block).is_some() {
        return Err(other("break_in_table: a break cannot go in a table cell"));
    }
    insert_break_run(host, block, offset, kind)?;
    let paragraph = host.paragraph(block).map_err(other)?;
    let runs = paragraph.get("runs").and_then(Value::as_array);
    let len = |r: &Value| r.get("text").and_then(Value::as_str).map_or(0, str::len);
    // The break sits at `offset`: cut the runs right behind it, not at the text offset, which is on both its sides.
    let mut pos = 0;
    let mut cut = 0;
    for (i, run) in runs.into_iter().flatten().enumerate() {
        pos += len(run);
        if run.get("break").is_some() && pos == offset {
            cut = i + 1;
        }
    }
    split_at_run(host, block, cut)?;
    Ok(block + 1)
}

/// Split a top-level paragraph before its run `cut`.
fn split_at_run(host: &mut DocxHost, block: usize, cut: usize) -> Result<(), EditError> {
    let len: usize = {
        let p = host.paragraph(block).map_err(other)?;
        let runs = p.get("runs").and_then(Value::as_array);
        runs.into_iter()
            .flatten()
            .filter_map(|r| r.get("text")?.as_str())
            .map(str::len)
            .sum()
    };
    let runs: Vec<Value> = host
        .paragraph(block)
        .map_err(other)?
        .get("runs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    split_paragraph_runs(host, block, len)?;
    let (left, right) = runs.split_at(cut.min(runs.len()));
    host.paragraph_mut(block).map_err(other)?["runs"] = json!(left);
    if !right.is_empty() {
        host.paragraph_mut(block + 1).map_err(other)?["runs"] = json!(right);
    }
    Ok(())
}

/// End a section at the caret: the paragraph is split there and the first half ends the section. Returns the package op
/// that puts the section's properties on it ([`crate::write::package_ops`]).
pub fn insert_section_break(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    kind: &str,
) -> Result<Value, EditError> {
    if host.cell_path(block).is_some() {
        return Err(other("break_in_table: a break cannot go in a table cell"));
    }
    split_paragraph_runs(host, block, offset)?;
    crate::para_ids::ensure_para_ids(&mut host.blocks);
    let id = host
        .paragraph(block)
        .map_err(other)?
        .get("paraId")
        .and_then(Value::as_str)
        .ok_or_else(|| other("the paragraph has no id"))?
        .to_owned();
    Ok(json!({ "op": "sectionBreak", "at": id, "type": kind }))
}

/// Put an empty table at the caret: before the paragraph when the caret is at its start, else between the two halves of
/// the paragraph. `width` is the text column's, in twips. Returns the table's block index.
pub fn insert_table_at(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    rows: usize,
    cols: usize,
    width: i64,
) -> Result<usize, EditError> {
    if !(1..=TABLE_ROWS_MAX).contains(&rows) || !(1..=TABLE_COLUMNS_MAX).contains(&cols) {
        return Err(other(format!(
            "table_size_invalid: a table has 1 to {TABLE_ROWS_MAX} rows and 1 to {TABLE_COLUMNS_MAX} columns"
        )));
    }
    if host.cell_path(block).is_some() {
        return Err(other(
            "table_in_cell: a table cannot go inside a table cell yet",
        ));
    }
    let mut at = block;
    if offset > 0 {
        split_paragraph_runs(host, block, offset)?;
        at += 1;
    } else if at > 0 && host.blocks[at - 1].get("type").and_then(Value::as_str) == Some("table") {
        // Word joins two tables that touch: keep a line between them.
        split_paragraph_runs(host, block, 0)?;
        at += 1;
    }
    let at = super::table::insert_table(host, at, rows, cols)?;
    let each = (width / cols as i64).max(240);
    let line =
        json!({ "style": "single", "sizeEighthPoints": 4, "spacePoints": 0, "color": "auto" });
    let mut borders = json!({});
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        borders[side] = line.clone();
    }
    let table = &mut host.blocks[at];
    table["grid"] = json!(vec![each; cols]);
    table["widthTwips"] = json!(each * cols as i64);
    table["look"] = json!({ "firstRow": true, "lastRow": false, "firstColumn": true, "lastColumn": false,
        "noHBand": false, "noVBand": true });
    table["borders"] = borders;
    for cell in table
        .get_mut("rows")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .filter_map(Value::as_array_mut)
        .flatten()
    {
        cell["widthTwips"] = json!(each);
    }
    Ok(at)
}

/// The link of the run the caret is in or right behind, and the byte range of its text in the paragraph.
pub fn link_at(host: &DocxHost, block: usize, offset: usize) -> Option<(Value, usize, usize)> {
    let runs = host.paragraph(block).ok()?.get("runs")?.as_array()?;
    let mut found: Option<(Value, usize, usize)> = None;
    let mut pos = 0;
    for run in runs {
        let len = run.get("text").and_then(Value::as_str).map_or(0, str::len);
        let link = run.get("link").filter(|l| !l.is_null());
        match (&mut found, link) {
            (Some((of, _, end)), Some(l)) if *end == pos && of == l => *end = pos + len,
            (Some((_, start, end)), _) if (*start..=*end).contains(&offset) => break,
            (_, Some(l)) => found = Some((l.clone(), pos, pos + len)),
            _ => {}
        }
        pos += len;
    }
    found.filter(|(_, start, end)| (*start..=*end).contains(&offset))
}

/// Make the text of `span` a link, or stop it being one (`None`).
pub fn set_link(host: &mut DocxHost, span: &Span, link: Option<&Value>) -> Result<(), EditError> {
    let has_style = host
        .character_styles
        .as_ref()
        .and_then(|c| c.get("styles"))
        .is_some_and(|s| s.get("Hyperlink").is_some());
    let look = match (link, has_style) {
        (Some(_), true) => json!({ "style": "Hyperlink" }),
        (Some(_), false) => json!({
            "underline": true, "color": "#0563C1", "colorTheme": { "token": "hyperlink" },
        }),
        (None, _) => json!({
            "style": null, "underline": null, "underlineStyle": null, "color": null, "colorTheme": null,
        }),
    };
    let look = look.as_object().cloned().unwrap_or_default();
    for &(p, a, b) in &span.slices {
        for r in split_out_runs(host, p, a, b)? {
            let runs = host.paragraph_mut(p).map_err(other)?.get_mut("runs");
            let Some(run) = runs
                .and_then(|runs| runs.get_mut(r))
                .and_then(Value::as_object_mut)
            else {
                continue;
            };
            if link.is_none() && run.get("link").is_none() {
                continue;
            }
            merge_patch(run, &look);
            match link {
                Some(link) => run.insert("link".into(), link.clone()),
                None => run.remove("link"),
            };
        }
        host.mark_touched(p);
    }
    Ok(())
}

/// Type `text` at the caret as a link. Returns the offset after it.
pub fn insert_link(
    host: &mut DocxHost,
    block: usize,
    offset: usize,
    text: &str,
    link: &Value,
) -> Result<usize, EditError> {
    insert_text(host, block, offset, text)?;
    let end = offset + text.len();
    let span = Span::between(host, (block, offset), (block, end));
    set_link(host, &span, Some(link))?;
    Ok(end)
}
