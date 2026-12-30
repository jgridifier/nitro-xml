// SPDX-License-Identifier: MIT
//! Write `word/numbering.xml` and the document relationship that points at it.

use indexmap::IndexMap;
use nitro_xml_opc::small_sort::SmallSort;
use serde_json::{Map, Value};

use nitro_xml_opc::opc::rel_types::NUMBERING;
use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};
use nitro_xml_opc::write::PackageWriter;

use super::comment_parts::RelWant;
use crate::edit::host::DocxHost;
use crate::edit::numbering::{default_levels, MAX_LEVEL};

const CT_NUMBERING: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";
const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
const NUMBERING_PART: &str = "word/numbering.xml";
const DOCUMENT_PART: &str = "word/document.xml";

/// Definitions the host catalog can round-trip through `parse_numbering_catalog`.
struct ListDef {
    num_id: u32,
    abs_id: String,
    /// The catalog's levels, by `ilvl`.
    levels: Map<String, Value>,
}

/// Append any catalog list the package does not already contain, and link the part.
///
/// `extra` relationships (comment parts) are written into the same relationships part; returns
/// whether that part was written here (else the caller adds `extra` itself).
pub fn write_numbering(
    writer: &mut PackageWriter<'_>,
    original: &[u8],
    host: &DocxHost,
    extra: &[RelWant],
) -> Result<bool, String> {
    if !numbering_changed(host) {
        return Ok(false);
    }
    let Some(catalog) = host.numbering_catalog.as_ref() else {
        return Ok(false);
    };
    let defs = defs_from_catalog(catalog);
    if defs.is_empty() {
        return Ok(false);
    }
    let mut pkg = Package::open(original).map_err(|e| e.to_string())?;
    let existing = pkg
        .text(NUMBERING_PART)
        .map_err(|e| e.to_string())?
        .map(str::to_owned);
    let xml = merge_numbering_xml(existing.as_deref(), &defs);
    writer.add_text(NUMBERING_PART, xml, Some(CT_NUMBERING));
    ensure_numbering_rel(writer, &mut pkg, extra)?;
    Ok(true)
}

fn numbering_changed(host: &DocxHost) -> bool {
    host.blocks.iter().enumerate().any(|(i, block)| {
        let base = host.base_blocks.get(i);
        if block.get("type").and_then(Value::as_str) == Some("table") {
            // A list made in a cell needs its definition as much as one in the body.
            return host.touched.contains(&i)
                && cell_lists(block) != base.map_or(Vec::new(), cell_lists);
        }
        block.get("numbering") != base.and_then(|b| b.get("numbering"))
    })
}

/// The `numbering` of every cell paragraph that has one.
fn cell_lists(table: &Value) -> Vec<&Value> {
    let rows = table.get("rows").and_then(Value::as_array);
    rows.into_iter()
        .flatten()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|cell| cell.get("paragraphs").and_then(Value::as_array))
        .flatten()
        .filter_map(|p| p.get("numbering"))
        .collect()
}

fn defs_from_catalog(catalog: &Value) -> Vec<ListDef> {
    let Some(nums) = catalog.get("nums").and_then(|n| n.as_object()) else {
        return Vec::new();
    };
    let Some(abs) = catalog.get("abstractNums").and_then(|n| n.as_object()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (id, num) in nums {
        let Some(num_id) = id.parse::<u32>().ok() else {
            continue;
        };
        let Some(abs_id) = num.get("abstractNumId").and_then(|v| v.as_str()) else {
            continue;
        };
        let levels = abs
            .get(abs_id)
            .and_then(|a| a.get("levels")?.as_object().cloned())
            .unwrap_or_default();
        out.push(ListDef {
            num_id,
            abs_id: abs_id.to_owned(),
            levels,
        });
    }
    out.small_sort_by_key(|d| d.num_id);
    out
}

fn merge_numbering_xml(existing: Option<&str>, defs: &[ListDef]) -> String {
    let missing: Vec<&ListDef> = defs
        .iter()
        .filter(|d| match existing {
            Some(xml) => !xml.contains(&format!("w:numId=\"{}\"", d.num_id)),
            None => true,
        })
        .collect();
    if let Some(xml) = existing {
        if missing.is_empty() {
            return xml.to_owned();
        }
        if let Some(end) = xml.rfind("</w:numbering>") {
            // The schema has every `w:abstractNum` before the first `w:num`.
            let nums_at = xml.find("<w:num ").unwrap_or(end).min(end);
            let nums_end = xml[..end].rfind("</w:num>").map_or(nums_at, |at| at + 8);
            let mut out = String::with_capacity(xml.len() + 4096 * missing.len());
            out.push_str(&xml[..nums_at]);
            missing.iter().for_each(|d| out.push_str(&abstract_xml(d)));
            out.push_str(&xml[nums_at..nums_end]);
            missing.iter().for_each(|d| out.push_str(&num_xml(d)));
            out.push_str(&xml[nums_end..]);
            return out;
        }
    }
    let mut out = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    );
    defs.iter().for_each(|d| out.push_str(&abstract_xml(d)));
    defs.iter().for_each(|d| out.push_str(&num_xml(d)));
    out.push_str("</w:numbering>");
    out
}

/// `w:numbering` with just the list `num` of `catalog`.
pub(crate) fn definition_xml(catalog: &Value, num: u32) -> Option<String> {
    let def = defs_from_catalog(catalog)
        .into_iter()
        .find(|d| d.num_id == num)?;
    Some(merge_numbering_xml(None, &[def]))
}

/// All nine levels, as the catalog holds them, so Tab-demoted items reopen with a defined `ilvl`.
fn abstract_xml(def: &ListDef) -> String {
    let first = def.levels.get("0");
    let text_of = |l: Option<&Value>, key: &str| Some(l?.get(key)?.as_str()?.to_owned());
    let fmt = text_of(first, "numFmt").unwrap_or_else(|| "decimal".into());
    let bullet = fmt == "bullet";
    let text = text_of(first, "lvlText");
    let text = text.unwrap_or_else(|| if bullet { "•" } else { "%1." }.into());
    let defaults = default_levels(&fmt, &text);
    let level = |n: i64| {
        let key = n.to_string();
        def.levels.get(&key).unwrap_or(&defaults[&key])
    };
    let mut levels = String::new();
    for n in 0..=MAX_LEVEL {
        levels.push_str(&level_xml(n, level(n)));
    }
    // A list whose levels are of different kinds, or name the ones above, is one of Word's multilevel lists.
    let second = level(1);
    let multi = text_of(Some(second), "numFmt").as_deref() != Some(&fmt)
        || text_of(Some(second), "lvlText").is_some_and(|t| t.contains("%1"))
        || second.get("paragraphStyleId").is_some();
    let kind = if multi {
        r#"<w:multiLevelType w:val="multilevel"/>"#
    } else {
        ""
    };
    format!(
        r#"<w:abstractNum w:abstractNumId="{abs}">{kind}{levels}</w:abstractNum>"#,
        abs = xml_attr(&def.abs_id),
    )
}

/// One `w:lvl`, its children in the schema's order.
fn level_xml(n: i64, level: &Value) -> String {
    let number = |key: &str| level.get(key).and_then(Value::as_i64);
    let text = |key: &str| level.get(key).and_then(Value::as_str);
    let mut out = format!(r#"<w:lvl w:ilvl="{n}">"#);
    let mut put = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            out.push_str(&format!(r#"<w:{name} w:val="{}"/>"#, xml_attr(&value)));
        }
    };
    put("start", Some(number("start").unwrap_or(1).to_string()));
    put("numFmt", Some(text("numFmt").unwrap_or("decimal").into()));
    put("lvlRestart", number("lvlRestart").map(|n| n.to_string()));
    put("pStyle", text("paragraphStyleId").map(str::to_owned));
    if level.get("isLgl") == Some(&Value::Bool(true)) {
        put("isLgl", Some("1".into()));
    }
    let suffix = match text("suffix") {
        Some("space") => Some("space"),
        Some("none") => Some("nothing"),
        _ => None,
    };
    put("suff", suffix.map(str::to_owned));
    put("lvlText", Some(text("lvlText").unwrap_or("").into()));
    put("lvlJc", text("lvlJc").map(str::to_owned));
    let mut paragraph = String::new();
    if let Some(at) = number("tabStopTwips") {
        paragraph.push_str(&format!(
            r#"<w:tabs><w:tab w:val="num" w:pos="{at}"/></w:tabs>"#
        ));
    }
    let ind: String = [
        ("indentLeftTwips", "left"),
        ("hangingTwips", "hanging"),
        ("firstLineTwips", "firstLine"),
    ]
    .into_iter()
    .filter_map(|(key, name)| Some(format!(r#" w:{name}="{}""#, number(key)?)))
    .collect();
    if !ind.is_empty() {
        paragraph.push_str(&format!("<w:ind{ind}/>"));
    }
    if !paragraph.is_empty() {
        out.push_str(&format!("<w:pPr>{paragraph}</w:pPr>"));
    }
    if let Some(marker) = level.get("markerFormat") {
        let mut run = String::new();
        if let Some(font) = marker.get("fontFamily").and_then(Value::as_str) {
            let font = xml_attr(font);
            run.push_str(&format!(
                r#"<w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:hint="default"/>"#
            ));
        }
        for (key, name) in [("bold", "b"), ("italic", "i")] {
            if marker.get(key) == Some(&Value::Bool(true)) {
                run.push_str(&format!("<w:{name}/>"));
            }
        }
        if let Some(color) = marker.get("color").and_then(Value::as_str) {
            let color = xml_attr(color.trim_start_matches('#'));
            run.push_str(&format!(r#"<w:color w:val="{color}"/>"#));
        }
        if let Some(size) = marker.get("fontSizeHalfPoints").and_then(Value::as_i64) {
            run.push_str(&format!(r#"<w:sz w:val="{size}"/>"#));
        }
        out.push_str(&format!("<w:rPr>{run}</w:rPr>"));
    }
    out.push_str("</w:lvl>");
    out
}

fn num_xml(def: &ListDef) -> String {
    format!(
        r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{abs}"/></w:num>"#,
        abs = xml_attr(&def.abs_id),
        id = def.num_id,
    )
}

fn xml_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

fn ensure_numbering_rel(
    writer: &mut PackageWriter<'_>,
    pkg: &mut Package,
    extra: &[RelWant],
) -> Result<(), String> {
    let mut wants: Vec<RelWant> = vec![RelWant {
        type_: NUMBERING.to_owned(),
        target: "numbering.xml".to_owned(),
        ..RelWant::default()
    }];
    wants.extend(extra.iter().cloned());
    add_rels(writer, pkg, &wants)
}

/// Add each wanted document relationship the package lacks (by type, or by id when it names one), in one write.
pub fn add_rels(
    writer: &mut PackageWriter<'_>,
    pkg: &mut Package,
    wants: &[RelWant],
) -> Result<(), String> {
    let rels = pkg.rels(DOCUMENT_PART).map_err(|e| e.to_string())?;
    let mut map: IndexMap<String, Relationship> = rels.clone();
    let mut next = 1u32;
    for id in rels.keys() {
        if let Some(n) = id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()) {
            next = next.max(n + 1);
        }
    }
    let mut changed = false;
    for want in wants {
        let id = match &want.id {
            Some(id) if map.contains_key(id) => continue,
            Some(id) => id.clone(),
            None if map.values().any(|r| r.type_ == want.type_) => continue,
            None => {
                next += 1;
                format!("rId{}", next - 1)
            }
        };
        map.insert(
            id.clone(),
            Relationship {
                id,
                type_: want.type_.clone(),
                target: want.target.clone(),
                mode: if want.external {
                    RelMode::External
                } else {
                    RelMode::Internal
                },
            },
        );
        changed = true;
    }
    if changed {
        let part = relationships_part_for(DOCUMENT_PART);
        writer.add_text(part, super::picture::rels_xml(&map), Some(CT_RELS));
    }
    Ok(())
}
