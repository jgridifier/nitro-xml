// SPDX-License-Identifier: MIT
//! Animations tab (#1431) at save time: the slide's main sequence is rewritten from the editor's list when it was
//! edited. Everything else in `p:timing` (interactive trigger sequences, media nodes) stays as it is. An effect kept
//! from the file reuses its own `p:par`, retimed; a new one is written the way PowerPoint writes that preset.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::xml::{ns, Attr, Element, Node};

use super::slide_xml::{attr, child_mut, elem, set_attr};
use crate::edit::animation::{duration_of, effect_def, effect_pars, main_seq, SlideAnimation};
use crate::edit::host::EditableSlide;

/// What the writer knows of a top-level shape: its written `spid`, and whether it holds text (for `p:bldP`).
pub(super) struct Target {
    pub spid: String,
    pub has_text: bool,
    pub picture: bool,
}

fn p(local: &str, attrs: &[(&str, &str)], children: Vec<Element>) -> Element {
    let mut e = elem(ns::P, local);
    e.attrs = attrs
        .iter()
        .map(|(k, v)| Attr {
            ns: None,
            local: (*k).to_owned(),
            value: (*v).to_owned(),
        })
        .collect();
    e.children = children.into_iter().map(Node::Element).collect();
    e
}

fn text_node(local: &str, text: &str) -> Element {
    let mut e = elem(ns::P, local);
    e.children.push(Node::Text(text.to_owned()));
    e
}

fn elements_mut(parent: &mut Element) -> impl Iterator<Item = &mut Element> {
    parent.children.iter_mut().filter_map(|n| match n {
        Node::Element(e) => Some(e),
        _ => None,
    })
}

fn cond(delay: &str) -> Element {
    p("cond", &[("delay", delay)], vec![])
}

fn tgt(spid: &str) -> Element {
    p("tgtEl", &[], vec![p("spTgt", &[("spid", spid)], vec![])])
}

/// `p:cBhvr` with its timing node (id filled in later) and target.
fn bhvr(ctn: Element, spid: &str, attr_names: &[&str], extra: &[(&str, &str)]) -> Element {
    let mut kids = vec![ctn, tgt(spid)];
    if !attr_names.is_empty() {
        kids.push(p(
            "attrNameLst",
            &[],
            attr_names
                .iter()
                .map(|n| text_node("attrName", n))
                .collect(),
        ));
    }
    p("cBhvr", extra, kids)
}

fn ctn(dur: u32, hold: bool) -> Element {
    let dur = dur.max(1).to_string();
    if hold {
        p(
            "cTn",
            &[("id", "0"), ("dur", &dur), ("fill", "hold")],
            vec![],
        )
    } else {
        p("cTn", &[("id", "0"), ("dur", &dur)], vec![])
    }
}

/// `p:set` of `style.visibility` at `delay`.
fn visibility(spid: &str, visible: bool, delay: u32) -> Element {
    let timing = p(
        "cTn",
        &[("id", "0"), ("dur", "1"), ("fill", "hold")],
        vec![p("stCondLst", &[], vec![cond(&delay.to_string())])],
    );
    p(
        "set",
        &[],
        vec![
            bhvr(timing, spid, &["style.visibility"], &[]),
            p(
                "to",
                &[],
                vec![p(
                    "strVal",
                    &[("val", if visible { "visible" } else { "hidden" })],
                    vec![],
                )],
            ),
        ],
    )
}

fn anim_effect(spid: &str, filter: &str, entering: bool, dur: u32) -> Element {
    p(
        "animEffect",
        &[
            ("transition", if entering { "in" } else { "out" }),
            ("filter", filter),
        ],
        vec![bhvr(ctn(dur, false), spid, &[], &[])],
    )
}

/// A two-point `p:anim` of one property (`ppt_x`, `ppt_w`, ...).
fn anim(spid: &str, name: &str, from: &str, to: &str, dur: u32) -> Element {
    let tav = |tm: &str, v: &str| {
        p(
            "tav",
            &[("tm", tm)],
            vec![p("val", &[], vec![p("strVal", &[("val", v)], vec![])])],
        )
    };
    p(
        "anim",
        &[("calcmode", "lin"), ("valueType", "num")],
        vec![
            bhvr(ctn(dur, true), spid, &[name], &[("additive", "base")]),
            p("tavLst", &[], vec![tav("0", from), tav("100000", to)]),
        ],
    )
}

/// The behaviours of a gallery effect, as PowerPoint writes that preset.
fn behaviours(a: &SlideAnimation, spid: &str) -> Vec<Element> {
    let dur = a.duration_ms.max(1);
    let entering = a.class != "exit";
    // Entrances show the shape first; exits hide it at the end.
    let mut out = Vec::new();
    if a.class == "entr" {
        out.push(visibility(spid, true, 0));
    }
    let edge = a.dir.as_deref().unwrap_or("bottom");
    match (a.class.as_str(), a.effect.as_str()) {
        ("entr" | "exit", "fade") => out.push(anim_effect(spid, "fade", entering, dur)),
        ("entr" | "exit", "fly") => {
            let (x, y) = match edge {
                "left" => ("0-#ppt_w/2", "#ppt_y"),
                "right" => ("1+#ppt_w/2", "#ppt_y"),
                "top" => ("#ppt_x", "0-#ppt_h/2"),
                _ => ("#ppt_x", "1+#ppt_h/2"),
            };
            let pair = |off: &'static str, home: &'static str| {
                if entering {
                    (off, home)
                } else {
                    (home, off)
                }
            };
            let (fx, tx) = pair(x, "#ppt_x");
            let (fy, ty) = pair(y, "#ppt_y");
            out.push(anim(spid, "ppt_x", fx, tx, dur));
            out.push(anim(spid, "ppt_y", fy, ty, dur));
        }
        ("entr" | "exit", "wipe") => {
            // The wipe runs away from the edge it starts at.
            let filter = match edge {
                "left" => "wipe(right)",
                "right" => "wipe(left)",
                "top" => "wipe(down)",
                _ => "wipe(up)",
            };
            out.push(anim_effect(spid, filter, entering, dur));
        }
        ("entr" | "exit", "zoom") => {
            let (w0, w1, h0, h1) = if entering {
                ("0", "#ppt_w", "0", "#ppt_h")
            } else {
                ("#ppt_w", "0", "#ppt_h", "0")
            };
            out.push(anim(spid, "ppt_w", w0, w1, dur));
            out.push(anim(spid, "ppt_h", h0, h1, dur));
            out.push(anim_effect(spid, "fade", entering, dur));
        }
        ("entr" | "exit", "float") => {
            out.push(anim_effect(spid, "fade", entering, dur));
            let (y0, y1) = if entering {
                ("#ppt_y+.1", "#ppt_y")
            } else {
                ("#ppt_y", "#ppt_y+.1")
            };
            out.push(anim(spid, "ppt_x", "#ppt_x", "#ppt_x", dur));
            out.push(anim(spid, "ppt_y", y0, y1, dur));
        }
        ("emph", "pulse") => {
            let mut timing = ctn(dur / 2, true);
            set_attr(&mut timing, "autoRev", "1");
            out.push(p(
                "animScale",
                &[],
                vec![
                    bhvr(timing, spid, &[], &[]),
                    p("by", &[("x", "105000"), ("y", "105000")], vec![]),
                ],
            ));
        }
        ("emph", "spin") => out.push(p(
            "animRot",
            &[("by", "21600000")],
            vec![bhvr(ctn(dur, true), spid, &["r"], &[])],
        )),
        ("emph", "grow") => out.push(p(
            "animScale",
            &[],
            vec![
                bhvr(ctn(dur, true), spid, &[], &[]),
                p("by", &[("x", "150000"), ("y", "150000")], vec![]),
            ],
        )),
        _ => {}
    }
    if a.class == "exit" {
        out.push(visibility(spid, false, dur.saturating_sub(1)));
    }
    out
}

fn node_type(start: &str) -> &'static str {
    match start {
        "with" => "withEffect",
        "after" => "afterEffect",
        _ => "clickEffect",
    }
}

/// Set the first non-event `p:cond/@delay` of a `p:cTn` (adding the list when missing).
fn set_delay(ctn: &mut Element, delay: u32) {
    let delay = delay.to_string();
    if child_mut(ctn, "stCondLst", ns::P).is_none() {
        ctn.children
            .insert(0, Node::Element(p("stCondLst", &[], vec![])));
    }
    let list = child_mut(ctn, "stCondLst", ns::P).expect("stCondLst");
    let at = list.children.iter().position(
        |n| matches!(n, Node::Element(c) if c.local == "cond" && attr(c, "evt").is_none()),
    );
    match at.map(|i| &mut list.children[i]) {
        Some(Node::Element(c)) => set_attr(c, "delay", &delay),
        _ => list.children.push(Node::Element(cond(&delay))),
    }
}

/// Every behaviour duration under `el` scaled by `ratio`.
fn scale_durations(el: &mut Element, ratio: f64) {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.local == "cBhvr" {
            if let Some(c) = child_mut(e, "cTn", ns::P) {
                if let Some(d) = attr(c, "dur").and_then(|d| d.trim().parse::<f64>().ok()) {
                    if d > 1.0 {
                        let next = ((d * ratio).round() as u64).max(1).to_string();
                        set_attr(c, "dur", &next);
                    }
                }
            }
        }
        stack.extend(elements_mut(e));
    }
}

/// Point every `p:spTgt` under `el` at `spid`.
fn retarget(el: &mut Element, spid: &str) {
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.local == "spTgt" {
            set_attr(e, "spid", spid);
        }
        stack.extend(elements_mut(e));
    }
}

/// The effect `p:par` for one entry: the file's own, retimed, or a fresh gallery effect.
fn effect_par(
    a: &SlideAnimation,
    spid: &str,
    originals: &[Element],
    old_duration: Option<u32>,
) -> Option<Element> {
    if let Some(mut par) = a.source.and_then(|i| originals.get(i).cloned()) {
        retarget(&mut par, spid);
        let ctn = child_mut(&mut par, "cTn", ns::P)?;
        set_attr(ctn, "nodeType", node_type(&a.start));
        set_delay(ctn, a.delay_ms);
        if let Some(old) = old_duration.filter(|d| *d > 0 && *d != a.duration_ms) {
            if a.duration_ms > 0 {
                scale_durations(&mut par, a.duration_ms as f64 / old as f64);
            }
        }
        return Some(par);
    }
    let def = effect_def(&a.class, &a.effect)?;
    let preset = def.3.to_string();
    let sub = a.subtype().to_string();
    let timing = p(
        "cTn",
        &[
            ("id", "0"),
            ("presetID", &preset),
            ("presetClass", &a.class),
            ("presetSubtype", &sub),
            ("fill", "hold"),
            ("grpId", "0"),
            ("nodeType", node_type(&a.start)),
        ],
        vec![
            p("stCondLst", &[], vec![cond(&a.delay_ms.to_string())]),
            p("childTnLst", &[], behaviours(a, spid)),
        ],
    );
    Some(p("par", &[], vec![timing]))
}

/// A group of effects that start together: its start in the click step, and the effects' `p:par`s.
type Group = (u32, Vec<Element>);

/// A click step or group `p:par` around `children`.
fn step_par(delay: &str, on_begin: Option<&str>, children: Vec<Element>) -> Element {
    let mut conds = vec![cond(delay)];
    if let Some(seq_id) = on_begin {
        conds.push(p(
            "cond",
            &[("evt", "onBegin"), ("delay", "0")],
            vec![p("tn", &[("val", seq_id)], vec![])],
        ));
    }
    p(
        "par",
        &[],
        vec![p(
            "cTn",
            &[("id", "0"), ("fill", "hold")],
            vec![p("stCondLst", &[], conds), p("childTnLst", &[], children)],
        )],
    )
}

fn max_ctn_id(el: &Element) -> u32 {
    let mut best = 0;
    let mut stack = vec![el];
    while let Some(e) = stack.pop() {
        if e.local == "cTn" {
            if let Some(id) = attr(e, "id").and_then(|v| v.trim().parse::<u32>().ok()) {
                best = best.max(id);
            }
        }
        stack.extend(e.children.iter().filter_map(|n| match n {
            Node::Element(c) => Some(c),
            _ => None,
        }));
    }
    best
}

/// Number every `p:cTn` under `el` from `next`, in document order.
fn number(el: &mut Element, next: &mut u32) {
    if el.local == "cTn" {
        set_attr(el, "id", &next.to_string());
        *next += 1;
    }
    for c in elements_mut(el) {
        number(c, next);
    }
}

fn skeleton() -> Element {
    let seq_ctn = p(
        "cTn",
        &[("id", "2"), ("dur", "indefinite"), ("nodeType", "mainSeq")],
        vec![p("childTnLst", &[], vec![])],
    );
    let slide_cond = |evt: &str| {
        p(
            "cond",
            &[("evt", evt), ("delay", "0")],
            vec![p("tgtEl", &[], vec![p("sldTgt", &[], vec![])])],
        )
    };
    let seq = p(
        "seq",
        &[("concurrent", "1"), ("nextAc", "seek")],
        vec![
            seq_ctn,
            p("prevCondLst", &[], vec![slide_cond("onPrev")]),
            p("nextCondLst", &[], vec![slide_cond("onNext")]),
        ],
    );
    let root = p(
        "par",
        &[],
        vec![p(
            "cTn",
            &[
                ("id", "1"),
                ("dur", "indefinite"),
                ("restart", "never"),
                ("nodeType", "tmRoot"),
            ],
            vec![p("childTnLst", &[], vec![seq])],
        )],
    );
    p("timing", &[], vec![p("tnLst", &[], vec![root])])
}

/// The main sequence's `p:cTn` inside `timing`.
fn main_seq_ctn(timing: &mut Element) -> Option<&mut Element> {
    let root = child_mut(child_mut(timing, "tnLst", ns::P)?, "par", ns::P)?;
    let list = child_mut(child_mut(root, "cTn", ns::P)?, "childTnLst", ns::P)?;
    let seq = elements_mut(list).find(|s| {
        s.local == "seq"
            && s.children.iter().any(|c| {
                matches!(c, Node::Element(e) if e.local == "cTn" && attr(e, "nodeType") == Some("mainSeq"))
            })
    })?;
    child_mut(seq, "cTn", ns::P)
}

/// Rewrite the slide's main sequence and build list from `slide.animations` (see the module docs).
pub(super) fn apply_animations(
    root: &mut Element,
    slide: &EditableSlide,
    targets: &HashMap<String, Target>,
) {
    if root.local != "sld" || !slide.animations_dirty {
        return;
    }
    let timing_at = root.children.iter().position(
        |c| matches!(c, Node::Element(e) if e.local == "timing" && e.ns.as_deref() == Some(ns::P)),
    );
    // The file's own effects, for entries that keep them, and their durations as read.
    let originals: Vec<Element> = timing_at
        .and_then(|i| match &root.children[i] {
            Node::Element(t) => main_seq(t),
            _ => None,
        })
        .map(|seq| effect_pars(seq).into_iter().cloned().collect())
        .unwrap_or_default();
    let old_durations: Vec<u32> = originals.iter().map(duration_of).collect();

    // Resolve each entry's written spid; an entry whose shape is gone is dropped.
    let resolved: Vec<(&SlideAnimation, String)> = slide
        .animations
        .iter()
        .filter_map(|a| {
            let spid = if a.target.is_empty() {
                a.spid.clone()?
            } else {
                targets.get(&a.target)?.spid.clone()
            };
            Some((a, spid))
        })
        .collect();

    if resolved.is_empty() {
        let Some(i) = timing_at else {
            return;
        };
        let Node::Element(timing) = &mut root.children[i] else {
            return;
        };
        // Drop the main sequence; drop the whole timing when nothing else is in it.
        if let Some(list) = child_mut(timing, "tnLst", ns::P)
            .and_then(|l| child_mut(l, "par", ns::P))
            .and_then(|r| child_mut(r, "cTn", ns::P))
            .and_then(|c| child_mut(c, "childTnLst", ns::P))
        {
            list.children.retain(|c| {
                !matches!(c, Node::Element(s) if s.local == "seq" && s.children.iter().any(|k| matches!(k, Node::Element(e) if e.local == "cTn" && attr(e, "nodeType") == Some("mainSeq"))))
            });
            if list.children.iter().all(|c| matches!(c, Node::Text(_))) {
                root.children.remove(i);
                return;
            }
        }
        timing
            .children
            .retain(|c| !matches!(c, Node::Element(e) if e.local == "bldLst"));
        return;
    }

    let i = match timing_at {
        Some(i) => i,
        None => {
            // Schema order: ..., transition, timing, extLst.
            let at = root
                .children
                .iter()
                .position(|c| matches!(c, Node::Element(e) if e.local == "extLst"))
                .unwrap_or(root.children.len());
            root.children.insert(at, Node::Element(skeleton()));
            at
        }
    };
    let Node::Element(timing) = &mut root.children[i] else {
        return;
    };
    if main_seq_ctn(timing).is_none() {
        // A timing with no main sequence (only trigger sequences): add one beside them.
        let fresh = skeleton();
        let seq = main_seq(&fresh).cloned();
        if let (Some(seq), Some(list)) = (
            seq,
            child_mut(timing, "tnLst", ns::P)
                .and_then(|l| child_mut(l, "par", ns::P))
                .and_then(|r| child_mut(r, "cTn", ns::P))
                .and_then(|c| child_mut(c, "childTnLst", ns::P)),
        ) {
            list.children.insert(0, Node::Element(seq));
        } else {
            *timing = skeleton();
        }
    }

    // The steps: a click starts a new step, After Previous a new group in it, With Previous joins the group.
    let seq_id = main_seq_ctn(timing)
        .and_then(|c| attr(c, "id").map(str::to_owned))
        .unwrap_or_else(|| "2".to_owned());
    let mut clicks: Vec<(bool, Vec<Group>)> = Vec::new();
    let mut group_end = 0u32;
    let mut click_end = 0u32;
    for (a, spid) in &resolved {
        let old = a.source.and_then(|s| old_durations.get(s).copied());
        let Some(par) = effect_par(a, spid, &originals, old) else {
            continue;
        };
        let end = a.delay_ms.saturating_add(a.duration_ms);
        match (a.start.as_str(), clicks.last_mut()) {
            ("with", Some((_, groups))) if !groups.is_empty() => {
                let (start, pars) = groups.last_mut().expect("group");
                pars.push(par);
                group_end = group_end.max(*start + end);
                click_end = click_end.max(group_end);
            }
            ("after", Some((_, groups))) => {
                let start = click_end;
                groups.push((start, vec![par]));
                group_end = start + end;
                click_end = group_end;
            }
            ("with" | "after", None) | ("with", Some(_)) => {
                // The first effect starts by itself when the slide appears.
                clicks.push((true, vec![(0, vec![par])]));
                group_end = end;
                click_end = end;
            }
            _ => {
                clicks.push((false, vec![(0, vec![par])]));
                group_end = end;
                click_end = end;
            }
        }
    }
    let steps: Vec<Element> = clicks
        .into_iter()
        .map(|(auto, groups)| {
            let groups = groups
                .into_iter()
                .map(|(start, pars)| step_par(&start.to_string(), None, pars))
                .collect();
            step_par("indefinite", auto.then_some(seq_id.as_str()), groups)
        })
        .collect();

    // New ids above every id kept outside the main sequence.
    let mut next = {
        let ctn = main_seq_ctn(timing).expect("main sequence");
        if let Some(list) = child_mut(ctn, "childTnLst", ns::P) {
            list.children.clear();
        }
        0
    };
    next = next.max(max_ctn_id(timing)) + 1;
    let mut steps = steps;
    for s in &mut steps {
        number(s, &mut next);
    }
    if let Some(list) = main_seq_ctn(timing).and_then(|c| child_mut(c, "childTnLst", ns::P)) {
        list.children = steps.into_iter().map(Node::Element).collect();
    }

    // Build list: keep the file's entries for shapes still animated, add one for a new text or shape target.
    let animated: HashSet<&str> = resolved.iter().map(|(_, s)| s.as_str()).collect();
    let mut kept: Vec<Element> = Vec::new();
    if let Some(Node::Element(list)) = timing
        .children
        .iter()
        .find(|c| matches!(c, Node::Element(e) if e.local == "bldLst"))
    {
        for b in list.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        }) {
            if attr(b, "spid").is_some_and(|s| animated.contains(s)) {
                kept.push(b.clone());
            }
        }
    }
    let mut have: HashSet<String> = kept
        .iter()
        .filter_map(|b| attr(b, "spid").map(str::to_owned))
        .collect();
    for (a, spid) in &resolved {
        if a.source.is_some() || have.contains(spid) {
            continue;
        }
        let Some(t) = targets.get(&a.target) else {
            continue;
        };
        if t.picture {
            continue;
        }
        have.insert(spid.clone());
        if t.has_text {
            kept.push(p("bldP", &[("spid", spid), ("grpId", "0")], vec![]));
        } else {
            kept.push(p(
                "bldP",
                &[("spid", spid), ("grpId", "0"), ("animBg", "1")],
                vec![],
            ));
        }
    }
    timing
        .children
        .retain(|c| !matches!(c, Node::Element(e) if e.local == "bldLst"));
    if !kept.is_empty() {
        let at = timing
            .children
            .iter()
            .position(|c| matches!(c, Node::Element(e) if e.local == "extLst"))
            .unwrap_or(timing.children.len());
        timing
            .children
            .insert(at, Node::Element(p("bldLst", &[], kept)));
    }
}
