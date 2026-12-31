// SPDX-License-Identifier: MIT
//! Table, row and cell properties written from the model: a property the edit changed replaces the one in the file, every
//! other child of `w:tblPr` / `w:trPr` / `w:tcPr` stays as it was.

use serde_json::Value;

use nitro_xml_opc::xml::{Element, Node};

use super::element::{first_w, first_w_mut, make_w, remove_w_children, set_w_attr};
use super::paragraph::border_side_el;

/// `CT_TblPr`, `CT_TrPr` (any order in the schema, Word's own here) and `CT_TcPr` children in schema order.
const TABLE_ORDER: &[&str] = &[
    "tblStyle",
    "tblpPr",
    "tblOverlap",
    "bidiVisual",
    "tblStyleRowBandSize",
    "tblStyleColBandSize",
    "tblW",
    "jc",
    "tblCellSpacing",
    "tblInd",
    "tblBorders",
    "shd",
    "tblLayout",
    "tblCellMar",
    "tblLook",
    "tblCaption",
    "tblDescription",
    "tblPrChange",
];
const ROW_ORDER: &[&str] = &[
    "cnfStyle",
    "divId",
    "gridBefore",
    "gridAfter",
    "wBefore",
    "wAfter",
    "cantSplit",
    "trHeight",
    "tblHeader",
    "tblCellSpacing",
    "jc",
    "hidden",
    "ins",
    "del",
    "trPrChange",
];
const CELL_ORDER: &[&str] = &[
    "cnfStyle",
    "tcW",
    "gridSpan",
    "hMerge",
    "vMerge",
    "tcBorders",
    "shd",
    "noWrap",
    "tcMar",
    "textDirection",
    "tcFitText",
    "vAlign",
    "hideMark",
    "headers",
    "cellIns",
    "cellDel",
    "cellMerge",
    "tcPrChange",
];
const SIDES: &[&str] = &[
    "top", "left", "bottom", "right", "insideH", "insideV", "tl2br", "tr2bl",
];

/// Put `child` in its schema place in `parent`, over the one that was there.
fn put(parent: &mut Element, order: &[&str], child: Element) {
    remove_w_children(parent, &child.local);
    let rank = |name: &str| order.iter().position(|o| *o == name).unwrap_or(order.len());
    let at = parent
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(e) if rank(&e.local) > rank(&child.local)))
        .unwrap_or(parent.children.len());
    parent.children.insert(at, Node::Element(child));
}

fn with(local: &str, attrs: &[(&str, &str)]) -> Element {
    let mut e = make_w(local);
    for (name, value) in attrs {
        set_w_attr(&mut e, name, value);
    }
    e
}

/// Change `props`' child `local` to what `make` builds, or take it away.
fn set(props: &mut Element, order: &[&str], local: &str, made: Option<Element>) {
    match made {
        Some(e) => put(props, order, e),
        None => remove_w_children(props, local),
    }
}

/// Run `f` on the properties element `local` of `parent`, made first in the element when missing and dropped when it
/// ends up empty.
fn in_props(parent: &mut Element, local: &str, f: impl FnOnce(&mut Element)) {
    if first_w(parent, local).is_none() {
        parent.children.insert(0, Node::Element(make_w(local)));
    }
    if let Some(props) = first_w_mut(parent, local) {
        f(props);
        if props.children.is_empty() {
            remove_w_children(parent, local);
        }
    }
}

/// The keys of `keys` that differ between the model and what it was opened as.
fn changed<'a>(now: &Value, base: Option<&Value>, keys: &[&'a str]) -> Vec<&'a str> {
    keys.iter()
        .copied()
        .filter(|k| now.get(*k) != base.and_then(|b| b.get(*k)))
        .collect()
}

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn twips(local: &str, v: &Value) -> Option<Element> {
    let n = v.as_i64()?;
    Some(with(local, &[("w", &n.to_string()), ("type", "dxa")]))
}

fn borders(local: &str, v: Option<&Value>) -> Option<Element> {
    let v = v.filter(|v| v.is_object())?;
    let mut out = make_w(local);
    for side in SIDES {
        if let Some(b) = v.get(*side) {
            out.children.push(Node::Element(border_side_el(side, b)));
        }
    }
    (!out.children.is_empty()).then_some(out)
}

fn margins(local: &str, v: Option<&Value>) -> Option<Element> {
    let v = v?;
    let mut out = make_w(local);
    for side in ["top", "left", "bottom", "right"] {
        if let Some(e) = v.get(side).and_then(|n| twips(side, n)) {
            out.children.push(Node::Element(e));
        }
    }
    (!out.children.is_empty()).then_some(out)
}

fn look(v: Option<&Value>) -> Option<Element> {
    let v = v?;
    let mut bits = 0u16;
    let mut out = make_w("tblLook");
    let flags = [
        ("firstRow", 0x0020),
        ("lastRow", 0x0040),
        ("firstColumn", 0x0080),
        ("lastColumn", 0x0100),
        ("noHBand", 0x0200),
        ("noVBand", 0x0400),
    ];
    let on = |name: &str| v.get(name).and_then(Value::as_bool) == Some(true);
    for (name, bit) in flags {
        if on(name) {
            bits |= bit;
        }
    }
    set_w_attr(&mut out, "val", &format!("{bits:04X}"));
    for (name, _) in flags {
        set_w_attr(&mut out, name, if on(name) { "1" } else { "0" });
    }
    Some(out)
}

const TABLE_KEYS: &[&str] = &[
    "style",
    "widthTwips",
    "widthPct",
    "justification",
    "indentTwips",
    "borders",
    "tableLayout",
    "cellMargins",
    "look",
];

/// `w:tblPr` and the widths of `w:tblGrid`.
pub(super) fn sync_table(out: &mut Element, table: &Value, base: Option<&Value>) {
    let keys = changed(table, base, TABLE_KEYS);
    if !keys.is_empty() {
        in_props(out, "tblPr", |p| {
            for key in keys {
                let v = table.get(key);
                match key {
                    "style" => {
                        let e = text(table, key).map(|s| with("tblStyle", &[("val", s)]));
                        set(p, TABLE_ORDER, "tblStyle", e);
                    }
                    "widthTwips" => {
                        if let Some(e) = v.and_then(|v| twips("tblW", v)) {
                            put(p, TABLE_ORDER, e);
                        }
                    }
                    // Not in the reader's model: set by an edit, in percent of the text's width (0: as wide as the text needs).
                    "widthPct" => {
                        if let Some(n) = v.and_then(Value::as_i64) {
                            let w = (n * 50).to_string();
                            let kind = if n == 0 { "auto" } else { "pct" };
                            put(p, TABLE_ORDER, with("tblW", &[("w", &w), ("type", kind)]));
                        }
                    }
                    "justification" => {
                        let e = text(table, key).map(|s| with("jc", &[("val", s)]));
                        set(p, TABLE_ORDER, "jc", e);
                    }
                    "indentTwips" => {
                        set(p, TABLE_ORDER, "tblInd", v.and_then(|v| twips("tblInd", v)))
                    }
                    "borders" => set(p, TABLE_ORDER, "tblBorders", borders("tblBorders", v)),
                    "tableLayout" => {
                        let e = text(table, key).map(|s| with("tblLayout", &[("type", s)]));
                        set(p, TABLE_ORDER, "tblLayout", e);
                    }
                    "cellMargins" => set(p, TABLE_ORDER, "tblCellMar", margins("tblCellMar", v)),
                    _ => set(p, TABLE_ORDER, "tblLook", look(v)),
                }
            }
        });
    }
    if table.get("grid") != base.and_then(|b| b.get("grid")) {
        let widths = table.get("grid").and_then(Value::as_array);
        let cols = first_w_mut(out, "tblGrid").map(|g| &mut g.children);
        if let (Some(widths), Some(cols)) = (widths, cols) {
            let cols = cols.iter_mut().filter_map(|n| match n {
                Node::Element(e) if e.local == "gridCol" => Some(e),
                _ => None,
            });
            for (col, w) in cols.zip(widths) {
                if let Some(w) = w.as_i64() {
                    set_w_attr(col, "w", &w.to_string());
                }
            }
        }
    }
}

/// `w:trPr` of a row whose model properties are `row`.
pub(super) fn sync_row(tr: &mut Element, row: Option<&Value>, base: Option<&Value>) {
    let none = Value::Null;
    let row = row.unwrap_or(&none);
    let keys = changed(
        row,
        base,
        &["heightTwips", "heightRule", "cantSplit", "header"],
    );
    if keys.is_empty() {
        return;
    }
    in_props(tr, "trPr", |p| {
        let flag = |key: &str, local: &str| {
            (row.get(key).and_then(Value::as_bool) == Some(true)).then(|| make_w(local))
        };
        for key in keys {
            match key {
                "cantSplit" => set(p, ROW_ORDER, "cantSplit", flag(key, "cantSplit")),
                "header" => set(p, ROW_ORDER, "tblHeader", flag(key, "tblHeader")),
                _ => {
                    let e = row.get("heightTwips").and_then(Value::as_i64).map(|h| {
                        let rule = text(row, "heightRule").unwrap_or("atLeast");
                        with("trHeight", &[("val", &h.to_string()), ("hRule", rule)])
                    });
                    set(p, ROW_ORDER, "trHeight", e);
                }
            }
        }
    });
}

const CELL_KEYS: &[&str] = &[
    "widthTwips",
    "gridSpan",
    "verticalMerge",
    "borders",
    "shadingFill",
    "margins",
    "textDirection",
    "verticalAlign",
];

/// `w:tcPr` of a cell.
pub(super) fn sync_cell(tc: &mut Element, cell: &Value, base: Option<&Value>) {
    let keys = changed(cell, base, CELL_KEYS);
    if keys.is_empty() {
        return;
    }
    in_props(tc, "tcPr", |p| {
        for key in keys {
            let v = cell.get(key);
            match key {
                "widthTwips" => set(p, CELL_ORDER, "tcW", v.and_then(|v| twips("tcW", v))),
                "gridSpan" => {
                    let e = v
                        .and_then(Value::as_i64)
                        .filter(|n| *n > 1)
                        .map(|n| with("gridSpan", &[("val", &n.to_string())]));
                    set(p, CELL_ORDER, "gridSpan", e);
                }
                "verticalMerge" => {
                    let e = text(cell, key).map(|s| match s {
                        "restart" => with("vMerge", &[("val", "restart")]),
                        _ => make_w("vMerge"),
                    });
                    set(p, CELL_ORDER, "vMerge", e);
                }
                "borders" => set(p, CELL_ORDER, "tcBorders", borders("tcBorders", v)),
                "shadingFill" => {
                    let e = text(cell, key).map(|fill| {
                        let fill = fill.trim_start_matches('#');
                        with(
                            "shd",
                            &[("val", "clear"), ("color", "auto"), ("fill", fill)],
                        )
                    });
                    set(p, CELL_ORDER, "shd", e);
                }
                "margins" => set(p, CELL_ORDER, "tcMar", margins("tcMar", v)),
                "textDirection" => {
                    let e = text(cell, key).map(|s| with("textDirection", &[("val", s)]));
                    set(p, CELL_ORDER, "textDirection", e);
                }
                _ => {
                    let e = text(cell, key).map(|s| with("vAlign", &[("val", s)]));
                    set(p, CELL_ORDER, "vAlign", e);
                }
            }
        }
    });
}
