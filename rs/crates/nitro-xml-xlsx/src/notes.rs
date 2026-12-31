// SPDX-License-Identifier: MIT
//! Notes (Excel's legacy comments): reading them with their authors and Show Note state, making a note, and the
//! parts a sheet's notes live in (`commentsN.xml` and the VML drawing with one `x:ClientData ObjectType="Note"`
//! shape per note).
//!
//! A [`Note`] keeps the `<comment>` element it was read from (its rich-text runs survive an edit of another note)
//! and the position of its shape in the VML drawing, so a save can keep, move or drop each shape and leave the
//! shapes it does not understand (form controls, header and footer pictures) as they are.

use nitro_xml_opc::opc::{relationship_types, Package};
use nitro_xml_opc::small_sort::SmallSort;

use crate::address::{format_address, parse_address};
use crate::model::CellAddress;
use crate::write::fragments::direct_child_xml;

/// The author Excel gives the shadow note of a threaded comment (`tc={guid}`).
pub const THREADED_AUTHOR_PREFIX: &str = "tc=";

pub const CT_COMMENTS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml";
pub const CT_VML: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";

const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// One note of a sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub row: u32,
    pub col: u32,
    pub author: String,
    /// The `<comment>` element as read or made; `ref` and `authorId` are rewritten when it is saved.
    pub xml: String,
    /// Show Note: the note stays on the sheet instead of appearing when the cell is pointed at.
    pub visible: bool,
    /// Where this note's shape stood in the sheet's VML drawing as read; `None` for a note made this session.
    pub shape_at: Option<(u32, u32)>,
    /// The conversation of a threaded comment, whose shadow this note then is (see [`crate::threads`]).
    pub thread: Option<crate::threads::Thread>,
}

impl Note {
    pub fn address(&self) -> CellAddress {
        CellAddress {
            row: self.row,
            col: self.col,
        }
    }

    /// The shadow note of a threaded comment: its text is written from the conversation, never edited as a note.
    pub fn is_threaded(&self) -> bool {
        self.author.starts_with(THREADED_AUTHOR_PREFIX)
    }

    /// A shadow note whose conversation the file does not hold: it is shown, and nothing here changes it.
    pub fn is_orphan_shadow(&self) -> bool {
        self.is_threaded() && self.thread.is_none()
    }

    /// The shadow note of a conversation on a cell.
    pub fn of_thread(row: u32, col: u32, thread: crate::threads::Thread) -> Self {
        Self {
            row,
            col,
            author: format!("{THREADED_AUTHOR_PREFIX}{}", thread.id()),
            xml: thread.shadow_xml(),
            visible: false,
            shape_at: None,
            thread: Some(thread),
        }
    }

    /// A note made this session: the author's name in bold on the first line, as Excel types it, then the text.
    pub fn made(row: u32, col: u32, author: &str, text: &str) -> Result<Self, String> {
        Ok(Self {
            row,
            col,
            author: author.to_owned(),
            xml: comment_xml(author, text)?,
            visible: false,
            shape_at: None,
            thread: None,
        })
    }

    /// The same note with other text; everything else (author, Show Note, shape) stays.
    pub fn with_text(&self, text: &str) -> Result<Self, String> {
        let mut next = self.clone();
        next.xml = comment_xml(&self.author, text)?;
        Ok(next)
    }

    /// The text of the note: every run of its rich text, without the phonetic runs.
    pub fn text(&self) -> String {
        let xml = &self.xml;
        let Some(open) = xml.find("<text") else {
            return String::new();
        };
        let Some(open_end) = xml[open..].find('>') else {
            return String::new();
        };
        if xml[open..open + open_end].ends_with('/') {
            return String::new();
        }
        let from = open + open_end + 1;
        let to = xml[from..].find("</text>").map_or(xml.len(), |p| from + p);
        let body = &xml[from..to];
        let mut out = String::new();
        let mut i = 0;
        while let Some(p) = body[i..].find('<') {
            let at = i + p;
            let rest = &body[at..];
            if rest.starts_with("<rPh") {
                i = rest.find("</rPh>").map_or(body.len(), |e| at + e + 6);
                continue;
            }
            let named_t = rest.starts_with("<t")
                && rest[2..]
                    .chars()
                    .next()
                    .is_some_and(|c| c == '>' || c == '/' || c.is_whitespace());
            if !named_t {
                i = at + 1;
                continue;
            }
            let Some(gt) = rest.find('>') else { break };
            if rest[..gt].ends_with('/') {
                i = at + gt + 1;
                continue;
            }
            let start = at + gt + 1;
            let end = body[start..].find("</t>").map_or(body.len(), |e| start + e);
            out.push_str(&unescape(&body[start..end]));
            i = end;
        }
        out
    }

    /// What the note box shows below the author. A threaded comment's shadow note carries Excel's notice for older
    /// versions before the conversation; only the conversation is shown.
    pub fn display_text(&self) -> String {
        if let Some(thread) = &self.thread {
            return thread.display_text();
        }
        // Excel writes line breaks as CRLF; a text box holds LF.
        let text = self.text().replace("\r\n", "\n").replace('\r', "\n");
        if !self.is_threaded() {
            return text;
        }
        match text.split_once("Comment:\n") {
            Some((_, conversation)) => conversation
                .lines()
                .map(|l| l.strip_prefix("    ").unwrap_or(l))
                .collect::<Vec<_>>()
                .join("\n"),
            None => text,
        }
    }
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

pub(crate) fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(semi) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..semi];
        let ch = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=semi]),
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    out
}

/// A control character XML 1.0 cannot hold is refused, never dropped.
pub(crate) fn check_text(text: &str) -> Result<(), String> {
    match text
        .chars()
        .find(|c| (*c as u32) < 0x20 && !matches!(c, '\n' | '\t' | '\r'))
    {
        Some(c) => Err(format!(
            "note_bad_character: a note cannot hold the control character U+{:04X}",
            c as u32
        )),
        None => Ok(()),
    }
}

const RUN_FONT: &str =
    "<sz val=\"9\"/><color indexed=\"81\"/><rFont val=\"Tahoma\"/><family val=\"2\"/>";

fn run(bold: bool, text: &str) -> String {
    let b = if bold { "<b/>" } else { "" };
    format!(
        "<r><rPr>{b}{RUN_FONT}</rPr><t xml:space=\"preserve\">{}</t></r>",
        escape(text)
    )
}

/// `<comment>` for a note: the author's name and colon in bold when the text starts with them, as Excel types it.
fn comment_xml(author: &str, text: &str) -> Result<String, String> {
    check_text(text)?;
    check_text(author)?;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let prefix = format!("{author}:");
    let runs = match text.strip_prefix(&prefix) {
        Some(rest) if !author.is_empty() => {
            let mut runs = run(true, &prefix);
            if !rest.is_empty() {
                runs.push_str(&run(false, rest));
            }
            runs
        }
        _ => run(false, &text),
    };
    Ok(format!(
        "<comment ref=\"A1\" authorId=\"0\" shapeId=\"0\"><text>{runs}</text></comment>"
    ))
}

/// `(name, raw value)` of each attribute of a start tag.
pub(crate) fn tag_attrs(tag: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let Some(sp) = tag.find(|c: char| c.is_whitespace()) else {
        return out;
    };
    let mut rest = &tag[sp..];
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let Some(eq) = rest.find('=') else { break };
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let Some(close) = after[1..].find(q) else {
            break;
        };
        out.push((name, &after[1..1 + close]));
        rest = &after[close + 2..];
    }
    out
}

pub(crate) fn attr<'a>(attrs: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
}

/// The `<comment>` with its `ref` and `authorId` set, its other attributes (`shapeId`, `xr:uid`) kept.
fn retarget(xml: &str, at: &CellAddress, author_id: usize) -> String {
    let Some(end) = xml.find('>') else {
        return xml.to_owned();
    };
    let tag = &xml[..end];
    let mut out = format!(
        "<comment ref=\"{}\" authorId=\"{author_id}\"",
        format_address(at)
    );
    for (name, value) in tag_attrs(tag) {
        if name != "ref" && name != "authorId" {
            out.push_str(&format!(" {name}=\"{value}\""));
        }
    }
    if tag.ends_with('/') {
        out.push('/');
    }
    out.push_str(&xml[end..]);
    out
}

/// The comment XML of a note for a part whose root declares `root_tag`: the revision id attribute needs its namespace.
fn fit_to_root(xml: &str, root_tag: &str) -> String {
    if root_tag.contains("xmlns:xr=") || !xml.contains(" xr:uid=\"") {
        return xml.to_owned();
    }
    let Some(at) = xml.find(" xr:uid=\"") else {
        return xml.to_owned();
    };
    let value = at + " xr:uid=\"".len();
    match xml[value..].find('"') {
        Some(end) => format!("{}{}", &xml[..at], &xml[value + end + 1..]),
        None => xml.to_owned(),
    }
}

/// The start tag at the front of `chunk` (`<authors>`), as written, with its end index.
fn start_tag(chunk: &str) -> Option<(&str, usize)> {
    let mut quote = None;
    for (i, c) in chunk.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return Some((&chunk[..=i], i + 1)),
            _ => {}
        }
    }
    None
}

/// The comments part after the notes changed, built on the source part: its declaration, root element (namespaces,
/// attributes) and every child that is not the author or comment list (an `extLst`) stay as written. Refuses, with a
/// code, what cannot be carried as written: a root with a namespace prefix, or an author or comment list with
/// attributes or children of its own that are not authors and comments.
pub fn comments_xml_from(source: &str, notes: &[Note]) -> Result<String, String> {
    let refuse = |code: &str, what: &str| Err(format!("{code}: {what}"));
    let Some(root_at) = source
        .match_indices('<')
        .find(|(at, _)| !source[at + 1..].starts_with(['?', '!']))
        .map(|(at, _)| at)
    else {
        return refuse(
            "note_comments_unreadable",
            "the comments part has no root element",
        );
    };
    let Some((root_tag, _)) = start_tag(&source[root_at..]) else {
        return refuse(
            "note_comments_unreadable",
            "the comments part has no root element",
        );
    };
    let name = root_tag[1..]
        .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .next()
        .unwrap_or("");
    if name != "comments" {
        return refuse(
            "note_comments_prefixed",
            "the comments part uses a namespace prefix on its elements, which cannot be rewritten without changing it",
        );
    }
    let mut authors: Vec<&str> = Vec::new();
    for n in notes {
        if !authors.contains(&n.author.as_str()) {
            authors.push(&n.author);
        }
    }
    let mut order: Vec<&Note> = notes.iter().collect();
    order.small_sort_by_key(|n| (n.row, n.col));
    let list: String = order
        .iter()
        .map(|n| {
            let id = authors
                .iter()
                .position(|a| *a == n.author)
                .unwrap_or_default();
            fit_to_root(&retarget(&n.xml, &n.address(), id), root_tag)
        })
        .collect();
    let people: String = authors
        .iter()
        .map(|a| format!("<author>{}</author>", escape(a)))
        .collect();
    let rebuild = |chunk: &str, inner: String, child: &str, what: &str| -> Result<String, String> {
        let Some((open, _)) = start_tag(chunk) else {
            return refuse("note_comments_unreadable", what);
        };
        if direct_child_xml(chunk).iter().any(|(n, _)| n != child) {
            return refuse(
                "note_comments_unknown_content",
                &format!("the comments part holds elements in its {what} that are not {child}s"),
            );
        }
        let open = open.trim_end_matches("/>").trim_end_matches('>');
        let tag = open.trim_start_matches('<').trim_end();
        let name = tag.split_whitespace().next().unwrap_or("");
        Ok(format!("{open}>{inner}</{name}>"))
    };
    let mut body = String::new();
    let mut wrote = (false, false);
    let children = direct_child_xml(source);
    for (child, chunk) in &children {
        match child.as_str() {
            "authors" => {
                body.push_str(&rebuild(chunk, people.clone(), "author", "author list")?);
                wrote.0 = true;
            }
            "commentList" => {
                if !wrote.0 {
                    body.push_str(&format!("<authors>{people}</authors>"));
                    wrote.0 = true;
                }
                body.push_str(&rebuild(chunk, list.clone(), "comment", "comment list")?);
                wrote.1 = true;
            }
            _ => {
                if !wrote.0 {
                    body.push_str(&format!("<authors>{people}</authors>"));
                    wrote.0 = true;
                }
                if !wrote.1 {
                    body.push_str(&format!("<commentList>{list}</commentList>"));
                    wrote.1 = true;
                }
                body.push_str(chunk);
            }
        }
    }
    if !wrote.0 {
        body.push_str(&format!("<authors>{people}</authors>"));
    }
    if !wrote.1 {
        body.push_str(&format!("<commentList>{list}</commentList>"));
    }
    let close = source.rfind("</").map_or("</comments>", |at| &source[at..]);
    Ok(format!(
        "{}{root_tag}{body}{}",
        &source[..root_at],
        close.trim_end()
    ))
}

/// What a comments part holds that the notes do not: any child besides the author and comment lists (an `extLst`).
pub fn comments_foreign_content(source: &str) -> bool {
    direct_child_xml(source)
        .iter()
        .any(|(n, _)| n != "authors" && n != "commentList")
}

/// `commentsN.xml` for these notes (row by row, as Excel writes it).
pub fn comments_xml(notes: &[Note]) -> String {
    let mut authors: Vec<&str> = Vec::new();
    for n in notes {
        if !authors.contains(&n.author.as_str()) {
            authors.push(&n.author);
        }
    }
    let mut order: Vec<&Note> = notes.iter().collect();
    order.small_sort_by_key(|n| (n.row, n.col));
    let list: String = order
        .iter()
        .map(|n| {
            let id = authors
                .iter()
                .position(|a| *a == n.author)
                .unwrap_or_default();
            retarget(&n.xml, &n.address(), id)
        })
        .collect();
    let people: String = authors
        .iter()
        .map(|a| format!("<author>{}</author>", escape(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<comments xmlns=\"{NS_MAIN}\" xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" mc:Ignorable=\"xr\" xmlns:xr=\"http://schemas.microsoft.com/office/spreadsheetml/2014/revision\"><authors>{people}</authors><commentList>{list}</commentList></comments>"
    )
}

// ---- the VML drawing ----

/// One `<v:shape>` of a note in a VML drawing.
struct Shape {
    start: usize,
    end: usize,
    row: u32,
    col: u32,
    visible: bool,
}

fn tag_value(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let at = xml.find(&open)? + open.len();
    let end = xml[at..].find(&format!("</{tag}>"))?;
    Some(xml[at..at + end].trim().to_owned())
}

/// The note shapes of a VML drawing, in file order.
fn note_shapes(vml: &str) -> Vec<Shape> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = vml[from..].find("<v:shape") {
        let start = from + p;
        let after = &vml[start + 8..];
        // `<v:shapetype>` and `<v:shapelayout>` are not shapes.
        if !after.starts_with(|c: char| c.is_whitespace() || c == '>') {
            from = start + 8;
            continue;
        }
        let Some(close) = vml[start..].find("</v:shape>") else {
            break;
        };
        let end = start + close + "</v:shape>".len();
        let shape = &vml[start..end];
        from = end;
        if !shape.contains("ObjectType=\"Note\"") {
            continue;
        }
        let (Some(row), Some(col)) = (
            tag_value(shape, "x:Row").and_then(|v| v.parse().ok()),
            tag_value(shape, "x:Column").and_then(|v| v.parse().ok()),
        ) else {
            continue;
        };
        out.push(Shape {
            start,
            end,
            row,
            col,
            visible: shape.contains("<x:Visible") || shape.contains("visibility:visible"),
        });
    }
    out
}

fn replace_tag_value(shape: &str, tag: &str, value: &str) -> String {
    let open = format!("<{tag}>");
    let (Some(a), Some(b)) = (shape.find(&open), shape.find(&format!("</{tag}>"))) else {
        return shape.to_owned();
    };
    format!("{}{value}{}", &shape[..a + open.len()], &shape[b..])
}

/// The anchor `<x:Anchor>` of a shape moved by `(dr, dc)` cells: the box keeps its size and its offsets.
fn move_anchor(shape: &str, dr: i64, dc: i64) -> String {
    let (Some(a), Some(b)) = (shape.find("<x:Anchor>"), shape.find("</x:Anchor>")) else {
        return shape.to_owned();
    };
    let body = &shape[a + 10..b];
    let parts: Vec<i64> = body
        .split(',')
        .filter_map(|p| p.trim().parse().ok())
        .collect();
    if parts.len() != 8 {
        return shape.to_owned();
    }
    let mut p = parts;
    p[0] = (p[0] + dc).max(0);
    p[4] = (p[4] + dc).max(0);
    p[2] = (p[2] + dr).max(0);
    p[6] = (p[6] + dr).max(0);
    let text = p.iter().map(i64::to_string).collect::<Vec<_>>().join(", ");
    format!("{}\n    {text}{}", &shape[..a + 10], &shape[b..])
}

fn set_visible(shape: &str, visible: bool) -> String {
    let mut s = shape.replace("<x:Visible/>", "");
    while let (Some(a), Some(b)) = (s.find("<x:Visible>"), s.find("</x:Visible>")) {
        s.replace_range(a..b + "</x:Visible>".len(), "");
    }
    let (from, to) = if visible {
        ("visibility:hidden", "visibility:visible")
    } else {
        ("visibility:visible", "visibility:hidden")
    };
    s = s.replace(from, to);
    if visible {
        if let Some(at) = s.rfind("</x:ClientData>") {
            s.insert_str(at, "<x:Visible/>");
        }
    }
    s
}

fn shape_ids(vml: &str) -> u32 {
    let mut max = 0;
    let mut from = 0;
    while let Some(p) = vml[from..].find("_x0000_s") {
        let at = from + p + 8;
        let digits: String = vml[at..].chars().take_while(char::is_ascii_digit).collect();
        max = max.max(digits.parse().unwrap_or(0));
        from = at;
    }
    max
}

/// A new note's shape, the way Excel writes one: a hidden box two columns wide below and right of the cell.
fn new_shape(id: u32, note: &Note) -> String {
    let (r, c) = (note.row as i64, note.col as i64);
    let top = (r - 1).max(0);
    let visibility = if note.visible { "visible" } else { "hidden" };
    let shown = if note.visible { "<x:Visible/>" } else { "" };
    format!(
        "<v:shape id=\"_x0000_s{id}\" type=\"#_x0000_t202\" style='position:absolute;\n  margin-left:{left}pt;margin-top:{mtop}pt;width:108pt;height:59.25pt;z-index:{z};\n  visibility:{visibility}' fillcolor=\"infoBackground [80]\" strokecolor=\"none [81]\"\n  o:insetmode=\"auto\">\n  <v:fill color2=\"infoBackground [80]\"/>\n  <v:shadow color=\"none [81]\" obscured=\"t\"/>\n  <v:path o:connecttype=\"none\"/>\n  <v:textbox style='mso-direction-alt:auto'>\n   <div style='text-align:left'></div>\n  </v:textbox>\n  <x:ClientData ObjectType=\"Note\">\n   <x:MoveWithCells/>\n   <x:SizeWithCells/>\n   <x:Anchor>\n    {c1}, 15, {top}, 10, {c3}, 15, {r4}, 16</x:Anchor>\n   <x:AutoFill>False</x:AutoFill>\n   <x:Row>{r}</x:Row>\n   <x:Column>{c}</x:Column>{shown}\n  </x:ClientData>\n </v:shape>",
        left = (c + 1) * 48 + 3,
        mtop = top * 15 + 1,
        z = id % 1024,
        c1 = c + 1,
        c3 = c + 3,
        r4 = r + 3,
    )
}

fn new_vml_head(id_base: u32) -> String {
    format!(
        "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\"\n xmlns:o=\"urn:schemas-microsoft-com:office:office\"\n xmlns:x=\"urn:schemas-microsoft-com:office:excel\">\n <o:shapelayout v:ext=\"edit\">\n  <o:idmap v:ext=\"edit\" data=\"{}\"/>\n </o:shapelayout><v:shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" o:spt=\"202\"\n  path=\"m,l,21600r21600,l21600,xe\">\n  <v:stroke joinstyle=\"miter\"/>\n  <v:path gradientshapeok=\"t\" o:connecttype=\"rect\"/>\n </v:shapetype>",
        id_base
    )
}

/// The VML drawing after the notes of the sheet changed: shapes of notes that stay are kept (moved, shown or hidden
/// as the note now is), shapes of deleted notes go, every note without a shape gets one, and anything else in the
/// drawing is untouched. `source` is the drawing as read, `None` when the sheet had none; `sheet_index` makes the
/// ids of a new drawing unique among the workbook's.
pub fn vml_xml(source: Option<&str>, notes: &[Note], sheet_index: usize) -> String {
    let (mut out, tail, mut next_id);
    match source {
        Some(src) => {
            let shapes = note_shapes(src);
            let mut kept = String::new();
            let mut at = 0;
            for shape in &shapes {
                kept.push_str(&src[at..shape.start]);
                at = shape.end;
                let claimed = notes
                    .iter()
                    .find(|n| n.shape_at == Some((shape.row, shape.col)));
                if let Some(n) = claimed {
                    let mut text = src[shape.start..shape.end].to_owned();
                    let moved = (n.row, n.col) != (shape.row, shape.col);
                    if moved {
                        text = replace_tag_value(&text, "x:Row", &n.row.to_string());
                        text = replace_tag_value(&text, "x:Column", &n.col.to_string());
                        text = move_anchor(
                            &text,
                            i64::from(n.row) - i64::from(shape.row),
                            i64::from(n.col) - i64::from(shape.col),
                        );
                    }
                    if n.visible != shape.visible {
                        text = set_visible(&text, n.visible);
                    }
                    kept.push_str(&text);
                }
            }
            kept.push_str(&src[at..]);
            let close = kept.rfind("</xml>").unwrap_or(kept.len());
            tail = kept[close..].to_owned();
            out = kept[..close].to_owned();
            next_id = shape_ids(src);
        }
        None => {
            let base = (sheet_index as u32 + 1).min(63);
            out = new_vml_head(base);
            tail = "</xml>".to_owned();
            next_id = base * 1024;
        }
    }
    for n in notes.iter().filter(|n| n.shape_at.is_none()) {
        next_id += 1;
        out.push_str(&new_shape(next_id, n));
    }
    out.push_str(&tail);
    out
}

/// Whether a VML drawing holds anything but note shapes (form controls, header and footer pictures): then it is
/// kept when the last note goes.
pub fn vml_has_other_content(vml: &str) -> bool {
    let mut rest = vml.to_owned();
    for s in note_shapes(vml).iter().rev() {
        rest.replace_range(s.start..s.end, "");
    }
    rest.contains("<v:shape ") || rest.contains("<v:shape\n") || rest.contains("<v:shape\r")
}

// ---- reading ----

/// What a sheet's note parts hold, as read.
pub struct SheetNotes {
    pub notes: Vec<Note>,
    /// Part names, resolved from the sheet's relationships.
    pub comments_part: Option<String>,
    pub vml_part: Option<String>,
    /// The VML drawing's text.
    pub vml: Option<String>,
    /// The comments part's text.
    pub comments: Option<String>,
    /// The sheet's conversations part and its text, read when a note is the shadow of one.
    pub threaded: Option<(String, String)>,
}

/// A part whose elements carry a namespace prefix (`<x:comment>`) is written back under the default namespace, so
/// the prefix of its root is dropped from the chunk.
pub(crate) fn strip_prefix_of_root(xml: &str, chunk: String) -> String {
    let root = xml
        .match_indices('<')
        .map(|(at, _)| &xml[at + 1..])
        .find(|rest| !rest.starts_with('?') && !rest.starts_with('!'));
    let Some(root) = root else { return chunk };
    let name = root
        .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .next()
        .unwrap_or("");
    match name.split_once(':') {
        Some((prefix, _)) => chunk
            .replace(&format!("<{prefix}:"), "<")
            .replace(&format!("</{prefix}:"), "</"),
        None => chunk,
    }
}

fn parse_comments(part: &str, xml: &str) -> Vec<(CellAddress, String, String)> {
    let note = |detail: String| {
        nitro_xml_opc::opc::repair::note(part, nitro_xml_opc::opc::repair::What::Dropped, detail);
    };
    let top = direct_child_xml(xml);
    let mut authors: Vec<String> = Vec::new();
    for (name, chunk) in &top {
        if name == "authors" {
            let chunk = strip_prefix_of_root(xml, chunk.clone());
            for (n, a) in direct_child_xml(&chunk) {
                if n == "author" {
                    let inner = a
                        .split_once('>')
                        .map_or("", |(_, rest)| rest.trim_end_matches("</author>"));
                    authors.push(unescape(inner));
                }
            }
        }
    }
    let mut out = Vec::new();
    for (name, chunk) in &top {
        if name != "commentList" {
            continue;
        }
        for (n, raw) in direct_child_xml(chunk) {
            if n != "comment" {
                continue;
            }
            let raw = strip_prefix_of_root(xml, raw);
            let head = raw.split('>').next().unwrap_or("");
            let attrs = tag_attrs(head);
            let Some(at) = attr(&attrs, "ref").and_then(parse_address) else {
                note("a comment has no valid cell reference; it was dropped".into());
                continue;
            };
            let author = match attr(&attrs, "authorId").and_then(|v| v.parse::<usize>().ok()) {
                Some(i) if i < authors.len() => authors[i].clone(),
                _ => {
                    note(format!(
                        "the comment on {} names an author that does not exist; its author was left empty",
                        format_address(&at)
                    ));
                    String::new()
                }
            };
            out.push((at, author, raw));
        }
    }
    out
}

/// A sheet's notes with their parts. Without a comments part it reads nothing (cold open of a sheet with no notes
/// does not compile the comment parser, #30).
pub fn read_sheet_notes(pkg: &mut Package, worksheet_part: &str) -> SheetNotes {
    let mut out = SheetNotes {
        notes: Vec::new(),
        comments_part: None,
        vml_part: None,
        vml: None,
        comments: None,
        threaded: None,
    };
    out.comments_part = pkg
        .target_of_type(worksheet_part, relationship_types::COMMENTS)
        .ok()
        .flatten();
    let Some(part) = out.comments_part.clone() else {
        return out;
    };
    out.vml_part = pkg
        .target_of_type(worksheet_part, relationship_types::VML_DRAWING)
        .ok()
        .flatten();
    if let Some(vml_part) = &out.vml_part {
        out.vml =
            nitro_xml_opc::opc::repair::ok_or_note(vml_part, pkg.text(vml_part)).map(str::to_owned);
    }
    let Some(xml) = nitro_xml_opc::opc::repair::ok_or_note(&part, pkg.text(&part)) else {
        return out;
    };
    out.notes = read_notes_outlined(&part, xml, out.vml.as_deref());
    out.comments = Some(xml.to_owned());
    if out.notes.iter().any(Note::is_threaded) {
        read_threads_outlined(pkg, worksheet_part, &mut out);
    }
    out
}

#[inline(never)]
fn read_threads_outlined(pkg: &mut Package, worksheet_part: &str, out: &mut SheetNotes) {
    let Some(part) = pkg
        .target_of_type(worksheet_part, relationship_types::THREADED_COMMENT)
        .ok()
        .flatten()
    else {
        return;
    };
    let Some(text) =
        nitro_xml_opc::opc::repair::ok_or_note(&part, pkg.text(&part)).map(str::to_owned)
    else {
        return;
    };
    let persons = crate::threads::persons_part(pkg)
        .map(|(_, xml)| crate::threads::read_persons(&xml))
        .unwrap_or_default();
    crate::threads::attach(
        &mut out.notes,
        crate::threads::read_threads(&text, &persons),
    );
    out.threaded = Some((part, text));
}

#[inline(never)]
fn read_notes_outlined(part: &str, xml: &str, vml: Option<&str>) -> Vec<Note> {
    let shapes = vml.map(note_shapes).unwrap_or_default();
    parse_comments(part, xml)
        .into_iter()
        .map(|(at, author, raw)| {
            let shape = shapes.iter().find(|s| (s.row, s.col) == (at.row, at.col));
            Note {
                row: at.row,
                col: at.col,
                author,
                xml: raw,
                visible: shape.is_some_and(|s| s.visible),
                shape_at: shape.map(|s| (s.row, s.col)),
                thread: None,
            }
        })
        .collect()
}

/// The notes of a sheet part, for the model.
pub fn load_notes(pkg: &mut Package, worksheet_part: &str) -> Vec<Note> {
    read_sheet_notes(pkg, worksheet_part).notes
}
