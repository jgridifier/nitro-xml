// SPDX-License-Identifier: MIT
//! Write an edited table row and cell back into `a:tbl`, keeping what the model does not carry.
//!
//! The editable model holds a cell as flat text. A cell that came from the opened file names its `a:tc`
//! (`TableCellModel::source`), so the cell is written as that element: its `a:tcPr`, attributes and extension
//! list stay as they were, and when its text changed only the text moves. Each character of the new text keeps
//! the `a:rPr` of the run it came from; text typed in is formatted like the character before it (as
//! PowerPoint does), and a paragraph made by Enter keeps the `a:pPr` of the paragraph it was split from.
//! A row names its `a:tr` the same way, so row attributes and the extension list survive.

use nitro_xml_opc::drawingml::{emu_to_pixels, EMU_PER_PIXEL};
use nitro_xml_opc::xml::ns;
use nitro_xml_opc::xml::{Element, Node};

use super::slide_xml::{
    attr, child_mut, child_ref, elem, is_a, remove_attr, remove_children, run_text, set_attr,
    set_text,
};
use crate::edit::shapes::{FIELD_CHAR, LINE_BREAK_CHAR};
use crate::edit::table::{TableCellModel, TableRowModel, CELL_LOOK_FILLS, CELL_LOOK_PARTS};

/// The rows of the `a:tbl` as opened, which the edited model's `source` indexes point into.
pub(super) fn source_rows(tbl: &Element) -> Vec<Element> {
    tbl.children
        .iter()
        .filter_map(|n| match n {
            Node::Element(tr) if is_a(tr, "tr") => Some(tr.clone()),
            _ => None,
        })
        .collect()
}

/// The identity elements named `local` (`rowId`, `colId`) of a row or grid column (inside its extension list).
fn identity_elements<'a>(owner: &'a mut Element, local: &str) -> Vec<&'a mut Element> {
    let mut found = Vec::new();
    for ext_list in owner.children.iter_mut() {
        let Node::Element(list) = ext_list else {
            continue;
        };
        if !is_a(list, "extLst") {
            continue;
        }
        for ext in list.children.iter_mut() {
            let Node::Element(ext) = ext else { continue };
            for id in ext.children.iter_mut() {
                if let Node::Element(id) = id {
                    if id.local == local {
                        found.push(id);
                    }
                }
            }
        }
    }
    found
}

/// The `a:gridCol`s of the `a:tbl` as opened, which the edited model's `source_col` indexes point into.
pub(super) fn source_columns(tbl: &Element) -> Vec<Element> {
    tbl.children
        .iter()
        .filter_map(|n| match n {
            Node::Element(grid) if is_a(grid, "tblGrid") => Some(grid),
            _ => None,
        })
        .flat_map(|grid| {
            grid.children.iter().filter_map(|n| match n {
                Node::Element(col) if is_a(col, "gridCol") => Some(col.clone()),
                _ => None,
            })
        })
        .collect()
}

/// Hands out `a16:rowId` / `a16:colId` values for rows and columns that copy another: the largest id the opened table
/// has, plus one, wrapping at 2^32 and skipping any id in use. Deterministic, so a save is reproducible.
pub(super) struct FreshIds {
    local: &'static str,
    used: std::collections::BTreeSet<u32>,
    last: u32,
}

impl FreshIds {
    /// Ids of the `a16:rowId`s of the opened rows.
    pub(super) fn for_rows(source: &[Element]) -> Self {
        Self::new(source, "rowId")
    }

    /// Ids of the `a16:colId`s of the opened grid columns.
    pub(super) fn for_columns(source: &[Element]) -> Self {
        Self::new(source, "colId")
    }

    fn new(source: &[Element], local: &'static str) -> Self {
        let mut used = std::collections::BTreeSet::new();
        for owner in source {
            let mut owner = owner.clone();
            for id in identity_elements(&mut owner, local) {
                if let Some(v) = attr(id, "val").and_then(|v| v.parse::<u32>().ok()) {
                    used.insert(v);
                }
            }
        }
        let last = used.last().copied().unwrap_or(0);
        Self { local, used, last }
    }

    /// Give the row or column a new id in place of the copied one. One that has no id gets none.
    pub(super) fn renew(&mut self, tr: &mut Element) {
        for id in identity_elements(tr, self.local) {
            let mut next = self.last.wrapping_add(1);
            while self.used.contains(&next) {
                next = next.wrapping_add(1);
            }
            self.last = next;
            self.used.insert(next);
            set_attr(id, "val", &next.to_string());
        }
    }
}

pub(super) fn table_row(row: &TableRowModel, source: &[Element]) -> Result<Element, String> {
    let px = row.height.filter(|h| *h > 0.0).unwrap_or(40.0);
    let original = row.source_row.and_then(|i| source.get(i));
    let mut tr = match original {
        Some(orig) => {
            let mut bare = orig.clone();
            bare.children
                .retain(|n| !matches!(n, Node::Element(c) if is_a(c, "tc")));
            bare
        }
        None => elem(ns::A, "tr"),
    };
    let kept_h = original
        .and_then(|o| attr(o, "h"))
        .and_then(|h| h.parse::<i64>().ok())
        .filter(|h| (emu_to_pixels(*h) - px).abs() < 1e-9);
    let h = kept_h.unwrap_or_else(|| ((px * EMU_PER_PIXEL as f64).round() as i64).max(1));
    set_attr(&mut tr, "h", &h.to_string());
    // New cells go before the row's extension list, which a row without cells of its own has at the front.
    let at = tr
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(c) if is_a(c, "extLst")))
        .unwrap_or(tr.children.len());
    let cells = row
        .cells
        .iter()
        .map(|cell| table_cell(cell, source).map(Node::Element))
        .collect::<Result<Vec<Node>, String>>()?;
    tr.children.splice(at..at, cells);
    Ok(tr)
}

/// The cell as the model has it, then the formats an edit set on it.
fn table_cell(cell: &TableCellModel, source: &[Element]) -> Result<Element, String> {
    let mut tc = unformatted_cell(cell, source);
    super::cell_format_xml::apply_cell_formats(&mut tc, cell)?;
    Ok(tc)
}

fn unformatted_cell(cell: &TableCellModel, source: &[Element]) -> Element {
    let original = cell.source.and_then(|(r, c)| {
        let tr = source.get(r)?;
        tr.children
            .iter()
            .filter_map(|n| match n {
                Node::Element(tc) if is_a(tc, "tc") => Some(tc),
                _ => None,
            })
            .nth(c)
    });
    let Some(original) = original else {
        return new_cell(cell);
    };
    let mut tc = original.clone();
    for (name, on) in [
        ("gridSpan", cell.grid_span > 1),
        ("rowSpan", cell.row_span > 1),
    ] {
        if on {
            let n = if name == "gridSpan" {
                cell.grid_span
            } else {
                cell.row_span
            };
            set_attr(&mut tc, name, &n.to_string());
        } else {
            remove_attr(&mut tc, name);
        }
    }
    for (name, on) in [("hMerge", cell.h_merge), ("vMerge", cell.v_merge)] {
        if on {
            set_attr(&mut tc, name, "1");
        } else {
            remove_attr(&mut tc, name);
        }
    }
    if cell.text != crate::table::cell_model_text(original) {
        rewrite_text(&mut tc, &cell.text);
    }
    if let Some(anchor) = cell.anchor {
        set_anchor(&mut tc, anchor);
    }
    set_borders_and_fill(&mut tc, cell);
    tc
}

/// `a:tcPr` children in schema order: the four edges, the diagonals, `cell3D`, the fill, then `headers` and `extLst`.
const TCPR_ORDER: &[&str] = &[
    "lnL", "lnR", "lnT", "lnB", "lnTlToBr", "lnBlToTr", "cell3D", "FILL", "headers", "extLst",
];
const FILLS: &[&str] = &[
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

fn tcpr_rank(el: &Element) -> usize {
    let key = if FILLS.contains(&el.local.as_str()) {
        "FILL"
    } else {
        el.local.as_str()
    };
    TCPR_ORDER
        .iter()
        .position(|k| *k == key)
        .unwrap_or(TCPR_ORDER.len())
}

/// Put `child` into `a:tcPr` in schema order, replacing any with the same name (or any fill, for a fill).
fn put_tcpr(pr: &mut Element, child: Element) {
    let fill = FILLS.contains(&child.local.as_str());
    pr.children.retain(|n| match n {
        Node::Element(c) if c.ns.as_deref() == Some(ns::A) => {
            !(c.local == child.local || (fill && FILLS.contains(&c.local.as_str())))
        }
        _ => true,
    });
    let rank = tcpr_rank(&child);
    let at = pr
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(c) if tcpr_rank(c) > rank))
        .unwrap_or(pr.children.len());
    pr.children.insert(at, Node::Element(child));
}

/// A plain hex colour as `a:srgbClr`, a theme colour as `a:schemeClr` (see `edit::color`).
fn solid(color: &str) -> Element {
    super::slide_xml::solid_fill_of(color)
}

/// Table Design's Shading and Borders and Table Layout's Cell Margins (#1427): what an edit set on the cell, written
/// into its `a:tcPr`.
fn set_borders_and_fill(tc: &mut Element, cell: &TableCellModel) {
    if cell.fill.is_none()
        && cell.edges.iter().all(Option::is_none)
        && cell.margins.is_none()
        && cell.look.is_none()
    {
        return;
    }
    if child_ref(tc, "tcPr", ns::A).is_none() {
        let at = tc
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(c) if is_a(c, "extLst")))
            .unwrap_or(tc.children.len());
        tc.children.insert(at, Node::Element(elem(ns::A, "tcPr")));
    }
    let Some(pr) = child_mut(tc, "tcPr", ns::A) else {
        return;
    };
    if let Some(look) = &cell.look {
        if look.whole {
            let parts = if look.keep_fill {
                &CELL_LOOK_PARTS[..CELL_LOOK_FILLS]
            } else {
                CELL_LOOK_PARTS
            };
            remove_children(pr, ns::A, parts);
            for name in ["marL", "marR", "marT", "marB"] {
                remove_attr(pr, name);
            }
        }
        for (name, emu) in &look.margins {
            set_attr(pr, name, &emu.max(&0).to_string());
        }
        for part in &look.parts {
            put_tcpr(pr, part.to_element());
        }
    }
    if let Some(margins) = cell.margins {
        for (emu, name) in margins.iter().zip(["marL", "marR", "marT", "marB"]) {
            set_attr(pr, name, &emu.max(&0).to_string());
        }
    }
    for (edge, name) in cell.edges.iter().zip(["lnL", "lnR", "lnT", "lnB"]) {
        let Some(edge) = edge else { continue };
        let mut ln = elem(ns::A, name);
        set_attr(&mut ln, "w", &edge.width.max(0).to_string());
        set_attr(&mut ln, "cap", "flat");
        set_attr(&mut ln, "cmpd", "sng");
        set_attr(&mut ln, "algn", "ctr");
        match edge.color.as_deref() {
            Some(color) => {
                ln.children.push(Node::Element(solid(color)));
                let mut dash = elem(ns::A, "prstDash");
                set_attr(&mut dash, "val", "solid");
                ln.children.push(Node::Element(dash));
                ln.children.push(Node::Element(elem(ns::A, "round")));
            }
            None => ln.children.push(Node::Element(elem(ns::A, "noFill"))),
        }
        put_tcpr(pr, ln);
    }
    match &cell.fill {
        Some(crate::edit::table::CellFill::Solid { color }) => put_tcpr(pr, solid(color)),
        Some(crate::edit::table::CellFill::None) => put_tcpr(pr, elem(ns::A, "noFill")),
        None => {}
    }
}

/// Set `a:tcPr@anchor`, adding an empty `a:tcPr` after the text body when the cell has none. The rest of the cell's
/// properties stay as they were.
fn set_anchor(tc: &mut Element, anchor: crate::edit::table::CellAnchor) {
    if child_ref(tc, "tcPr", ns::A).is_none() {
        // `a:tcPr` follows `a:txBody` and comes before the cell's extension list.
        let at = tc
            .children
            .iter()
            .position(|n| matches!(n, Node::Element(c) if is_a(c, "extLst")))
            .unwrap_or(tc.children.len());
        tc.children.insert(at, Node::Element(elem(ns::A, "tcPr")));
    }
    if let Some(pr) = child_mut(tc, "tcPr", ns::A) {
        set_attr(pr, "anchor", anchor.attr_value());
    }
}

/// A cell the model made up: an empty `a:tcPr` and one paragraph per line of its text.
fn new_cell(cell: &TableCellModel) -> Element {
    let mut tc = elem(ns::A, "tc");
    if cell.grid_span > 1 {
        set_attr(&mut tc, "gridSpan", &cell.grid_span.to_string());
    }
    if cell.row_span > 1 {
        set_attr(&mut tc, "rowSpan", &cell.row_span.to_string());
    }
    if cell.h_merge {
        set_attr(&mut tc, "hMerge", "1");
    }
    if cell.v_merge {
        set_attr(&mut tc, "vMerge", "1");
    }
    let mut body = elem(ns::A, "txBody");
    body.children.push(Node::Element(elem(ns::A, "bodyPr")));
    body.children.push(Node::Element(elem(ns::A, "lstStyle")));
    for line in cell.text.split('\n') {
        let mut p = elem(ns::A, "p");
        if line.is_empty() {
            let mut end = elem(ns::A, "endParaRPr");
            set_attr(&mut end, "lang", "en-US");
            p.children.push(Node::Element(end));
        } else {
            for (i, piece) in line.split(LINE_BREAK_CHAR).enumerate() {
                let mut rpr = elem(ns::A, "rPr");
                set_attr(&mut rpr, "lang", "en-US");
                if i > 0 {
                    let mut br = elem(ns::A, "br");
                    br.children.push(Node::Element(rpr.clone()));
                    p.children.push(Node::Element(br));
                }
                if piece.is_empty() {
                    continue;
                }
                let mut t = elem(ns::A, "t");
                set_text(&mut t, piece);
                let mut r = elem(ns::A, "r");
                r.children.push(Node::Element(rpr));
                r.children.push(Node::Element(t));
                p.children.push(Node::Element(r));
            }
        }
        body.children.push(Node::Element(p));
    }
    tc.children.push(Node::Element(body));
    tc.children.push(Node::Element(elem(ns::A, "tcPr")));
    if let Some(anchor) = cell.anchor {
        set_anchor(&mut tc, anchor);
    }
    set_borders_and_fill(&mut tc, cell);
    tc
}

/// Where a character of the cell text came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Origin {
    /// Run `.1` of paragraph `.0`.
    Run(usize, usize),
    /// The paragraph break after paragraph `.0`.
    Break(usize),
    /// Typed into a paragraph that has no run to take its formatting from.
    Bare(usize),
}

impl Origin {
    fn paragraph(self) -> usize {
        match self {
            Self::Run(p, _) | Self::Break(p) | Self::Bare(p) => p,
        }
    }
}

fn paragraphs(body: &Element) -> Vec<&Element> {
    body.children
        .iter()
        .filter_map(|n| match n {
            Node::Element(p) if is_a(p, "p") => Some(p),
            _ => None,
        })
        .collect()
}

/// The text runs, line breaks and fields of a paragraph, in order.
fn runs(p: &Element) -> Vec<&Element> {
    p.children
        .iter()
        .filter_map(|n| match n {
            Node::Element(r) if is_a(r, "r") || is_a(r, "br") || is_a(r, "fld") => Some(r),
            _ => None,
        })
        .collect()
}

/// The text run at `at` of [`runs`], or the nearest one before it, else after it.
fn text_run_near(p: &Element, at: usize) -> Option<usize> {
    let all = runs(p);
    let is_text = |i: &usize| is_a(all[*i], "r");
    let end = (at + 1).min(all.len());
    (0..end)
        .rev()
        .find(is_text)
        .or_else(|| (end..all.len()).find(is_text))
}

/// Replace the text of `tc` with `text` (paragraphs joined by `\n`) keeping run and paragraph properties.
fn rewrite_text(tc: &mut Element, text: &str) {
    if child_ref(tc, "txBody", ns::A).is_none() {
        let mut body = elem(ns::A, "txBody");
        body.children.push(Node::Element(elem(ns::A, "bodyPr")));
        body.children.push(Node::Element(elem(ns::A, "lstStyle")));
        body.children.push(Node::Element(elem(ns::A, "p")));
        tc.children.insert(0, Node::Element(body));
    }
    let Some(body) = child_mut(tc, "txBody", ns::A) else {
        return;
    };
    let old_paras: Vec<Element> = paragraphs(body).into_iter().cloned().collect();
    let old_paras = if old_paras.is_empty() {
        vec![elem(ns::A, "p")]
    } else {
        old_paras
    };
    // The old text, one entry per character, with the run it is in.
    let mut old: Vec<(char, Origin)> = Vec::new();
    for (pi, p) in old_paras.iter().enumerate() {
        if pi > 0 {
            old.push(('\n', Origin::Break(pi - 1)));
        }
        for (ri, r) in runs(p).into_iter().enumerate() {
            let origin = Origin::Run(pi, ri);
            if is_a(r, "br") {
                old.push((LINE_BREAK_CHAR, origin));
            } else if is_a(r, "fld") {
                old.extend((!run_text(r).is_empty()).then_some((FIELD_CHAR, origin)));
            } else {
                old.extend(run_text(r).chars().map(|c| (c, origin)));
            }
        }
    }
    let new: Vec<char> = text.chars().collect();
    let max_common = old.len().min(new.len());
    let pre = (0..max_common).take_while(|&i| old[i].0 == new[i]).count();
    let suf = (0..max_common - pre)
        .take_while(|&i| old[old.len() - 1 - i].0 == new[new.len() - 1 - i])
        .count();
    // Typed text is formatted like the character before it, or the one after at the start of the text.
    let inherit = if pre > 0 {
        Some(old[pre - 1].1)
    } else {
        old.first().map(|o| o.1)
    };
    let para_at = match inherit {
        Some(Origin::Break(p)) => p + 1,
        Some(o) => o.paragraph(),
        None => 0,
    }
    .min(old_paras.len() - 1);
    let style = match inherit {
        // After a line break or a field, the text run nearest to it.
        Some(Origin::Run(p, r)) => {
            text_run_near(&old_paras[p], r).map_or(Origin::Bare(p), |r| Origin::Run(p, r))
        }
        // After a paragraph break the next paragraph's first run, else a bare paragraph.
        _ => text_run_near(&old_paras[para_at], 0)
            .map_or(Origin::Bare(para_at), |r| Origin::Run(para_at, r)),
    };
    // A text whose characters only changed case (Change Case) keeps each character in the run it was in, so the run
    // boundaries and their formats stay where they were.
    let case_only = old.len() == new.len()
        && old
            .iter()
            .zip(&new)
            .all(|((o, _), n)| o == n || o.to_lowercase().eq(n.to_lowercase()));
    let mut atoms: Vec<(char, Origin)> = if case_only {
        old.iter()
            .zip(&new)
            .map(|((_, origin), &c)| (c, *origin))
            .collect()
    } else {
        old[..pre].to_vec()
    };
    if !case_only {
        atoms.extend(new[pre..new.len() - suf].iter().map(|&c| {
            if c == '\n' {
                (c, Origin::Break(para_at))
            } else {
                (c, style)
            }
        }));
        atoms.extend_from_slice(&old[old.len() - suf..]);
    }

    let mut rebuilt: Vec<Node> = Vec::new();
    let mut last_template = para_at;
    for line in atoms.split(|(c, _)| *c == '\n') {
        let template = line
            .first()
            .map_or(last_template, |a| a.1.paragraph())
            .min(old_paras.len() - 1);
        last_template = template;
        rebuilt.push(Node::Element(line_paragraph(&old_paras, template, line)));
    }
    let first_p = body
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(p) if is_a(p, "p")))
        .unwrap_or(body.children.len());
    body.children
        .retain(|n| !matches!(n, Node::Element(p) if is_a(p, "p")));
    let at = first_p.min(body.children.len());
    body.children.splice(at..at, rebuilt);
}

/// One `a:p` for a line: the template paragraph's properties, then the line's runs.
fn line_paragraph(old_paras: &[Element], template: usize, atoms: &[(char, Origin)]) -> Element {
    let mut p = old_paras[template].clone();
    p.children.retain(
        |n| !matches!(n, Node::Element(c) if is_a(c, "r") || is_a(c, "br") || is_a(c, "fld")),
    );
    let mut fresh: Vec<Node> = Vec::new();
    let mut i = 0;
    while i < atoms.len() {
        let origin = atoms[i].1;
        let source = match origin {
            Origin::Run(pi, ri) => runs(&old_paras[pi]).get(ri).copied(),
            _ => None,
        };
        // A line break or a field goes with the text as it is; a break typed into the text takes the run's format.
        if let Some(whole) = source.filter(|r| !is_a(r, "r")) {
            fresh.push(Node::Element(whole.clone()));
            i += 1;
            continue;
        }
        if atoms[i].0 == LINE_BREAK_CHAR {
            let mut br = elem(ns::A, "br");
            let run = source.cloned();
            let run = run.unwrap_or_else(|| bare_run(&old_paras[template]));
            if let Some(rpr) = child_ref(&run, "rPr", ns::A) {
                br.children.push(Node::Element(rpr.clone()));
            }
            fresh.push(Node::Element(br));
            i += 1;
            continue;
        }
        let mut j = i;
        let mut piece = String::new();
        while j < atoms.len() && atoms[j].1 == origin && atoms[j].0 != LINE_BREAK_CHAR {
            piece.push(atoms[j].0);
            j += 1;
        }
        let mut r = source
            .cloned()
            .unwrap_or_else(|| bare_run(&old_paras[template]));
        match child_mut(&mut r, "t", ns::A) {
            Some(t) => set_text(t, &piece),
            None => {
                let mut t = elem(ns::A, "t");
                set_text(&mut t, &piece);
                r.children.push(Node::Element(t));
            }
        }
        fresh.push(Node::Element(r));
        i = j;
    }
    let end_at = p
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(c) if is_a(c, "endParaRPr") || is_a(c, "extLst")))
        .unwrap_or(p.children.len());
    if fresh.is_empty() && child_ref(&p, "endParaRPr", ns::A).is_none() {
        // Emptied line: keep the size the text had, so the row does not jump to the default.
        if let Some(rpr) = runs(&old_paras[template])
            .first()
            .and_then(|r| child_ref(r, "rPr", ns::A))
        {
            let mut end = rpr.clone();
            end.local = "endParaRPr".to_owned();
            p.children.insert(end_at, Node::Element(end));
        }
    }
    p.children.splice(end_at..end_at, fresh);
    p
}

/// A run for text typed into a paragraph without runs: the paragraph's `a:endParaRPr` is its formatting.
fn bare_run(template: &Element) -> Element {
    let rpr = match child_ref(template, "endParaRPr", ns::A) {
        Some(end) => {
            let mut rpr = end.clone();
            rpr.local = "rPr".to_owned();
            rpr
        }
        None => {
            let mut rpr = elem(ns::A, "rPr");
            set_attr(&mut rpr, "lang", "en-US");
            rpr
        }
    };
    let mut r = elem(ns::A, "r");
    r.children.push(Node::Element(rpr));
    r.children.push(Node::Element(elem(ns::A, "t")));
    r
}

#[cfg(test)]
mod tests {
    use nitro_xml_opc::edit::EditError;
    use nitro_xml_opc::opc::Package;

    use crate::edit::host::PptxHost;
    use crate::write::save_pptx;

    const DECK: &[u8] = include_bytes!("../../../../../fixtures/agent-generated/pptxgenjs.pptx");

    fn open() -> (PptxHost, String) {
        let host = PptxHost::open(DECK).expect("open");
        let id = host.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .expect("the fixture has a table")
            .id
            .clone();
        (host, id)
    }

    fn slide_xml(bytes: &[u8]) -> String {
        let mut pkg = Package::open(bytes).expect("package");
        pkg.text("ppt/slides/slide1.xml")
            .expect("text")
            .expect("slide part")
            .to_owned()
    }

    #[test]
    fn catches_cell_edit_rewriting_the_cell_without_its_run_and_cell_properties() {
        // Catches: saving an edited cell as a fresh bare paragraph, so the cell loses its font size, colour and margins.
        let (mut host, id) = open();
        let before = slide_xml(DECK);
        host.set_slide_cell_text(0, Some(&id), None, 1, 0, "Alphabet")
            .expect("edit");
        let saved = save_pptx(&host, DECK).expect("save");
        let xml = slide_xml(&saved);
        assert!(
            xml.contains(r#"<a:rPr dirty="0" lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>Alphabet</a:t>"#),
            "the edited run lost its a:rPr: {xml}"
        );
        for needle in [r#"marT="45720""#, r#"sz="1200""#, "<a:lnL ", "<a:buNone/>"] {
            assert_eq!(
                xml.matches(needle).count(),
                before.matches(needle).count(),
                "{needle} count changed by a text edit"
            );
        }
        let again = PptxHost::open(&saved).expect("reopen");
        let table = again.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .and_then(|e| e.table.as_ref())
            .expect("table");
        assert_eq!(table.rows[1].cells[0].text, "Alphabet");
        assert_eq!(
            table.rows[1].cells[1].text, "42",
            "a neighbour cell changed"
        );
    }

    #[test]
    fn catches_tab_in_the_last_cell_adding_a_row_without_the_last_rows_style_and_height() {
        // Catches: the row Tab adds at the end of a table coming out as a bare 40px row with no cell properties.
        let (mut host, id) = open();
        let before = slide_xml(DECK);
        let last = host.slides[0]
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| e.table.as_ref())
            .map(|t| t.rows.len() - 1)
            .expect("rows");
        host.insert_slide_row(0, Some(&id), None, last as u32, "below", true)
            .expect("add row");
        let saved = save_pptx(&host, DECK).expect("save");
        let xml = slide_xml(&saved);
        assert_eq!(
            xml.matches(r#"<a:tr h="457200""#).count(),
            before.matches(r#"<a:tr h="457200""#).count() + 1,
            "the new row's height is not the last row's"
        );
        assert_eq!(
            xml.matches(r#"marT="45720""#).count(),
            before.matches(r#"marT="45720""#).count() + 2,
            "the new row's cells lost the cell properties"
        );
        assert_eq!(
            xml.matches(r#"sz="1200""#).count(),
            before.matches(r#"sz="1200""#).count() + 2,
            "the new row's empty cells lost the text size"
        );
        let again = PptxHost::open(&saved).expect("reopen");
        let table = again.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .and_then(|e| e.table.as_ref())
            .expect("table");
        assert_eq!(table.rows.len(), last + 2);
        assert!(
            table.rows[last + 1].cells.iter().all(|c| c.text.is_empty()),
            "the new row is not empty"
        );
    }

    #[test]
    fn catches_undo_snapshot_dropping_the_cell_sources_so_the_table_is_saved_bare() {
        // Catches: an undo snapshot that forgets which opened cell each model cell is, so after Undo the table loses its cell properties.
        use nitro_xml_opc::edit::EditHost;
        let (mut host, id) = open();
        let before = slide_xml(DECK);
        let snap = host.capture(&[]).expect("capture");
        host.set_slide_cell_text(0, Some(&id), None, 1, 0, "x")
            .expect("edit");
        host.restore(&snap).expect("restore");
        host.set_slide_cell_text(0, Some(&id), None, 1, 1, "y")
            .expect("edit after undo");
        let saved = save_pptx(&host, DECK).expect("save");
        let xml = slide_xml(&saved);
        for needle in [r#"marT="45720""#, r#"sz="1200""#] {
            assert_eq!(
                xml.matches(needle).count(),
                before.matches(needle).count(),
                "{needle} lost after Undo then an edit"
            );
        }
    }

    #[test]
    fn catches_a_one_space_cell_text_lost_on_save_so_it_reopens_as_an_empty_cell() {
        // Catches: whitespace-only cell text dropped by the write-back or the reader, so a typed space reopens as an empty cell.
        let (mut host, id) = open();
        host.set_slide_cell_text(0, Some(&id), None, 1, 0, " ")
            .expect("edit");
        let saved = save_pptx(&host, DECK).expect("save");
        let again = PptxHost::open(&saved).expect("reopen");
        let table = again.slides[0]
            .elements
            .iter()
            .find(|e| e.type_ == "table")
            .and_then(|e| e.table.as_ref())
            .expect("table");
        assert_eq!(
            table.rows[1].cells[0].text, " ",
            "the space was lost on save"
        );
    }

    #[test]
    fn catches_merged_cell_edit_changing_the_file_instead_of_refusing() {
        // Catches: typing into a cell a merge covers (which holds no text of its own) silently rewriting it, or doing nothing.
        let (mut host, id) = open();
        {
            let table = host.slides[0]
                .elements
                .iter_mut()
                .find(|e| e.id == id)
                .and_then(|e| e.table.as_mut())
                .expect("table");
            table.rows[0].cells[0].grid_span = 2;
            table.rows[0].cells[1].h_merge = true;
            table.rows[1].cells[0].v_merge = true;
        }
        let refused = |r: Result<(), EditError>, code: &str| match r {
            Err(EditError::Refused { code: c, .. }) => assert_eq!(c, code),
            other => panic!("expected {code}, got {other:?}"),
        };
        refused(
            host.set_slide_cell_text(0, Some(&id), None, 0, 1, "x"),
            "table_cell_merged",
        );
        refused(
            host.set_slide_cell_text(0, Some(&id), None, 1, 0, "x"),
            "table_cell_merged",
        );
        refused(
            host.set_slide_cell_text(0, Some(&id), None, 5, 0, "x"),
            "table_cell_range",
        );
        assert!(!host.is_dirty(), "a refusal changed the document");
        // The cell the merge is anchored in is an ordinary cell: it takes text, and a row added after the last row copies it.
        host.set_slide_cell_text(0, Some(&id), None, 0, 0, "x")
            .expect("the anchor takes text");
        host.insert_slide_row(0, Some(&id), None, 1, "below", true)
            .expect("a row after a last row that holds a covered cell");
    }
}
