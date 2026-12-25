// SPDX-License-Identifier: MIT
//! Slide Show data model: a slide's `p:transition` and `p:timing` read into a small, serialisable form
//! for the lazy Slide Show player (`packages/nitro-xml/loader/lazy/pptx-slideshow*.js`).
//!
//! Read-only. Saving never goes through this model: the slide part keeps its `p:transition` and
//! `p:timing` nodes as parsed XML, so an unedited slide round-trips untouched.
//!
//! Malformed input is never fatal: an attribute or node this module cannot read is skipped and
//! recorded in [`SlideShow::notes`] (the player forwards them as a debug note), never defaulted silently.
//! The only defaults used are the ones the schema itself defines (`advClick` = true, `spd` = fast).

use nitro_xml_opc::xml::{ns, Element, Node};
use serde_json::{json, Value};

use crate::inheritance::{attr, child_local};

/// Legacy `spd` to milliseconds (PowerPoint reads these back as 0.5 s / 0.75 s / 1 s).
const SPEED_FAST_MS: u32 = 500;
const SPEED_MED_MS: u32 = 750;
const SPEED_SLOW_MS: u32 = 1000;

#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    /// Child element name (`fade`, `push`, `vortex`, `morph`, ...) or the p15 `prst` of a `prstTrans`.
    /// `none` when the transition carries no effect element.
    pub kind: String,
    pub dir: Option<String>,
    pub orient: Option<String>,
    pub spokes: Option<u32>,
    pub pattern: Option<String>,
    pub thru_blk: bool,
    pub morph_option: Option<String>,
    pub speed: Option<String>,
    /// Effective duration: `p14:dur`, else the legacy `spd`.
    pub dur_ms: u32,
    /// `advClick`; the schema default is true.
    pub adv_click: bool,
    /// `advTm`: advance automatically this long after the slide appears.
    pub adv_tm_ms: Option<u32>,
}

/// One effect of a click step. Times are relative to the start of its click step.
#[derive(Debug, Clone, PartialEq)]
pub struct Effect {
    pub spid: String,
    /// Paragraph range of a by-paragraph build (`p:txEl/p:pRg`).
    pub para: Option<(u32, u32)>,
    /// `entr`, `exit`, `emph`, `path`, ... (`presetClass`).
    pub class: String,
    pub preset_id: Option<u32>,
    pub preset_sub: Option<u32>,
    pub node_type: Option<String>,
    pub start_ms: u32,
    pub dur_ms: u32,
    /// `p:animEffect/@filter` (`wipe(left)`, `fade`, `barn(inVertical)`, ...).
    pub filter: Option<String>,
    /// `p:animScale/p:by` in percent.
    pub scale_by: Option<(f64, f64)>,
    /// `p:animRot/@by` in degrees.
    pub rot_by: Option<f64>,
    /// The behaviours rewind (`autoRev`).
    pub auto_rev: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Starts by itself when the slide appears (`onBegin`), not on a click.
    pub auto: bool,
    pub effects: Vec<Effect>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlideShow {
    pub transition: Option<Transition>,
    pub steps: Vec<Step>,
    /// Debug notes: everything that was skipped and why.
    pub notes: Vec<String>,
    /// The main sequence as the Animations tab edits it (#1431), targets as `spid`.
    pub authored: Vec<crate::edit::animation::SlideAnimation>,
}

impl SlideShow {
    pub fn to_json(&self) -> Value {
        json!({
            "transition": self.transition.as_ref().map(|t| json!({
                "type": t.kind,
                "dir": t.dir,
                "orient": t.orient,
                "spokes": t.spokes,
                "pattern": t.pattern,
                "thruBlk": t.thru_blk,
                "morph": t.morph_option,
                "speed": t.speed,
                "durMs": t.dur_ms,
                "advClick": t.adv_click,
                "advTmMs": t.adv_tm_ms,
            })),
            "steps": self.steps.iter().map(|s| json!({
                "auto": s.auto,
                "fx": s.effects.iter().map(|e| json!({
                    "spid": e.spid,
                    "para": e.para.map(|(a, b)| [a, b]),
                    "cls": e.class,
                    "preset": e.preset_id,
                    "sub": e.preset_sub,
                    "node": e.node_type,
                    "start": e.start_ms,
                    "dur": e.dur_ms,
                    "filter": e.filter,
                    "scale": e.scale_by.map(|(x, y)| [x, y]),
                    "rot": e.rot_by,
                    "autoRev": e.auto_rev,
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "notes": self.notes,
        })
    }
}

fn elements(parent: &Element) -> impl Iterator<Item = &Element> {
    parent.children.iter().filter_map(|n| match n {
        Node::Element(e) => Some(e),
        _ => None,
    })
}

/// An attribute by local name in any namespace (`p14:dur`, `p159:option`).
fn attr_any<'a>(el: &'a Element, local: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .find(|a| a.local == local)
        .map(|a| a.value.as_str())
}

fn parse_flag(value: &str) -> Option<bool> {
    match value.trim() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

fn read_u32(
    el: &Element,
    name: &str,
    what: &str,
    notes: &mut Vec<String>,
    bad: &mut bool,
) -> Option<u32> {
    let v = attr_any(el, name)?;
    match v.trim().parse::<u32>() {
        Ok(n) => Some(n),
        Err(_) => {
            notes.push(format!("{what}: {name}=\"{v}\" is not a number; ignored"));
            *bad = true;
            None
        }
    }
}

/// Read the slide root (`p:sld`): its transition and main-sequence build list.
pub fn parse_slide_show(sld: &Element) -> SlideShow {
    let mut out = SlideShow::default();
    let mut notes = Vec::new();
    out.transition = find_transition(sld).and_then(|t| parse_transition(t, &mut notes));
    if let Some(timing) = child_local(sld, "timing", ns::P) {
        out.steps = parse_timing(timing, &mut notes);
    }
    out.authored = crate::edit::animation::read_animations(sld);
    out.notes = notes;
    out
}

/// `p:transition` directly under the slide, or inside `mc:AlternateContent` (the p14 form).
/// The `mc:Choice` wins: every namespace it can require is one this player maps (or reports).
fn find_transition(sld: &Element) -> Option<&Element> {
    for c in elements(sld) {
        if c.local == "transition" && c.ns.as_deref() == Some(ns::P) {
            return Some(c);
        }
        if c.local == "AlternateContent" && c.ns.as_deref() == Some(ns::MC) {
            let pick = |name: &str| {
                elements(c)
                    .filter(|b| b.local == name && b.ns.as_deref() == Some(ns::MC))
                    .find_map(|b| elements(b).find(|t| t.local == "transition"))
            };
            if let Some(t) = pick("Choice").or_else(|| pick("Fallback")) {
                return Some(t);
            }
        }
    }
    None
}

fn parse_transition(t: &Element, notes: &mut Vec<String>) -> Option<Transition> {
    let speed = match attr(t, "spd") {
        None => None,
        Some(s @ ("fast" | "med" | "slow")) => Some(s.to_owned()),
        Some(other) => {
            notes.push(format!(
                "transition: spd=\"{other}\" is not fast, med or slow; ignored"
            ));
            None
        }
    };
    let adv_click = match attr(t, "advClick") {
        None => true, // schema default
        Some(v) => match parse_flag(v) {
            Some(b) => b,
            None => {
                notes.push(format!(
                    "transition: advClick=\"{v}\" is not a boolean; ignored"
                ));
                true
            }
        },
    };
    let adv_tm_ms = read_u32(t, "advTm", "transition", notes, &mut false);
    let dur_attr = read_u32(t, "dur", "transition", notes, &mut false);
    let dur_ms = match (dur_attr, speed.as_deref()) {
        (Some(d), _) => d,
        (None, Some("slow")) => SPEED_SLOW_MS,
        (None, Some("med")) => SPEED_MED_MS,
        (None, _) => SPEED_FAST_MS, // schema default spd="fast"
    };
    let fx = elements(t).find(|c| !matches!(c.local.as_str(), "sndAc" | "extLst"));
    let mut tr = Transition {
        kind: "none".to_owned(),
        dir: None,
        orient: None,
        spokes: None,
        pattern: None,
        thru_blk: false,
        morph_option: None,
        speed,
        dur_ms,
        adv_click,
        adv_tm_ms,
    };
    if let Some(fx) = fx {
        tr.kind = if fx.local == "prstTrans" {
            match attr(fx, "prst") {
                Some(p) => p.to_owned(),
                // schema default prst for p15:prstTrans is "fallOver"
                None => "fallOver".to_owned(),
            }
        } else {
            fx.local.to_string()
        };
        tr.dir = attr(fx, "dir").map(str::to_owned);
        tr.orient = attr(fx, "orient").map(str::to_owned);
        tr.pattern = attr(fx, "pattern").map(str::to_owned);
        tr.morph_option = attr_any(fx, "option").map(str::to_owned);
        tr.spokes = read_u32(fx, "spokes", "transition", notes, &mut false);
        tr.thru_blk = match attr(fx, "thruBlk").map(parse_flag) {
            None => false,
            Some(Some(b)) => b,
            Some(None) => {
                notes.push("transition: thruBlk is not a boolean; ignored".to_owned());
                false
            }
        };
    }
    Some(tr)
}

/// Delay of a `p:stCondLst` in ms: `Ok(None)` for `indefinite` (wait for a trigger), `Err` when unreadable.
fn start_delay(cn: &Element) -> Result<Option<u32>, String> {
    let Some(list) = child_local(cn, "stCondLst", ns::P) else {
        return Ok(Some(0));
    };
    let mut best: Option<Option<u32>> = None;
    for cond in elements(list).filter(|c| c.local == "cond") {
        if attr(cond, "evt").is_some_and(|e| e == "onBegin") {
            continue;
        }
        match attr(cond, "delay") {
            Some("indefinite") => {
                best.get_or_insert(None);
            }
            Some(v) => match v.trim().parse::<u32>() {
                Ok(n) => best = Some(Some(n)),
                Err(_) => return Err(format!("delay=\"{v}\"")),
            },
            None => {
                best.get_or_insert(Some(0));
            }
        }
    }
    Ok(best.unwrap_or(Some(0)))
}

fn has_on_begin(cn: &Element) -> bool {
    child_local(cn, "stCondLst", ns::P).is_some_and(|l| {
        elements(l).any(|c| c.local == "cond" && attr(c, "evt") == Some("onBegin"))
    })
}

fn ctn_children(par: &Element) -> Option<(&Element, Vec<&Element>)> {
    let ctn = child_local(par, "cTn", ns::P)?;
    let kids = child_local(ctn, "childTnLst", ns::P)
        .map(|l| elements(l).collect())
        .unwrap_or_default();
    Some((ctn, kids))
}

fn parse_timing(timing: &Element, notes: &mut Vec<String>) -> Vec<Step> {
    let mut steps = Vec::new();
    let Some(root) = child_local(timing, "tnLst", ns::P).and_then(|l| child_local(l, "par", ns::P))
    else {
        notes.push("timing: no root p:par under p:tnLst; no builds".to_owned());
        return steps;
    };
    let Some((_, root_kids)) = ctn_children(root) else {
        notes.push("timing: root p:par has no p:cTn; no builds".to_owned());
        return steps;
    };
    for seq in root_kids.into_iter().filter(|e| e.local == "seq") {
        let Some((ctn, clicks)) = ctn_children(seq) else {
            continue;
        };
        match attr(ctn, "nodeType") {
            Some("mainSeq") => {}
            Some("interactiveSeq") => {
                notes.push("timing: interactive (trigger shape) sequence not played".to_owned());
                continue;
            }
            other => {
                notes.push(format!("timing: p:seq nodeType={other:?} not played"));
                continue;
            }
        }
        for click in clicks.into_iter().filter(|e| e.local == "par") {
            if let Some(step) = parse_step(click, notes) {
                steps.push(step);
            }
        }
    }
    steps
}

fn parse_step(click: &Element, notes: &mut Vec<String>) -> Option<Step> {
    let (ctn, groups) = ctn_children(click)?;
    let mut step = Step {
        auto: has_on_begin(ctn),
        effects: Vec::new(),
    };
    for group in groups.into_iter().filter(|e| e.local == "par") {
        let Some((gctn, effects)) = ctn_children(group) else {
            continue;
        };
        let base = match start_delay(gctn) {
            Ok(Some(d)) => d,
            Ok(None) => 0,
            Err(e) => {
                notes.push(format!(
                    "timing: group {e} is not a millisecond count; group skipped"
                ));
                continue;
            }
        };
        for fx in effects.into_iter().filter(|e| e.local == "par") {
            parse_effect(fx, base, &mut step, notes);
        }
    }
    if step.effects.is_empty() {
        notes.push("timing: click step without a readable effect; dropped".to_owned());
        return None;
    }
    Some(step)
}

fn parse_effect(par: &Element, base: u32, step: &mut Step, notes: &mut Vec<String>) {
    let Some((ctn, behaviours)) = ctn_children(par) else {
        return;
    };
    let delay = match start_delay(ctn) {
        Ok(Some(d)) => d,
        Ok(None) => {
            notes.push("timing: effect waits for an unsupported trigger; skipped".to_owned());
            return;
        }
        Err(e) => {
            notes.push(format!(
                "timing: effect {e} is not a millisecond count; skipped"
            ));
            return;
        }
    };
    let mut bad = false; // a present but unreadable value: the effect is skipped, not guessed
    let mut fx = Effect {
        spid: String::new(),
        para: None,
        // No presetClass is a custom effect (not a preset): it is not played, and says so.
        class: match attr(ctn, "presetClass") {
            Some(c) => c.to_owned(),
            None => "custom".to_owned(),
        },
        preset_id: read_u32(ctn, "presetID", "effect", notes, &mut bad),
        preset_sub: read_u32(ctn, "presetSubtype", "effect", notes, &mut bad),
        node_type: attr(ctn, "nodeType").map(str::to_owned),
        start_ms: base.saturating_add(delay),
        dur_ms: 0,
        filter: None,
        scale_by: None,
        rot_by: None,
        auto_rev: false,
    };
    for b in behaviours {
        if !matches!(
            b.local.as_str(),
            "set" | "anim" | "animEffect" | "animScale" | "animRot" | "animClr" | "animMotion"
        ) {
            continue;
        }
        let Some(cb) = child_local(b, "cBhvr", ns::P) else {
            continue;
        };
        if let Some(bctn) = child_local(cb, "cTn", ns::P) {
            match attr(bctn, "dur") {
                None | Some("indefinite") => {}
                Some(v) => match v.trim().parse::<u32>() {
                    Ok(d) => fx.dur_ms = fx.dur_ms.max(d),
                    Err(_) => {
                        notes.push(format!(
                            "effect: dur=\"{v}\" is not a millisecond count; effect skipped"
                        ));
                        bad = true;
                    }
                },
            }
            if attr(bctn, "autoRev").and_then(parse_flag) == Some(true) {
                fx.auto_rev = true;
            }
        }
        if fx.spid.is_empty() {
            if let Some(sp) =
                child_local(cb, "tgtEl", ns::P).and_then(|t| child_local(t, "spTgt", ns::P))
            {
                if let Some(id) = attr(sp, "spid") {
                    fx.spid = id.to_owned();
                    if let Some(r) =
                        child_local(sp, "txEl", ns::P).and_then(|t| child_local(t, "pRg", ns::P))
                    {
                        let num = |n: &str| attr(r, n).and_then(|v| v.parse::<u32>().ok());
                        match (num("st"), num("end")) {
                            (Some(s), Some(e)) => fx.para = Some((s, e)),
                            _ => {
                                notes.push(
                                    "effect: p:pRg st/end unreadable; effect skipped".to_owned(),
                                );
                                bad = true;
                            }
                        }
                    }
                }
            }
        }
        match b.local.as_str() {
            "animEffect" => fx.filter = attr(b, "filter").map(str::to_owned),
            "animScale" => {
                if let Some(by) = child_local(b, "by", ns::P) {
                    let num = |n: &str| attr(by, n).and_then(|v| v.parse::<f64>().ok());
                    if let (Some(x), Some(y)) = (num("x"), num("y")) {
                        fx.scale_by = Some((x / 1000.0, y / 1000.0));
                    } else {
                        notes
                            .push("effect: p:animScale/p:by unreadable; effect skipped".to_owned());
                        bad = true;
                    }
                }
            }
            "animRot" => {
                if let Some(v) = attr(b, "by") {
                    match v.parse::<f64>() {
                        Ok(n) => fx.rot_by = Some(n / 60000.0),
                        Err(_) => {
                            notes.push(format!(
                                "effect: animRot by=\"{v}\" unreadable; effect skipped"
                            ));
                            bad = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if bad {
        return;
    }
    if fx.spid.is_empty() {
        notes.push(
            "timing: effect without a shape target (sound, slide or sub-shape); skipped".to_owned(),
        );
        return;
    }
    step.effects.push(fx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::xml::parse_xml_str;

    const HEAD: &str = r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p:cSld><p:spTree/></p:cSld>"#;

    fn parse(body: &str) -> SlideShow {
        let xml = format!("{HEAD}{body}</p:sld>");
        let doc = parse_xml_str(&xml).expect("xml");
        parse_slide_show(&doc.root)
    }

    #[test]
    fn p14_choice_wins_over_fallback_and_reads_duration_and_advance() {
        // Catches: reading the mc:Fallback fade (or nothing) for a p14 transition, losing its
        // p14:dur and the after-time.
        let s = parse(
            r#"<mc:AlternateContent><mc:Choice Requires="p14"><p:transition spd="slow" p14:dur="2000" advTm="3000"><p14:vortex dir="r"/></p:transition></mc:Choice><mc:Fallback><p:transition spd="slow" advTm="3000"><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#,
        );
        let t = s.transition.expect("transition");
        assert_eq!(
            (t.kind.as_str(), t.dir.as_deref(), t.dur_ms),
            ("vortex", Some("r"), 2000)
        );
        assert_eq!((t.adv_tm_ms, t.adv_click), (Some(3000), true));
    }

    #[test]
    fn click_steps_keep_group_and_effect_delays_in_document_order() {
        // Catches: with-previous and after-previous effects landing in their own click steps, or
        // losing the group delay that makes an after-previous effect wait for the one before it.
        let eff = |spid: u32, node: &str, delay: u32| {
            format!(
                r#"<p:par><p:cTn id="9" presetID="10" presetClass="entr" presetSubtype="0" fill="hold" nodeType="{node}"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="10" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl></p:cBhvr></p:set><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="11" dur="500"/><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par>"#
            )
        };
        let click = |inner: String| {
            format!(
                r#"<p:par><p:cTn id="5" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst>{inner}</p:childTnLst></p:cTn></p:par>"#
            )
        };
        let group = |delay: u32, inner: String| {
            format!(
                r#"<p:par><p:cTn id="6" fill="hold"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst>{inner}</p:childTnLst></p:cTn></p:par>"#
            )
        };
        let steps = format!(
            "{}{}",
            click(format!(
                "{}{}",
                group(
                    0,
                    format!("{}{}", eff(2, "clickEffect", 0), eff(3, "withEffect", 100))
                ),
                group(500, eff(4, "afterEffect", 0))
            )),
            click(group(0, eff(5, "clickEffect", 0)))
        );
        let s = parse(&format!(
            r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{steps}</p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
        ));
        assert_eq!(s.steps.len(), 2);
        let starts: Vec<(&str, u32)> = s.steps[0]
            .effects
            .iter()
            .map(|e| (e.spid.as_str(), e.start_ms))
            .collect();
        assert_eq!(starts, [("2", 0), ("3", 100), ("4", 500)]);
        assert_eq!(s.steps[0].effects[0].dur_ms, 500);
        assert!(!s.steps[0].auto && s.notes.is_empty(), "{:?}", s.notes);
    }

    #[test]
    fn malformed_timing_is_skipped_with_a_note() {
        // Catches: a non-numeric delay or advTm panicking or silently becoming 0.
        let s = parse(
            r#"<p:transition advTm="soon"><p:fade/></p:transition><p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst><p:seq><p:cTn id="2" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3"><p:childTnLst><p:par><p:cTn id="4"><p:stCondLst><p:cond delay="x"/></p:stCondLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#,
        );
        assert!(s.steps.is_empty());
        assert_eq!(s.transition.expect("kept").adv_tm_ms, None);
        assert!(
            s.notes.iter().any(|n| n.contains("advTm"))
                && s.notes.iter().any(|n| n.contains("delay")),
            "{:?}",
            s.notes
        );
    }

    fn one_effect(preset: &str, behaviour: &str) -> SlideShow {
        parse(&format!(
            r#"<p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst><p:seq><p:cTn id="2" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="5" {preset}><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>{behaviour}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
        ))
    }

    #[test]
    fn present_but_invalid_values_skip_the_effect_instead_of_widening_it() {
        // Catches: a garbage paragraph range, scale, rotation, duration or preset id read as "absent",
        // which animates the whole shape or plays the wrong effect instead of skipping it.
        let tgt =
            |extra: &str| format!(r#"<p:tgtEl><p:spTgt spid="3">{extra}</p:spTgt></p:tgtEl>"#);
        let ok = r#"presetID="10" presetClass="entr""#;
        let cases = [
            (
                ok,
                format!(
                    r#"<p:set><p:cBhvr><p:cTn id="6" dur="1"/>{}</p:cBhvr></p:set>"#,
                    tgt(r#"<p:txEl><p:pRg st="a" end="1"/></p:txEl>"#)
                ),
                "pRg",
            ),
            (
                ok,
                format!(
                    r#"<p:animScale><p:cBhvr><p:cTn id="6" dur="1"/>{}</p:cBhvr><p:by x="oops" y="1"/></p:animScale>"#,
                    tgt("")
                ),
                "animScale",
            ),
            (
                ok,
                format!(
                    r#"<p:animRot by="x"><p:cBhvr><p:cTn id="6" dur="1"/>{}</p:cBhvr></p:animRot>"#,
                    tgt("")
                ),
                "animRot",
            ),
            (
                ok,
                format!(
                    r#"<p:set><p:cBhvr><p:cTn id="6" dur="soon"/>{}</p:cBhvr></p:set>"#,
                    tgt("")
                ),
                "dur",
            ),
            (
                r#"presetID="ten" presetClass="entr""#,
                format!(
                    r#"<p:set><p:cBhvr><p:cTn id="6" dur="1"/>{}</p:cBhvr></p:set>"#,
                    tgt("")
                ),
                "presetID",
            ),
        ];
        for (preset, beh, what) in cases {
            let s = one_effect(preset, &beh);
            assert!(
                s.steps.is_empty(),
                "{what}: invalid value must skip the effect: {:?}",
                s.steps
            );
            assert!(
                s.notes.iter().any(|n| n.contains(what)),
                "{what}: no debug note: {:?}",
                s.notes
            );
        }
    }

    #[test]
    fn effect_without_a_preset_class_is_custom_and_invalid_transition_numbers_are_noted() {
        // Catches: a custom effect (no presetClass) being filed as an entrance, and a bad advTm / p14:dur
        // vanishing without a trace.
        let s = one_effect(
            "",
            r#"<p:set><p:cBhvr><p:cTn id="6" dur="1"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr></p:set>"#,
        );
        assert_eq!(s.steps[0].effects[0].class, "custom");
        let t = parse(
            r#"<p:transition spd="med" advTm="-5" p14:dur="x" advClick="maybe"><p:fade/></p:transition>"#,
        );
        let n = t.notes.join("|");
        assert!(
            n.contains("advTm") && n.contains("dur") && n.contains("advClick"),
            "{n}"
        );
    }
}
