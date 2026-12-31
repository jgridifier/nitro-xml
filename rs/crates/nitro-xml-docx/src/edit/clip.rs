// SPDX-License-Identifier: MIT
//! Text on the clipboard with its look: what Copy picks up from a selection, and what a paste puts back.
//!
//! The text itself goes in as [`super::paste::paste_text`] puts plain text in, one undo step; this module says which
//! characters, which paragraphs and which links then look like the source. The same shape carries text from another
//! program: the loader reads its HTML into it.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Map, Value};

use super::home::{self, Command, Pos, Span};
use super::host::{table_cells, CellPath, DocxHost};
use super::insert::{insert_table_at, set_link, TABLE_COLUMNS_MAX, TABLE_ROWS_MAX};
use super::numbering::{apply_numbering, paragraph_list, set_list, ListStyle};
use super::paste::{same_story, PastedText, LINE_BREAK, PAGE_BREAK, PASTE_MAX_BYTES};
use super::restore_format::{DIRECT_RUN_PROPERTY_KEYS, PARAGRAPH_FORMAT_KEYS};
use super::text::is_atom_run;

/// Text that looks the same from end to end.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichRun {
    pub text: String,
    pub look: Map<String, Value>,
    pub link: Option<Value>,
}

/// One pasted paragraph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichLine {
    pub runs: Vec<RichRun>,
    /// Paragraph properties.
    pub paragraph: Map<String, Value>,
    /// Every character of its paragraph was copied.
    pub whole: bool,
    /// `true` bullets, `false` numbers, and the level.
    pub list: Option<(bool, u32)>,
}

/// A copied table: its cells, each the lines in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichTable {
    pub rows: Vec<Vec<Vec<RichLine>>>,
    /// Column widths in twips, when the source gave them all.
    pub widths: Vec<i64>,
    /// The table itself, for a paste into the document it came from: its style, borders, merged cells and row heights.
    pub block: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichText {
    pub lines: Vec<RichLine>,
    /// Tables, each with the line it stands before. The last line is always text: Word keeps a paragraph after a table.
    pub tables: Vec<(usize, RichTable)>,
    /// The looks are complete, from a document with these styles and lists; otherwise they say only what stands out.
    pub exact: bool,
}

/// Properties of plain text another program's text does not take over from the text it lands in.
const EMPHASIS: &[&str] = &[
    "bold",
    "italic",
    "boldComplexScript",
    "italicComplexScript",
    "strike",
    "doubleStrike",
    "underline",
    "underlineStyle",
    "underlineColor",
    "verticalAlign",
    "highlight",
];

fn known(value: Option<&Value>, keys: &[&str]) -> Map<String, Value> {
    let all = value.and_then(Value::as_object).cloned();
    let mut all = all.unwrap_or_default();
    all.retain(|k, _| keys.contains(&k.as_str()));
    all
}

fn read_line(line: &Value) -> Option<RichLine> {
    let mut out = RichLine {
        paragraph: known(line.get("paragraph"), PARAGRAPH_FORMAT_KEYS),
        whole: line.get("whole").and_then(Value::as_bool) == Some(true),
        ..RichLine::default()
    };
    if let Some([kind, level]) = line
        .get("list")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    {
        let level = level.as_u64().unwrap_or(0).min(8) as u32;
        out.list = Some((kind.as_str() == Some("bullet"), level));
    }
    for run in line.get("runs")?.as_array()? {
        let text = run.get("text")?.as_str()?;
        let carried = |c: char| !c.is_control() || matches!(c, '\t' | LINE_BREAK | PAGE_BREAK);
        out.runs.push(RichRun {
            // A break inside a paragraph stays inside it; what XML cannot carry goes, as in plain text.
            text: text
                .replace("\r\n", "\n")
                .replace(['\r', '\n'], "\u{B}")
                .replace(|c| !carried(c), ""),
            look: known(run.get("look"), DIRECT_RUN_PROPERTY_KEYS),
            link: run.get("link").filter(|l| l.is_object()).cloned(),
        });
    }
    Some(out)
}

fn read_table(table: &Value) -> Option<RichTable> {
    let cell = |c: &Value| {
        c.as_array()?
            .iter()
            .map(read_line)
            .collect::<Option<Vec<_>>>()
    };
    let row = |r: &Value| r.as_array()?.iter().map(cell).collect::<Option<Vec<_>>>();
    let mut rows = table
        .get("rows")?
        .as_array()?
        .iter()
        .map(row)
        .collect::<Option<Vec<_>>>()?;
    let cols = rows.iter().map(Vec::len).max().filter(|n| *n > 0)?;
    for row in &mut rows {
        row.resize(cols, Vec::new());
    }
    let widths = table.get("widths").and_then(Value::as_array);
    let widths: Vec<i64> = widths
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    let whole = widths.len() == cols && widths.iter().all(|w| (100..=31680).contains(w));
    let same_cells = |block: &&Value| {
        let theirs = block.get("rows").and_then(Value::as_array);
        theirs.is_some_and(|theirs| {
            let cells = |r: &Value| {
                r.as_array()
                    .is_some_and(|r| !r.is_empty() && r.len() <= cols)
            };
            theirs.len() == rows.len() && theirs.iter().all(cells)
        })
    };
    let block = table.get("block").filter(same_cells).cloned();
    Some(RichTable {
        block,
        rows,
        widths: if whole { widths } else { Vec::new() },
    })
}

impl RichText {
    /// Read the JSON [`capture`] writes. `None` when it is not one.
    pub fn parse(value: &Value) -> Option<Self> {
        let mut out = Self {
            exact: value.get("exact").and_then(Value::as_bool) == Some(true),
            ..Self::default()
        };
        for line in value.get("lines")?.as_array()? {
            let Some(table) = line.get("table") else {
                out.lines.push(read_line(line)?);
                continue;
            };
            // Word joins two tables that touch: a line keeps them apart.
            if out
                .tables
                .last()
                .is_some_and(|(at, _)| *at == out.lines.len())
            {
                out.lines.push(RichLine::default());
            }
            out.tables.push((out.lines.len(), read_table(table)?));
        }
        if out.lines.is_empty()
            || out
                .tables
                .last()
                .is_some_and(|(at, _)| *at == out.lines.len())
        {
            out.lines.push(RichLine::default());
        }
        let any = |l: &RichLine| l.runs.iter().any(|r| !r.text.is_empty());
        (out.lines.len() > 1 || !out.tables.is_empty() || out.lines.iter().any(any)).then_some(out)
    }

    /// Ready to go in at `at`. A table cell takes no table yet, so there its rows become lines with tabs, as they do for
    /// a table too big to make; and a table pasted into the middle of a paragraph splits it.
    pub fn fit(mut self, host: &DocxHost, at: Pos) -> Self {
        let in_cell = host.cell_path(at.0).is_some();
        let fits = |t: &RichTable| {
            !in_cell && t.rows.len() <= TABLE_ROWS_MAX && t.rows[0].len() <= TABLE_COLUMNS_MAX
        };
        for (at, table) in std::mem::take(&mut self.tables).into_iter().rev() {
            if fits(&table) {
                self.tables.insert(0, (at, table));
                continue;
            }
            let rows: Vec<RichLine> = table.rows.into_iter().map(tabbed).collect();
            for later in &mut self.tables {
                later.0 += rows.len();
            }
            self.lines.splice(at..at, rows);
        }
        if at.1 > 0 && self.tables.first().is_some_and(|(at, _)| *at == 0) {
            self.lines.insert(0, RichLine::default());
            self.tables.iter_mut().for_each(|t| t.0 += 1);
        }
        self
    }

    /// The text to insert: one line per paragraph. None of it may be there, when a table is.
    pub fn text(&self) -> Result<PastedText, EditError> {
        let line = |l: &RichLine| l.runs.iter().map(|r| r.text.as_str()).collect::<String>();
        let lines: Vec<String> = self.lines.iter().map(line).collect();
        if lines.iter().map(String::len).sum::<usize>() > PASTE_MAX_BYTES {
            return Err(EditError::refused(
                "paste_bad_argument",
                format!("text is larger than {PASTE_MAX_BYTES} bytes"),
            ));
        }
        Ok(PastedText { lines, removed: 0 })
    }
}

/// A row as one line, its cells apart by tabs.
fn tabbed(row: Vec<Vec<RichLine>>) -> RichLine {
    let mut line = RichLine::default();
    for (i, cell) in row.into_iter().enumerate() {
        let tab = |text: &str| RichRun {
            text: text.into(),
            ..RichRun::default()
        };
        if i > 0 {
            line.runs.push(tab("\t"));
        }
        for (j, part) in cell.into_iter().enumerate() {
            if j > 0 {
                line.runs.push(tab(" "));
            }
            line.runs.extend(part.runs);
        }
    }
    line
}

/// Put the tables of a paste in, before the paragraphs its lines went to. `width` is the text column's, in twips.
pub(super) fn place_tables(
    host: &mut DocxHost,
    rich: &RichText,
    at: &[Pos],
    width: i64,
) -> Result<(), EditError> {
    for (before, table) in rich.tables.iter().rev() {
        let Some(&(block, _)) = at.get(*before) else {
            continue;
        };
        let (rows, cols) = (table.rows.len(), table.rows[0].len());
        let i = insert_table_at(host, block, 0, rows, cols, width)?;
        let made = &mut host.blocks[i];
        if let Some(own) = &table.block {
            let id = made["id"].clone();
            *made = own.clone();
            made["type"] = json!("table");
            made["id"] = id.clone();
            let id = id.as_str().unwrap_or_default().to_owned();
            let rows = made["rows"].as_array_mut().into_iter().flatten();
            for (r, row) in rows.enumerate() {
                for (c, cell) in row.as_array_mut().into_iter().flatten().enumerate() {
                    let paragraphs = cell["paragraphs"].as_array_mut();
                    for (n, p) in paragraphs.into_iter().flatten().enumerate() {
                        p["id"] = json!(format!("{id}-r{r}c{c}p{n}"));
                    }
                }
            }
            host.mark_touched(i);
            continue;
        }
        if !table.widths.is_empty() {
            let sum: i64 = table.widths.iter().sum();
            let scale = |w: &i64| if sum > width { w * width / sum } else { *w };
            let widths: Vec<i64> = table.widths.iter().map(scale).collect();
            made["widthTwips"] = json!(widths.iter().sum::<i64>());
            for r in 0..rows {
                for (c, w) in widths.iter().enumerate() {
                    made["rows"][r][c]["widthTwips"] = json!(w);
                }
            }
            made["grid"] = json!(widths);
        }
        for (r, row) in table.rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                let id = made["rows"][r][c]["paragraphs"][0]["id"].clone();
                let id = id.as_str().unwrap_or_default().to_owned();
                let paragraphs: Vec<Value> = cell
                    .iter()
                    .enumerate()
                    .map(|(n, line)| {
                        cell_paragraph(
                            line,
                            if n == 0 {
                                id.clone()
                            } else {
                                format!("{id}-{n}")
                            },
                        )
                    })
                    .collect();
                if !paragraphs.is_empty() {
                    made["rows"][r][c]["paragraphs"] = json!(paragraphs);
                }
            }
        }
        host.mark_touched(i);
    }
    Ok(())
}

fn cell_paragraph(line: &RichLine, id: String) -> Value {
    let set = |all: &Map<String, Value>| {
        let mut all = all.clone();
        all.retain(|_, v| !v.is_null());
        Value::Object(all)
    };
    let mut paragraph = set(&line.paragraph);
    paragraph["type"] = json!("paragraph");
    paragraph["id"] = json!(id);
    let runs = line.runs.iter().map(|run| {
        let mut out = set(&run.look);
        out["text"] = json!(run.text.replace(LINE_BREAK, "\n").replace(PAGE_BREAK, ""));
        if let Some(link) = &run.link {
            out["link"] = link.clone();
        }
        out
    });
    let runs: Vec<Value> = runs.collect();
    paragraph["runs"] = if runs.is_empty() {
        json!([{ "text": "" }])
    } else {
        json!(runs)
    };
    paragraph
}

/// The selected text with its look. A selection that leaves a table cell takes whole cells: those between its two ends in
/// one table, and whole rows of a table it only reaches into or passes. `None` when it holds no text.
pub fn capture(host: &DocxHost, a: Pos, b: Pos) -> Option<Value> {
    let span = Span::between(host, a, b);
    if span.slices.is_empty() {
        return None;
    }
    let last = if a <= b { b } else { a };
    let text_only = same_story(host, a.0, b.0) && host.cell_path(a.0).is_some();
    let mut lines = Vec::new();
    let mut rest = span.paragraphs.as_slice();
    while let Some(&p) = rest.first() {
        let table = host.cell_path(p).filter(|_| !text_only).map(|c| c.block);
        let Some(table) = table else {
            let slice = span.slices.iter().find(|s| s.0 == p);
            lines.push(line_of(host, p, slice.map_or((0, 0), |s| (s.1, s.2)))?);
            rest = &rest[1..];
            continue;
        };
        let inside = |p: &&usize| host.cell_path(**p).is_some_and(|c| c.block == table);
        let count = rest.iter().take_while(inside).count();
        let own_ends = [a.0, b.0].map(|p| host.cell_path(p).filter(|c| c.block == table));
        let (ends, columns) = match own_ends {
            [Some(x), Some(y)] => ([x, y], true),
            _ => (
                [host.cell_path(p)?, host.cell_path(rest[count - 1])?],
                false,
            ),
        };
        lines.push(json!({ "table": cells_between(host, ends, columns)? }));
        rest = &rest[count..];
    }
    // The selection ends at the start of a paragraph: the mark before it is in, that paragraph is not.
    if host.cell_path(last.0).is_none_or(|_| text_only) && span.paragraphs.last() != Some(&last.0) {
        lines.push(json!({ "runs": [], "paragraph": {}, "whole": false }));
    }
    Some(json!({ "exact": true, "lines": lines }))
}

/// Where cell `c` of row `r` stands in the grid.
fn place(rows: &[Value], r: usize, c: usize) -> Option<(usize, usize)> {
    let span_of = |cell: &Value| cell.get("gridSpan").and_then(Value::as_u64).unwrap_or(1) as usize;
    let row = rows.get(r)?.as_array()?;
    let from = row.iter().take(c).map(span_of).sum::<usize>();
    Some((from, from + span_of(row.get(c)?)))
}

/// The grid columns from one of `ends` to the other.
fn columns_of(rows: &[Value], ends: [CellPath; 2]) -> Option<(usize, usize)> {
    let x = place(rows, ends[0].row, ends[0].col)?;
    let y = place(rows, ends[1].row, ends[1].col)?;
    Some((x.0.min(y.0), x.1.max(y.1)))
}

/// Row, column and number of paragraphs of each cell from one of `ends` to the other.
pub(super) fn cells_in(host: &DocxHost, ends: [CellPath; 2]) -> Vec<(usize, usize, usize)> {
    let block = &host.blocks[ends[0].block];
    let rows = block.get("rows").and_then(Value::as_array);
    let Some((rows, (left, right))) = rows.and_then(|r| Some((r, columns_of(r, ends)?))) else {
        return Vec::new();
    };
    let of_rows = ends[0].row.min(ends[1].row)..=ends[0].row.max(ends[1].row);
    table_cells(block)
        .into_iter()
        .filter(|(r, c, _)| {
            of_rows.contains(r)
                && place(rows, *r, *c).is_some_and(|(from, to)| to > left && from < right)
        })
        .collect()
}

/// The cells from one of `ends` to the other, or with `columns` false the whole rows.
fn cells_between(host: &DocxHost, ends: [CellPath; 2], columns: bool) -> Option<Value> {
    let source = host.blocks.get(ends[0].block)?;
    let rows = source.get("rows")?.as_array()?;
    let (left, right) = if columns {
        columns_of(rows, ends)?
    } else {
        (0, usize::MAX)
    };
    let (top, bottom) = (ends[0].row.min(ends[1].row), ends[0].row.max(ends[1].row));
    let mut kept_rows = Vec::new();
    let mut texts = Vec::new();
    for r in top..=bottom {
        let (mut kept, mut text) = (Vec::new(), Vec::new());
        for (c, cell) in rows.get(r)?.as_array()?.iter().enumerate() {
            let (from, to) = place(rows, r, c)?;
            if to <= left || from >= right {
                continue;
            }
            let mut cell = cell.clone();
            let count = cell
                .get("paragraphs")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let mut lines = Vec::new();
            for para in 0..count {
                let path = CellPath {
                    block: ends[0].block,
                    row: r,
                    col: c,
                    para,
                };
                let p = host.cell_index(path)?;
                lines.push(line_of(host, p, (0, usize::MAX))?);
            }
            if let Some(cell) = cell.as_object_mut() {
                let paragraphs = cell.get_mut("paragraphs").and_then(Value::as_array_mut);
                paragraphs.into_iter().flatten().for_each(text_alone);
                cell.remove("nestedTables");
                // The cell this one was merged with above is not copied: it starts the merged cell now.
                if r == top && cell.contains_key("verticalMerge") {
                    cell.insert("verticalMerge".into(), json!("restart"));
                }
            }
            kept.push(cell);
            text.push(Value::Array(lines));
        }
        kept_rows.push(Value::Array(kept));
        texts.push(Value::Array(text));
    }
    let mut block = source.clone();
    let table = block.as_object_mut()?;
    table.remove("id");
    if let Some(all) = table.get_mut("rowProperties").and_then(Value::as_array_mut) {
        *all = all
            .iter()
            .skip(top)
            .take(bottom + 1 - top)
            .cloned()
            .collect();
    }
    let mut widths = Vec::new();
    if let Some(grid) = table.get_mut("grid").and_then(Value::as_array_mut) {
        let cut = grid.len();
        *grid = grid.iter().take(right).skip(left).cloned().collect();
        widths = grid.clone();
        if grid.len() < cut {
            let sum: i64 = grid.iter().filter_map(Value::as_i64).sum();
            table.insert("widthTwips".into(), json!(sum));
        }
    }
    table.insert("rows".into(), Value::Array(kept_rows));
    Some(json!({ "rows": texts, "widths": widths, "block": block }))
}

/// Take what only the copied paragraph may have out of `paragraph`: its lasting id, its place in the review and its pictures.
fn text_alone(paragraph: &mut Value) {
    let Some(p) = paragraph.as_object_mut() else {
        return;
    };
    for key in ["paraId", "bookmarks", "markRevision", "formatRevision"] {
        p.remove(key);
    }
    let Some(runs) = p.get_mut("runs").and_then(Value::as_array_mut) else {
        return;
    };
    let struck = |r: &Value| r.pointer("/revision/kind").and_then(Value::as_str) == Some("delete");
    runs.retain(|r| r.get("text").is_some_and(Value::is_string) && !struck(r) && !is_atom_run(r));
    for run in runs.iter_mut().filter_map(Value::as_object_mut) {
        for key in ["revision", "formatRevision", "commentIds"] {
            run.remove(key);
        }
    }
    if runs.is_empty() {
        runs.push(json!({ "text": "" }));
    }
}

/// Paragraph `p` from byte `start` to `stop` as one copied line.
fn line_of(host: &DocxHost, p: usize, (start, stop): (usize, usize)) -> Option<Value> {
    let block = host.paragraph(p).ok()?;
    let runs = block.get("runs").and_then(Value::as_array)?;
    let (mut pos, mut out) = (0, Vec::<Value>::new());
    for (i, run) in runs.iter().enumerate() {
        let text = run.get("text").and_then(Value::as_str).unwrap_or_default();
        let (from, to) = (start.max(pos), stop.min(pos + text.len()));
        let part = (from < to)
            .then(|| text.get(from - pos..to - pos))
            .flatten();
        pos += text.len();
        let struck = run.pointer("/revision/kind").and_then(Value::as_str) == Some("delete");
        let Some(part) = part.filter(|_| !struck && !is_atom_run(run)) else {
            continue;
        };
        let (look, link) = (home::look_of(host, p, i), run.get("link"));
        match out.last_mut() {
            Some(prev) if prev["look"] == json!(look) && prev.get("link") == link => {
                prev["text"] = json!(format!(
                    "{}{part}",
                    prev["text"].as_str().unwrap_or_default()
                ));
            }
            _ => {
                let mut run = json!({ "text": part, "look": look });
                if let Some(link) = link {
                    run["link"] = link.clone();
                }
                out.push(run);
            }
        }
    }
    Some(json!({
        "runs": out,
        "paragraph": home::paragraph_look(host, p),
        "whole": start == 0 && stop >= pos,
        "list": super::numbering::paragraph_list_kind(host, p).map(|bullet| {
            let level = paragraph_list(host, p).map_or(0, |(_, level)| level);
            json!([if bullet { "bullet" } else { "number" }, level])
        }),
    }))
}

/// Give pasted text its look. `at` is where each line went in; `own` says whether a line's paragraph is the paste's own.
pub(super) fn dress(
    host: &mut DocxHost,
    rich: &RichText,
    at: &[Pos],
    own: impl Fn(usize) -> bool,
) -> Result<(), EditError> {
    let ours: Vec<(usize, &RichLine)> = rich
        .lines
        .iter()
        .enumerate()
        .filter(|(i, _)| own(*i))
        .filter_map(|(i, line)| Some((at.get(i)?.0, line)))
        .collect();
    for (p, line) in &ours {
        // Another program's style is set as a style is, so that the document gets it when it lacks it.
        let mut patch = line.paragraph.clone();
        if let Some(Value::String(style)) = patch.remove("style") {
            Command::Style(style).apply(host, Span::paragraph(host, *p))?;
        } else if rich.exact {
            patch.insert("style".into(), Value::Null);
        }
        home::patch_paragraph(host, *p, &patch)?;
    }
    if !rich.exact {
        lists(host, &ours)?;
    }
    for (line, &(p, start)) in rich.lines.iter().zip(at) {
        let mut from = start;
        for run in &line.runs {
            // A page break is a run of its own and takes no room in the text; the line break takes its one byte.
            let to = from + run.text.replace(PAGE_BREAK, "").len();
            if from < to {
                if rich.exact {
                    home::dress_text(host, p, from, to, &run.look)?;
                } else {
                    let mut look: Map<String, Value> = EMPHASIS
                        .iter()
                        .map(|k| ((*k).to_owned(), Value::Null))
                        .collect();
                    look.extend(run.look.clone());
                    home::format_typed(host, p, from, to, &look)?;
                }
                if let Some(link) = &run.link {
                    let slices = vec![(p, from, to)];
                    let span = Span {
                        slices,
                        paragraphs: vec![p],
                        whole: false,
                    };
                    set_link(host, &span, Some(link))?;
                }
            }
            from = to;
        }
    }
    Ok(())
}

/// Put another program's list items in lists of this document: items that follow each other share one.
fn lists(host: &mut DocxHost, ours: &[(usize, &RichLine)]) -> Result<(), EditError> {
    let mut i = 0;
    while i < ours.len() {
        let Some((bullet, _)) = ours[i].1.list else {
            i += 1;
            continue;
        };
        let same = |(_, line): &&(usize, &RichLine)| line.list.is_some_and(|(b, _)| b == bullet);
        let group: Vec<_> = ours[i..].iter().take_while(same).collect();
        let paragraphs: Vec<usize> = group.iter().map(|(p, _)| *p).collect();
        let style = ListStyle::named(if bullet {
            "filled-round"
        } else {
            "arabicPeriod"
        });
        let style = style.ok_or_else(|| home::error("no list style"))?;
        set_list(host, &paragraphs, &style)?;
        for (p, line) in &group {
            let (num, level) = (paragraph_list(host, *p), line.list.map_or(0, |(_, l)| l));
            if let Some((num, _)) = num.filter(|_| level > 0) {
                apply_numbering(host, *p, num as u32, level)?;
            }
        }
        i += group.len();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::paste::paste_text;
    use super::*;

    fn host() -> DocxHost {
        let mut host = DocxHost::stub(vec![
            json!({ "type": "paragraph", "id": "h", "style": "Heading1", "align": "center", "runs": [{ "text": "Head" }] }),
            json!({ "type": "paragraph", "id": "a", "runs": [
                { "text": "plain " }, { "text": "bold", "bold": true }, { "text": " red", "color": "#FF0000" },
            ] }),
            json!({ "type": "paragraph", "id": "e", "runs": [] }),
            json!({ "type": "paragraph", "id": "z", "align": "right", "runs": [{ "text": "abcd", "bold": true }] }),
        ]);
        host.paragraph_styles = Some(json!({ "styles": {
            "Heading1": { "formatting": { "bold": true, "fontSize": 16.0 } },
        } }));
        host
    }

    fn put(host: &mut DocxHost, rich: &Value, at: Pos, to: Option<Pos>) {
        let rich = RichText::parse(rich).expect("rich").fit(host, at);
        paste_text(host, at, to, "", Some((&rich, 9000))).expect("paste");
    }

    fn runs(host: &DocxHost, p: usize) -> Vec<(String, bool)> {
        let runs = host.blocks[p]["runs"].as_array().unwrap();
        let on = |r: &Value| r["bold"].as_bool().unwrap_or(false);
        let text = |r: &Value| r["text"].as_str().unwrap_or_default().to_owned();
        runs.iter()
            .map(|r| (text(r), on(r)))
            .filter(|r| !r.0.is_empty())
            .collect()
    }

    #[test]
    fn copied_text_keeps_its_look_and_the_paragraph_it_lands_in_keeps_its_own() {
        // Catches: copy and paste inside a document dropping bold and colour (it was plain text), or the pasted words
        // taking on the bold of the text around them, or bringing their paragraph's alignment into the middle of another.
        let mut h = host();
        let rich = capture(&h, (1, 3), (1, 12)).expect("text");
        put(&mut h, &rich, (3, 2), None);
        let s = |t: &str, b| (t.to_owned(), b);
        assert_eq!(
            runs(&h, 3),
            [
                s("ab", true),
                s("in ", false),
                s("bold", true),
                s(" r", false),
                s("cd", true)
            ]
        );
        assert_eq!(h.blocks[3]["align"], "right");
        let red = h.blocks[3]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["text"] == " r")
            .unwrap();
        assert_eq!(red["color"], "#FF0000");
    }

    #[test]
    fn whole_paragraphs_bring_their_style() {
        // Catches: a copied heading pasted as body text, the paragraph after the paste turning into a heading, or a
        // heading's look written on every run instead of coming from its style.
        let mut h = host();
        let rich = capture(&h, (0, 0), (1, 14)).expect("text");
        put(&mut h, &rich, (2, 0), None);
        assert_eq!(
            (&h.blocks[2]["style"], &h.blocks[2]["align"]),
            (&json!("Heading1"), &json!("center"))
        );
        assert!(h.blocks[2]["runs"][0]
            .get("fontSize")
            .is_none_or(Value::is_null));
        assert!(
            h.blocks[3].get("style").is_none_or(Value::is_null),
            "{}",
            h.blocks[3]
        );
        assert_eq!(h.blocks[4]["align"], "right");

        // Up to the start of the next paragraph: the mark of the heading comes along, the text after keeps its format.
        let mut h = host();
        let rich = capture(&h, (0, 0), (1, 0)).expect("text");
        put(&mut h, &rich, (3, 0), None);
        assert_eq!(
            (h.blocks.len(), &h.blocks[3]["style"]),
            (5, &json!("Heading1"))
        );
        assert_eq!(
            (&h.blocks[4]["align"], runs(&h, 4)),
            (&json!("right"), vec![("abcd".to_owned(), true)])
        );
    }

    #[test]
    fn a_paste_over_a_selection_dresses_only_the_new_text() {
        // Catches: offsets of the look counted from before the old text went, so that it lands on the text around it.
        let mut h = host();
        let rich = capture(&h, (1, 6), (1, 10)).expect("text");
        put(&mut h, &rich, (1, 0), Some((1, 6)));
        assert_eq!(runs(&h, 1)[0], ("bold".to_owned(), true));
        assert_eq!(
            h.blocks[1]["runs"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["bold"] == true)
                .count(),
            2
        );
    }

    #[test]
    fn text_from_another_program_gets_lists_links_and_styles() {
        // Catches: a web page's list, link or heading pasted as plain lines, two list items in two lists, or the bold
        // of the text at the cursor spreading over it; also that unknown properties never reach the file.
        let mut h = host();
        let rich = json!({ "lines": [
            { "runs": [{ "text": "Title" }], "paragraph": { "style": "Heading1", "evil": 1 } },
            { "runs": [{ "text": "one", "look": { "italic": true, "evil": 1 } }], "list": ["bullet", 0] },
            { "runs": [{ "text": "two\nmore\u{7}", "link": { "target": "https://example.com/" } }], "list": ["bullet", 1] },
            { "runs": [] },
        ] });
        put(&mut h, &rich, (3, 0), None);
        assert_eq!(
            (h.blocks.len(), &h.blocks[3]["style"]),
            (7, &json!("Heading1"))
        );
        let list = |p: usize| h.blocks[p]["numbering"].clone();
        assert_eq!(
            (&list(4)["numId"], &list(4)["level"]),
            (&list(5)["numId"], &json!(0))
        );
        assert_eq!(list(5)["level"], 1);
        assert_eq!(h.blocks[5]["runs"][0]["text"], "two\nmore");
        assert_eq!(
            h.blocks[5]["runs"][0]["link"]["target"],
            "https://example.com/"
        );
        assert_eq!(
            (h.blocks[4]["runs"][0]["italic"].clone(), runs(&h, 4)[0].1),
            (json!(true), false)
        );
        assert!(!h.blocks.iter().any(|b| b.to_string().contains("evil")));
        assert_eq!(runs(&h, 6), [("abcd".to_owned(), true)]);
    }

    #[test]
    fn a_table_from_a_spreadsheet_becomes_a_table() {
        // Catches: cells copied in Excel or on a web page pasted as text with tabs, a table put in the wrong place or run
        // together with the next, the text after the cursor lost, and a table written inside a table cell.
        let cell =
            |t: &str| json!([{ "runs": [{ "text": t }], "paragraph": { "align": "right" } }]);
        let table = json!({ "table": { "rows": [[cell("a"), cell("b")], [cell("c")]], "widths": [1000, 3000] } });
        let mut h = host();
        let rich = json!({ "lines": [table, table, { "runs": [{ "text": "after" }] }, table] });
        put(&mut h, &rich, (1, 6), None);
        let kinds = |h: &DocxHost| -> Vec<String> {
            let kind = |b: &Value| {
                b["type"]
                    .as_str()
                    .unwrap()
                    .chars()
                    .next()
                    .unwrap()
                    .to_string()
            };
            h.blocks.iter().map(kind).collect()
        };
        assert_eq!(kinds(&h).concat(), "pptptptppp"[..].to_owned());
        assert_eq!(runs(&h, 1), [("plain ".to_owned(), false)]);
        assert_eq!(
            (runs(&h, 5), runs(&h, 7)[0].clone()),
            (vec![("after".to_owned(), false)], ("bold".to_owned(), true))
        );
        let t = &h.blocks[2];
        assert_eq!(
            (&t["grid"], t["rows"][1].as_array().unwrap().len()),
            (&json!([1000, 3000]), 2)
        );
        assert_eq!(
            (
                &t["rows"][0][1]["paragraphs"][0]["runs"][0]["text"],
                &t["rows"][0][1]["paragraphs"][0]["align"]
            ),
            (&json!("b"), &json!("right"))
        );

        // In an empty paragraph the table stands before it, and in a cell the rows are text.
        let mut h = host();
        put(&mut h, &json!({ "lines": [table] }), (2, 0), None);
        assert_eq!(kinds(&h).concat(), "pptpp");
        let first = h
            .cell_index(super::super::host::CellPath {
                block: 2,
                row: 0,
                col: 0,
                para: 0,
            })
            .unwrap();
        put(&mut h, &json!({ "lines": [table] }), (first, 1), None);
        assert_eq!(kinds(&h).concat(), "pptpp");
        let texts: Vec<_> = h.blocks[2]["rows"][0][0]["paragraphs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["runs"].to_string())
            .collect();
        assert_eq!(texts.len(), 3, "{texts:?}");
    }
}
