// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/write-paragraph.ts; changes listed in PROVENANCE.md.

use serde_json::Value;

use nitro_xml_opc::xml::{Element, Node};

use super::element::{first_w_mut, make_w, remove_w_children, set_w_attr};
use super::inline::{collect_inline_slots, replaceable_inline_indices};
use super::run::create_run;
use crate::paragraph_alignment::paragraph_justification_for_write;
use crate::xml_util::ElementExt;
pub fn write_paragraph(
    paragraph: &Value,
    node: &Element,
    base: Option<&Value>,
) -> Result<Element, String> {
    let mut out = write_paragraph_content(paragraph, node, base)?;
    stamp_para_id(&mut out, paragraph);
    Ok(out)
}

/// Write the block's stable `paraId` (#698) as `w14:paraId`, replacing whatever the node had.
pub(super) fn stamp_para_id(out: &mut Element, paragraph: &Value) {
    let Some(id) = paragraph.get("paraId").and_then(|v| v.as_str()) else {
        return;
    };
    let w14 = crate::para_ids::W14;
    if let Some(a) = out
        .attrs
        .iter_mut()
        .find(|a| a.local == "paraId" && a.ns.as_deref() == Some(w14))
    {
        if a.value != id {
            a.value = id.to_owned();
        }
        return;
    }
    out.attrs.insert(
        0,
        nitro_xml_opc::xml::Attr {
            ns: Some(std::sync::Arc::from(w14)),
            local: "paraId".into(),
            value: id.to_owned(),
        },
    );
}

/// Keys of a model run that say what it holds, not how it looks.
const ATOM_CONTENT_KEYS: &[&str] = &[
    "text",
    "image",
    "break",
    "field",
    "fieldChar",
    "fieldCode",
    "fieldFlags",
    "noteReference",
    "equation",
    "revision",
    "formatRevision",
    "commentIds",
    "link",
];

/// The same picture, chart, field or note reference, whatever character formatting an edit put on
/// it (Bold with the caret beside a picture): it goes back as it was rather than refusing the whole
/// paragraph, which left the document unable to refresh or save. Character formatting on such a run
/// changes nothing on the page.
fn same_atom(was: &Value, now: &Value) -> bool {
    let is_atom = |r: &Value| {
        [
            "image",
            "fieldChar",
            "fieldCode",
            "noteReference",
            "equation",
        ]
        .iter()
        .any(|k| r.get(*k).is_some_and(|v| !v.is_null()))
    };
    if !is_atom(was) || !is_atom(now) {
        return false;
    }
    ATOM_CONTENT_KEYS.iter().all(|k| was.get(*k) == now.get(*k))
}

/// Indices of the base's picture runs that are not among `runs` any more, matched in order.
fn deleted_pictures(base: &[Value], runs: &[Value]) -> Vec<usize> {
    let mut next = 0;
    (0..base.len())
        .filter(|&j| {
            // A shape or a chart has no picture file and is not one Delete takes away.
            let part = base[j]
                .get("image")
                .and_then(|i| i.get("partName")?.as_str());
            part.is_some_and(|p| !p.is_empty())
        })
        .filter(|&j| {
            let found = (next..runs.len()).find(|&i| {
                same_atom(&base[j], &runs[i]) || super::picture::is_edit_of(&base[j], &runs[i])
            });
            if let Some(i) = found {
                next = i + 1;
            }
            found.is_none()
        })
        .collect()
}

/// When an edit split, added or removed runs: the file run each model run is written from. A run comes from
/// the next file run that looks like it, else from the one before it (new text continues the text it
/// follows; a word made bold is the run it was cut from plus bold). Without this a run past the
/// file's last one took the look of the paragraph's first run.
fn run_sources(
    runs: &[Value],
    base: &[Value],
    slots: &[super::inline::InlineSlot],
) -> Option<Vec<usize>> {
    let same_look = |a: &Value, b: &Value| {
        let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
            return false;
        };
        let look = |k: &str| !ATOM_CONTENT_KEYS.contains(&k);
        a.iter().all(|(k, v)| !look(k) || b.get(k) == Some(v))
            && b.keys().all(|k| !look(k) || a.contains_key(k))
    };
    let usable = |j: usize| !slots[j].opaque && slots[j].element.is_some();
    let mut last = (0..base.len()).find(|&j| usable(j))?;
    Some(
        runs.iter()
            .map(|run| {
                if let Some(j) = (last..base.len()).find(|&j| usable(j) && same_look(run, &base[j]))
                {
                    last = j;
                }
                last
            })
            .collect(),
    )
}

fn slot_is_equation(slot: &super::inline::InlineSlot) -> bool {
    slot.element
        .as_ref()
        .is_some_and(crate::equation::is_equation_element)
}

fn write_paragraph_content(
    paragraph: &Value,
    node: &Element,
    base: Option<&Value>,
) -> Result<Element, String> {
    if base.is_some_and(|b| paragraph == b) {
        return Ok(node.clone());
    }
    let slots = collect_inline_slots(node).ok_or_else(|| {
        format!(
            "Cannot edit paragraph {}: unsupported inline content",
            paragraph.get("id").and_then(|v| v.as_str()).unwrap_or("?")
        )
    })?;
    let mut out = node.clone();

    if base.is_none()
        || base.and_then(|b| b.get("align")) != paragraph.get("align")
        || base.and_then(|b| b.get("justification")) != paragraph.get("justification")
        || base.and_then(|b| b.get("direction")) != paragraph.get("direction")
    {
        if first_w_mut(&mut out, "pPr").is_none() {
            out.children.insert(0, Node::Element(make_w("pPr")));
        }
        let p_pr = first_w_mut(&mut out, "pPr").expect("pPr");
        remove_w_children(p_pr, "jc");
        if let Some(jc) = paragraph_justification_for_write(paragraph) {
            let mut align_el = make_w("jc");
            set_w_attr(&mut align_el, "val", &jc);
            p_pr.children.push(Node::Element(align_el));
        }
    }

    if indent_differs(paragraph, base) {
        sync_indent(&mut out, paragraph);
    }
    if spacing_differs(paragraph, base) {
        sync_spacing(&mut out, paragraph);
    }
    if field_differs(paragraph, base, "shadingFill") {
        sync_shading(&mut out, paragraph);
    }
    if field_differs(paragraph, base, "borders") {
        sync_borders(&mut out, paragraph);
    }
    if field_differs(paragraph, base, "pageBreakBefore") {
        sync_page_break_before(&mut out, paragraph);
    }
    if field_differs(paragraph, base, "dropCap") {
        sync_drop_cap(&mut out, paragraph);
    }

    let runs = paragraph
        .get("runs")
        .and_then(|r| r.as_array())
        .ok_or_else(|| "paragraph missing runs".to_string())?;
    let base_runs = base.and_then(|b| b.get("runs").and_then(|r| r.as_array()));

    let sources = base_runs
        .filter(|b| b.len() != runs.len() && b.len() == slots.len())
        .and_then(|b| run_sources(runs, b, &slots));
    let mut new_runs: Vec<Element> = Vec::new();
    // Which `w:hyperlink` each new run goes into.
    let mut link_slots: Vec<Option<Link>> = Vec::new();
    // Runs the writer copies back as they were, in order. Each must reappear unchanged in the
    // model; one that an edit removed or changed refuses the paragraph rather than saving a
    // broken field or a lost footnote reference.
    // A picture the edit deleted is the one kind that may go.
    let deleted = base_runs.map_or_else(Vec::new, |b| deleted_pictures(b, runs));
    let opaque: Vec<usize> = (0..slots.len())
        .filter(|j| slots[*j].opaque && !deleted.contains(j))
        .collect();
    let mut next_opaque = 0;
    // Later runs of a wrapper already written with its first run.
    let mut covered = 0usize;
    for (i, run) in runs.iter().enumerate() {
        if covered > 0 {
            covered -= 1;
            continue;
        }
        // An equation: the one in the file when unchanged, else written from the run's OMML. A changed one takes the
        // place of the equation slot it stands at.
        if let Some(omml) = run
            .get("equation")
            .and_then(|eq| eq.get("omml"))
            .and_then(|v| v.as_str())
        {
            let slot = opaque
                .get(next_opaque)
                .copied()
                .filter(|&j| slot_is_equation(&slots[j]));
            if let Some(j) = slot {
                next_opaque += 1;
                let was = base_runs.and_then(|b| b.get(j));
                if was.is_some_and(|w| w == run || same_atom(w, run)) {
                    if let Some(el) = slots[j].element.clone() {
                        new_runs.push(el);
                        link_slots.push(None);
                        continue;
                    }
                }
            }
            let el = crate::equation::omml_element(omml).ok_or_else(|| {
                format!(
                    "Cannot edit paragraph {}: an equation that is not Office Math",
                    paragraph.get("id").and_then(|v| v.as_str()).unwrap_or("?")
                )
            })?;
            new_runs.push(el);
            link_slots.push(None);
            continue;
        }
        if let Some(&j) = opaque.get(next_opaque) {
            // A wrapper (content control, smart tag) goes back whole only when every run it
            // stands for is unchanged and still together.
            let n = slots[j].group_len.max(1);
            let same =
                (0..n).all(
                    |k| match (base_runs.and_then(|b| b.get(j + k)), runs.get(i + k)) {
                        (Some(was), Some(now)) => was == now || (n == 1 && same_atom(was, now)),
                        _ => false,
                    },
                );
            // The same picture with another size, place, description or file.
            let edited = base_runs
                .and_then(|b| b.get(j))
                .filter(|was| n == 1 && !same && super::picture::is_edit_of(was, run));
            if let (Some(was), Some(mut el)) = (edited, slots[j].element.clone()) {
                super::picture::edit_picture_run(&mut el, was, run);
                new_runs.push(el);
                link_slots.push(None);
                next_opaque += 1;
                continue;
            }
            if same {
                if let Some(el) = slots[j].element.clone() {
                    new_runs.push(el);
                    link_slots.push(None);
                    next_opaque += n;
                    covered = n - 1;
                    continue;
                }
            }
        }
        let from = sources.as_ref().map_or(i, |s| s[i]);
        let base_run = base_runs.and_then(|br| br.get(from));
        let old = slots
            .get(from)
            .and_then(|s| s.element.as_ref())
            .or_else(|| slots.first().and_then(|s| s.element.as_ref()));
        let created = create_run(run, base_run, old);
        // Runs inside revision wrappers are regenerated with the model's id / author / date.
        new_runs.push(super::run::wrap_tracked_run(run, created));
        let link = run.get("link").filter(|l| !l.is_null());
        link_slots.push(
            link.map(|link| match link_source(link, i, &slots, base_runs) {
                Some(slot) => Link::Source(slot),
                None => Link::New(link),
            }),
        );
    }

    if next_opaque != opaque.len() {
        return Err(format!(
            "Cannot edit paragraph {}: unsupported inline content",
            paragraph.get("id").and_then(|v| v.as_str()).unwrap_or("?")
        ));
    }

    let indices = replaceable_inline_indices(&out);
    let has_links =
        link_slots.iter().any(Option::is_some) || slots.iter().any(|s| s.link_wrapper.is_some());
    let single_runs = !has_links
        && indices.iter().all(|i| match &out.children[*i] {
            Node::Element(e) if e.local == "r" => true,
            Node::Element(e) => e.element_children().len() == 1,
            _ => false,
        });
    if new_runs.len() == indices.len() && single_runs {
        for (child_idx, run_el) in indices.iter().zip(new_runs.iter()) {
            out.children[*child_idx] = Node::Element(run_el.clone());
        }
    } else {
        // The run count changed (split by typing, or a tracked edit), or links need their
        // wrappers back: lay the new runs out in order where the first old run sat, after `pPr`
        // when there was none. Neighbouring runs of the same link share one `w:hyperlink`.
        let at = indices.first().copied().unwrap_or_else(|| {
            out.children
                .iter()
                .position(|n| matches!(n, Node::Element(e) if e.local == "pPr"))
                .map(|i| i + 1)
                .unwrap_or(0)
        });
        for idx in indices.iter().rev() {
            out.children.remove(*idx);
        }
        let mut laid_out: Vec<Node> = Vec::new();
        let mut open: Option<(Link, Element)> = None;
        for (run_el, link) in new_runs.into_iter().zip(link_slots) {
            if let Some((of, wrapper)) = open.as_mut() {
                if link == Some(*of) {
                    wrapper.children.push(Node::Element(run_el));
                    continue;
                }
            }
            if let Some((_, wrapper)) = open.take() {
                laid_out.push(Node::Element(wrapper));
            }
            let wrapper = link.and_then(|l| {
                let wrapper = match l {
                    Link::Source(j) => slots[j].link_wrapper.clone(),
                    Link::New(link) => Some(new_link(link)),
                };
                Some((l, wrapper?))
            });
            match wrapper {
                Some((of, mut wrapper)) => {
                    wrapper.children.push(Node::Element(run_el));
                    open = Some((of, wrapper));
                }
                None => laid_out.push(Node::Element(run_el)),
            }
        }
        if let Some((_, wrapper)) = open {
            laid_out.push(Node::Element(wrapper));
        }
        for (k, node) in laid_out.into_iter().enumerate() {
            out.children.insert(at + k, node);
        }
        // The spelling marks no longer bracket the words they were about; Word rechecks on open.
        out.children
            .retain(|n| !matches!(n, Node::Element(e) if e.local == "proofErr"));
    }

    let style_changed = match base {
        None => paragraph
            .get("style")
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.is_empty()),
        Some(b) => b.get("style") != paragraph.get("style"),
    };
    if style_changed {
        sync_p_style(&mut out, paragraph);
    }

    if base.is_none_or(|b| b.get("tabStops") != paragraph.get("tabStops")) {
        sync_tabs(&mut out, paragraph);
    }
    sync_num_pr(&mut out, paragraph);
    if paragraph.get("markRevision").filter(|m| !m.is_null())
        != base
            .and_then(|b| b.get("markRevision"))
            .filter(|m| !m.is_null())
    {
        sync_mark_revision(&mut out, paragraph);
    }
    if let Some(p_pr) = first_w_mut(&mut out, "pPr") {
        order_properties(p_pr);
        if p_pr.children.is_empty() {
            out.children
                .retain(|n| !matches!(n, Node::Element(e) if e.local == "pPr"));
        }
    }

    Ok(out)
}

/// The `w:hyperlink` a run sits in: the one of a source slot, or one made for a link put in this session.
#[derive(Clone, Copy, PartialEq)]
enum Link<'a> {
    Source(usize),
    New(&'a Value),
}

/// `w:hyperlink` for a model link `{href?, anchor?, tooltip?}`; [`super::refs`] turns the address into a relationship.
fn new_link(link: &Value) -> Element {
    let text = |key: &str| {
        link.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let mut wrapper = make_w("hyperlink");
    if let Some(href) = text("href") {
        wrapper.attrs.push(nitro_xml_opc::xml::Attr {
            ns: Some(nitro_xml_opc::xml::ns::R.into()),
            local: "id".to_owned(),
            value: format!("{}{href}", super::refs::LINK),
        });
    }
    for (key, attr) in [("anchor", "anchor"), ("tooltip", "tooltip")] {
        if let Some(value) = text(key) {
            set_w_attr(&mut wrapper, attr, value);
        }
    }
    set_w_attr(&mut wrapper, "history", "1");
    wrapper
}

/// The slot whose `w:hyperlink` a run with `link` belongs in: the first source run that had the
/// same link, or (with no base to compare) the run's own slot.
fn link_source(
    link: &Value,
    i: usize,
    slots: &[super::inline::InlineSlot],
    base_runs: Option<&Vec<Value>>,
) -> Option<usize> {
    match base_runs {
        Some(base) => base
            .iter()
            .enumerate()
            .find(|(j, b)| {
                b.get("link") == Some(link)
                    && slots.get(*j).is_some_and(|s| s.link_wrapper.is_some())
            })
            .map(|(j, _)| j),
        None => slots
            .get(i)
            .is_some_and(|s| s.link_wrapper.is_some())
            .then_some(i),
    }
}

const INDENT_ATTRS: &[(&str, &str)] = &[
    ("indentLeftTwips", "left"),
    ("indentRightTwips", "right"),
    ("indentStartTwips", "start"),
    ("indentEndTwips", "end"),
    ("firstLineTwips", "firstLine"),
    ("hangingTwips", "hanging"),
];

const SPACING_KEYS: &[&str] = &[
    "spacingBeforeTwips",
    "spacingAfterTwips",
    "lineSpacingTwips",
    "lineSpacingRule",
];

fn field_differs(paragraph: &Value, base: Option<&Value>, key: &str) -> bool {
    match base {
        None => paragraph.get(key).is_some(),
        Some(b) => paragraph.get(key) != b.get(key),
    }
}

fn indent_differs(paragraph: &Value, base: Option<&Value>) -> bool {
    INDENT_ATTRS
        .iter()
        .any(|(key, _)| field_differs(paragraph, base, key))
}

fn spacing_differs(paragraph: &Value, base: Option<&Value>) -> bool {
    SPACING_KEYS
        .iter()
        .any(|key| field_differs(paragraph, base, key))
}

fn json_int(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(|n| {
        n.as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f.round() as i64))
    })
}

/// `w:ind` follows indent fields. A paragraph with none of them drops a stale `w:ind`.
fn sync_indent(out: &mut Element, paragraph: &Value) {
    let any = INDENT_ATTRS
        .iter()
        .any(|(key, _)| paragraph.get(*key).is_some());
    let has = first_w_mut(out, "pPr")
        .and_then(|p| first_w_mut(p, "ind"))
        .is_some();
    if !any && !has {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    remove_w_children(p_pr, "ind");
    if !any {
        return;
    }
    let mut ind = make_w("ind");
    for (key, xml) in INDENT_ATTRS {
        if let Some(n) = json_int(paragraph, key) {
            set_w_attr(&mut ind, xml, &n.to_string());
        }
    }
    if !ind.attrs.is_empty() {
        p_pr.children.push(Node::Element(ind));
    }
}

/// `w:spacing` follows spacing fields, including `w:line` / `w:lineRule`.
fn sync_spacing(out: &mut Element, paragraph: &Value) {
    let before = json_int(paragraph, "spacingBeforeTwips");
    let after = json_int(paragraph, "spacingAfterTwips");
    let line = json_int(paragraph, "lineSpacingTwips");
    let rule = paragraph
        .get("lineSpacingRule")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    let any = before.is_some() || after.is_some() || line.is_some() || rule.is_some();
    let has = first_w_mut(out, "pPr")
        .and_then(|p| first_w_mut(p, "spacing"))
        .is_some();
    if !any && !has {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    remove_w_children(p_pr, "spacing");
    if !any {
        return;
    }
    let mut spacing = make_w("spacing");
    if let Some(n) = before {
        set_w_attr(&mut spacing, "before", &n.to_string());
    }
    if let Some(n) = after {
        set_w_attr(&mut spacing, "after", &n.to_string());
    }
    if let Some(n) = line {
        set_w_attr(&mut spacing, "line", &n.to_string());
        set_w_attr(&mut spacing, "lineRule", rule.unwrap_or("auto"));
    } else if let Some(rule) = rule {
        set_w_attr(&mut spacing, "lineRule", rule);
    }
    if !spacing.attrs.is_empty() {
        p_pr.children.push(Node::Element(spacing));
    }
}

/// `w:shd` follows `shadingFill`. An absent field drops a stale shade. An empty string writes
/// `w:fill="auto"` so a styled shade does not stick.
fn sync_shading(out: &mut Element, paragraph: &Value) {
    let fill = paragraph.get("shadingFill").and_then(|v| v.as_str());
    let has = first_w_mut(out, "pPr")
        .and_then(|p| first_w_mut(p, "shd"))
        .is_some();
    if fill.is_none() && !has {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    remove_w_children(p_pr, "shd");
    let Some(fill) = fill else {
        return;
    };
    let mut shd = make_w("shd");
    set_w_attr(&mut shd, "val", "clear");
    set_w_attr(&mut shd, "color", "auto");
    let hex = fill.trim_start_matches('#');
    let fill_attr = if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        hex
    } else {
        "auto"
    };
    set_w_attr(&mut shd, "fill", fill_attr);
    p_pr.children.push(Node::Element(shd));
}

const BORDER_SIDES: &[&str] = &["top", "left", "bottom", "right", "between"];

/// `w:pBdr` follows `borders`. An absent field drops a stale border. `style: "nil"` writes
/// `w:val="nil"` so a styled rule does not stick. Other sides are kept.
fn sync_borders(out: &mut Element, paragraph: &Value) {
    let borders = paragraph.get("borders").filter(|v| v.is_object());
    let has = first_w_mut(out, "pPr")
        .and_then(|p| first_w_mut(p, "pBdr"))
        .is_some();
    if borders.is_none() && !has {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    remove_w_children(p_pr, "pBdr");
    let Some(borders) = borders else {
        return;
    };
    let mut p_bdr = make_w("pBdr");
    for side in BORDER_SIDES {
        if let Some(value) = borders.get(*side) {
            p_bdr
                .children
                .push(Node::Element(border_side_el(side, value)));
        }
    }
    if !p_bdr.children.is_empty() {
        p_pr.children.push(Node::Element(p_bdr));
    }
}

pub(super) fn border_side_el(name: &str, side: &Value) -> Element {
    let mut el = make_w(name);
    let style = side
        .get("style")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("single");
    set_w_attr(&mut el, "val", style);
    if style == "nil" || style == "none" {
        return el;
    }
    if let Some(n) = json_int(side, "sizeEighthPoints") {
        set_w_attr(&mut el, "sz", &n.to_string());
    }
    if let Some(n) = json_int(side, "spacePoints") {
        set_w_attr(&mut el, "space", &n.to_string());
    }
    if let Some(color) = side
        .get("color")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        set_w_attr(&mut el, "color", color.trim_start_matches('#'));
    }
    el
}

/// `w:pageBreakBefore` follows `pageBreakBefore`. An absent field drops a stale element.
/// `true` writes an empty element (on). `false` writes `w:val="0"` so a styled break does not stick.
fn sync_page_break_before(out: &mut Element, paragraph: &Value) {
    let value = paragraph.get("pageBreakBefore").and_then(|v| v.as_bool());
    let has = first_w_mut(out, "pPr")
        .and_then(|p| first_w_mut(p, "pageBreakBefore"))
        .is_some();
    if value.is_none() && !has {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    remove_w_children(p_pr, "pageBreakBefore");
    let Some(value) = value else {
        return;
    };
    let mut el = make_w("pageBreakBefore");
    if !value {
        set_w_attr(&mut el, "val", "0");
    }
    p_pr.children.push(Node::Element(el));
}

/// `CT_PPr` children in schema order.
const PARAGRAPH_ORDER: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];

/// Put the properties an edit added in their places. One the schema does not name stays behind its neighbour.
fn order_properties(p_pr: &mut Element) {
    let mut last = 0;
    let mut ranked: Vec<(usize, Node)> = Vec::with_capacity(p_pr.children.len());
    for node in std::mem::take(&mut p_pr.children) {
        if let Node::Element(e) = &node {
            let rank = PARAGRAPH_ORDER.iter().position(|name| *name == e.local);
            last = rank.unwrap_or(last);
        }
        ranked.push((last, node));
    }
    ranked.sort_by_key(|(rank, _)| *rank);
    p_pr.children = ranked.into_iter().map(|(_, node)| node).collect();
}

/// `w:framePr` follows the block's `dropCap`. Word keeps the letter on the page of its text with `w:keepNext`.
fn sync_drop_cap(out: &mut Element, paragraph: &Value) {
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let Some(p_pr) = first_w_mut(out, "pPr") else {
        return;
    };
    remove_w_children(p_pr, "framePr");
    remove_w_children(p_pr, "keepNext");
    let Some(cap) = paragraph.get("dropCap").filter(|c| c.is_object()) else {
        return;
    };
    let kind = cap.get("kind").and_then(Value::as_str).unwrap_or("drop");
    let lines = json_int(cap, "lines").unwrap_or(3).to_string();
    let anchor = if kind == "margin" { "page" } else { "text" };
    let mut frame = make_w("framePr");
    set_w_attr(&mut frame, "dropCap", kind);
    set_w_attr(&mut frame, "lines", &lines);
    if let Some(distance) = json_int(cap, "distanceTwips").filter(|d| *d > 0) {
        set_w_attr(&mut frame, "hSpace", &distance.to_string());
    }
    set_w_attr(&mut frame, "wrap", "around");
    set_w_attr(&mut frame, "vAnchor", "text");
    set_w_attr(&mut frame, "hAnchor", anchor);
    p_pr.children.push(Node::Element(make_w("keepNext")));
    p_pr.children.push(Node::Element(frame));
}

/// `w:pStyle` follows the block's `style` field. An empty style drops a stale `pStyle`.
fn sync_p_style(out: &mut Element, paragraph: &Value) {
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    remove_w_children(p_pr, "pStyle");
    let Some(style) = paragraph
        .get("style")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        return;
    };
    let mut el = make_w("pStyle");
    set_w_attr(&mut el, "val", style);
    p_pr.children.insert(0, Node::Element(el));
}

/// `w:tabs` follows the block's `tabStops`.
fn sync_tabs(out: &mut Element, paragraph: &Value) {
    let stops = paragraph.get("tabStops").and_then(Value::as_array);
    if stops.is_none_or(Vec::is_empty) && first_w_mut(out, "pPr").is_none() {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let Some(p_pr) = first_w_mut(out, "pPr") else {
        return;
    };
    remove_w_children(p_pr, "tabs");
    let mut tabs = make_w("tabs");
    for stop in stops.into_iter().flatten() {
        let mut tab = make_w("tab");
        for (key, attr) in [("align", "val"), ("leader", "leader")] {
            if let Some(v) = stop.get(key).and_then(Value::as_str) {
                set_w_attr(&mut tab, attr, v);
            }
        }
        let at = stop.get("posTwips").and_then(Value::as_i64).unwrap_or(0);
        set_w_attr(&mut tab, "pos", &at.to_string());
        tabs.children.push(Node::Element(tab));
    }
    if !tabs.children.is_empty() {
        p_pr.children.push(Node::Element(tabs));
    }
}

/// `w:numPr` follows the block's `numbering` field. Absent numbering drops a stale `numPr`.
fn sync_num_pr(out: &mut Element, paragraph: &Value) {
    let numbering = paragraph.get("numbering").filter(|n| !n.is_null());
    let has_num_pr = first_w_mut(out, "pPr")
        .and_then(|p| first_w_mut(p, "numPr"))
        .is_some();
    if numbering.is_none() && !has_num_pr {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    remove_w_children(p_pr, "numPr");
    let Some(numbering) = numbering else {
        return;
    };
    let num_id = numbering
        .get("numId")
        .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|n| n as u64)))
        .unwrap_or(1);
    let level = numbering
        .get("level")
        .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|n| n as u64)))
        .unwrap_or(0);
    let mut ilvl = make_w("ilvl");
    set_w_attr(&mut ilvl, "val", &level.to_string());
    let mut num_id_el = make_w("numId");
    set_w_attr(&mut num_id_el, "val", &num_id.to_string());
    let mut num_pr = make_w("numPr");
    num_pr.children.push(Node::Element(ilvl));
    num_pr.children.push(Node::Element(num_id_el));
    p_pr.children.insert(0, Node::Element(num_pr));
}

/// Paragraph-mark revision (`w:pPr/w:rPr/w:ins|w:del`): Enter and joins under Track Changes.
fn sync_mark_revision(out: &mut Element, paragraph: &Value) {
    let mark = paragraph.get("markRevision").filter(|m| !m.is_null());
    let kind = mark.and_then(|m| m.get("kind")).and_then(|k| k.as_str());
    let wrapper = match kind {
        Some("insert") => Some("ins"),
        Some("delete") => Some("del"),
        _ => None,
    };
    if wrapper.is_none()
        && first_w_mut(out, "pPr")
            .and_then(|p| first_w_mut(p, "rPr"))
            .is_none()
    {
        return;
    }
    if first_w_mut(out, "pPr").is_none() {
        out.children.insert(0, Node::Element(make_w("pPr")));
    }
    let p_pr = first_w_mut(out, "pPr").expect("pPr");
    if first_w_mut(p_pr, "rPr").is_none() {
        let at = p_pr
            .children
            .iter()
            .position(
                |n| matches!(n, Node::Element(e) if e.local == "sectPr" || e.local == "pPrChange"),
            )
            .unwrap_or(p_pr.children.len());
        p_pr.children.insert(at, Node::Element(make_w("rPr")));
    }
    let r_pr = first_w_mut(p_pr, "rPr").expect("rPr");
    remove_w_children(r_pr, "ins");
    remove_w_children(r_pr, "del");
    if let (Some(wrapper), Some(mark)) = (wrapper, mark) {
        let mut el = make_w(wrapper);
        for (attr, key) in [("id", "id"), ("author", "author"), ("date", "date")] {
            if let Some(v) = mark.get(key).and_then(|v| v.as_str()) {
                set_w_attr(&mut el, attr, v);
            }
        }
        r_pr.children.insert(0, Node::Element(el));
    }
    if r_pr.children.is_empty() {
        remove_w_children(p_pr, "rPr");
    }
}

pub fn create_paragraph(paragraph: &Value) -> Result<Element, String> {
    let node = make_w("p");
    write_paragraph(paragraph, &node, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_bold_beside_a_picture_making_the_paragraph_unsavable() {
        // Catches: Bold (or any character format) landing on a picture's run, after which the
        // writer refused the paragraph and the document could no longer refresh or save.
        let xml = r#"<w:p xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:r><w:drawing/></w:r><w:r><w:t>Figure</w:t></w:r></w:p>"#;
        let node = nitro_xml_opc::xml::parse_xml_str(xml).unwrap().root;
        let base = json!({ "type": "paragraph", "id": "p1", "runs": [
            { "image": { "relId": "rId5" }, "text": "" }, { "text": "Figure" }
        ]});
        let mut bold = base.clone();
        bold["runs"][0]["bold"] = json!(true);
        bold["runs"][1]["bold"] = json!(true);
        let out = write_paragraph(&bold, &node, Some(&base)).expect("saves");
        let xml = crate::write::build_document_xml_for_tests(&out);
        assert!(xml.contains("<w:drawing"), "the picture is kept: {xml}");
        assert!(xml.contains("<w:b"), "the text run is bold: {xml}");
        // A different picture in the same place is still refused, not silently swapped.
        let mut other = base.clone();
        other["runs"][0]["image"]["relId"] = json!("rId9");
        assert!(write_paragraph(&other, &node, Some(&base)).is_err());
    }

    fn shd_fill(el: &Element) -> Option<&str> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "pPr" => Some(e),
            _ => None,
        })?;
        let shd = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "shd" => Some(e),
            _ => None,
        })?;
        shd.attrs
            .iter()
            .find(|a| a.local == "fill")
            .map(|a| a.value.as_str())
    }

    fn side_attr<'a>(el: &'a Element, side: &str, attr: &str) -> Option<&'a str> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "pPr" => Some(e),
            _ => None,
        })?;
        let bdr = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "pBdr" => Some(e),
            _ => None,
        })?;
        let edge = bdr.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == side => Some(e),
            _ => None,
        })?;
        edge.attrs
            .iter()
            .find(|a| a.local == attr)
            .map(|a| a.value.as_str())
    }

    #[test]
    fn catches_shade_omitting_w_shd() {
        // Catches: a yellow paragraph saving without w:shd, or a cleared shade leaving the old fill.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let shaded = json!({"id": "p0", "runs": [{"text": "Hi"}], "shadingFill": "#FFFF00"});
        let on = write_paragraph(&shaded, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(shd_fill(&on), Some("FFFF00"));
        let cleared = write_paragraph(&base, &on, Some(&shaded)).unwrap();
        assert_eq!(shd_fill(&cleared), None);
        let auto = write_paragraph(
            &json!({"id": "p0", "runs": [{"text": "Hi"}], "shadingFill": ""}),
            &on,
            Some(&shaded),
        )
        .unwrap();
        assert_eq!(shd_fill(&auto), Some("auto"));
    }

    #[test]
    fn catches_bottom_border_omitting_w_pbdr() {
        // Catches: a bottom border saving without w:pBdr, a cleared border leaving the old rule, or nil omitted.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let bordered = json!({
            "id": "p0",
            "runs": [{"text": "Hi"}],
            "borders": {
                "bottom": {"style": "single", "sizeEighthPoints": 12, "spacePoints": 1, "color": "000000"},
                "left": {"style": "single", "sizeEighthPoints": 4, "color": "FF0000"}
            }
        });
        let on = write_paragraph(&bordered, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(side_attr(&on, "bottom", "val"), Some("single"));
        assert_eq!(side_attr(&on, "bottom", "sz"), Some("12"));
        assert_eq!(side_attr(&on, "bottom", "space"), Some("1"));
        assert_eq!(side_attr(&on, "bottom", "color"), Some("000000"));
        assert_eq!(side_attr(&on, "left", "val"), Some("single"));
        let cleared = write_paragraph(&base, &on, Some(&bordered)).unwrap();
        assert_eq!(side_attr(&cleared, "bottom", "val"), None);
        let nil =
            json!({"id": "p0", "runs": [{"text": "Hi"}], "borders": {"bottom": {"style": "nil"}}});
        let off = write_paragraph(&nil, &on, Some(&bordered)).unwrap();
        assert_eq!(side_attr(&off, "bottom", "val"), Some("nil"));
        assert_eq!(side_attr(&off, "bottom", "sz"), None);
    }

    fn page_break_val(el: &Element) -> Option<Option<&str>> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "pPr" => Some(e),
            _ => None,
        })?;
        let brk = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "pageBreakBefore" => Some(e),
            _ => None,
        })?;
        Some(
            brk.attrs
                .iter()
                .find(|a| a.local == "val")
                .map(|a| a.value.as_str()),
        )
    }

    #[test]
    fn catches_page_break_before_omitting_the_element() {
        // Catches: a page-break paragraph saving without w:pageBreakBefore, or false omitting w:val="0".
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let broken = json!({"id": "p0", "runs": [{"text": "Hi"}], "pageBreakBefore": true});
        let on = write_paragraph(&broken, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(page_break_val(&on), Some(None));
        let cleared = write_paragraph(&base, &on, Some(&broken)).unwrap();
        assert_eq!(page_break_val(&cleared), None);
        let off = write_paragraph(
            &json!({"id": "p0", "runs": [{"text": "Hi"}], "pageBreakBefore": false}),
            &on,
            Some(&broken),
        )
        .unwrap();
        assert_eq!(page_break_val(&off), Some(Some("0")));
    }

    #[test]
    fn catches_top_border_omitting_w_top() {
        // Catches: a top border saving without w:top, or a styled bottom rule dropped from w:pBdr.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let bordered = json!({
            "id": "p0",
            "runs": [{"text": "Hi"}],
            "borders": {
                "top": {"style": "single", "sizeEighthPoints": 12, "spacePoints": 1, "color": "000000"},
                "bottom": {"style": "single", "sizeEighthPoints": 8, "color": "4F81BD"}
            }
        });
        let on = write_paragraph(&bordered, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(side_attr(&on, "top", "val"), Some("single"));
        assert_eq!(side_attr(&on, "top", "sz"), Some("12"));
        assert_eq!(side_attr(&on, "bottom", "val"), Some("single"));
        assert_eq!(side_attr(&on, "bottom", "color"), Some("4F81BD"));
    }

    #[test]
    fn catches_left_border_omitting_w_left() {
        // Catches: a left border saving without w:left, or a styled bottom rule dropped from w:pBdr.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let bordered = json!({
            "id": "p0",
            "runs": [{"text": "Hi"}],
            "borders": {
                "left": {"style": "single", "sizeEighthPoints": 12, "spacePoints": 1, "color": "000000"},
                "bottom": {"style": "single", "sizeEighthPoints": 8, "color": "4F81BD"}
            }
        });
        let on = write_paragraph(&bordered, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(side_attr(&on, "left", "val"), Some("single"));
        assert_eq!(side_attr(&on, "left", "sz"), Some("12"));
        assert_eq!(side_attr(&on, "bottom", "val"), Some("single"));
        assert_eq!(side_attr(&on, "bottom", "color"), Some("4F81BD"));
    }

    #[test]
    fn catches_double_border_omitting_w_bottom() {
        // Catches: a double bottom border saving without w:bottom val="double", or a styled left rule dropped from w:pBdr.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let bordered = json!({
            "id": "p0",
            "runs": [{"text": "Hi"}],
            "borders": {
                "bottom": {"style": "double", "sizeEighthPoints": 12, "spacePoints": 1, "color": "000000"},
                "left": {"style": "single", "sizeEighthPoints": 4, "color": "FF0000"}
            }
        });
        let on = write_paragraph(&bordered, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(side_attr(&on, "bottom", "val"), Some("double"));
        assert_eq!(side_attr(&on, "bottom", "sz"), Some("12"));
        assert_eq!(side_attr(&on, "left", "val"), Some("single"));
        assert_eq!(side_attr(&on, "left", "color"), Some("FF0000"));
    }

    #[test]
    fn catches_right_border_omitting_w_right() {
        // Catches: a right border saving without w:right, or a styled bottom rule dropped from w:pBdr.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let bordered = json!({
            "id": "p0",
            "runs": [{"text": "Hi"}],
            "borders": {
                "right": {"style": "single", "sizeEighthPoints": 12, "spacePoints": 1, "color": "000000"},
                "bottom": {"style": "single", "sizeEighthPoints": 8, "color": "4F81BD"}
            }
        });
        let on = write_paragraph(&bordered, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(side_attr(&on, "right", "val"), Some("single"));
        assert_eq!(side_attr(&on, "right", "sz"), Some("12"));
        assert_eq!(side_attr(&on, "bottom", "val"), Some("single"));
        assert_eq!(side_attr(&on, "bottom", "color"), Some("4F81BD"));
    }

    #[test]
    fn catches_dashed_border_omitting_w_bottom() {
        // Catches: a dashed bottom border saving without w:bottom val="dashed", or a styled left rule dropped from w:pBdr.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let bordered = json!({
            "id": "p0",
            "runs": [{"text": "Hi"}],
            "borders": {
                "bottom": {"style": "dashed", "sizeEighthPoints": 12, "spacePoints": 1, "color": "000000"},
                "left": {"style": "single", "sizeEighthPoints": 4, "color": "FF0000"}
            }
        });
        let on = write_paragraph(&bordered, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(side_attr(&on, "bottom", "val"), Some("dashed"));
        assert_eq!(side_attr(&on, "bottom", "sz"), Some("12"));
        assert_eq!(side_attr(&on, "left", "val"), Some("single"));
        assert_eq!(side_attr(&on, "left", "color"), Some("FF0000"));
    }

    #[test]
    fn catches_dotted_border_omitting_w_bottom() {
        // Catches: a dotted bottom border saving without w:bottom val="dotted", or a styled left rule dropped from w:pBdr.
        let base = json!({"id": "p0", "runs": [{"text": "Hi"}]});
        let bordered = json!({
            "id": "p0",
            "runs": [{"text": "Hi"}],
            "borders": {
                "bottom": {"style": "dotted", "sizeEighthPoints": 12, "spacePoints": 1, "color": "000000"},
                "left": {"style": "single", "sizeEighthPoints": 4, "color": "FF0000"}
            }
        });
        let on = write_paragraph(&bordered, &make_w("p"), Some(&base)).unwrap();
        assert_eq!(side_attr(&on, "bottom", "val"), Some("dotted"));
        assert_eq!(side_attr(&on, "bottom", "sz"), Some("12"));
        assert_eq!(side_attr(&on, "left", "val"), Some("single"));
        assert_eq!(side_attr(&on, "left", "color"), Some("FF0000"));
    }
}
