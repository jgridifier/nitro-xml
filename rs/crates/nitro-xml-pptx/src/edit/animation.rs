// SPDX-License-Identifier: MIT
//! Animations tab (#1431): a slide's main animation sequence as the editor changes it. The slide show plays builds
//! through `crate::slide_show`; this is the list the Animations tab edits and the writer saves.
//!
//! Each entry is one effect on one shape, in play order, with how it starts (on a click, with the previous effect, or
//! after it), its delay and its duration. An effect read from the file keeps its index in the file's main sequence
//! (`source`): the writer reuses its XML, so an effect the tab cannot author (a motion path, a by-paragraph build, a
//! custom effect) survives a reorder or a timing change. A new or re-picked effect is written fresh.

use serde::{Deserialize, Serialize};

use nitro_xml_opc::xml::{ns, Element, Node};

use super::host::PptxHost;
use crate::inheritance::{attr, child_local};

/// How an effect starts.
pub const STARTS: [&str; 3] = ["click", "with", "after"];

/// One effect on one shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideAnimation {
    /// The editor element it animates; empty when the file's target is not a top-level shape (then `spid` is kept).
    pub target: String,
    /// `spTgt/@spid` in the file, for an effect read from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spid: Option<String>,
    /// `entr`, `exit`, `emph`, or the file's `presetClass` for an effect the tab does not author.
    pub class: String,
    /// A name from [`EFFECTS`], or `custom`.
    pub effect: String,
    /// Fly In / Wipe direction: `bottom`, `left`, `right`, `top`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// One of [`STARTS`].
    pub start: String,
    pub duration_ms: u32,
    pub delay_ms: u32,
    /// Index of the effect in the file's main sequence, while its XML is still the file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<usize>,
    /// The file's `presetID` / `presetSubtype`, for an effect kept from the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<(u32, u32)>,
}

/// An effect the gallery offers: (class, name, PowerPoint's label, presetID, default duration ms, has directions).
pub const EFFECTS: &[(&str, &str, &str, u32, u32, bool)] = &[
    ("entr", "appear", "Appear", 1, 0, false),
    ("entr", "fade", "Fade", 10, 500, false),
    ("entr", "fly", "Fly In", 2, 500, true),
    ("entr", "wipe", "Wipe", 22, 500, true),
    ("entr", "zoom", "Zoom", 53, 500, false),
    ("entr", "float", "Float In", 42, 1000, false),
    ("emph", "pulse", "Pulse", 26, 500, false),
    ("emph", "spin", "Spin", 8, 2000, false),
    ("emph", "grow", "Grow/Shrink", 6, 2000, false),
    ("exit", "appear", "Disappear", 1, 0, false),
    ("exit", "fade", "Fade", 10, 500, false),
    ("exit", "fly", "Fly Out", 2, 500, true),
    ("exit", "wipe", "Wipe", 22, 500, true),
    ("exit", "zoom", "Zoom", 53, 500, false),
    ("exit", "float", "Float Out", 42, 1000, false),
];

/// Fly In / Wipe directions and their `presetSubtype`.
pub const DIRECTIONS: [(&str, u32); 4] = [("bottom", 4), ("left", 8), ("right", 2), ("top", 1)];

/// The gallery entry for `class` + `name`.
pub fn effect_def(
    class: &str,
    name: &str,
) -> Option<&'static (&'static str, &'static str, &'static str, u32, u32, bool)> {
    EFFECTS.iter().find(|e| e.0 == class && e.1 == name)
}

/// A gallery entry by class and name or label (`Fly In`, `fly`, `Disappear`).
pub fn find_effect(
    class: &str,
    asked: &str,
) -> Option<&'static (&'static str, &'static str, &'static str, u32, u32, bool)> {
    let fold = |s: &str| {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let want = fold(asked);
    EFFECTS
        .iter()
        .filter(|e| e.0 == class)
        .find(|e| fold(e.1) == want || fold(e.2) == want)
}

impl SlideAnimation {
    /// PowerPoint's name for the effect (`Fly In`, `Disappear`, `Custom`).
    pub fn label(&self) -> &'static str {
        effect_def(&self.class, &self.effect)
            .map(|e| e.2)
            .unwrap_or("Custom")
    }

    /// The `presetSubtype` it is written with.
    pub fn subtype(&self) -> u32 {
        if let Some(d) = self.dir.as_deref() {
            if let Some((_, s)) = DIRECTIONS.iter().find(|(n, _)| *n == d) {
                return *s;
            }
        }
        if self.effect == "zoom" {
            16
        } else {
            0
        }
    }
}

fn elements(parent: &Element) -> impl Iterator<Item = &Element> {
    parent.children.iter().filter_map(|n| match n {
        Node::Element(e) => Some(e),
        _ => None,
    })
}

/// The `p:childTnLst` children of a timing `p:par` / `p:seq`, with its `p:cTn`.
pub(crate) fn ctn_kids(node: &Element) -> Option<(&Element, Vec<&Element>)> {
    let ctn = child_local(node, "cTn", ns::P)?;
    let kids = child_local(ctn, "childTnLst", ns::P)
        .map(|l| elements(l).collect())
        .unwrap_or_default();
    Some((ctn, kids))
}

/// The main sequence `p:seq` of a slide's `p:timing`.
pub(crate) fn main_seq(timing: &Element) -> Option<&Element> {
    let root = child_local(timing, "tnLst", ns::P).and_then(|l| child_local(l, "par", ns::P))?;
    let (_, kids) = ctn_kids(root)?;
    kids.into_iter().find(|seq| {
        seq.local == "seq"
            && child_local(seq, "cTn", ns::P).and_then(|c| attr(c, "nodeType")) == Some("mainSeq")
    })
}

/// The effect `p:par`s of the main sequence in play order: click step, then group, then effect. The writer walks the
/// same order, so an index here is an entry's `source`.
pub(crate) fn effect_pars(seq: &Element) -> Vec<&Element> {
    let mut out = Vec::new();
    let Some((_, clicks)) = ctn_kids(seq) else {
        return out;
    };
    for click in clicks.into_iter().filter(|e| e.local == "par") {
        let Some((_, groups)) = ctn_kids(click) else {
            continue;
        };
        for group in groups.into_iter().filter(|e| e.local == "par") {
            let Some((_, effects)) = ctn_kids(group) else {
                continue;
            };
            out.extend(effects.into_iter().filter(|e| e.local == "par"));
        }
    }
    out
}

fn delay_of(ctn: &Element) -> u32 {
    child_local(ctn, "stCondLst", ns::P)
        .into_iter()
        .flat_map(elements)
        .filter(|c| c.local == "cond" && attr(c, "evt").is_none())
        .find_map(|c| attr(c, "delay").and_then(|d| d.trim().parse::<u32>().ok()))
        .unwrap_or(0)
}

/// Longest behaviour duration under an effect.
pub(crate) fn duration_of(par: &Element) -> u32 {
    let mut best = 0u32;
    let mut stack = vec![par];
    while let Some(el) = stack.pop() {
        if el.local == "cBhvr" {
            if let Some(ctn) = child_local(el, "cTn", ns::P) {
                if let Some(d) = attr(ctn, "dur").and_then(|d| d.trim().parse::<u32>().ok()) {
                    let end = d.saturating_add(delay_of(ctn));
                    best = best.max(if d <= 1 { 0 } else { end });
                }
            }
        }
        stack.extend(elements(el));
    }
    best
}

/// First `p:spTgt` under an effect: its `spid`, and whether it targets paragraphs (`p:txEl`).
fn target_of(par: &Element) -> (Option<String>, bool) {
    let mut stack = vec![par];
    while let Some(el) = stack.pop() {
        if el.local == "spTgt" {
            let para = elements(el).any(|c| c.local == "txEl");
            return (attr(el, "spid").map(str::to_owned), para);
        }
        stack.extend(elements(el).collect::<Vec<_>>().into_iter().rev());
    }
    (None, false)
}

/// The slide's main sequence as editor entries, targets still as `spid` (the host resolves them to elements).
pub fn read_animations(sld: &Element) -> Vec<SlideAnimation> {
    let Some(seq) = child_local(sld, "timing", ns::P).and_then(main_seq) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some((_, clicks)) = ctn_kids(seq) else {
        return out;
    };
    let mut index = 0usize;
    for click in clicks.into_iter().filter(|e| e.local == "par") {
        let mut first_in_click = true;
        let Some((_, groups)) = ctn_kids(click) else {
            continue;
        };
        for (g, group) in groups.into_iter().filter(|e| e.local == "par").enumerate() {
            let Some((_, effects)) = ctn_kids(group) else {
                continue;
            };
            for (k, par) in effects.into_iter().filter(|e| e.local == "par").enumerate() {
                let Some(ctn) = child_local(par, "cTn", ns::P) else {
                    index += 1;
                    continue;
                };
                let class = attr(ctn, "presetClass").unwrap_or("custom").to_owned();
                let preset = attr(ctn, "presetID").and_then(|v| v.trim().parse::<u32>().ok());
                let sub = attr(ctn, "presetSubtype")
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(0);
                let (spid, para) = target_of(par);
                let start = match attr(ctn, "nodeType") {
                    Some("clickEffect") => "click",
                    Some("withEffect") => "with",
                    Some("afterEffect") => "after",
                    _ if first_in_click => "click",
                    _ if k == 0 && g > 0 => "after",
                    _ => "with",
                };
                let known = (!para)
                    .then(|| EFFECTS.iter().find(|e| e.0 == class && Some(e.3) == preset))
                    .flatten();
                let dir = known
                    .filter(|e| e.5)
                    .and_then(|_| DIRECTIONS.iter().find(|(_, s)| *s == sub))
                    .map(|(n, _)| (*n).to_owned());
                out.push(SlideAnimation {
                    target: String::new(),
                    spid,
                    effect: known.map(|e| e.1).unwrap_or("custom").to_owned(),
                    class,
                    dir,
                    start: start.to_owned(),
                    duration_ms: duration_of(par),
                    delay_ms: delay_of(ctn),
                    source: Some(index),
                    preset: preset.map(|p| (p, sub)),
                });
                first_in_click = false;
                index += 1;
            }
        }
    }
    out
}

impl PptxHost {
    /// The slide's animations in play order.
    pub fn animations(&self, slide_index: u32) -> Result<&[SlideAnimation], String> {
        Ok(&self.slide(slide_index)?.animations)
    }

    /// Replace the slide's animation list. The writer rewrites the slide's main sequence from it.
    pub fn set_animations(
        &mut self,
        slide_index: u32,
        animations: Vec<SlideAnimation>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        slide.animations = animations;
        slide.animations_dirty = true;
        self.touch(slide_index)
    }
}

/// One change the Animations tab makes to the selected shapes' effects.
#[derive(Debug, Clone, PartialEq)]
pub enum AnimationChange {
    /// The gallery: each shape gets this one effect in place of what it had (`None` removes its effects).
    Effect(Option<(&'static str, &'static str)>),
    /// Add Animation: one more effect after the slide's last.
    Add(&'static str, &'static str),
    /// Effect Options: the direction of a Fly or Wipe.
    Direction(String),
    Start(String),
    DurationMs(u32),
    DelayMs(u32),
    /// Reorder: one place earlier (`true`) or later.
    Move(bool),
    /// Animation Pane: to this place in the play order (0-based).
    MoveTo(usize),
}

/// A fresh gallery effect on `target`.
fn fresh(target: &str, class: &str, name: &str, start: &str, delay_ms: u32) -> SlideAnimation {
    let def = effect_def(class, name).expect("gallery effect");
    SlideAnimation {
        target: target.to_owned(),
        spid: None,
        class: class.to_owned(),
        effect: name.to_owned(),
        dir: def.5.then(|| "bottom".to_owned()),
        start: start.to_owned(),
        duration_ms: def.4,
        delay_ms,
        source: None,
        preset: None,
    }
}

/// `list` after `change` to the effects of `targets` (editor element ids). Refused (with the reason) when the change
/// has nothing to act on, so the ribbon's click does not record an empty undo step.
pub fn change_animations(
    list: &[SlideAnimation],
    targets: &[String],
    change: &AnimationChange,
) -> Result<Vec<SlideAnimation>, String> {
    let mine = |a: &SlideAnimation| !a.target.is_empty() && targets.contains(&a.target);
    let mut out = list.to_vec();
    match change {
        AnimationChange::Effect(pick) => {
            let mut next = Vec::with_capacity(out.len());
            let mut placed: Vec<&String> = Vec::new();
            for a in out {
                if !mine(&a) {
                    next.push(a);
                    continue;
                }
                let target = targets.iter().find(|t| **t == a.target).expect("mine");
                if placed.contains(&target) {
                    continue;
                }
                placed.push(target);
                if let Some((class, name)) = pick {
                    if a.class == *class && a.effect == *name {
                        next.push(a);
                    } else {
                        next.push(fresh(target, class, name, &a.start, a.delay_ms));
                    }
                }
            }
            if let Some((class, name)) = pick {
                for t in targets.iter().filter(|t| !placed.contains(t)) {
                    next.push(fresh(t, class, name, "click", 0));
                }
            }
            out = next;
        }
        AnimationChange::Add(class, name) => {
            for t in targets {
                out.push(fresh(t, class, name, "click", 0));
            }
        }
        AnimationChange::Direction(dir) => {
            let mut any = false;
            for a in out.iter_mut().filter(|a| mine(a)) {
                if effect_def(&a.class, &a.effect).is_some_and(|d| d.5)
                    && a.dir.as_deref() != Some(dir)
                {
                    a.dir = Some(dir.clone());
                    a.source = None;
                    any = true;
                }
            }
            if !any && !out.iter().any(|a| mine(a) && a.dir.as_deref() == Some(dir)) {
                return Err("the selected shapes have no effect with that direction".into());
            }
        }
        AnimationChange::Start(start) => {
            for a in out.iter_mut().filter(|a| mine(a)) {
                a.start = start.clone();
            }
        }
        AnimationChange::DurationMs(ms) => {
            for a in out.iter_mut().filter(|a| mine(a)) {
                a.duration_ms = *ms;
            }
        }
        AnimationChange::DelayMs(ms) => {
            for a in out.iter_mut().filter(|a| mine(a)) {
                a.delay_ms = *ms;
            }
        }
        AnimationChange::MoveTo(_) => {
            return Err("moving to a place names one effect (its index)".into());
        }
        AnimationChange::Move(earlier) => {
            let picked: Vec<usize> = (0..out.len()).filter(|&i| mine(&out[i])).collect();
            if *earlier {
                for &i in &picked {
                    if i > 0 && !mine(&out[i - 1]) {
                        out.swap(i, i - 1);
                    }
                }
            } else {
                for &i in picked.iter().rev() {
                    if i + 1 < out.len() && !mine(&out[i + 1]) {
                        out.swap(i, i + 1);
                    }
                }
            }
        }
    }
    let touches = matches!(
        change,
        AnimationChange::Effect(_) | AnimationChange::Add(..)
    ) || list.iter().any(mine);
    if !touches {
        return Err("the selected shapes have no animation".into());
    }
    Ok(out)
}

/// `list` after `change` to the one effect at `index` (the Animation Pane, or an agent naming the effect by its place
/// in the play order). Refused (with the reason) for an index past the list, a change that does nothing to that effect
/// (a direction on an effect without one, a move past either end), and an effect the file targets at something other
/// than a top-level shape, which the pane can only reorder or remove.
pub fn change_animation_at(
    list: &[SlideAnimation],
    index: usize,
    change: &AnimationChange,
) -> Result<Vec<SlideAnimation>, String> {
    let Some(at) = list.get(index) else {
        return Err(format!(
            "there is no effect {} on this slide ({} in all)",
            index + 1,
            list.len()
        ));
    };
    let mut out = list.to_vec();
    let keeps_xml = matches!(
        change,
        AnimationChange::Effect(None) | AnimationChange::Move(_) | AnimationChange::MoveTo(_)
    );
    if at.target.is_empty() && !keeps_xml {
        return Err("that effect animates part of a shape: it can only be moved or removed".into());
    }
    match change {
        AnimationChange::Effect(None) => {
            out.remove(index);
        }
        AnimationChange::Effect(Some((class, name))) => {
            if at.class != *class || at.effect != *name {
                out[index] = fresh(&at.target, class, name, &at.start, at.delay_ms);
            }
        }
        AnimationChange::Add(..) => {
            return Err("Add Animation acts on the selected shapes, not one effect".into());
        }
        AnimationChange::Direction(dir) => {
            if !effect_def(&at.class, &at.effect).is_some_and(|d| d.5) {
                return Err("that effect has no direction".into());
            }
            if at.dir.as_deref() != Some(dir) {
                out[index].dir = Some(dir.clone());
                out[index].source = None;
            }
        }
        AnimationChange::Start(start) => out[index].start = start.clone(),
        AnimationChange::DurationMs(ms) => out[index].duration_ms = *ms,
        AnimationChange::DelayMs(ms) => out[index].delay_ms = *ms,
        AnimationChange::Move(earlier) => {
            let to = if *earlier {
                index.checked_sub(1)
            } else {
                Some(index + 1).filter(|&t| t < out.len())
            };
            let Some(to) = to else {
                return Err(format!(
                    "effect {} is already the {}",
                    index + 1,
                    if *earlier { "first" } else { "last" }
                ));
            };
            out.swap(index, to);
        }
        AnimationChange::MoveTo(to) => {
            if *to >= out.len() {
                return Err(format!(
                    "there is no place {} on this slide ({} effects)",
                    to + 1,
                    out.len()
                ));
            }
            let a = out.remove(index);
            out.insert(*to, a);
        }
    }
    Ok(out)
}

/// What the Animations tab shows for the selected shapes: the first selected shape's first effect, with its place
/// (1-based) in the play order and how many effects the slide has.
pub fn selected_animation<'a>(
    list: &'a [SlideAnimation],
    ids: &[&str],
) -> Option<(usize, &'a SlideAnimation)> {
    list.iter()
        .enumerate()
        .find(|(_, a)| !a.target.is_empty() && ids.contains(&a.target.as_str()))
        .map(|(i, a)| (i + 1, a))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    // Catches: picking a gallery effect adding a second effect instead of replacing the shape's own, and a reorder
    // jumping over another selected shape.
    #[test]
    fn catches_gallery_replace_and_reorder() {
        let list = change_animations(
            &[],
            &ids(&["a", "b"]),
            &AnimationChange::Effect(Some(("entr", "fade"))),
        )
        .unwrap();
        assert_eq!(list.len(), 2);
        let list = change_animations(
            &list,
            &ids(&["a"]),
            &AnimationChange::Effect(Some(("entr", "fly"))),
        )
        .unwrap();
        assert_eq!(
            list.iter().map(|a| a.effect.as_str()).collect::<Vec<_>>(),
            ["fly", "fade"]
        );
        assert_eq!(list[0].dir.as_deref(), Some("bottom"));
        let list = change_animations(&list, &ids(&["b"]), &AnimationChange::Move(true)).unwrap();
        assert_eq!(list[0].target, "b");
        let none = change_animations(&list, &ids(&["c"]), &AnimationChange::Start("with".into()));
        assert!(none.is_err());
        let list =
            change_animations(&list, &ids(&["a", "b"]), &AnimationChange::Effect(None)).unwrap();
        assert!(list.is_empty());
    }

    // Catches: an Animation Pane edit reaching every effect of the shape (not the one row), a drag that drops the
    // effect in the wrong place, and edits to an effect on part of a shape that the writer cannot rebuild.
    #[test]
    fn catches_one_effect_by_index() {
        let list = change_animations(
            &[],
            &ids(&["a", "b", "c"]),
            &AnimationChange::Effect(Some(("entr", "fade"))),
        )
        .unwrap();
        let list =
            change_animations(&list, &ids(&["a"]), &AnimationChange::Add("exit", "fade")).unwrap();
        // a, b, c, a(exit): change only the last one.
        let next = change_animation_at(&list, 3, &AnimationChange::Start("after".into())).unwrap();
        assert_eq!(
            next.iter().map(|a| a.start.as_str()).collect::<Vec<_>>(),
            ["click", "click", "click", "after"]
        );
        let next = change_animation_at(&list, 3, &AnimationChange::MoveTo(0)).unwrap();
        assert_eq!(
            next.iter()
                .map(|a| (a.target.as_str(), a.class.as_str()))
                .collect::<Vec<_>>(),
            [("a", "exit"), ("a", "entr"), ("b", "entr"), ("c", "entr")]
        );
        let next = change_animation_at(&list, 0, &AnimationChange::MoveTo(2)).unwrap();
        assert_eq!(
            next.iter().map(|a| a.target.as_str()).collect::<Vec<_>>(),
            ["b", "c", "a", "a"]
        );
        let next = change_animation_at(&list, 1, &AnimationChange::Effect(None)).unwrap();
        assert_eq!(next.len(), 3);
        assert!(next.iter().all(|a| a.target != "b"));
        assert!(change_animation_at(&list, 0, &AnimationChange::Move(true)).is_err());
        assert!(change_animation_at(&list, 4, &AnimationChange::Effect(None)).is_err());
        assert!(change_animation_at(&list, 0, &AnimationChange::Direction("left".into())).is_err());
        let mut part = list.clone();
        part[2].target.clear();
        assert!(change_animation_at(&part, 2, &AnimationChange::Start("with".into())).is_err());
        assert!(change_animation_at(&part, 2, &AnimationChange::MoveTo(0)).is_ok());
    }
}
