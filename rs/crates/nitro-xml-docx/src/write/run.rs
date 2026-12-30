// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/write-run.ts; changes listed in PROVENANCE.md.

use nitro_xml_opc::small_sort::SmallSort;
use serde_json::Value;

use nitro_xml_opc::xml::{ns, Attr, Element, Node};

use super::element::{first_w_mut, make_w, remove_w_children, set_w_attr};
use super::picture::inline_drawing;
use super::xml_escape::encode_escapes;

pub fn run_property_changed(run: &Value, base: Option<&Value>, key: &str) -> bool {
    match base {
        None => run.get(key).is_some(),
        Some(b) => run.get(key) != b.get(key),
    }
}

pub fn create_run(run: &Value, base: Option<&Value>, old: Option<&Element>) -> Element {
    let mut node = old.cloned().unwrap_or_else(|| make_w("r"));
    set_run_properties(&mut node, run, base);
    node.children
        .retain(|n| matches!(n, Node::Element(e) if e.local == "rPr"));

    if let Some(image) = run.get("image") {
        if let Some(drawing) = inline_drawing(image) {
            node.children.push(Node::Element(drawing));
            return node;
        }
        if let Some(drawing) = preserved_drawing(old) {
            node.children.push(Node::Element(drawing));
            return node;
        }
    }

    if let Some(field) = created_part(run) {
        node.children.push(Node::Element(field));
        return node;
    }

    let text = run.get("text").and_then(|t| t.as_str()).unwrap_or("");
    if run.get("break").is_some() {
        let mut br = make_w("br");
        if let Some(ty) = run.get("break").and_then(|t| t.as_str()) {
            set_w_attr(&mut br, "type", ty);
        }
        node.children.push(Node::Element(br));
        return node;
    }

    for piece in split_text_pieces(text) {
        match piece {
            TextPiece::Newline => node.children.push(Node::Element(make_w("br"))),
            TextPiece::Tab => node.children.push(Node::Element(make_w("tab"))),
            TextPiece::Text(s) if !s.is_empty() => {
                let mut t = make_w("t");
                if s.starts_with(' ') || s.ends_with(' ') {
                    t.attrs.push(Attr {
                        ns: Some(ns::XML.into()),
                        local: "space".to_owned(),
                        value: "preserve".to_owned(),
                    });
                }
                t.children.push(Node::Text(encode_escapes(&s)));
                node.children.push(Node::Element(t));
            }
            TextPiece::Text(_) => {}
        }
    }
    if text.is_empty()
        && !node
            .children
            .iter()
            .any(|n| matches!(n, Node::Element(e) if e.local == "t"))
    {
        node.children.push(Node::Element(make_w("t")));
    }
    node
}

/// What a run made in this session (`created`) holds instead of text: a field character, a field's code or a note reference.
/// One that came with the file is copied back instead.
fn created_part(run: &Value) -> Option<Element> {
    if run.get("created").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    if let Some(kind) = run.get("fieldChar").and_then(Value::as_str) {
        let mut char = make_w("fldChar");
        set_w_attr(&mut char, "fldCharType", kind);
        return Some(char);
    }
    if let Some(code) = run.get("fieldCode").and_then(Value::as_str) {
        let mut instr = make_w("instrText");
        instr.attrs.push(Attr {
            ns: Some(ns::XML.into()),
            local: "space".to_owned(),
            value: "preserve".to_owned(),
        });
        instr.children.push(Node::Text(encode_escapes(code)));
        return Some(instr);
    }
    let note = run.get("noteReference")?;
    let mut reference = make_w(&format!("{}Reference", note.get("kind")?.as_str()?));
    set_w_attr(&mut reference, "id", note.get("id")?.as_str()?);
    Some(reference)
}

fn preserved_drawing(old: Option<&Element>) -> Option<Element> {
    let old = old?;
    old.children.iter().find_map(|child| match child {
        Node::Element(el)
            if el.ns.as_deref() == Some(ns::W) && (el.local == "drawing" || el.local == "pict") =>
        {
            Some(el.clone())
        }
        _ => None,
    })
}

enum TextPiece {
    Text(String),
    Newline,
    Tab,
}

fn split_text_pieces(text: &str) -> Vec<TextPiece> {
    let mut out = Vec::new();
    let mut buf = String::new();
    for ch in text.chars() {
        if ch == '\n' {
            if !buf.is_empty() {
                out.push(TextPiece::Text(buf.clone()));
                buf.clear();
            }
            out.push(TextPiece::Newline);
        } else if ch == '\t' {
            if !buf.is_empty() {
                out.push(TextPiece::Text(buf.clone()));
                buf.clear();
            }
            out.push(TextPiece::Tab);
        } else {
            buf.push(ch);
        }
    }
    if !buf.is_empty() {
        out.push(TextPiece::Text(buf));
    }
    out
}

/// Run properties the editor only ever takes away (Clear All Formatting), and the `w:rPr` child each one is.
const REMOVED_WITH: &[(&str, &str)] = &[
    ("style", "rStyle"),
    ("shadingFill", "shd"),
    ("shadingThemeFill", "shd"),
    ("kerningHalfPoints", "kern"),
    ("positionHalfPoints", "position"),
    ("fontSizeComplexScript", "szCs"),
    ("boldComplexScript", "bCs"),
    ("italicComplexScript", "iCs"),
    ("ligatures", "ligatures"),
];

/// `val` of `w:themeTint` / `w:themeShade`: the fraction as two hex digits.
fn theme_byte(fraction: Option<&Value>) -> Option<String> {
    let f = fraction.and_then(Value::as_f64)?;
    Some(format!("{:02X}", (f.clamp(0.0, 1.0) * 255.0).round() as u8))
}

fn set_run_properties(run_node: &mut Element, run: &Value, base: Option<&Value>) {
    let needs_props = [
        "bold",
        "italic",
        "underline",
        "underlineStyle",
        "fontSize",
        "color",
        "colorTheme",
        "strike",
        "doubleStrike",
        "highlight",
        "verticalAlign",
        "fontFamily",
        "fontFamilyEastAsia",
        "fontFamilyComplexScript",
        "fontTheme",
        "caps",
        "smallCaps",
        "vanish",
        "characterSpacingTwips",
        "textScalePercent",
    ]
    .iter()
    .any(|k| run_property_changed(run, base, k));
    let taken_away: Vec<&str> = REMOVED_WITH
        .iter()
        .filter(|(key, _)| run.get(*key).is_none() && base.is_some_and(|b| b.get(*key).is_some()))
        .map(|(_, local)| *local)
        .collect();
    let needs_props = needs_props || !taken_away.is_empty();
    if !needs_props {
        return;
    }
    if first_w_mut(run_node, "rPr").is_none() {
        run_node.children.insert(0, Node::Element(make_w("rPr")));
    }
    let props = first_w_mut(run_node, "rPr").expect("rPr");
    if !taken_away.is_empty() {
        props
            .children
            .retain(|n| !matches!(n, Node::Element(e) if taken_away.contains(&e.local.as_ref())));
    }

    if run_property_changed(run, base, "bold") {
        set_toggle(props, "b", run.get("bold").and_then(|v| v.as_bool()));
    }
    if run_property_changed(run, base, "italic") {
        set_toggle(props, "i", run.get("italic").and_then(|v| v.as_bool()));
    }
    if run_property_changed(run, base, "underline")
        || run_property_changed(run, base, "underlineStyle")
    {
        remove_w_children(props, "u");
        match run.get("underline").and_then(|v| v.as_bool()) {
            Some(false) => {
                let mut u = make_w("u");
                set_w_attr(&mut u, "val", "none");
                props.children.push(Node::Element(u));
            }
            Some(true) => {
                let mut u = make_w("u");
                let style = run
                    .get("underlineStyle")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("single");
                set_w_attr(&mut u, "val", style);
                props.children.push(Node::Element(u));
            }
            None => {}
        }
    }
    if run_property_changed(run, base, "fontSize") {
        remove_w_children(props, "sz");
        if let Some(size) = run.get("fontSize").and_then(|v| v.as_f64()) {
            let mut sz = make_w("sz");
            set_w_attr(&mut sz, "val", &format!("{}", (size * 2.0).round() as i64));
            props.children.push(Node::Element(sz));
        }
    }
    if run_property_changed(run, base, "characterSpacingTwips") {
        remove_w_children(props, "spacing");
        if let Some(twips) = run
            .get("characterSpacingTwips")
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|n| n.round() as i64)))
        {
            let mut spacing = make_w("spacing");
            set_w_attr(&mut spacing, "val", &twips.to_string());
            props.children.push(Node::Element(spacing));
        }
    }
    if run_property_changed(run, base, "color") || run_property_changed(run, base, "colorTheme") {
        remove_w_children(props, "color");
        let hex = run
            .get("color")
            .and_then(|v| v.as_str())
            .map(|color| color.trim_start_matches('#'))
            .filter(|hex| hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()));
        let theme = run
            .get("colorTheme")
            .filter(|t| t.get("token").and_then(Value::as_str).is_some());
        if hex.is_some() || theme.is_some() {
            let mut c = make_w("color");
            set_w_attr(&mut c, "val", hex.unwrap_or("auto"));
            if let Some(theme) = theme {
                let token = theme.get("token").and_then(Value::as_str).unwrap_or("");
                set_w_attr(&mut c, "themeColor", token);
                for (key, attr) in [("tint", "themeTint"), ("shade", "themeShade")] {
                    if let Some(byte) = theme_byte(theme.get(key)) {
                        set_w_attr(&mut c, attr, &byte);
                    }
                }
            }
            props.children.push(Node::Element(c));
        }
    }
    if run_property_changed(run, base, "strike") {
        set_toggle(props, "strike", run.get("strike").and_then(|v| v.as_bool()));
    }
    if run_property_changed(run, base, "doubleStrike") {
        set_toggle(
            props,
            "dstrike",
            run.get("doubleStrike").and_then(|v| v.as_bool()),
        );
    }
    if run_property_changed(run, base, "caps") {
        set_toggle(props, "caps", run.get("caps").and_then(|v| v.as_bool()));
    }
    if run_property_changed(run, base, "smallCaps") {
        set_toggle(
            props,
            "smallCaps",
            run.get("smallCaps").and_then(|v| v.as_bool()),
        );
    }
    if run_property_changed(run, base, "vanish") {
        set_toggle(props, "vanish", run.get("vanish").and_then(|v| v.as_bool()));
    }
    if run_property_changed(run, base, "textScalePercent") {
        remove_w_children(props, "w");
        if let Some(percent) = run
            .get("textScalePercent")
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|n| n.round() as i64)))
        {
            let mut scale = make_w("w");
            set_w_attr(&mut scale, "val", &percent.to_string());
            props.children.push(Node::Element(scale));
        }
    }
    if run_property_changed(run, base, "highlight") {
        remove_w_children(props, "highlight");
        if let Some(color) = run.get("highlight").and_then(|v| v.as_str()) {
            if !color.is_empty() && color != "none" {
                let mut highlight = make_w("highlight");
                set_w_attr(&mut highlight, "val", color);
                props.children.push(Node::Element(highlight));
            }
        }
    }
    if run_property_changed(run, base, "verticalAlign") {
        remove_w_children(props, "vertAlign");
        if let Some(align) = run.get("verticalAlign").and_then(|v| v.as_str()) {
            if matches!(align, "superscript" | "subscript" | "baseline") {
                let mut vert = make_w("vertAlign");
                set_w_attr(&mut vert, "val", align);
                props.children.push(Node::Element(vert));
            }
        }
    }
    if run_property_changed(run, base, "fontFamily")
        || run_property_changed(run, base, "fontFamilyEastAsia")
        || run_property_changed(run, base, "fontFamilyComplexScript")
        || run_property_changed(run, base, "fontTheme")
    {
        remove_w_children(props, "rFonts");
        let mut fonts = make_w("rFonts");
        if let Some(name) = non_empty_str(run, "fontFamily") {
            set_w_attr(&mut fonts, "ascii", name);
            set_w_attr(&mut fonts, "hAnsi", name);
        }
        if let Some(name) = non_empty_str(run, "fontFamilyEastAsia") {
            set_w_attr(&mut fonts, "eastAsia", name);
        }
        if let Some(name) = non_empty_str(run, "fontFamilyComplexScript") {
            set_w_attr(&mut fonts, "cs", name);
        }
        if !fonts.attrs.is_empty() {
            props.children.push(Node::Element(fonts));
        }
    }
    order_rpr_children(props);
    if props.children.is_empty() {
        run_node
            .children
            .retain(|n| !matches!(n, Node::Element(e) if e.local == "rPr"));
    }
}

fn order_rpr_children(props: &mut Element) {
    const ORDER: &[&str] = &[
        "rStyle",
        "rFonts",
        "b",
        "bCs",
        "i",
        "iCs",
        "caps",
        "smallCaps",
        "strike",
        "dstrike",
        "vanish",
        "color",
        "spacing",
        "w",
        "sz",
        "szCs",
        "highlight",
        "u",
        "vertAlign",
        "rtl",
        "lang",
    ];
    props.children.small_sort_by_key(|child| match child {
        Node::Element(e) => ORDER
            .iter()
            .position(|name| *name == e.local)
            .unwrap_or(ORDER.len()),
        Node::Text(_) => ORDER.len() + 1,
    });
}

fn non_empty_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
}

fn set_toggle(props: &mut Element, local: &str, value: Option<bool>) {
    remove_w_children(props, local);
    if value.is_none() {
        return;
    }
    let mut el = make_w(local);
    if value == Some(false) {
        set_w_attr(&mut el, "val", "0");
    }
    props.children.push(Node::Element(el));
}

/// Wrap a freshly tracked run in `w:ins` / `w:del` (author, date and id from the model run's
/// `revision`). Deleted text moves to `w:delText`, as Word writes it. Runs without a tracked
/// `insert` / `delete` revision are returned as they are.
pub fn wrap_tracked_run(run: &Value, node: Element) -> Element {
    let Some(rev) = run.get("revision") else {
        return node;
    };
    let kind = rev.get("kind").and_then(|k| k.as_str()).unwrap_or("");
    let wrapper = match kind {
        "insert" => "ins",
        "delete" => "del",
        "moveFrom" => "moveFrom",
        "moveTo" => "moveTo",
        _ => return node,
    };
    let mut node = node;
    if wrapper == "del" || wrapper == "moveFrom" {
        for child in &mut node.children {
            if let Node::Element(e) = child {
                if e.local == "t" && e.ns.as_deref() == Some(ns::W) {
                    e.local = "delText".into();
                }
            }
        }
    }
    let mut w = make_w(wrapper);
    for (attr, key) in [("id", "id"), ("author", "author"), ("date", "date")] {
        if let Some(v) = rev.get(key).and_then(|v| v.as_str()) {
            set_w_attr(&mut w, attr, v);
        }
    }
    w.children.push(Node::Element(node));
    w
}

#[cfg(test)]
mod tests {
    use super::create_run;
    use nitro_xml_opc::xml::Node;
    use serde_json::json;

    fn underline_val(el: &nitro_xml_opc::xml::Element) -> Option<&str> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "rPr" => Some(e),
            _ => None,
        })?;
        let u = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "u" => Some(e),
            _ => None,
        })?;
        u.attrs
            .iter()
            .find(|a| a.local == "val")
            .map(|a| a.value.as_str())
    }

    #[test]
    fn catches_double_underline_on_a_single_underlined_run_writing_val_single() {
        // Catches: a run that stays underlined but gains underlineStyle "double" still saving w:u val="single".
        let base = json!({"text": "Hi", "underline": true});
        let run = json!({"text": "Hi", "underline": true, "underlineStyle": "double"});
        let el = create_run(&run, Some(&base), None);
        assert_eq!(underline_val(&el), Some("double"));
    }

    /// `None` when `w:caps` is absent. `Some(None)` is a val-less (on) element.
    fn caps_val(el: &nitro_xml_opc::xml::Element) -> Option<Option<&str>> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "rPr" => Some(e),
            _ => None,
        })?;
        let caps = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "caps" => Some(e),
            _ => None,
        })?;
        Some(
            caps.attrs
                .iter()
                .find(|a| a.local == "val")
                .map(|a| a.value.as_str()),
        )
    }

    fn spacing_val(el: &nitro_xml_opc::xml::Element) -> Option<&str> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "rPr" => Some(e),
            _ => None,
        })?;
        let spacing = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "spacing" => Some(e),
            _ => None,
        })?;
        spacing
            .attrs
            .iter()
            .find(|a| a.local == "val")
            .map(|a| a.value.as_str())
    }

    #[test]
    fn catches_all_caps_omitting_w_caps_or_writing_val_on() {
        // Catches: a caps-true run saving without w:caps, or caps false omitting w:val="0".
        let base = json!({"text": "Hi"});
        let on = create_run(&json!({"text": "Hi", "caps": true}), Some(&base), None);
        assert_eq!(caps_val(&on), Some(None));
        let off = create_run(&json!({"text": "Hi", "caps": false}), Some(&base), None);
        assert_eq!(caps_val(&off), Some(Some("0")));
    }

    /// `None` when the toggle element is absent. `Some(None)` is a val-less (on) element.
    fn toggle_val<'a>(el: &'a nitro_xml_opc::xml::Element, local: &str) -> Option<Option<&'a str>> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "rPr" => Some(e),
            _ => None,
        })?;
        let node = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == local => Some(e),
            _ => None,
        })?;
        Some(
            node.attrs
                .iter()
                .find(|a| a.local == "val")
                .map(|a| a.value.as_str()),
        )
    }

    #[test]
    fn catches_small_caps_omitting_w_small_caps_or_writing_val_on() {
        // Catches: a smallCaps-true run saving without w:smallCaps, or smallCaps false omitting w:val="0".
        let base = json!({"text": "Hi"});
        let on = create_run(&json!({"text": "Hi", "smallCaps": true}), Some(&base), None);
        assert_eq!(toggle_val(&on, "smallCaps"), Some(None));
        let off = create_run(
            &json!({"text": "Hi", "smallCaps": false}),
            Some(&base),
            None,
        );
        assert_eq!(toggle_val(&off, "smallCaps"), Some(Some("0")));
    }

    #[test]
    fn catches_double_strike_omitting_w_dstrike_or_writing_val_on() {
        // Catches: a doubleStrike-true run saving without w:dstrike, or doubleStrike false omitting w:val="0".
        let base = json!({"text": "Hi"});
        let on = create_run(
            &json!({"text": "Hi", "doubleStrike": true}),
            Some(&base),
            None,
        );
        assert_eq!(toggle_val(&on, "dstrike"), Some(None));
        let off = create_run(
            &json!({"text": "Hi", "doubleStrike": false}),
            Some(&base),
            None,
        );
        assert_eq!(toggle_val(&off, "dstrike"), Some(Some("0")));
    }

    /// `None` when `w:vanish` is absent. `Some(None)` is a val-less (on) element.
    fn vanish_val(el: &nitro_xml_opc::xml::Element) -> Option<Option<&str>> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "rPr" => Some(e),
            _ => None,
        })?;
        let vanish = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "vanish" => Some(e),
            _ => None,
        })?;
        Some(
            vanish
                .attrs
                .iter()
                .find(|a| a.local == "val")
                .map(|a| a.value.as_str()),
        )
    }

    #[test]
    fn catches_hidden_omitting_w_vanish_or_writing_val_on() {
        // Catches: a vanish-true run saving without w:vanish, or vanish false omitting w:val="0".
        let base = json!({"text": "Hi"});
        let on = create_run(&json!({"text": "Hi", "vanish": true}), Some(&base), None);
        assert_eq!(vanish_val(&on), Some(None));
        let off = create_run(&json!({"text": "Hi", "vanish": false}), Some(&base), None);
        assert_eq!(vanish_val(&off), Some(Some("0")));
    }

    #[test]
    fn catches_expand_spacing_omitting_w_spacing() {
        // Catches: a run expanded by 1 pt saving without w:spacing, or a cleared spacing leaving the old value.
        let base = json!({"text": "Hi"});
        let expanded = json!({"text": "Hi", "characterSpacingTwips": 20});
        let on = create_run(&expanded, Some(&base), None);
        assert_eq!(spacing_val(&on), Some("20"));
        let cleared = create_run(&json!({"text": "Hi"}), Some(&expanded), None);
        assert_eq!(spacing_val(&cleared), None);
        let zero = create_run(
            &json!({"text": "Hi", "characterSpacingTwips": 0}),
            Some(&base),
            None,
        );
        assert_eq!(spacing_val(&zero), Some("0"));
    }

    fn scale_val(el: &nitro_xml_opc::xml::Element) -> Option<&str> {
        let props = el.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "rPr" => Some(e),
            _ => None,
        })?;
        let scale = props.children.iter().find_map(|child| match child {
            Node::Element(e) if e.local == "w" => Some(e),
            _ => None,
        })?;
        scale
            .attrs
            .iter()
            .find(|a| a.local == "val")
            .map(|a| a.value.as_str())
    }

    #[test]
    fn catches_scale_up_omitting_w_w() {
        // Catches: a run scaled to 110 percent saving without w:w, or a cleared scale leaving the old value.
        let base = json!({"text": "Hi"});
        let wider = json!({"text": "Hi", "textScalePercent": 110});
        let on = create_run(&wider, Some(&base), None);
        assert_eq!(scale_val(&on), Some("110"));
        let cleared = create_run(&json!({"text": "Hi"}), Some(&wider), None);
        assert_eq!(scale_val(&cleared), None);
        let normal = create_run(
            &json!({"text": "Hi", "textScalePercent": 100}),
            Some(&base),
            None,
        );
        assert_eq!(scale_val(&normal), Some("100"));
    }
}
