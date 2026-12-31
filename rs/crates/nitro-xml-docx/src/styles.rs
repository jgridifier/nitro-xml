// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/paragraph-styles.ts and
// character-styles.ts; changes listed in PROVENANCE.md.

use nitro_xml_opc::small_sort::SmallSort;
use serde_json::{json, Map, Value};

use nitro_xml_opc::xml::{parse_xml_str, Document, Element};

use crate::borders::{parse_paragraph_borders, parse_shading_fill};
use crate::json_util::{insert_bool, insert_i64, insert_str, omit_undefined_object};
use crate::paragraph_alignment::{align_from_justification, parse_justification};
use crate::run_properties::parse_run_properties;
use crate::simple_types::{
    on_off_element, parse_integer, parse_on_off, parse_signed_twips, parse_twips,
};
use crate::tab_stops::parse_tab_stops;
use crate::xml_util::{first_w, get_w, named_w, ElementExt};

pub const PAGINATION_KEYS: [&str; 5] = [
    "keepNext",
    "keepLines",
    "widowControl",
    "contextualSpacing",
    "suppressLineNumbers",
];

pub fn parse_outline_level(element: Option<&Element>) -> Option<i64> {
    let raw = get_w(element, "val");
    let value = parse_integer(raw.as_deref())?;
    if !(0..=9).contains(&value) {
        return None;
    }
    Some(if value == 9 { 0 } else { value + 1 })
}

pub fn parse_formatting(p_pr: Option<&Element>) -> Value {
    let mut result = Map::new();
    let parsed = parse_justification(p_pr);
    insert_str(&mut result, "justification", parsed.justification);
    if let Some(a) = parsed.align {
        result.insert("align".into(), json!(a));
    }
    let bidi = on_off_element(first_w(p_pr, "bidi"));
    if let Some(b) = bidi {
        result.insert("direction".into(), json!(if b { "rtl" } else { "ltr" }));
    }
    insert_bool(
        &mut result,
        "pageBreakBefore",
        on_off_element(first_w(p_pr, "pageBreakBefore")),
    );
    for key in PAGINATION_KEYS {
        insert_bool(&mut result, key, on_off_element(first_w(p_pr, key)));
    }
    if let Some(o) = parse_outline_level(first_w(p_pr, "outlineLvl")) {
        insert_i64(&mut result, "outlineLevel", Some(o));
    }
    if let Some(b) = parse_paragraph_borders(first_w(p_pr, "pBdr")) {
        result.insert("borders".into(), b);
    }
    if let Some(s) = parse_shading_fill(first_w(p_pr, "shd")) {
        result.insert("shadingFill".into(), json!(s));
    }
    let spacing = first_w(p_pr, "spacing");
    insert_i64(
        &mut result,
        "spacingBeforeTwips",
        parse_twips(get_w(spacing, "before").as_deref()).map(|n| n as i64),
    );
    insert_i64(
        &mut result,
        "spacingAfterTwips",
        parse_twips(get_w(spacing, "after").as_deref()).map(|n| n as i64),
    );
    insert_i64(
        &mut result,
        "lineSpacingTwips",
        parse_signed_twips(get_w(spacing, "line").as_deref()),
    );
    let rule = get_w(spacing, "lineRule");
    if matches!(
        rule.as_deref(),
        Some("auto") | Some("exact") | Some("atLeast")
    ) {
        insert_str(&mut result, "lineSpacingRule", rule);
    } else if result.contains_key("lineSpacingTwips") {
        result.insert("lineSpacingRule".into(), json!("auto"));
    }
    let ind = first_w(p_pr, "ind");
    for (xml, key) in [
        ("left", "indentLeftTwips"),
        ("right", "indentRightTwips"),
        ("start", "indentStartTwips"),
        ("end", "indentEndTwips"),
    ] {
        insert_i64(
            &mut result,
            key,
            parse_signed_twips(get_w(ind, xml).as_deref()),
        );
    }
    for (xml, key) in [("firstLine", "firstLineTwips"), ("hanging", "hangingTwips")] {
        insert_i64(
            &mut result,
            key,
            parse_twips(get_w(ind, xml).as_deref()).map(|n| n as i64),
        );
    }
    omit_undefined_object(result)
}

/// Direct paragraph properties (`parseDirectParagraphProperties` upstream).
pub fn parse_direct_paragraph_formatting(p_pr: Option<&Element>) -> Value {
    let mut result = parse_formatting(p_pr);
    if let Some(obj) = result.as_object_mut() {
        let tab_stops = parse_tab_stops(first_w(p_pr, "tabs"));
        if !tab_stops.is_empty() {
            obj.insert("tabStops".into(), json!(tab_stops));
        }
        if let Some(num) = parse_style_numbering(p_pr) {
            obj.insert("numbering".into(), num);
        }
        if let Some(cap) = parse_drop_cap(first_w(p_pr, "framePr")) {
            obj.insert("dropCap".into(), cap);
        }
    }
    result
}

/// `{kind: "drop" | "margin", lines, distanceTwips?}` from a `w:framePr` that makes the paragraph a drop cap.
fn parse_drop_cap(frame: Option<&Element>) -> Option<Value> {
    let kind = get_w(frame, "dropCap").filter(|k| k == "drop" || k == "margin")?;
    let lines = parse_integer(get_w(frame, "lines").as_deref()).unwrap_or(1);
    let mut cap = json!({ "kind": kind, "lines": lines.clamp(1, 10) });
    if let Some(distance) = parse_twips(get_w(frame, "hSpace").as_deref()).filter(|d| *d > 0) {
        cap["distanceTwips"] = json!(distance as i64);
    }
    Some(cap)
}

fn parse_style_numbering(p_pr: Option<&Element>) -> Option<Value> {
    let num_pr = first_w(p_pr, "numPr")?;
    let num_id = parse_integer(get_w(first_w(Some(num_pr), "numId"), "val").as_deref())?;
    if num_id < 0 {
        return None;
    }
    let level = parse_integer(get_w(first_w(Some(num_pr), "ilvl"), "val").as_deref()).unwrap_or(0);
    Some(json!({ "numId": num_id, "level": level }))
}

fn paragraph_style_elements(document: &Document) -> Vec<&Element> {
    let mut out = Vec::new();
    collect_styles(&document.root, &mut out, "paragraph");
    out
}

fn collect_styles<'a>(el: &'a Element, out: &mut Vec<&'a Element>, ty: &str) {
    if named_w(el, "style") && get_w(Some(el), "type").as_deref() == Some(ty) {
        out.push(el);
    }
    for child in el.element_children() {
        collect_styles(child, out, ty);
    }
}

/// `w:next` in the paragraph style catalog. The editor's own key: [`without_next_styles`] takes it out where the
/// catalog's shape is compared against upstream.
const NEXT_STYLE: &str = "nextStyle";
/// The tab stops of a style, beside its `formatting`.
const STYLE_TABS: &str = "tabStops";

/// The style a paragraph started after one of `style` takes: `w:next` when the file defines it, else `None`
/// (the new paragraph keeps the style it came from). No `style` means the document's default paragraph style.
pub fn next_paragraph_style<'a>(
    catalog: Option<&'a Value>,
    style: Option<&str>,
) -> Option<&'a str> {
    let styles = catalog?.get("styles")?.as_object()?;
    let current = match style {
        Some(id) => styles.get(id)?,
        None => styles
            .values()
            .find(|s| s.get("isDefault").and_then(Value::as_bool) == Some(true))?,
    };
    let next = current.get(NEXT_STYLE)?.as_str()?;
    styles.contains_key(next).then_some(next)
}

pub fn without_next_styles(catalog: &Value) -> Value {
    let mut out = catalog.clone();
    if let Some(styles) = out.get_mut("styles").and_then(Value::as_object_mut) {
        for style in styles.values_mut().filter_map(Value::as_object_mut) {
            style.remove(NEXT_STYLE);
            style.remove(STYLE_TABS);
        }
    }
    out
}

pub fn parse_paragraph_style_catalog(xml: &str) -> Value {
    let document = crate::xml_util::parse_part(xml, "word/styles.xml");
    let defaults = first_w(first_w(Some(&document.root), "docDefaults"), "pPrDefault");
    let p_defaults = first_w(defaults, "pPr");
    let mut styles = Map::new();
    for element in paragraph_style_elements(&document) {
        let id = get_w(Some(element), "styleId");
        if id.is_none() {
            continue;
        }
        let id = id.unwrap();
        let mut style = Map::new();
        style.insert("id".into(), json!(id));
        insert_str(
            &mut style,
            "name",
            get_w(first_w(Some(element), "name"), "val"),
        );
        insert_str(
            &mut style,
            "basedOn",
            get_w(first_w(Some(element), "basedOn"), "val"),
        );
        // The style Enter starts at the end of a paragraph of this one. A style that names itself says nothing.
        insert_str(
            &mut style,
            NEXT_STYLE,
            get_w(first_w(Some(element), "next"), "val").filter(|next| *next != id),
        );
        let is_default = parse_on_off(get_w(Some(element), "default").as_deref());
        insert_bool(&mut style, "isDefault", is_default);
        if let Some(n) = parse_style_numbering(first_w(Some(element), "pPr")) {
            style.insert("numbering".into(), n);
        }
        let tab_stops = parse_tab_stops(first_w(first_w(Some(element), "pPr"), "tabs"));
        if !tab_stops.is_empty() {
            style.insert(STYLE_TABS.into(), json!(tab_stops));
        }
        style.insert(
            "formatting".into(),
            parse_formatting(first_w(Some(element), "pPr")),
        );
        styles.insert(id, Value::Object(style));
    }
    let warnings = paragraph_style_warnings(&styles);
    json!({
        "docDefaults": parse_formatting(p_defaults),
        "styles": styles,
        "warnings": warnings
    })
}

fn paragraph_style_warnings(styles: &Map<String, Value>) -> Vec<String> {
    let mut warnings = Vec::new();
    for style in styles.values() {
        let id = style.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let mut seen = std::collections::HashSet::from([id.to_owned()]);
        let mut parent = style.get("basedOn").and_then(|v| v.as_str());
        while let Some(p) = parent {
            if seen.contains(p) {
                warnings.push(format!(
                    "Paragraph style inheritance cycle detected at “{p}”; cyclic inheritance is ignored."
                ));
                break;
            }
            seen.insert(p.to_owned());
            parent = styles
                .get(p)
                .and_then(|s| s.get("basedOn"))
                .and_then(|v| v.as_str());
        }
    }
    dedupe(warnings)
}

pub fn parse_run_style_catalog(xml: &str) -> Value {
    let document = crate::xml_util::parse_part(xml, "word/styles.xml");
    let defaults = first_w(first_w(Some(&document.root), "docDefaults"), "rPrDefault");
    let mut styles = Map::new();
    let mut out = Vec::new();
    collect_character_styles(&document.root, &mut out);
    for element in out {
        let id = get_w(Some(element), "styleId");
        if id.is_none() {
            continue;
        }
        let id = id.unwrap();
        let ty = if get_w(Some(element), "type").as_deref() == Some("character") {
            "character"
        } else {
            "paragraph"
        };
        let mut style = Map::new();
        style.insert("id".into(), json!(id));
        style.insert("type".into(), json!(ty));
        insert_str(
            &mut style,
            "name",
            get_w(first_w(Some(element), "name"), "val"),
        );
        insert_str(
            &mut style,
            "basedOn",
            get_w(first_w(Some(element), "basedOn"), "val"),
        );
        insert_str(
            &mut style,
            "linkedStyle",
            get_w(first_w(Some(element), "link"), "val"),
        );
        insert_bool(
            &mut style,
            "isDefault",
            parse_on_off(get_w(Some(element), "default").as_deref()),
        );
        style.insert(
            "formatting".into(),
            parse_run_properties(first_w(Some(element), "rPr")),
        );
        styles.insert(id, Value::Object(style));
    }
    let warnings = character_style_warnings(&styles);
    json!({
        "docDefaults": parse_run_properties(first_w(defaults, "rPr")),
        "styles": styles,
        "warnings": warnings
    })
}

fn collect_character_styles<'a>(el: &'a Element, out: &mut Vec<&'a Element>) {
    if named_w(el, "style") {
        if let Some(t) = get_w(Some(el), "type") {
            if t == "character" || t == "paragraph" {
                out.push(el);
            }
        }
    }
    for child in el.element_children() {
        collect_character_styles(child, out);
    }
}

fn character_style_warnings(styles: &Map<String, Value>) -> Vec<String> {
    let mut warnings = Vec::new();
    for style in styles.values() {
        let id = style.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let mut seen = std::collections::HashSet::from([id.to_owned()]);
        let mut parent = style.get("basedOn").and_then(|v| v.as_str());
        while let Some(p) = parent {
            if seen.contains(p) {
                warnings.push(format!(
                    "Character style inheritance cycle detected at \"{p}\"; cyclic inheritance is ignored."
                ));
                break;
            }
            seen.insert(p.to_owned());
            parent = styles
                .get(p)
                .and_then(|s| s.get("basedOn"))
                .and_then(|v| v.as_str());
        }
    }
    dedupe(warnings)
}

fn dedupe(mut warnings: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    warnings.retain(|w| seen.insert(w.clone()));
    warnings
}

/// Whether the paragraph style catalog defines `id` (`style-apply` refuses anything else).
pub fn paragraph_style_defined(catalog: Option<&Value>, id: &str) -> bool {
    catalog
        .and_then(|c| c.get("styles"))
        .and_then(|s| s.get(id))
        .is_some()
}

/// Quick-style metadata per paragraph style (#928). Kept apart from `parse_paragraph_style_catalog`,
/// whose shape is compared against upstream; only the Styles gallery reads this.
pub fn parse_quick_style_catalog(xml: &str) -> Result<Value, String> {
    let document = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let mut styles = Map::new();
    for element in paragraph_style_elements(&document) {
        let Some(id) = get_w(Some(element), "styleId") else {
            continue;
        };
        let mut style = Map::new();
        insert_str(
            &mut style,
            "name",
            get_w(first_w(Some(element), "name"), "val"),
        );
        insert_str(
            &mut style,
            "basedOn",
            get_w(first_w(Some(element), "basedOn"), "val"),
        );
        insert_bool(
            &mut style,
            "isDefault",
            parse_on_off(get_w(Some(element), "default").as_deref()),
        );
        insert_bool(
            &mut style,
            "quickStyle",
            on_off_element(first_w(Some(element), "qFormat")),
        );
        insert_bool(
            &mut style,
            "hidden",
            on_off_element(first_w(Some(element), "hidden")),
        );
        insert_bool(
            &mut style,
            "semiHidden",
            on_off_element(first_w(Some(element), "semiHidden")),
        );
        insert_bool(
            &mut style,
            "unhideWhenUsed",
            on_off_element(first_w(Some(element), "unhideWhenUsed")),
        );
        insert_i64(
            &mut style,
            "uiPriority",
            parse_integer(get_w(first_w(Some(element), "uiPriority"), "val").as_deref()),
        );
        if let Some(r_pr) = first_w(Some(element), "rPr") {
            style.insert("runFormatting".into(), parse_run_properties(Some(r_pr)));
        }
        styles.insert(id, Value::Object(style));
    }
    Ok(json!({ "styles": styles }))
}

/// The quick-style catalog of a package: its `word/styles.xml`, or the built-in styles when the
/// package has no styles part (the same fallback as the paragraph catalog).
pub fn quick_style_catalog_from_package(bytes: &[u8]) -> Result<Value, String> {
    let mut pkg = nitro_xml_opc::opc::Package::open(bytes).map_err(|e| e.to_string())?;
    let xml = match pkg
        .take_text("word/styles.xml")
        .map_err(|e| e.to_string())?
    {
        Some(xml) => xml,
        None => crate::default_styles::default_styles_xml(),
    };
    parse_quick_style_catalog(&xml)
}

/// Paragraph style ids used by paragraphs in `blocks`, including table cells and nested tables.
pub fn used_paragraph_style_ids(blocks: &[Value]) -> std::collections::HashSet<String> {
    let mut used = std::collections::HashSet::new();
    collect_used_styles(blocks, &mut used);
    used
}

fn collect_used_styles(blocks: &[Value], used: &mut std::collections::HashSet<String>) {
    for block in blocks {
        match block.get("type").and_then(|v| v.as_str()) {
            Some("paragraph") => {
                if let Some(id) = block.get("style").and_then(|v| v.as_str()) {
                    used.insert(id.to_owned());
                }
            }
            Some("table") => {
                for row in block
                    .get("rows")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                {
                    for cell in row.as_array().into_iter().flatten() {
                        for key in ["paragraphs", "nestedTables"] {
                            if let Some(inner) = cell.get(key).and_then(|v| v.as_array()) {
                                collect_used_styles(inner, used);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// Word's Styles gallery (#928): paragraph styles marked `w:qFormat` and not hidden. The default
/// paragraph style (Normal) comes first; the rest are ordered by `w:uiPriority` (absent sorts last,
/// as Word does), then name. Names are Word's UI names (see `word_ui_style_name`). A `w:semiHidden` style shows only
/// when it carries `w:unhideWhenUsed` and is used, or is `Heading N+1` while `Heading N` is used
/// (Word reveals the next heading level). `used` holds the ids of paragraphs in the document.
/// Preview fields come from the first style in the `basedOn` chain that sets them.
pub fn quick_paragraph_styles(
    catalog: &Value,
    used: &std::collections::HashSet<String>,
) -> Vec<Value> {
    let Some(styles) = catalog.get("styles").and_then(|s| s.as_object()) else {
        return Vec::new();
    };
    let mut rows: Vec<(u8, i64, String, String, Value)> = Vec::new();
    for (id, style) in styles {
        let flag = |key: &str| style.get(key).and_then(|v| v.as_bool()) == Some(true);
        if !flag("quickStyle") || flag("hidden") {
            continue;
        }
        if flag("semiHidden") {
            let revealed = used.contains(id) || next_heading_revealed(id, used);
            if !flag("unhideWhenUsed") || !revealed {
                continue;
            }
        }
        let name = word_ui_style_name(style.get("name").and_then(|v| v.as_str()).unwrap_or(id));
        let priority = style
            .get("uiPriority")
            .and_then(|v| v.as_i64())
            .unwrap_or(99);
        // Word lists the default paragraph style (Normal) first, whatever its uiPriority.
        let default_rank = if flag("isDefault") || id == "Normal" {
            0
        } else {
            1
        };
        let mut row = Map::new();
        row.insert("id".into(), json!(id));
        row.insert("name".into(), json!(name));
        if let Some(family) = inherited_run_value(id, styles, "fontFamily") {
            row.insert("previewFontFamily".into(), family.clone());
        }
        if let Some(size) = inherited_run_value(id, styles, "fontSize") {
            row.insert("previewSizePt".into(), size.clone());
        }
        if inherited_run_value(id, styles, "bold").and_then(|v| v.as_bool()) == Some(true) {
            row.insert("bold".into(), json!(true));
        }
        rows.push((
            default_rank,
            priority,
            name.to_lowercase(),
            id.clone(),
            Value::Object(row),
        ));
    }
    rows.small_sort_by(|a, b| (a.0, a.1, &a.2, &a.3).cmp(&(b.0, b.1, &b.2, &b.3)));
    rows.into_iter().map(|r| r.4).collect()
}

/// Built-in names that take a level suffix (`heading 1`, `toc 2`): the suffix is kept.
const LEVELLED_UI_NAMES: &[(&str, &str)] = &[
    ("heading", "Heading"),
    ("toc", "TOC"),
    ("index", "Index"),
    ("list", "List"),
    ("list bullet", "List Bullet"),
    ("list number", "List Number"),
    ("list continue", "List Continue"),
    ("body text", "Body Text"),
];

/// Built-in style names without a level suffix. styles.xml stores them in lowercase; Word shows these.
const WORD_UI_NAMES: &[(&str, &str)] = &[
    ("normal", "Normal"),
    ("caption", "Caption"),
    ("header", "Header"),
    ("footer", "Footer"),
    ("macro", "Macro Text"),
    ("footnote text", "Footnote Text"),
    ("endnote text", "Endnote Text"),
    ("toc heading", "TOC Heading"),
    ("list", "List"),
    ("body text", "Body Text"),
    ("block text", "Block Text"),
    ("plain text", "Plain Text"),
    ("message header", "Message Header"),
    ("note heading", "Note Heading"),
    ("salutation", "Salutation"),
    ("closing", "Closing"),
    ("signature", "Signature"),
    ("date", "Date"),
    ("envelope address", "Envelope Address"),
    ("envelope return", "Envelope Return"),
    ("index heading", "Index Heading"),
    ("table of figures", "Table of Figures"),
];

/// Word's UI name for a style. Built-in names stored in lowercase in styles.xml (`heading 1`,
/// `caption`) show in Word's capitalisation; any other name passes through unchanged.
pub fn word_ui_style_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    if let Some((base, level)) = lower.rsplit_once(' ') {
        if !level.is_empty() && level.chars().all(|c| c.is_ascii_digit()) {
            if let Some((_, shown)) = LEVELLED_UI_NAMES.iter().find(|(k, _)| *k == base) {
                return format!("{shown} {level}");
            }
        }
    }
    match WORD_UI_NAMES.iter().find(|(k, _)| *k == lower) {
        Some((_, shown)) => (*shown).to_owned(),
        None => name.to_owned(),
    }
}

/// `Heading N+1` is revealed while `Heading N` is used (N >= 1).
fn next_heading_revealed(id: &str, used: &std::collections::HashSet<String>) -> bool {
    let Some(level) = id
        .strip_prefix("Heading")
        .and_then(|n| n.parse::<u32>().ok())
    else {
        return false;
    };
    level >= 2 && used.contains(&format!("Heading{}", level - 1))
}

fn inherited_run_value<'a>(
    id: &str,
    styles: &'a Map<String, Value>,
    key: &str,
) -> Option<&'a Value> {
    let mut seen = std::collections::HashSet::new();
    let mut current = Some(id.to_owned());
    while let Some(cur) = current.take() {
        if !seen.insert(cur.clone()) {
            break;
        }
        let Some(style) = styles.get(&cur) else {
            break;
        };
        if let Some(v) = style.get("runFormatting").and_then(|r| r.get(key)) {
            return Some(v);
        }
        current = style
            .get("basedOn")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
    }
    None
}

pub struct ParagraphProps {
    pub id: String,
    pub style: Option<String>,
    pub numbering: Option<(i64, i64)>,
    pub direct: Value,
}

pub fn resolve_paragraph_formatting(paragraph: &ParagraphProps, catalog: &Value) -> Value {
    let doc_defaults = catalog.get("docDefaults").cloned().unwrap_or(json!({}));
    let mut result = object_to_map(doc_defaults);
    let styles = catalog.get("styles").and_then(|s| s.as_object());
    let explicit_style = paragraph.style.as_deref();
    let default_style = styles.and_then(|m| {
        m.values()
            .find(|s| s.get("isDefault") == Some(&json!(true)))
            .and_then(|s| s.get("id"))
            .and_then(|v| v.as_str())
    });
    apply_style(explicit_style.or(default_style), styles, &mut result);
    let direct = object_to_map(paragraph.direct.clone());
    for key in direct.keys() {
        if key == "style" || key == "numbering" {
            continue;
        }
        if let Some(v) = direct.get(key) {
            result.insert(key.clone(), v.clone());
        }
    }
    if paragraph.direct.get("align").is_some() && paragraph.direct.get("justification").is_none() {
        result.remove("justification");
    }
    let just = result.get("justification").and_then(|v| v.as_str());
    let dir_rtl = result.get("direction").and_then(|v| v.as_str()) == Some("rtl");
    if matches!(just, Some("start") | Some("end")) {
        let p_align = paragraph.direct.get("align");
        let p_just = paragraph
            .direct
            .get("justification")
            .and_then(|v| v.as_str());
        let p_dir_rtl = paragraph.direct.get("direction").and_then(|v| v.as_str()) == Some("rtl");
        let implied = p_just.and_then(|j| align_from_justification(j, p_dir_rtl));
        let needs = p_align.is_none()
            || (p_just.is_some() && p_align.cloned() == implied.map(|a| json!(a)));
        if needs {
            if let Some(a) = align_from_justification(just.unwrap(), dir_rtl) {
                result.insert("align".into(), json!(a));
            } else {
                result.remove("align");
            }
        }
    }
    Value::Object(result)
}

/// What the paragraph's style (the default one without a name) and its ancestors say, without the document defaults.
pub fn own_style_formatting(style: Option<&str>, catalog: Option<&Value>) -> Map<String, Value> {
    let styles = catalog
        .and_then(|c| c.get("styles"))
        .and_then(|s| s.as_object());
    let default = styles.and_then(|m| {
        m.values()
            .find(|s| s.get("isDefault") == Some(&json!(true)))
            .and_then(|s| s.get("id"))
            .and_then(|v| v.as_str())
    });
    let mut out = Map::new();
    apply_style(style.or(default), styles, &mut out);
    out
}

fn apply_style(
    style_id: Option<&str>,
    styles: Option<&Map<String, Value>>,
    out: &mut Map<String, Value>,
) {
    let Some(styles) = styles else {
        return;
    };
    let mut chain = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut current = style_id;
    while let Some(id) = current {
        if visited.contains(id) {
            break;
        }
        visited.insert(id);
        let Some(style) = styles.get(id) else {
            break;
        };
        chain.push(style);
        current = style.get("basedOn").and_then(|v| v.as_str());
    }
    for style in chain.iter().rev() {
        if let Some(fmt) = style.get("formatting") {
            merge_objects(out, object_to_map(fmt.clone()));
        }
    }
}

fn merge_objects(target: &mut Map<String, Value>, source: Map<String, Value>) {
    for (k, v) in source {
        target.insert(k, v);
    }
}

fn object_to_map(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The tab stops of a paragraph with those of its style: each adds to the ones of the style it is based on, and a stop
/// can clear one of theirs.
pub fn effective_tab_stops(style: Option<&str>, own: &[Value], catalog: &Value) -> Vec<Value> {
    let mut chain = Vec::new();
    if let Some(styles) = catalog.get("styles").and_then(Value::as_object) {
        let is_default = |s: &&Value| s.get("isDefault") == Some(&json!(true));
        let mut current = match style {
            Some(id) => styles.get(id),
            None => styles.values().find(is_default),
        };
        while let Some(at) = current {
            // A chain longer than the catalog goes round.
            if chain.len() > styles.len() {
                break;
            }
            chain.push(at);
            current = at
                .get("basedOn")
                .and_then(Value::as_str)
                .and_then(|id| styles.get(id));
        }
    }
    let of_styles = chain
        .iter()
        .rev()
        .filter_map(|s| s.get(STYLE_TABS)?.as_array())
        .flatten();
    let mut stops: Vec<Value> = Vec::new();
    for stop in of_styles.chain(own) {
        let place = |s: &Value| s.get("posTwips").and_then(Value::as_i64);
        stops.retain(|s| place(s) != place(stop));
        if stop.get("align").and_then(Value::as_str) != Some("clear") {
            stops.push(stop.clone());
        }
    }
    stops
}

pub fn resolve_style_numbering(style_id: Option<&str>, catalog: &Value) -> Option<(i64, i64)> {
    let styles = catalog.get("styles").and_then(|s| s.as_object())?;
    let mut chain = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut current = style_id;
    while let Some(id) = current {
        if visited.contains(id) {
            break;
        }
        visited.insert(id);
        let style = styles.get(id)?;
        chain.push(style);
        current = style.get("basedOn").and_then(|v| v.as_str());
    }
    for style in chain {
        if let Some(n) = style.get("numbering") {
            let num_id = n.get("numId").and_then(|v| v.as_i64())?;
            let level = n.get("level").and_then(|v| v.as_i64()).unwrap_or(0);
            return Some((num_id, level));
        }
    }
    None
}

pub fn default_style_catalogs() -> (Value, Value, Value) {
    let xml = crate::default_styles::default_styles_xml();
    let paragraph = parse_paragraph_style_catalog(&xml);
    let character = parse_run_style_catalog(&xml);
    let table = crate::table_styles::parse_table_style_catalog(&xml);
    (paragraph, character, table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_style_names_use_word_ui_casing() {
        // Catches: the Styles gallery listing styles.xml's lowercase built-in names (`heading 1`,
        // `caption`, `toc 2`) instead of Word's UI names, or renaming a custom style.
        assert_eq!(word_ui_style_name("heading 1"), "Heading 1");
        assert_eq!(word_ui_style_name("toc 2"), "TOC 2");
        assert_eq!(word_ui_style_name("caption"), "Caption");
        assert_eq!(word_ui_style_name("list bullet 2"), "List Bullet 2");
        assert_eq!(word_ui_style_name("macro"), "Macro Text");
        assert_eq!(word_ui_style_name("My Custom Style"), "My Custom Style");
    }
}
