// SPDX-License-Identifier: MIT
//! The Insert tab: breaks, tables, pictures, links, text, headers, footers and page numbers.

use nitro_xml_docx::edit::drawing::{insert_picture, NewPicture};
use nitro_xml_docx::edit::drop_cap::{cap_of, read, set_drop_cap, DropCap};
use nitro_xml_docx::edit::format::effective_run_font_pt;
use nitro_xml_docx::edit::home::{Pos, Span};
use nitro_xml_docx::edit::insert::{
    insert_break, insert_link, insert_section_break, insert_table_at, link_at, set_link,
};
use nitro_xml_docx::edit::DocxHost;
use nitro_xml_pptx::edit::picture::{decode_base64, sniff, PictureError};
use serde_json::{json, Value};

use super::design::watermark_in;
use super::Item;
use crate::docx::DocxState;
use crate::office_edit::{esc, OfficeEffect};

pub(super) const ITEMS: &[Item] = &[
    ("insert.blank-page", "Blank Page"),
    ("insert.break", "Breaks"),
    ("insert.link", "Link"),
    ("insert.drop-cap", "Drop Cap"),
    ("insert.text", "Date and Time"),
    ("insert.field", "Field"),
    ("insert.header", "Header"),
    ("insert.footer", "Footer"),
    ("insert.page-number", "Page Number"),
];

/// Twips in a CSS pixel.
const TWIPS_PX: f64 = 15.0;

impl DocxState {
    pub(super) fn insert_command(
        &mut self,
        name: &str,
        arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        Some(match (name, arg) {
            ("insert.page-break", None) => self.break_at_caret("page"),
            ("insert.break", Some(kind)) => self.break_at_caret(kind),
            ("insert.blank-page", None) => self.blank_page(),
            ("insert.table", Some(size)) => self.table_at_caret(size),
            ("insert.drop-cap", Some(kind)) => self.drop_cap(kind),
            ("insert.text", Some(text)) => self.text_at_caret(text),
            ("insert.field", Some(code)) => self.field_at_caret(code),
            ("insert.link", arg) => self.link(arg.unwrap_or(""), None),
            // The picked file (the loader opens the picker): what `insert_spec` takes, without the command.
            ("insert.picture", Some(arg)) => match serde_json::from_str(arg) {
                Ok(spec) => self.picture_at_caret(&spec),
                Err(_) => Err("picture_data_invalid: insert.picture needs data".into()),
            },
            ("insert.header" | "insert.footer", Some(arg)) => {
                self.header_footer(name.trim_start_matches("insert."), arg)
            }
            ("insert.page-number", Some(arg)) => self.page_number(arg),
            _ => return None,
        })
    }

    /// One undo step on the host at the caret; `f` says where the caret goes.
    fn at_caret(
        &mut self,
        label: &str,
        mut f: impl FnMut(&mut DocxHost, usize, usize) -> Result<Pos, String>,
    ) -> Result<OfficeEffect, String> {
        let (block, offset, _) = self.caret_paragraph().ok_or("no paragraph at the caret")?;
        let edit = self.edit.as_mut().ok_or("no edit session")?;
        let (to, _) = edit
            .session
            .batch(label, |host: &mut DocxHost| {
                host.ensure_base_blocks();
                f(host, block, offset)
                    .map_err(|message| nitro_xml_docx::edit::EditError::Other { message })
            })
            .map_err(|e| e.to_string())?;
        self.set_caret(to.0, to.1);
        Ok(OfficeEffect::Applied)
    }

    /// `none`, `drop` or `margin`, or `{"kind", "lines", "distance"}` with the distance in points.
    fn drop_cap(&mut self, arg: &str) -> Result<OfficeEffect, String> {
        let bad = || {
            "drop_cap_invalid: drop, margin, none, or {kind, lines from 1 to 10, distance in points}"
        };
        let spec = match arg {
            "none" | "drop" | "margin" => json!({ "kind": arg }),
            _ => serde_json::from_str::<Value>(arg).map_err(|_| bad())?,
        };
        let kind = spec.get("kind").and_then(Value::as_str).unwrap_or("drop");
        if !["none", "drop", "margin"].contains(&kind) {
            return Err(bad().into());
        }
        let (at, offset, _) = self.caret_paragraph().ok_or("no paragraph at the caret")?;
        let edit = self.edit.as_ref().ok_or("no edit session")?;
        let host = &edit.session.host;
        let now = cap_of(host, at);
        let had = now.and_then(|at| read(host, at));
        let number = |key: &str, was: i64, scale: f64, most: f64| match spec.get(key) {
            None => Some(was),
            Some(v) => v
                .as_f64()
                .filter(|n| (0.0..=most).contains(n))
                .map(|n| (n * scale).round() as i64),
        };
        let lines = number("lines", had.as_ref().map_or(3, |c| c.lines), 1.0, 10.0);
        let distance = had.as_ref().map_or(0, |c| c.distance_twips);
        let distance = number("distance", distance, 20.0, 144.0);
        let (Some(lines @ 1..), Some(distance_twips)) = (lines, distance) else {
            return Err(bad().into());
        };
        let cap = (kind != "none").then_some(DropCap {
            margin: kind == "margin",
            lines,
            distance_twips,
        });
        // The text whose lines it stands beside.
        let text = now.map_or(at, |cap| cap + 1);
        let size = effective_run_font_pt(host, text, 0) * 2.0;
        let line = self
            .line_height_px(text)
            .map_or(size * 12.0, |px| px * TWIPS_PX);
        let letters = |host: &DocxHost, at: usize| {
            let runs = host.block_at(at).and_then(|b| b.get("runs")?.as_array());
            let texts = runs
                .into_iter()
                .flatten()
                .filter_map(|r| r["text"].as_str());
            texts.map(str::len).sum::<usize>()
        };
        // The caret keeps its place in the words.
        let before = now
            .filter(|cap| *cap != at)
            .map_or(0, |cap| letters(host, cap));
        self.at_caret("drop cap", |host, block, _| {
            let to =
                set_drop_cap(host, block, cap.as_ref(), line, size).map_err(|e| e.to_string())?;
            let caret = before + offset;
            Ok(match cap_of(host, to).filter(|cap| *cap < to) {
                Some(cap) => (to, caret.saturating_sub(letters(host, cap))),
                None => (to, caret),
            })
        })
    }

    /// How far apart the lines of paragraph `at` stand on the page.
    fn line_height_px(&self, at: usize) -> Option<f64> {
        let id = self.session.model.blocks.get(at)?.get("id")?.as_str()?;
        let pages = self.session.result.pages.iter();
        let mut boxes = pages.flat_map(|p| &p.columns).flat_map(|c| &c.blocks);
        let shown = boxes.find(|b| b.get("blockId").and_then(Value::as_str) == Some(id))?;
        shown.get("lines")?.get(0)?.get("heightPx")?.as_f64()
    }

    fn break_at_caret(&mut self, kind: &str) -> Result<OfficeEffect, String> {
        match kind {
            "page" | "column" => self.at_caret("break", |host, block, offset| {
                let next = insert_break(host, block, offset, kind).map_err(|e| e.to_string())?;
                Ok((next, 0))
            }),
            "nextPage" | "continuous" | "evenPage" | "oddPage" => {
                self.at_caret("section break", |host, block, offset| {
                    let op = insert_section_break(host, block, offset, kind)
                        .map_err(|e| e.to_string())?;
                    host.package_ops.push(op);
                    Ok((block + 1, 0))
                })
            }
            _ => Err(format!("break_unknown: {kind} is not a kind of break")),
        }
    }

    /// Word's Blank Page: a page break before the empty page and one after it.
    fn blank_page(&mut self) -> Result<OfficeEffect, String> {
        self.at_caret("blank page", |host, block, offset| {
            let err = |e: nitro_xml_docx::edit::EditError| e.to_string();
            let empty = insert_break(host, block, offset, "page").map_err(err)?;
            nitro_xml_docx::edit::text::split_paragraph_runs(host, empty, 0).map_err(err)?;
            let next = insert_break(host, empty, 0, "page").map_err(err)?;
            // The break left a line of its own before the text that followed: that text starts the page.
            nitro_xml_docx::edit::text::join_paragraph(host, next).map_err(err)?;
            Ok((empty, 0))
        })
    }

    /// `<rows>x<columns>`.
    fn table_at_caret(&mut self, size: &str) -> Result<OfficeEffect, String> {
        let (rows, cols) = size
            .split_once('x')
            .and_then(|(r, c)| Some((r.parse().ok()?, c.parse().ok()?)))
            .ok_or("table_size_invalid: a table size is rows x columns")?;
        let width = self.column_width();
        // Word's Table Grid: the lines, and no space after the text of a cell.
        let define = self.table_style_op("TableGrid")?;
        self.at_caret("insert table", |host, block, offset| {
            let at = insert_table_at(host, block, offset, rows, cols, width)
                .map_err(|e| e.to_string())?;
            host.blocks[at]["style"] = json!("TableGrid");
            if let Some(table) = host.blocks[at].as_object_mut() {
                table.remove("borders");
            }
            host.package_ops.extend(define.iter().cloned());
            let cell = nitro_xml_docx::edit::host::CellPath {
                block: at,
                row: 0,
                col: 0,
                para: 0,
            };
            Ok((host.cell_index(cell).unwrap_or(at), 0))
        })
    }

    fn text_at_caret(&mut self, text: &str) -> Result<OfficeEffect, String> {
        self.at_caret("insert text", |host, block, offset| {
            nitro_xml_docx::edit::text::insert_text(host, block, offset, text)
                .map_err(|e| e.to_string())?;
            Ok((block, offset + text.len()))
        })
    }

    /// A page number, total or date that keeps itself right: `code` is the field's instruction.
    fn field_at_caret(&mut self, code: &str) -> Result<OfficeEffect, String> {
        let name = code.split_whitespace().next().unwrap_or("").to_uppercase();
        if !matches!(
            name.as_str(),
            "PAGE" | "NUMPAGES" | "SECTIONPAGES" | "DATE" | "TIME"
        ) || code.contains(['\n', '\r'])
        {
            return Err(format!(
                "field_invalid: {name} is not a field this can insert"
            ));
        }
        let shown = match (&self.shown_fields, name.as_str()) {
            (Some(shown), "PAGE") => shown[0].clone(),
            (Some(shown), "NUMPAGES") => shown[1].clone(),
            (Some(shown), "SECTIONPAGES") => shown[2].clone(),
            (_, "DATE" | "TIME") => self.session.shown_field(0, code).unwrap_or_default(),
            _ => "1".to_owned(),
        };
        self.at_caret("field", |host, block, offset| {
            let end =
                nitro_xml_docx::edit::references::insert_field(host, block, offset, code, &shown)
                    .map_err(|e| e.to_string())?;
            Ok((block, end))
        })
    }

    /// The text column's width where the caret is, in twips.
    pub(crate) fn column_width(&self) -> i64 {
        let Some((_, s)) = self.caret_section() else {
            return 9360;
        };
        let n = |key: &str, or: i64| s.get(key).and_then(Value::as_i64).unwrap_or(or);
        let text =
            n("pageWidthTwips", 12240) - n("marginLeftTwips", 1440) - n("marginRightTwips", 1440);
        let columns = s.get("columns");
        let c = |key: &str| columns.and_then(|c| c.get(key)).and_then(Value::as_i64);
        let count = c("count").unwrap_or(1).max(1);
        ((text - c("spaceTwips").unwrap_or(720) * (count - 1)) / count).max(720)
    }

    /// `insert.picture` as an edit spec: `data` is the file in base64, `fallback` the PNG copy of an SVG, `width` /
    /// `height` the size in CSS pixels. Without a size the picture is its own size, made to fit the column.
    pub(crate) fn insert_spec(&mut self, spec: &str) -> Option<Result<OfficeEffect, String>> {
        if !spec.contains("insert.picture") {
            return None;
        }
        let spec: Value = serde_json::from_str(spec).ok()?;
        (spec.get("command").and_then(Value::as_str) == Some("insert.picture"))
            .then(|| self.picture_at_caret(&spec))
    }

    fn picture_at_caret(&mut self, spec: &Value) -> Result<OfficeEffect, String> {
        let (picture, own) = read_picture(spec)?;
        let side = |key: &str| {
            spec.get(key)
                .and_then(Value::as_f64)
                .filter(|n| (1.0..=4000.0).contains(n))
        };
        let (own_w, own_h) = own;
        let (w, h) = match (side("width"), side("height")) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * own_h / own_w),
            (None, Some(h)) => (h * own_w / own_h, h),
            (None, None) => (own_w, own_h),
        };
        let (max_w, max_h) = self.picture_room();
        let k = (max_w / w).min(max_h / h).min(1.0);
        let picture = NewPicture {
            width_px: w * k,
            height_px: h * k,
            ..picture
        };
        self.at_caret("insert picture", |host, block, offset| {
            insert_picture(host, block, offset, picture.clone()).map_err(|e| e.to_string())?;
            Ok((block, offset))
        })
    }

    /// The most a picture at the caret may measure, in CSS pixels: the column (or table cell) and the page's text height.
    fn picture_room(&self) -> (f64, f64) {
        let mut width = self.column_width();
        if let Some(cell) = self.caret_cell() {
            if let Some(w) = cell.get("widthTwips").and_then(Value::as_i64) {
                // Word's cell margins, left and right.
                width = width.min((w - 216).max(360));
            }
        }
        let height = self.caret_section().map_or(12960, |(_, s)| {
            let n = |key: &str, or: i64| s.get(key).and_then(Value::as_i64).unwrap_or(or);
            n("pageHeightTwips", 15840) - n("marginTopTwips", 1440) - n("marginBottomTwips", 1440)
        });
        (width as f64 / TWIPS_PX, height.max(720) as f64 / TWIPS_PX)
    }

    /// The table cell the caret is in.
    pub(super) fn caret_cell(&self) -> Option<&Value> {
        let edit = self.edit.as_ref()?;
        let host = &edit.session.host;
        let path = host.cell_path(edit.caret().block_index)?;
        host.blocks
            .get(path.block)?
            .get("rows")?
            .get(path.row)?
            .get(path.col)
    }

    /// `{"href","text"}` links the selection, or the link at the caret, or types `text` as a link; `{"remove":true}` takes
    /// the link away.
    pub(super) fn link(
        &mut self,
        arg: &str,
        selection: Option<(Pos, Pos)>,
    ) -> Result<OfficeEffect, String> {
        let spec: Value = serde_json::from_str(arg).unwrap_or_else(|_| json!({ "href": arg }));
        let remove = spec.get("remove").and_then(Value::as_bool) == Some(true);
        let field = |key: &str| spec.get(key).and_then(Value::as_str).unwrap_or("").trim();
        let href = field("href");
        if !remove && !is_address(href) {
            return Err(
                "link_invalid: a link opens a web page (https://...) or an email address (mailto:...)".into(),
            );
        }
        let link = json!({ "href": href });
        let link = (!remove).then_some(&link);
        let typed = field("text").to_owned();
        let text = if typed.is_empty() {
            href.trim_start_matches("mailto:").to_owned()
        } else {
            typed
        };
        self.at_caret(
            if remove { "remove link" } else { "link" },
            |host, block, offset| {
                let err = |e: nitro_xml_docx::edit::EditError| e.to_string();
                let span = match selection {
                    Some((a, b)) => Span::between(host, a, b),
                    None => match link_at(host, block, offset) {
                        Some((_, a, b)) => Span::between(host, (block, a), (block, b)),
                        None => match link {
                            Some(link) => {
                                let end =
                                    insert_link(host, block, offset, &text, link).map_err(err)?;
                                return Ok((block, end));
                            }
                            None => {
                                return Err("link_not_found: there is no link at the cursor".into())
                            }
                        },
                    },
                };
                set_link(host, &span, link).map_err(err)?;
                Ok(selection.map_or((block, offset), |(_, b)| b))
            },
        )
    }

    fn header_footer(&mut self, part: &str, arg: &str) -> Result<OfficeEffect, String> {
        let spec: Value = serde_json::from_str(arg)
            .map_err(|_| "header_footer_invalid: left, center and right as JSON".to_string())?;
        let text = |key: &str| spec.get(key).and_then(Value::as_str).unwrap_or("");
        let at = self.caret_section().map_or(Value::Null, |(at, _)| at);
        let mut ops = vec![json!({
            "op": "headerFooter", "at": at, "part": part,
            "text": { "left": text("left"), "center": text("center"), "right": text("right") },
        })];
        if let Some(on) = spec.get("differentFirst").and_then(Value::as_bool) {
            ops.push(json!({ "op": "section", "at": at, "titlePage": on }));
        }
        self.push_package_ops(part, ops)
    }

    /// `top|bottom:left|center|right[:plain|page|of]`, or `remove`.
    fn page_number(&mut self, arg: &str) -> Result<OfficeEffect, String> {
        let at = self.caret_section().map_or(Value::Null, |(at, _)| at);
        let op = |part: &str, align: &str, text: &str| json!({ "op": "headerFooter", "at": at, "part": part, "pageNumber": { "align": align, "text": text } });
        if arg == "remove" {
            return self.push_package_ops(
                "remove page numbers",
                vec![op("header", "", ""), op("footer", "", "")],
            );
        }
        let mut parts = arg.split(':');
        let (place, align) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let text = match parts.next().unwrap_or("plain") {
            "page" => "Page {page}",
            "of" => "Page {page} of {pages}",
            _ => "{page}",
        };
        if !matches!(place, "top" | "bottom") || !matches!(align, "left" | "center" | "right") {
            return Err(
                "page_number_invalid: top or bottom, then left, center or right".to_owned(),
            );
        }
        let (part, other) = if place == "top" {
            ("header", "footer")
        } else {
            ("footer", "header")
        };
        // One number a page: moving it to the top takes it from the bottom.
        self.push_package_ops(
            "page number",
            vec![op(other, "", ""), op(part, align, text)],
        )
    }

    /// `data-wlink`: the link at the caret (`{href}`), for the Link dialog.
    pub(super) fn link_state(&self) -> String {
        let Some(edit) = self.edit.as_ref() else {
            return String::new();
        };
        let caret = edit.caret();
        let link = link_at(&edit.session.host, caret.block_index, caret.offset)
            .and_then(|(link, _, _)| link.get("href").cloned())
            .map(|href| json!({ "href": href }).to_string())
            .unwrap_or_default();
        format!("<span hidden data-wlink=\"{}\"></span>", esc(&link))
    }

    /// `data-whf`: the text of the header and footer the caret's section shows, for their dialog.
    pub(super) fn insert_state(&self) -> String {
        if self.edit.is_none() {
            return String::new();
        }
        let hf = self.header_footer_text();
        let cap = self.caret_cap();
        let kind = cap.as_ref().map_or("none", |cap| match cap.margin {
            true => "margin",
            false => "drop",
        });
        let cap = cap.map_or_else(String::new, |cap| {
            let points = cap.distance_twips as f64 / 20.0;
            json!({ "lines": cap.lines, "distance": points }).to_string()
        });
        format!(
            "<span hidden data-whf=\"{}\"></span><span hidden data-pcap=\"{kind}\"></span><span hidden data-wcap=\"{}\"></span>",
            esc(&hf.to_string()),
            esc(&cap)
        )
    }

    /// The drop cap of the paragraph the caret is in.
    fn caret_cap(&self) -> Option<DropCap> {
        let host = &self.edit.as_ref()?.session.host;
        let at = self.caret_block()?;
        cap_of(host, at).and_then(|at| read(host, at))
    }

    fn header_footer_text(&self) -> Value {
        let sections = self.session.model.sections.as_deref().unwrap_or(&[]);
        let here = self.caret_section().map(|(_, s)| s);
        let last = here
            .and_then(|s| sections.iter().position(|o| std::ptr::eq(o, s)))
            .unwrap_or(0);
        let shown = |key: &str| {
            sections[..(last + 1).min(sections.len())]
                .iter()
                .rev()
                .find_map(|s| s.get(key)?.get("default"))
        };
        json!({
            "header": line_text(shown("headers")),
            "footer": line_text(shown("footers")),
            "differentFirst": here.and_then(|s| s.get("titlePage")).is_some(),
        })
    }
}

/// What the header or footer dialog shows: the text of the one line by where it stands. `more` is set when there is
/// anything the dialog does not hold (a picture, a table, a second line).
fn line_text(story: Option<&Value>) -> Value {
    let blocks = story
        .and_then(|s| s.get("blocks"))
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let runs = |b: &Value| -> Vec<Value> {
        b.get("runs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let mut lines: Vec<(String, &Value)> = Vec::new();
    let mut more = false;
    for b in blocks {
        if b.get("type").and_then(Value::as_str) != Some("paragraph") {
            more = true;
            continue;
        }
        let mut text = String::new();
        let mut field = String::new();
        for run in runs(b) {
            // A watermark is in the header but not in its text; changing the text keeps it.
            if watermark_in(&run).is_some() {
                continue;
            }
            more |= run.get("image").is_some();
            let instr = run
                .get("field")
                .and_then(|f| f.get("instr"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if instr.is_empty() {
                field.clear();
                text.push_str(run.get("text").and_then(Value::as_str).unwrap_or(""));
            } else if field != instr {
                field = instr.to_owned();
                let name = instr.split(' ').next().unwrap_or("").to_uppercase();
                text.push_str(match name.as_str() {
                    "PAGE" => "{page}",
                    "NUMPAGES" => "{pages}",
                    "DATE" => "{date}",
                    _ => run.get("text").and_then(Value::as_str).unwrap_or(""),
                });
            }
        }
        if !text.is_empty() {
            lines.push((text, b));
        }
    }
    // A line that is only the page number belongs to the Page Number menu.
    let number = |t: &str| matches!(t, "{page}" | "Page {page}" | "Page {page} of {pages}");
    let had = lines.len();
    if had > 1 {
        lines.retain(|(t, _)| !number(t));
    }
    more |= lines.len() > 1;
    let (text, block) = match lines.first() {
        Some((t, b)) => (t.as_str(), *b),
        None => ("", &Value::Null),
    };
    let mut parts = ["", "", ""];
    if text.contains('\t') {
        for (part, t) in parts.iter_mut().zip(text.splitn(3, '\t')) {
            *part = t;
        }
    } else {
        parts[match block.get("align").and_then(Value::as_str) {
            Some("center") => 1,
            Some("right") => 2,
            _ => 0,
        }] = text;
    }
    json!({ "left": parts[0], "center": parts[1], "right": parts[2], "more": more })
}

/// An address a link may open: nothing that runs in the page.
fn is_address(href: &str) -> bool {
    let lower = href.to_ascii_lowercase();
    ["https://", "http://", "mailto:", "tel:", "ftp://"]
        .iter()
        .any(|scheme| lower.len() > scheme.len() && lower.starts_with(scheme))
        && !href.chars().any(char::is_control)
}

/// The file of a picture spec: `data` in base64, `fallback` the PNG copy of an SVG, `alt` its description. Beside it the
/// size it is by itself, in CSS pixels.
pub(super) fn read_picture(spec: &Value) -> Result<(NewPicture, (f64, f64)), String> {
    let coded = |e: PictureError| format!("{}: {}", e.code, e.message);
    let file = |key: &str| spec.get(key).and_then(Value::as_str);
    let data = file("data").ok_or("picture_data_invalid: a picture needs data")?;
    let bytes = decode_base64(data).map_err(coded)?;
    let (bytes, svg) = match file("fallback") {
        Some(png) => (decode_base64(png).map_err(coded)?, Some(bytes)),
        None => (bytes, None),
    };
    let info = sniff(&bytes).map_err(coded)?;
    // The PNG copy of an SVG is drawn at twice its size.
    let own = if svg.is_some() { 0.5 } else { 1.0 };
    let size = (f64::from(info.width) * own, f64::from(info.height) * own);
    let mut picture = NewPicture::new(bytes, info.format.ext(), size.0, size.1);
    picture.svg = svg;
    picture.alt = file("alt").unwrap_or("").to_owned();
    Ok((picture, size))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use crate::docx::DocxState;

    const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");
    const MEMO: &[u8] = include_bytes!("../../../../../fixtures/product-test/docx/board_memo.docx");
    const PNG: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/sample.png");

    fn state(bytes: &[u8]) -> DocxState {
        let mut s = DocxState::open(bytes).expect("open");
        s.ensure_edit(bytes).expect("edit");
        s
    }

    fn run(s: &mut DocxState, bytes: &[u8], id: &str) {
        s.dispatch_chrome(id)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        s.refresh_view(bytes)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
    }

    fn blocks(s: &DocxState) -> &[Value] {
        &s.edit.as_ref().expect("edit").session.host.blocks
    }

    /// The view after the edits, which is the saved file read again.
    fn shown(s: &DocxState) -> String {
        json!({ "blocks": *s.session.model.blocks, "sections": s.session.model.sections })
            .to_string()
    }

    fn undo_all(s: &mut DocxState, bytes: &[u8], steps: usize) {
        for _ in 0..steps {
            run(s, bytes, "edit.undo");
        }
        assert_eq!(
            s.save_bytes(bytes).expect("save"),
            bytes,
            "undo left something"
        );
    }

    /// The first body paragraph with text, and its text.
    fn text_paragraph(s: &DocxState) -> (usize, String) {
        blocks(s)
            .iter()
            .enumerate()
            .find_map(|(i, b)| {
                let runs = b.get("runs")?.as_array()?;
                let t: String = runs
                    .iter()
                    .filter_map(|r| r.get("text")?.as_str())
                    .collect();
                (t.len() > 12).then_some((i, t))
            })
            .expect("a paragraph with text")
    }

    #[test]
    fn a_picture_goes_in_at_the_caret_at_a_size_that_fits() {
        // Catches: Insert > Picture putting in a placeholder dot, a picture wider than the page, the picture lost on save
        // or left by undo, or typing beside it repainting the whole document.
        let mut s = state(NOTES);
        let (at, _) = text_paragraph(&s);
        s.set_caret(at, 4);
        let data = nitro_xml_pptx::edit::picture::encode_base64(PNG);
        let spec =
            json!({ "command": "insert.picture", "data": data, "width": 3000, "alt": "A logo" });
        s.apply_raw_edit_and_refresh(&spec.to_string(), NOTES)
            .expect("picture");
        let runs = blocks(&s)[at]["runs"].as_array().expect("runs");
        assert_eq!(runs[0]["text"].as_str().map(str::len), Some(4));
        let image = s.session.model.blocks[at]["runs"]
            .as_array()
            .and_then(|r| r.iter().find_map(|r| r.get("image")))
            .expect("the page shows it");
        assert_eq!(image["altText"], "A logo");
        let width = image["widthPx"].as_f64().expect("width");
        assert!((500.0..=625.0).contains(&width), "{width}");
        for key in ["x", "y"] {
            s.type_key(key, false, false, false, false).expect(key);
            assert!(
                s.refresh_view_incremental().expect("refresh"),
                "typing beside the picture took the slow path"
            );
        }
        // The same picture twice is one file in the package, and one saved before is not written again.
        let saved = s.save_bytes(NOTES).expect("save");
        let mut again = state(&saved);
        again.set_caret(at, 0);
        again
            .apply_raw_edit_and_refresh(&spec.to_string(), &saved)
            .expect("second picture");
        let twice = again.save_bytes(&saved).expect("save");
        assert!(twice.len() < saved.len() + PNG.len() + 1500);
        assert_eq!(shown(&state(&twice)).matches("A logo").count(), 2);
        undo_all(&mut s, NOTES, 2);
    }

    #[test]
    fn links_are_saved_shown_changed_and_removed() {
        // Catches: Word having no way to link text, a link lost on save, one that cannot be taken away, or an address that
        // runs script being accepted.
        let mut s = state(NOTES);
        let (at, _) = text_paragraph(&s);
        let id = s.view_block_id(at);
        let n = s.edit.as_ref().unwrap().session.host.blocks[at]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["text"].as_str())
            .map(|t| t.chars().count())
            .sum::<usize>();
        let link = r#"insert.link={"href":"https://example.com/?a=1&b=2"}"#;
        s.format_selection(link, (&id, 0, n), (&id, 5, n))
            .expect("a command")
            .expect("link");
        s.refresh_view(NOTES).expect("refresh");
        assert!(shown(&s).contains(r#""href":"https://example.com/?a=1&b=2""#));
        assert!(s.link_state().contains("example.com"), "{}", s.link_state());
        s.set_caret(at, 3);
        run(
            &mut s,
            NOTES,
            r#"insert.link={"href":"mailto:a@example.com"}"#,
        );
        assert!(shown(&s).contains("mailto:a@example.com"));
        assert!(!shown(&s).contains("?a=1"));
        run(&mut s, NOTES, r#"insert.link={"remove":true}"#);
        assert!(!shown(&s).contains("mailto:"));
        // With nothing selected the text is typed in.
        s.set_caret(at, n.min(8));
        run(
            &mut s,
            NOTES,
            r#"insert.link={"href":"https://example.com","text":"our site"}"#,
        );
        assert!(shown(&s).contains("our site"));
        for bad in ["javascript:alert(1)", "https://", "example"] {
            let e = s
                .dispatch_chrome(&format!("insert.link={}", json!({ "href": bad })))
                .expect_err(bad);
            assert!(e.starts_with("link_invalid: "), "{e}");
        }
        undo_all(&mut s, NOTES, 4);
    }

    #[test]
    fn breaks_split_the_text_where_the_caret_is() {
        // Catches: a page, column or section break landing after the paragraph instead of at the caret, or a section break
        // that changes the pages before it.
        for (id, sections) in [
            ("insert.page-break", 1),
            ("insert.break=column", 1),
            ("insert.break=nextPage", 2),
            ("insert.break=continuous", 2),
        ] {
            let mut s = state(NOTES);
            let (at, text) = text_paragraph(&s);
            s.set_caret(at, 6);
            run(&mut s, NOTES, id);
            let right = blocks(&s)[at + 1]["runs"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|r| r["text"].as_str())
                .collect::<String>();
            assert_eq!(right, text[6..], "{id}");
            let shown = s.session.model.sections.as_ref().map_or(0, |v| v.len());
            assert_eq!(shown, sections, "{id}");
            if sections == 2 {
                // The caret is in the new section: its page setup is its own.
                run(&mut s, NOTES, "layout.orientation=landscape");
                let sections = s.session.model.sections.clone().expect("sections");
                assert_eq!(sections[0]["orientation"], "portrait");
                assert_eq!(sections[1]["orientation"], "landscape");
                run(&mut s, NOTES, "edit.undo");
            }
            undo_all(&mut s, NOTES, 1);
        }
        let mut s = state(NOTES);
        let before = blocks(&s).len();
        run(&mut s, NOTES, "insert.blank-page");
        assert!(blocks(&s).len() > before);
        assert_eq!(shown(&s).matches(r#""break":"page""#).count(), 2);
        undo_all(&mut s, NOTES, 1);
    }

    /// The painted box of block `at`, and its lines.
    fn shown_lines(s: &mut DocxState, at: usize) -> (Value, Vec<Value>) {
        crate::docx_refresh::tests::settle(s);
        let id = s.session.model.blocks[at]["id"].clone();
        let pages = s.session.result.pages.iter();
        let mut boxes = pages.flat_map(|p| &p.columns).flat_map(|c| &c.blocks);
        let b = boxes.find(|b| b["blockId"] == id).expect("box").clone();
        let lines = b["lines"].as_array().expect("lines").clone();
        (b, lines)
    }

    #[test]
    fn a_drop_cap_stands_beside_the_first_lines_and_goes_back() {
        // Catches: a drop cap drawn as a line of its own above the text, text running under it, a caret that leaves its
        // word, or a letter lost when the drop cap is taken away.
        let mut s = state(NOTES);
        let (at, text) = text_paragraph(&s);
        s.set_caret(at, text.len());
        let long = " and so on".repeat(40);
        run(&mut s, NOTES, &format!("insert.text={long}"));
        let (first, _) = shown_lines(&mut s, at);
        let left = |line: &Value| line["fragments"][0]["xPx"].as_f64().unwrap();
        s.set_caret(at, 6);
        run(&mut s, NOTES, "insert.drop-cap=drop");
        let (cap, letter) = shown_lines(&mut s, at);
        let (beside, lines) = shown_lines(&mut s, at + 1);
        assert_eq!(letter.len(), 1);
        assert_eq!(cap["yPx"], beside["yPx"], "both start at the same height");
        assert_eq!(cap["yPx"], first["yPx"], "where the paragraph stood");
        let width = cap["cap"][1].as_f64().unwrap();
        assert!(width > 20.0, "{width}");
        for (i, line) in lines.iter().enumerate() {
            let expect = if i < 3 { width } else { 0.0 };
            assert!(
                (left(line) - expect).abs() < 0.5,
                "line {i}: {}",
                left(line)
            );
        }
        // It stands on the third line.
        let foot = |b: &Value, l: &Value| {
            [&b["yPx"], &l["yPx"], &l["baselinePx"]]
                .iter()
                .map(|v| v.as_f64().unwrap())
                .sum::<f64>()
        };
        assert!((foot(&cap, &letter[0]) - foot(&beside, &lines[2])).abs() < 0.01);
        let (block, offset, _) = s.caret_paragraph().unwrap();
        assert_eq!((block, offset), (at + 1, 5));
        assert_eq!(s.caret_cap().map(|c| (c.margin, c.lines)), Some((false, 3)));
        // In the margin, two lines tall, a little away from the text.
        run(
            &mut s,
            NOTES,
            r#"insert.drop-cap={"kind":"margin","lines":2,"distance":6}"#,
        );
        let (cap, _) = shown_lines(&mut s, at);
        let (_, lines) = shown_lines(&mut s, at + 1);
        assert!(left(&lines[0]).abs() < 0.5);
        let (x, width) = (
            cap["cap"][0].as_f64().unwrap(),
            cap["cap"][1].as_f64().unwrap(),
        );
        assert!((x + width + 8.0).abs() < 0.01, "{x} {width}");
        run(&mut s, NOTES, "insert.drop-cap=none");
        let joined = blocks(&s)[at]["runs"].as_array().unwrap().clone();
        let joined: String = joined.iter().filter_map(|r| r["text"].as_str()).collect();
        assert_eq!(joined, format!("{text}{long}"));
        assert_eq!(s.caret_paragraph().map(|c| (c.0, c.1)), Some((at, 6)));
        for bad in ["sideways", r#"{"lines":0}"#, r#"{"lines":11}"#, "{"] {
            let e = s.dispatch_chrome(&format!("insert.drop-cap={bad}"));
            assert!(e.expect_err(bad).starts_with("drop_cap_invalid: "));
        }
        undo_all(&mut s, NOTES, 4);
    }

    #[test]
    fn a_table_of_any_size_fits_the_column_and_takes_the_caret() {
        // Catches: Insert > Table always 2 x 2, narrower than the text, without lines, or leaving the caret outside it.
        let mut s = state(NOTES);
        let (at, _) = text_paragraph(&s);
        s.set_caret(at, 5);
        run(&mut s, NOTES, "insert.table=3x4");
        let table = s
            .session
            .model
            .blocks
            .iter()
            .filter(|b| b["type"] == "table")
            .find(|t| t["rows"].as_array().map(Vec::len) == Some(3))
            .expect("table")
            .clone();
        assert_eq!(table["rows"][0].as_array().map(Vec::len), Some(4));
        let width: u64 = table["grid"]
            .as_array()
            .expect("grid")
            .iter()
            .filter_map(Value::as_u64)
            .sum();
        assert!((8500..=9500).contains(&width), "{width}");
        // Its lines come from Table Grid, which also leaves no space under a cell's text (rows were twice as tall).
        assert_eq!(table["style"], "TableGrid");
        let styles = json!(s.session.model.table_styles);
        let grid = styles["styles"]["TableGrid"].to_string();
        assert!(
            grid.contains("insideH") && grid.contains(r#""spacingAfterTwips":0"#),
            "{grid}"
        );
        assert!(s.caret_cell().is_some(), "the caret is in the first cell");
        assert!(
            s.dispatch_chrome("insert.table=2x2").is_err(),
            "no table in a cell"
        );
        undo_all(&mut s, NOTES, 1);
    }

    #[test]
    fn headers_footers_and_page_numbers_show_and_save() {
        // Catches: no way to put a header, footer or page number in, one that replaces the other's text, page numbers that
        // cannot be taken away, or undo leaving parts behind.
        let mut s = state(NOTES);
        run(
            &mut s,
            NOTES,
            r#"insert.header={"left":"Acme & Co","center":"","right":"{date}"}"#,
        );
        let hf = s.header_footer_text();
        assert_eq!(hf["header"]["left"], "Acme & Co");
        assert_eq!(hf["header"]["right"], "{date}");
        run(&mut s, NOTES, "insert.page-number=bottom:center:of");
        assert!(shown(&s).contains("NUMPAGES"));
        assert_eq!(
            s.header_footer_text()["footer"]["center"],
            "Page {page} of {pages}"
        );
        run(&mut s, NOTES, r#"insert.footer={"left":"Draft"}"#);
        let hf = s.header_footer_text();
        assert_eq!(
            (&hf["footer"]["left"], &hf["footer"]["more"]),
            (&json!("Draft"), &json!(false))
        );
        assert!(
            shown(&s).contains("NUMPAGES"),
            "the page number went with the text"
        );
        run(&mut s, NOTES, "insert.page-number=remove");
        assert!(!shown(&s).contains("NUMPAGES"));
        assert_eq!(s.header_footer_text()["footer"]["left"], "Draft");
        undo_all(&mut s, NOTES, 4);

        // A watermark stays when the header it sits in gets text or a page number, and is no text of its own.
        run(&mut s, NOTES, "design.watermark=DRAFT");
        assert_eq!(
            s.header_footer_text()["header"],
            json!({"left": "", "center": "", "right": "", "more": false})
        );
        run(&mut s, NOTES, r#"insert.header={"left":"Acme"}"#);
        run(&mut s, NOTES, "insert.page-number=top:right");
        let page = shown(&s);
        assert!(page.contains("DRAFT") && page.contains("Acme"), "{page}");
        undo_all(&mut s, NOTES, 3);

        // A document that has them: they are changed in place, not added a second time.
        let mut s = state(MEMO);
        let parts = |b: &[u8]| {
            // Names in a zip are plain text: twice for each part.
            let count = |name: &[u8]| b.windows(name.len()).filter(|w| *w == name).count();
            count(b"word/header") + count(b"word/footer")
        };
        let had = parts(MEMO);
        run(&mut s, MEMO, r#"insert.header={"center":"Board"}"#);
        run(&mut s, MEMO, "insert.page-number=bottom:right");
        assert_eq!(parts(&s.save_bytes(MEMO).expect("save")), had);
        assert_eq!(s.header_footer_text()["header"]["center"], "Board");
        undo_all(&mut s, MEMO, 2);
    }
}
