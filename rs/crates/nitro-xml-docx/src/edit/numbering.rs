// SPDX-License-Identifier: MIT
//! List / numbering edits on paragraph blocks (#78).
//!
//! Ports the model-side of upstream `numbering-editing.ts` (ensure definition,
//! apply/clear `numPr`). The catalog matches `parse_numbering_catalog` so the
//! writer can emit `word/numbering.xml` and a reopen reads the same num id.

use std::any::Any;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use super::host::DocxHost;
use crate::numbering::{resolve_numbering_level, resolve_paragraph_numbering};
use crate::styles::ParagraphProps;

/// Word's deepest list level (`w:ilvl` 0..=8).
pub(crate) const MAX_LEVEL: i64 = 8;

/// Ensure a simple bullet or decimal list definition exists; returns `numId`.
///
/// Reuses an existing level-0 definition of the same `numFmt`. New entries use
/// the parser's object catalog (`abstractNums` / `nums` keyed by id string).
pub fn ensure_list_definition(host: &mut DocxHost, kind: &str) -> Result<u32, EditError> {
    let fmt = match kind {
        "bullet" => "bullet",
        "decimal" | "number" => "decimal",
        other => {
            return Err(EditError::Other {
                message: format!("unsupported list kind {other}"),
            })
        }
    };
    let lvl_text = if fmt == "bullet" { "•" } else { "%1." };
    if host.numbering_catalog.is_none() {
        host.numbering_catalog = Some(json!({
            "abstractNums": {},
            "nums": {},
            "warnings": [],
        }));
    }
    let catalog = host
        .numbering_catalog
        .as_mut()
        .ok_or_else(|| EditError::Other {
            message: "numbering catalog missing".into(),
        })?;
    if let Some(id) = find_num_id(catalog, fmt) {
        return Ok(id);
    }
    let abs = catalog
        .get_mut("abstractNums")
        .and_then(|n| n.as_object_mut())
        .ok_or_else(|| EditError::Other {
            message: "numbering catalog abstractNums is not a map".into(),
        })?;
    let next = next_id(abs.keys().map(String::as_str));
    let id = next.to_string();
    abs.insert(
        id.clone(),
        json!({ "id": id, "levels": default_levels(fmt, lvl_text) }),
    );
    let nums = catalog
        .get_mut("nums")
        .and_then(|n| n.as_object_mut())
        .ok_or_else(|| EditError::Other {
            message: "numbering catalog nums is not a map".into(),
        })?;
    let num_id = next_id(nums.keys().map(String::as_str)).max(next);
    let num_key = num_id.to_string();
    nums.insert(
        num_key.clone(),
        json!({ "id": num_key, "abstractNumId": id }),
    );
    Ok(num_id)
}

/// Left indent (twips) of a generated list level: half an inch more per level, the marker a quarter inch before (Word).
pub(crate) fn generated_level_indent(level: i64) -> i64 {
    720 + 720 * level
}

/// `lvlText` of `level` in a list whose first level reads `first` (`%1)` gives `%2)`): bullets repeat theirs.
pub(crate) fn level_text(fmt: &str, first: &str, level: i64) -> String {
    if fmt == "bullet" {
        first.to_owned()
    } else {
        first.replace("%1", &format!("%{}", level + 1))
    }
}

/// Levels 0..=8 so Tab can demote a list this editor created without leaving an undefined `ilvl`.
pub(crate) fn default_levels(fmt: &str, lvl_text: &str) -> Value {
    let mut levels = serde_json::Map::new();
    for level in 0..=MAX_LEVEL {
        levels.insert(
            level.to_string(),
            json!({
                "level": level, "start": 1, "numFmt": fmt, "lvlText": level_text(fmt, lvl_text, level),
                "indentLeftTwips": generated_level_indent(level), "hangingTwips": 360,
            }),
        );
    }
    Value::Object(levels)
}

fn find_num_id(catalog: &serde_json::Value, fmt: &str) -> Option<u32> {
    let abs = catalog.get("abstractNums")?.as_object()?;
    let nums = catalog.get("nums")?.as_object()?;
    for (id, num) in nums {
        let abs_id = num.get("abstractNumId").and_then(|v| v.as_str())?;
        let levels = abs.get(abs_id)?.get("levels")?.as_object()?;
        // Only multilevel definitions: a single-level one (python-docx's List Number) cannot take Tab.
        if !levels.contains_key("1") {
            continue;
        }
        let lvl = levels.get("0")?;
        if lvl.get("numFmt").and_then(|v| v.as_str()) == Some(fmt) {
            return id.parse().ok();
        }
    }
    None
}

/// The list a `home.bullets=` / `home.numbering=` choice names: level 0's `numFmt` and `lvlText`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListStyle {
    pub fmt: &'static str,
    pub text: String,
}

/// The Bullets gallery, by the names PowerPoint's gallery sends too.
const BULLETS: &[(&str, &str)] = &[
    ("filled-round", "•"),
    ("hollow-round", "o"),
    ("filled-square", "▪"),
    ("hollow-square", "□"),
    ("star", "❖"),
    ("arrow", "➢"),
    ("check", "✓"),
    ("dash", "–"),
];

/// The Numbering gallery, by its `a:buAutoNum` names: `(name, numFmt, what follows the number)`.
const NUMBERS: &[(&str, &str, &str)] = &[
    ("arabicPeriod", "decimal", "."),
    ("arabicParenR", "decimal", ")"),
    ("romanUcPeriod", "upperRoman", "."),
    ("alphaUcPeriod", "upperLetter", "."),
    ("alphaLcParenR", "lowerLetter", ")"),
    ("alphaLcPeriod", "lowerLetter", "."),
    ("romanLcPeriod", "lowerRoman", "."),
];

impl ListStyle {
    /// The gallery entry `name`; `None` for a name neither gallery has.
    pub fn named(name: &str) -> Option<Self> {
        if let Some((_, glyph)) = BULLETS.iter().find(|(n, _)| *n == name) {
            return Some(Self {
                fmt: "bullet",
                text: (*glyph).to_owned(),
            });
        }
        let (_, fmt, after) = NUMBERS.iter().find(|(n, _, _)| *n == name)?;
        Some(Self {
            fmt,
            text: format!("%1{after}"),
        })
    }

    pub fn is_bullet(&self) -> bool {
        self.fmt == "bullet"
    }

    fn of_level(level: &Value) -> Option<(&str, &str)> {
        Some((
            level.get("numFmt").and_then(Value::as_str)?,
            level.get("lvlText").and_then(Value::as_str)?,
        ))
    }
}

/// The gallery name of the list paragraph `block_index` is in, for the galleries' check; empty for no list or one the
/// galleries do not hold.
pub fn paragraph_list_name(host: &DocxHost, block_index: usize) -> &'static str {
    let level = paragraph_list(host, block_index).and_then(|(num, level)| {
        resolve_numbering_level(host.numbering_catalog.as_ref()?, &num.to_string(), level)
            .map(|l| (l, level))
    });
    let Some((def, level)) = level else { return "" };
    let Some((fmt, text)) = ListStyle::of_level(&def) else {
        return "";
    };
    if fmt == "bullet" {
        // Word's own round bullet is the Symbol font's.
        let text = if text == "\u{f0b7}" { "•" } else { text };
        return BULLETS.iter().find(|(_, g)| *g == text).map_or("", |b| b.0);
    }
    let after = text.trim_start_matches(&format!("%{}", level + 1));
    NUMBERS
        .iter()
        .find(|(_, f, a)| *f == fmt && *a == after)
        .map_or("", |n| n.0)
}

/// Put the paragraphs in one list of `style`. Bullets share a definition; numbers go on from the list right above when
/// it has the same look, and start again at 1 otherwise (Word).
pub fn set_list(
    host: &mut DocxHost,
    paragraphs: &[usize],
    style: &ListStyle,
) -> Result<(), EditError> {
    let Some(&first) = paragraphs.first() else {
        return Ok(());
    };
    let above = first.checked_sub(1).filter(|_| first < host.blocks.len());
    let above = above.and_then(|p| paragraph_list(host, p)).map(|(n, _)| n);
    let looks = |host: &DocxHost, num: i64| {
        let level = resolve_numbering_level(host.numbering_catalog.as_ref()?, &num.to_string(), 0)?;
        ListStyle::of_level(&level).map(|(f, t)| f == style.fmt && t == style.text)
    };
    let num = match above {
        Some(n) if looks(host, n) == Some(true) => n as u32,
        _ => add_list(host, style, style.is_bullet())?,
    };
    for &p in paragraphs {
        let level = paragraph_list(host, p).map_or(0, |(_, level)| level);
        let defined = host
            .numbering_catalog
            .as_ref()
            .and_then(|c| resolve_numbering_level(c, &num.to_string(), level))
            .is_some();
        apply_numbering(host, p, num, if defined { level as u32 } else { 0 })?;
    }
    Ok(())
}

/// Start a list of `style` at this paragraph: bullets share a definition, and numbers count from 1 (`1. ` typed at its start).
pub fn start_list(
    host: &mut DocxHost,
    block_index: usize,
    style: &ListStyle,
) -> Result<(), EditError> {
    let num = add_list(host, style, style.is_bullet())?;
    apply_numbering(host, block_index, num, 0)
}

/// A definition of `style`: with `reuse` one the document has, else a new one, whose numbers count from 1.
fn add_list(host: &mut DocxHost, style: &ListStyle, reuse: bool) -> Result<u32, EditError> {
    let catalog = host
        .numbering_catalog
        .get_or_insert_with(|| json!({ "abstractNums": {}, "nums": {}, "warnings": [] }));
    let same = |catalog: &Value, num: &Value| {
        let levels = catalog
            .get("abstractNums")?
            .get(num.get("abstractNumId")?.as_str()?)?
            .get("levels")?;
        levels.get("1")?;
        ListStyle::of_level(levels.get("0")?).map(|(f, t)| f == style.fmt && t == style.text)
    };
    if reuse {
        let nums = catalog.get("nums").and_then(Value::as_object);
        for (id, num) in nums.into_iter().flatten() {
            if same(catalog, num) == Some(true) {
                if let Ok(id) = id.parse() {
                    return Ok(id);
                }
            }
        }
    }
    add_levels(host, default_levels(style.fmt, &style.text))
}

/// A new list whose levels are `levels`.
pub(super) fn add_levels(host: &mut DocxHost, levels: Value) -> Result<u32, EditError> {
    let catalog = host
        .numbering_catalog
        .get_or_insert_with(|| json!({ "abstractNums": {}, "nums": {}, "warnings": [] }));
    let ids = |part: &str| {
        next_id(
            catalog
                .get(part)
                .and_then(Value::as_object)
                .into_iter()
                .flat_map(|o| o.keys().map(String::as_str)),
        )
    };
    let id = ids("abstractNums").max(ids("nums"));
    let key = id.to_string();
    let mut put = |part: &str, value: Value| {
        catalog
            .get_mut(part)
            .and_then(Value::as_object_mut)
            .map(|o| o.insert(key.clone(), value))
            .ok_or_else(|| EditError::Other {
                message: "the numbering catalog is not a map".into(),
            })
    };
    put("abstractNums", json!({ "id": key, "levels": levels }))?;
    put("nums", json!({ "id": key, "abstractNumId": key }))?;
    Ok(id)
}

fn next_id<'a>(keys: impl Iterator<Item = &'a str>) -> u32 {
    keys.filter_map(|k| k.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1
}

/// Attach `numbering: { numId, level }` to a paragraph.
pub fn apply_numbering(
    host: &mut DocxHost,
    block_index: usize,
    num_id: u32,
    level: u32,
) -> Result<(), EditError> {
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    if let Some(obj) = block.as_object_mut() {
        obj.insert(
            "numbering".into(),
            json!({ "numId": num_id, "level": level }),
        );
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Clear list numbering from a paragraph.
pub fn clear_numbering(host: &mut DocxHost, block_index: usize) -> Result<(), EditError> {
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    if let Some(obj) = block.as_object_mut() {
        obj.remove("numbering");
    }
    host.mark_touched(block_index);
    Ok(())
}

/// The list a paragraph is in: direct `numPr`, else the one its style carries (`ListBullet`).
/// `numId` 0 (Word's "no list" override) and no numbering both give `None`.
pub fn paragraph_list(host: &DocxHost, block_index: usize) -> Option<(i64, i64)> {
    let block = host.paragraph(block_index).ok()?;
    let direct = block.get("numbering").filter(|n| !n.is_null()).map(|n| {
        (
            n.get("numId").and_then(Value::as_i64).unwrap_or(0),
            n.get("level").and_then(Value::as_i64).unwrap_or(0),
        )
    });
    let props = ParagraphProps {
        id: String::new(),
        style: block
            .get("style")
            .and_then(Value::as_str)
            .map(str::to_owned),
        numbering: direct,
        direct: Value::Null,
    };
    resolve_paragraph_numbering(
        &props,
        host.paragraph_styles.as_ref(),
        host.numbering_catalog.as_ref(),
    )
}

/// Whether the paragraph is in a bulleted list (`Some(true)`), a numbered one (`Some(false)`) or
/// none, direct or from its style: what the Bullets and Numbering buttons read as pressed (#610).
pub fn paragraph_list_kind(host: &DocxHost, block_index: usize) -> Option<bool> {
    let (num_id, level) = paragraph_list(host, block_index)?;
    Some(list_is_bullet(host, num_id, level))
}

fn list_is_bullet(host: &DocxHost, num_id: i64, level: i64) -> bool {
    host.numbering_catalog
        .as_ref()
        .and_then(|c| resolve_numbering_level(c, &num_id.to_string(), level))
        .and_then(|l| {
            l.get("numFmt")
                .and_then(Value::as_str)
                .map(|f| f == "bullet")
        })
        .unwrap_or(false)
}

/// Take a paragraph out of its list, whether the numbering is direct or from its style.
pub fn remove_list(host: &mut DocxHost, block_index: usize) -> Result<(), EditError> {
    // Clear direct numbering first, then check whether the paragraph style would
    // restore a list (including after converting an inherited list to another kind).
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    if let Some(obj) = block.as_object_mut() {
        obj.remove("numbering");
    }
    if paragraph_list(host, block_index).is_some() {
        let block = host
            .paragraph_mut(block_index)
            .map_err(|e| EditError::Other { message: e })?;
        if let Some(obj) = block.as_object_mut() {
            if obj
                .get("style")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("List"))
            {
                obj.remove("style");
            } else {
                // Preserve non-list styles such as headings with a no-list override.
                obj.insert("numbering".into(), json!({ "numId": 0, "level": 0 }));
            }
        }
    }
    host.mark_touched(block_index);
    Ok(())
}

/// Word's list buttons: off when the paragraph already has this kind of list, a switch when it
/// has the other kind (level kept), otherwise on at level 0. `kind` is `bullet` or `decimal`.
pub fn toggle_list(host: &mut DocxHost, block_index: usize, kind: &str) -> Result<(), EditError> {
    let want_bullet = kind == "bullet";
    let Some((num_id, level)) = paragraph_list(host, block_index) else {
        let id = ensure_list_definition(host, kind)?;
        return apply_numbering(host, block_index, id, 0);
    };
    if list_is_bullet(host, num_id, level) == want_bullet {
        return remove_list(host, block_index);
    }
    let id = ensure_list_definition(host, kind)?;
    let level = if host
        .numbering_catalog
        .as_ref()
        .and_then(|c| resolve_numbering_level(c, &id.to_string(), level))
        .is_some()
    {
        level
    } else {
        0
    };
    apply_numbering(host, block_index, id, level as u32)
}

/// Toggle a bullet list on a paragraph (create definition if needed).
pub fn toggle_bullet_list(host: &mut DocxHost, block_index: usize) -> Result<(), EditError> {
    toggle_list(host, block_index, "bullet")
}

/// Tab / Shift+Tab: move a list item one level. Returns false when it is not in a list or the
/// target level is not defined (nothing changes).
pub fn change_list_level(
    host: &mut DocxHost,
    block_index: usize,
    delta: i64,
) -> Result<bool, EditError> {
    let Some((num_id, level)) = paragraph_list(host, block_index) else {
        return Ok(false);
    };
    let target = level + delta;
    let defined = host
        .numbering_catalog
        .as_ref()
        .and_then(|c| resolve_numbering_level(c, &num_id.to_string(), target))
        .is_some();
    if !(0..=MAX_LEVEL).contains(&target) || !defined {
        return step_list_style(host, block_index, delta);
    }
    apply_numbering(host, block_index, num_id as u32, target as u32)?;
    Ok(true)
}

/// Word's single-level list styles are a ladder (List Bullet, List Bullet 2, ...): Tab moves
/// along it when the list has no deeper `ilvl`. Only steps to a style the document defines.
fn step_list_style(host: &mut DocxHost, block_index: usize, delta: i64) -> Result<bool, EditError> {
    let Some(style) = host
        .paragraph(block_index)
        .ok()
        .and_then(|b| b.get("style").and_then(Value::as_str).map(str::to_owned))
    else {
        return Ok(false);
    };
    let base = style.trim_end_matches(|c: char| c.is_ascii_digit());
    if !base.starts_with("List") {
        return Ok(false);
    }
    let rung: i64 = style[base.len()..].parse().unwrap_or(1);
    let next = rung + delta;
    let next_id = if next == 1 {
        base.to_owned()
    } else {
        format!("{base}{next}")
    };
    let exists = next >= 1
        && host
            .paragraph_styles
            .as_ref()
            .and_then(|c| c.get("styles"))
            .and_then(|s| s.get(&next_id))
            .is_some();
    if !exists {
        return Ok(false);
    }
    let block = host
        .paragraph_mut(block_index)
        .map_err(|e| EditError::Other { message: e })?;
    if let Some(obj) = block.as_object_mut() {
        obj.insert("style".into(), json!(next_id));
        obj.remove("numbering");
    }
    host.mark_touched(block_index);
    Ok(true)
}

/// Enter on an empty list item: one level up, or out of the list at level 0.
pub fn exit_list_item(host: &mut DocxHost, block_index: usize) -> Result<(), EditError> {
    match paragraph_list(host, block_index) {
        Some((_, level)) if level > 0 => {
            change_list_level(host, block_index, -1)?;
            Ok(())
        }
        Some(_) => remove_list(host, block_index),
        None => Ok(()),
    }
}

fn host_mut(host: &mut dyn Any) -> Result<&mut DocxHost, EditError> {
    host.downcast_mut::<DocxHost>()
        .ok_or_else(|| EditError::Other {
            message: "expected DocxHost".into(),
        })
}

pub fn register_numbering_commands(registry: &mut CommandRegistry) {
    let block_of = |args: &Value| {
        args.get("blockIndex")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .ok_or_else(|| EditError::Other {
                message: "missing blockIndex".into(),
            })
    };
    registry.register(Command::stub("exitListItem", "exitListItem").with_runner(
        move |host, args| {
            let bi = block_of(args)?;
            exit_list_item(host_mut(host)?, bi)?;
            Ok(list_change(format!("exitListItem {bi}")))
        },
    ));
    registry.register(
        Command::stub("removeList", "removeList").with_runner(move |host, args| {
            let bi = block_of(args)?;
            remove_list(host_mut(host)?, bi)?;
            Ok(list_change(format!("removeList {bi}")))
        }),
    );
    registry.register(
        Command::stub("changeListLevel", "changeListLevel").with_runner(move |host, args| {
            let bi = block_of(args)?;
            let delta = args.get("delta").and_then(Value::as_i64).unwrap_or(1);
            change_list_level(host_mut(host)?, bi, delta)?;
            Ok(list_change(format!("changeListLevel {bi}")))
        }),
    );
}

fn list_change(label: String) -> ChangeSet {
    let mut cs = ChangeSet::new(ChangeKind::Format, label);
    cs.dirty_parts = vec!["word/document.xml".into()];
    cs
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catches_toggle_bullet_adds_and_clears_numbering() {
        // Catches: list toggle leaving stale numbering after a second toggle (#78).
        let mut host = DocxHost::stub(vec![json!({
            "type": "paragraph",
            "id": "p0",
            "runs": [{ "text": "item" }],
        })]);
        toggle_bullet_list(&mut host, 0).unwrap();
        assert!(host.blocks[0].get("numbering").is_some());
        toggle_bullet_list(&mut host, 0).unwrap();
        assert!(host.blocks[0].get("numbering").is_none());
    }
}
