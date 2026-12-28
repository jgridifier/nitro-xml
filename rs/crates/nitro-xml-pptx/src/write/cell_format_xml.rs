// SPDX-License-Identifier: MIT
//! Write the formats an edit set on a table cell (`TableCellModel::formats`, `paragraph_formats`) onto the cell's
//! `a:txBody`, over the `a:rPr` and `a:pPr` it already has (#1269).
//!
//! A format on part of a run splits the run in two or three, each piece keeping the run's own properties. Only the
//! properties the format names are set, so `lang`, spacing, links and the like stay as authored. Nothing here
//! guesses: a range the runs do not cover, or a paragraph count that does not match the model, is an error.

use nitro_xml_opc::xml::ns;
use nitro_xml_opc::xml::{Element, Node};
use serde_json::{Map, Value};

use super::slide_xml::{
    attr, child_mut, child_ref, elem, is_a, remove_attr, remove_children, run_text, set_attr,
    set_rpr_child, set_text, solid_fill_of, strip_rpr,
};
use crate::edit::table::TableCellModel;
use crate::table_cell_text::ListKind;

/// Write the authored formats of `cell` onto `tc`. A cell nothing was formatted on is left as it is.
pub(super) fn apply_cell_formats(tc: &mut Element, cell: &TableCellModel) -> Result<(), String> {
    if !cell.has_authored_format() && (cell.typing_style.is_empty() || !cell.text.is_empty()) {
        return Ok(());
    }
    if child_ref(tc, "txBody", ns::A).is_none() {
        let mut body = elem(ns::A, "txBody");
        body.children.push(Node::Element(elem(ns::A, "bodyPr")));
        body.children.push(Node::Element(elem(ns::A, "lstStyle")));
        body.children.push(Node::Element(elem(ns::A, "p")));
        tc.children.insert(0, Node::Element(body));
    }
    let body = child_mut(tc, "txBody", ns::A).ok_or("the cell has no text body")?;
    let chars: Vec<char> = cell.text.chars().collect();
    for f in cell.formats.iter().filter(|f| !f.opened) {
        style_runs(body, &chars, f.from, f.to, &f.style)?;
    }
    merge_equal_runs(body);
    if cell.text.is_empty() {
        for style in &cell.typing_style {
            style_empty_paragraphs(body, style)?;
        }
    }
    if !cell.paragraph_formats.iter().any(|p| p.is_authored()) {
        return Ok(());
    }
    // `a:lstStyle` stands in for the body while a paragraph is borrowed from it: it decides the list a paragraph with
    // no `a:buChar` of its own shows.
    let mut list_style_holder = elem(ns::A, "txBody");
    if let Some(list_style) = child_ref(body, "lstStyle", ns::A) {
        list_style_holder
            .children
            .push(Node::Element(list_style.clone()));
    }
    let paras: Vec<&mut Element> = body
        .children
        .iter_mut()
        .filter_map(|n| match n {
            Node::Element(p) if is_a(p, "p") => Some(p),
            _ => None,
        })
        .collect();
    if paras.len() != cell.paragraph_formats.len() {
        return Err(format!(
            "the cell model has {} paragraph(s) but the file has {}, so their format cannot be placed",
            cell.paragraph_formats.len(),
            paras.len()
        ));
    }
    for (p, f) in paras.into_iter().zip(&cell.paragraph_formats) {
        if let Some(painted) = &f.painted {
            super::slide_xml::write_painted_ppr(p, painted);
        }
        if f.list.is_some() || f.level.is_some() {
            write_list(p, &list_style_holder, f)?;
        }
        if f.align.is_none() && f.line_spacing_pct.is_none() {
            continue;
        }
        if child_ref(p, "pPr", ns::A).is_none() {
            p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
        }
        let ppr = child_mut(p, "pPr", ns::A).ok_or("the paragraph has no a:pPr")?;
        if let Some(align) = &f.align {
            let token = match align.as_str() {
                "left" => "l",
                "center" => "ctr",
                "right" => "r",
                "justify" => "just",
                other => return Err(format!("`{other}` is not a paragraph alignment")),
            };
            set_attr(ppr, "algn", token);
        }
        if let Some(pct) = f.line_spacing_pct {
            remove_children(ppr, ns::A, &["lnSpc"]);
            let mut spc = elem(ns::A, "spcPct");
            set_attr(&mut spc, "val", &pct.to_string());
            let mut ln = elem(ns::A, "lnSpc");
            ln.children.push(Node::Element(spc));
            // `a:lnSpc` is the first child of `a:pPr`.
            ppr.children.insert(0, Node::Element(ln));
        }
    }
    Ok(())
}

/// One list level in EMU: what Increase List Level adds to a paragraph's left margin.
const LEVEL_EMU: i64 = 457_200;

/// `(marL, indent)` in EMU of a paragraph at `level` showing `kind`, as PowerPoint writes them: a bullet hangs by
/// 285750, a number by 342900, and no list has no hang.
fn list_indent(kind: ListKind, level: u8) -> (i64, i64) {
    let step = LEVEL_EMU * i64::from(level);
    match kind {
        ListKind::None => (step, 0),
        ListKind::Bullet => (285_750 + step, -285_750),
        ListKind::Numbered => (342_900 + step, -342_900),
    }
}

/// The `a:pPr` children that hold a paragraph's list marker (and its font), replaced as a unit.
const LIST_MARKER_CHILDREN: [&str; 6] = [
    "buFontTx",
    "buFont",
    "buNone",
    "buChar",
    "buAutoNum",
    "buBlip",
];

/// Make paragraph `p` show the list kind and level the cell model has for it (`f`), writing only what differs from the
/// file: the marker when the kind changed, `lvl` when the level did, and the margin and hanging indent with either. A
/// paragraph that already shows both is left as it was, so its own bullet character and font stay. Every other `a:pPr`
/// attribute and child (alignment, spacing, bullet colour and size, tabs) is kept.
fn write_list(
    p: &mut Element,
    list_style: &Element,
    f: &crate::edit::cell_format::CellParaFormat,
) -> Result<(), String> {
    let have_kind = crate::table_cell_text::paragraph_list_kind(p, list_style);
    let have_level = match child_ref(p, "pPr", ns::A).and_then(|pp| attr(pp, "lvl")) {
        None => 0,
        Some(v) => v
            .trim()
            .parse::<u8>()
            .map_err(|_| format!("`{v}` is not a list level (a:pPr/@lvl)"))?,
    };
    let (want_kind, want_level) = (f.kind(), f.level_now());
    if have_kind == want_kind && have_level == want_level {
        return Ok(());
    }
    if child_ref(p, "pPr", ns::A).is_none() {
        p.children.insert(0, Node::Element(elem(ns::A, "pPr")));
    }
    let ppr = child_mut(p, "pPr", ns::A).ok_or("the paragraph has no a:pPr")?;
    let have_margin = attr(ppr, "marL").map(str::to_owned);
    let have_hang = attr(ppr, "indent").map(str::to_owned);
    let (mar_l, indent) = if have_kind != want_kind {
        // A new kind of list sets its own margin and hang.
        list_indent(want_kind, want_level)
    } else {
        // The same list one level over: the margin moves by a level, the hang stays as authored.
        let parse = |name: &str, v: &Option<String>| -> Result<Option<i64>, String> {
            v.as_deref()
                .map(|v| {
                    v.trim()
                        .parse::<i64>()
                        .map_err(|_| format!("`{v}` is not a margin (a:pPr/@{name})"))
                })
                .transpose()
        };
        let (std_margin, std_hang) = list_indent(want_kind, have_level);
        let margin = parse("marL", &have_margin)?.unwrap_or(std_margin);
        let hang = parse("indent", &have_hang)?.unwrap_or(std_hang);
        (
            (margin + (i64::from(want_level) - i64::from(have_level)) * LEVEL_EMU).max(0),
            hang,
        )
    };
    if have_kind != want_kind {
        remove_children(ppr, ns::A, &LIST_MARKER_CHILDREN);
        // The marker follows `a:buClr` / `a:buSz*` and its font, and comes before tabs, the default run properties
        // and the extension list.
        let at = ppr
            .children
            .iter()
            .position(|c| {
                matches!(c, Node::Element(e) if is_a(e, "tabLst") || is_a(e, "defRPr") || is_a(e, "extLst"))
            })
            .unwrap_or(ppr.children.len());
        let marker = match want_kind {
            ListKind::None => elem(ns::A, "buNone"),
            ListKind::Bullet => {
                let mut bu = elem(ns::A, "buChar");
                set_attr(&mut bu, "char", "\u{2022}");
                bu
            }
            ListKind::Numbered => {
                let mut bu = elem(ns::A, "buAutoNum");
                set_attr(&mut bu, "type", "arabicPeriod");
                bu
            }
        };
        ppr.children.insert(at, Node::Element(marker));
        let face = match want_kind {
            ListKind::None => None,
            ListKind::Bullet => Some("Arial"),
            // The heading font, so the number matches the text's weight as PowerPoint's own numbering does.
            ListKind::Numbered => Some("+mj-lt"),
        };
        if let Some(face) = face {
            let mut bu_font = elem(ns::A, "buFont");
            set_attr(&mut bu_font, "typeface", face);
            ppr.children.insert(at, Node::Element(bu_font));
        }
    }
    if want_level == 0 {
        remove_attr(ppr, "lvl");
    } else {
        set_attr(ppr, "lvl", &want_level.to_string());
    }
    set_attr(ppr, "marL", &mar_l.to_string());
    set_attr(ppr, "indent", &indent.to_string());
    Ok(())
}

/// Set `style` on the characters `from..to` of the cell's text, splitting the runs at both edges.
fn style_runs(
    body: &mut Element,
    chars: &[char],
    from: usize,
    to: usize,
    style: &Map<String, Value>,
) -> Result<(), String> {
    let mut pos = 0usize;
    let mut styled = 0usize;
    let mut first = true;
    for child in &mut body.children {
        let Node::Element(p) = child else { continue };
        if !is_a(p, "p") {
            continue;
        }
        if !first {
            pos += 1; // the paragraph break
        }
        first = false;
        let mut rebuilt = Vec::with_capacity(p.children.len());
        for node in std::mem::take(&mut p.children) {
            let Node::Element(run) = node else {
                rebuilt.push(node);
                continue;
            };
            // A line break and a field are one step of the text each, and take the format whole.
            if is_a(&run, "br") || (is_a(&run, "fld") && !run_text(&run).is_empty()) {
                let mut run = run;
                if from <= pos && pos < to {
                    apply_style(&mut run, style)?;
                    styled += 1;
                }
                pos += 1;
                rebuilt.push(Node::Element(run));
                continue;
            }
            if !is_a(&run, "r") {
                rebuilt.push(Node::Element(run));
                continue;
            }
            let text: Vec<char> = run_text(&run).chars().collect();
            let (start, end) = (pos, pos + text.len());
            pos = end;
            let (a, b) = (from.max(start), to.min(end));
            if a >= b {
                rebuilt.push(Node::Element(run));
                continue;
            }
            let piece = |lo: usize, hi: usize| {
                let mut r = run.clone();
                if (lo, hi) != (start, end) {
                    let part: String = text[lo - start..hi - start].iter().collect();
                    if let Some(t) = child_mut(&mut r, "t", ns::A) {
                        set_text(t, &part);
                    }
                }
                r
            };
            if a > start {
                rebuilt.push(Node::Element(piece(start, a)));
            }
            let mut mid = piece(a, b);
            apply_style(&mut mid, style)?;
            rebuilt.push(Node::Element(mid));
            styled += b - a;
            if b < end {
                rebuilt.push(Node::Element(piece(b, end)));
            }
        }
        p.children = rebuilt;
    }
    let wanted = chars[from..to].iter().filter(|c| **c != '\n').count();
    if styled != wanted {
        return Err(format!(
            "the format on {from}..{to} reached {styled} of {wanted} characters: the cell's runs do not match its text"
        ));
    }
    Ok(())
}

/// Set `style` on the `a:endParaRPr` of each paragraph of an empty cell, which is what text typed into it takes.
fn style_empty_paragraphs(body: &mut Element, style: &Map<String, Value>) -> Result<(), String> {
    for child in &mut body.children {
        let Node::Element(p) = child else { continue };
        if !is_a(p, "p") {
            continue;
        }
        let at = p
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if is_a(e, "endParaRPr")));
        // Styled as a run's properties, then put back under its own name.
        let mut run = elem(ns::A, "r");
        if let Some(Node::Element(mut end)) = at.map(|i| p.children.remove(i)) {
            end.local = "rPr".to_owned();
            run.children.push(Node::Element(end));
        }
        apply_style(&mut run, style)?;
        if let Some(rpr) = child_ref(&run, "rPr", ns::A) {
            let mut end = rpr.clone();
            end.local = "endParaRPr".to_owned();
            let at = at.unwrap_or(p.children.len());
            p.children.insert(at, Node::Element(end));
        }
    }
    Ok(())
}

/// Runs next to each other with the same `a:rPr` are one run: formats set one character at a time (typing with a held
/// format) leave one run per character otherwise.
fn merge_equal_runs(body: &mut Element) {
    for child in &mut body.children {
        let Node::Element(p) = child else { continue };
        if !is_a(p, "p") {
            continue;
        }
        let mut merged: Vec<Node> = Vec::with_capacity(p.children.len());
        for node in std::mem::take(&mut p.children) {
            if let (Some(Node::Element(prev)), Node::Element(run)) = (merged.last_mut(), &node) {
                let plain = |r: &Element| {
                    is_a(r, "r")
                        && r.children.iter().all(
                            |c| matches!(c, Node::Element(e) if is_a(e, "rPr") || is_a(e, "t")),
                        )
                };
                if plain(prev)
                    && plain(run)
                    && child_ref(prev, "rPr", ns::A) == child_ref(run, "rPr", ns::A)
                {
                    let text = format!("{}{}", run_text(prev), run_text(run));
                    if let Some(t) = child_mut(prev, "t", ns::A) {
                        set_text(t, &text);
                        continue;
                    }
                }
            }
            merged.push(node);
        }
        p.children = merged;
    }
}

fn flag(style: &Map<String, Value>, key: &str) -> Option<bool> {
    style.get(key).and_then(Value::as_bool)
}

/// The properties `style` names, set on the run's `a:rPr` (made when the run has none).
fn apply_style(run: &mut Element, style: &Map<String, Value>) -> Result<(), String> {
    if child_ref(run, "rPr", ns::A).is_none() {
        run.children.insert(0, Node::Element(elem(ns::A, "rPr")));
    }
    // Clear All Formatting first: what else the format names is then set on the bare run.
    if flag(style, "clear") == Some(true) {
        strip_rpr(run);
    }
    let rpr = child_mut(run, "rPr", ns::A).ok_or("the run has no a:rPr")?;
    for (key, name) in [("bold", "b"), ("italic", "i")] {
        if let Some(on) = flag(style, key) {
            set_attr(rpr, name, if on { "1" } else { "0" });
        }
    }
    if let Some(on) = flag(style, "underline") {
        if on {
            set_attr(rpr, "u", "sng");
        } else {
            remove_attr(rpr, "u");
        }
    }
    // One `@strike`: double wins when both are named on; an off only clears its own kind.
    let have = attr(rpr, "strike").map(str::to_owned);
    match (flag(style, "doubleStrike"), flag(style, "strike")) {
        (Some(true), _) => set_attr(rpr, "strike", "dblStrike"),
        (_, Some(true)) => set_attr(rpr, "strike", "sngStrike"),
        (Some(false), Some(false)) => remove_attr(rpr, "strike"),
        (Some(false), None) if have.as_deref() == Some("dblStrike") => remove_attr(rpr, "strike"),
        (None, Some(false)) if have.as_deref() == Some("sngStrike") => remove_attr(rpr, "strike"),
        _ => {}
    }
    let have = attr(rpr, "cap").map(str::to_owned);
    match (flag(style, "allCaps"), flag(style, "smallCaps")) {
        (Some(true), _) => set_attr(rpr, "cap", "all"),
        (_, Some(true)) => set_attr(rpr, "cap", "small"),
        (Some(false), Some(false)) => remove_attr(rpr, "cap"),
        (Some(false), None) if have.as_deref() == Some("all") => remove_attr(rpr, "cap"),
        (None, Some(false)) if have.as_deref() == Some("small") => remove_attr(rpr, "cap"),
        _ => {}
    }
    if let Some(n) = style.get("baseline").and_then(Value::as_i64) {
        if n == 0 {
            remove_attr(rpr, "baseline");
        } else {
            set_attr(rpr, "baseline", &n.to_string());
        }
    }
    if let Some(n) = style.get("spacing").and_then(Value::as_i64) {
        set_attr(rpr, "spc", &n.to_string());
    }
    if let Some(hex) = style.get("highlight").and_then(Value::as_str) {
        if hex.is_empty() {
            remove_children(rpr, ns::A, &["highlight"]);
        } else {
            let mut clr = elem(ns::A, "srgbClr");
            set_attr(&mut clr, "val", hex);
            let mut hl = elem(ns::A, "highlight");
            hl.children.push(Node::Element(clr));
            set_rpr_child(rpr, &["highlight"], hl);
        }
    }
    if let Some(px) = style.get("fontSize").and_then(Value::as_f64) {
        // CSS px to hundredths of a point.
        let sz = (px * (72.0 / 96.0) * 100.0).round() as i64;
        set_attr(rpr, "sz", &sz.to_string());
    }
    if let Some(color) = style.get("color").and_then(Value::as_str) {
        set_rpr_child(
            rpr,
            &[
                "noFill",
                "solidFill",
                "gradFill",
                "blipFill",
                "pattFill",
                "grpFill",
            ],
            solid_fill_of(color),
        );
    }
    if let Some(face) = style.get("typeface").and_then(Value::as_str) {
        let mut latin = elem(ns::A, "latin");
        set_attr(&mut latin, "typeface", face);
        set_rpr_child(rpr, &["latin"], latin);
    }
    // What Format Painter carries that has no field of its own (kerning, underline style, theme colour, outline ...).
    if let Some(ext) = style.get("ext") {
        let ext = serde_json::from_value(ext.clone())
            .map_err(|e| format!("the painted character format is malformed: {e}"))?;
        super::slide_xml::write_run_ext(run, ext);
    }
    Ok(())
}
