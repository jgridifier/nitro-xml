// SPDX-License-Identifier: MIT
//! Save writes the cache (`c:numCache` / `c:strCache`) of each chart series, and of each chart or axis
//! title given as a `c:strRef`, from the cells its `c:f` names, the same values the viewer draws (`render::chart_refs`), as Excel does on every save. The chart part is
//! patched in place: only the cache element of a series whose cached values differ from its cells is
//! replaced (or added after `c:f`); every other byte, element and attribute is carried over. A reference
//! that cannot be resolved, and a series whose cache already holds the cells' values, are left as they are.

use crate::edit::chart_refs::{tag_at, xml_unescape};
use crate::model::{ActiveWorksheet, WorkbookSlice};
use crate::render::chart_refs::{Resolver, Slot};
use crate::view::sheets_ref::AllSheetsRef;
use nitro_xml_opc::chart::ChartDataCache;

use super::xml_out::escape_text;

/// A `numRef` / `strRef` that holds a series' data: byte span of the element, its tag prefix (`c:` or
/// empty), and the slot its parent gives it.
struct RefEl {
    start: usize,
    end: usize,
    prefix: String,
    num_ref: bool,
    slot: Slot,
}

/// The chart part `xml` with the cache of every series rewritten to the cells' current values; `None`
/// when nothing needs to change. `scope` is the chart's sheet (names without a sheet resolve against it).
pub(super) fn refresh(
    xml: &str,
    workbook: &WorkbookSlice,
    sheets: &[ActiveWorksheet],
    scope: Option<u32>,
) -> Option<String> {
    if crate::render::is_pivot_chart(xml) {
        return None;
    }
    let resolver = Resolver {
        workbook,
        sheets: AllSheetsRef::Dense(sheets),
        scope,
    };
    let mut out = xml.to_owned();
    let mut changed = false;
    // Last first, so the spans of the earlier ones stay valid.
    for el in series_refs(xml).into_iter().rev() {
        if let Some(next) = refresh_ref(&xml[el.start..el.end], &el, &resolver) {
            out.replace_range(el.start..el.end, &next);
            changed = true;
        }
    }
    changed.then_some(out)
}

/// Every `numRef` / `strRef` that is the series name, categories or values of a `c:ser`, or the text of a
/// chart or axis `c:title`.
fn series_refs(xml: &str) -> Vec<RefEl> {
    struct Open {
        local: String,
        start: usize,
        prefix: String,
    }
    let mut stack: Vec<Open> = Vec::new();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(i) = xml[at..].find('<') {
        let open = at + i;
        let Some((local, closing, gt)) = tag_at(xml, open) else {
            at = open + 1;
            continue;
        };
        let self_closing = xml[open..gt].ends_with('/');
        if closing {
            if let Some(top) = stack.pop() {
                if matches!(top.local.as_str(), "numRef" | "strRef") {
                    if let Some(slot) = stack.last().and_then(|p| slot_of(&p.local)) {
                        // A series' data, or a chart or axis title's `c:tx/c:strRef`.
                        let title = slot == Slot::Name
                            && stack.len() >= 2
                            && stack[stack.len() - 2].local == "title";
                        if title || stack.iter().any(|s| s.local == "ser") {
                            found.push(RefEl {
                                start: top.start,
                                end: gt + 1,
                                prefix: top.prefix,
                                num_ref: top.local == "numRef",
                                slot,
                            });
                        }
                    }
                }
            }
        } else if !self_closing {
            let name_len = xml[open + 1..]
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .expect("tag_at found this tag's name");
            let name = &xml[open + 1..open + 1 + name_len];
            stack.push(Open {
                local: local.to_owned(),
                start: open,
                prefix: name[..name.len() - local.len()].to_owned(),
            });
        }
        at = gt + 1;
    }
    found
}

fn slot_of(parent: &str) -> Option<Slot> {
    match parent {
        "tx" => Some(Slot::Name),
        "cat" => Some(Slot::Categories),
        "val" | "xVal" | "yVal" | "bubbleSize" => Some(Slot::Values),
        _ => None,
    }
}

/// The child elements of the ref element `el_xml` that matter: the `f` text span and the cache span.
struct Children {
    formula: (usize, usize),
    /// End of the `</c:f>` tag.
    after_f: usize,
    cache: Option<(usize, usize)>,
}

fn children(el_xml: &str) -> Option<Children> {
    let first_gt = tag_at(el_xml, 0)?.2;
    let mut depth = 0usize;
    let mut at = first_gt + 1;
    let mut formula = None;
    let mut after_f = 0;
    let mut cache = None;
    let mut cache_start = 0;
    while let Some(i) = el_xml[at..].find('<') {
        let open = at + i;
        let (local, closing, gt) = tag_at(el_xml, open)?;
        let self_closing = el_xml[open..gt].ends_with('/');
        if closing {
            if depth == 0 {
                break;
            }
            depth -= 1;
            if depth == 0 && matches!(local, "numCache" | "strCache") {
                cache = Some((cache_start, gt + 1));
            }
            if depth == 0 && local == "f" {
                after_f = gt + 1;
            }
        } else {
            if depth == 0 {
                match local {
                    "f" if !self_closing => {
                        let end = el_xml[gt + 1..].find('<')? + gt + 1;
                        formula = Some((gt + 1, end));
                    }
                    "numCache" | "strCache" => {
                        cache_start = open;
                        if self_closing {
                            cache = Some((open, gt + 1));
                        }
                    }
                    _ => {}
                }
            }
            if !self_closing {
                depth += 1;
            }
        }
        at = gt + 1;
    }
    Some(Children {
        formula: formula?,
        after_f: if after_f == 0 { return None } else { after_f },
        cache,
    })
}

/// The ref element's new text, or `None` to leave it.
fn refresh_ref(el_xml: &str, el: &RefEl, resolver: &Resolver<'_>) -> Option<String> {
    let kids = children(el_xml)?;
    let formula = xml_unescape(&el_xml[kids.formula.0..kids.formula.1])?;
    // A reference that cannot be read keeps what it has.
    let cache = resolver.resolve(&formula, el.slot, el.num_ref).ok()?;
    let numbers = cache.cache_type == "number";
    // A name is text and a value is a number; neither fits the other kind of reference.
    match el.slot {
        Slot::Name if el.num_ref => return None,
        Slot::Values if !el.num_ref => return None,
        _ => {}
    }
    if let Some((cs, ce)) = kids.cache {
        if existing_matches(&el_xml[cs..ce], &cache, numbers, el.num_ref) {
            return None;
        }
    }
    let new_cache = cache_xml(&cache, numbers, &el.prefix);
    let (head, tail) = match kids.cache {
        Some((cs, ce)) => {
            // Keep an extension list the cache carried.
            let old = &el_xml[cs..ce];
            let keep = old
                .find("extLst")
                .and_then(|p| old[..p].rfind('<'))
                .and_then(|from| old.rfind("</").map(|to| (from, to)))
                .filter(|(from, to)| from < to)
                .map(|(from, to)| old[from..to].to_owned())
                .unwrap_or_default();
            (&el_xml[..cs], (keep, &el_xml[ce..]))
        }
        None => (
            &el_xml[..kids.after_f],
            (String::new(), &el_xml[kids.after_f..]),
        ),
    };
    let mut cache_el = new_cache;
    if !tail.0.is_empty() {
        let close = cache_el.rfind("</").unwrap_or(cache_el.len());
        cache_el.insert_str(close, &tail.0);
    }
    let mut next = format!("{head}{cache_el}{}", tail.1);
    if numbers != el.num_ref {
        // Categories that are text under a `numRef`: Excel saves them as a `strRef`.
        let (from, to) = if el.num_ref {
            ("numRef", "strRef")
        } else {
            ("strRef", "numRef")
        };
        let open = format!("<{}{from}", el.prefix);
        let close = format!("</{}{from}>", el.prefix);
        next = format!("<{}{to}{}", el.prefix, &next[open.len()..]);
        let tail_at = next.len() - close.len();
        next = format!("{}</{}{to}>", &next[..tail_at], el.prefix);
    }
    Some(next)
}

fn cache_xml(cache: &ChartDataCache, numbers: bool, p: &str) -> String {
    let tag = if numbers { "numCache" } else { "strCache" };
    let mut out = format!("<{p}{tag}>");
    if numbers {
        let code = cache.format_code.as_deref().unwrap_or("General");
        out.push_str(&format!(
            "<{p}formatCode>{}</{p}formatCode>",
            escape_text(code)
        ));
    }
    out.push_str(&format!(
        "<{p}ptCount val=\"{}\"/>",
        cache.point_count.unwrap_or(0)
    ));
    for pt in &cache.points {
        out.push_str(&format!(
            "<{p}pt idx=\"{}\"><{p}v>{}</{p}v></{p}pt>",
            pt.index.unwrap_or(0),
            escape_text(&pt.value)
        ));
    }
    out.push_str(&format!("</{p}{tag}>"));
    out
}

/// Whether the cache element `old` already holds the values of `cache` (same kind, point count, indices and
/// values; numbers to 15 significant digits). The format code is not compared: a cache that agrees on every
/// value is left byte for byte.
fn existing_matches(old: &str, cache: &ChartDataCache, numbers: bool, num_ref: bool) -> bool {
    if numbers != num_ref {
        return false;
    }
    let mut count = None;
    let mut points: Vec<(i64, String)> = Vec::new();
    let mut at = 0;
    let mut idx: Option<i64> = None;
    while let Some(i) = old[at..].find('<') {
        let open = at + i;
        let Some((local, closing, gt)) = tag_at(old, open) else {
            at = open + 1;
            continue;
        };
        if !closing {
            let attrs = &old[open..gt];
            match local {
                "ptCount" => count = attr_i64(attrs, "val"),
                "pt" => idx = attr_i64(attrs, "idx"),
                "v" if !attrs.ends_with('/') => {
                    let end = old[gt + 1..].find('<').map(|e| e + gt + 1);
                    let (Some(end), Some(idx)) = (end, idx.take()) else {
                        return false;
                    };
                    let Some(text) = xml_unescape(&old[gt + 1..end]) else {
                        return false;
                    };
                    points.push((idx, text));
                }
                _ => {}
            }
        }
        at = gt + 1;
    }
    if count != cache.point_count || points.len() != cache.points.len() {
        return false;
    }
    points.iter().zip(&cache.points).all(|((i, v), want)| {
        Some(*i) == want.index
            && if numbers {
                match (v.trim().parse::<f64>(), want.value.parse::<f64>()) {
                    (Ok(a), Ok(b)) => format!("{a:.14e}") == format!("{b:.14e}"),
                    _ => false,
                }
            } else {
                *v == want.value
            }
    })
}

fn attr_i64(tag: &str, name: &str) -> Option<i64> {
    let at = tag.find(&format!("{name}=\""))? + name.len() + 2;
    let rest = &tag[at..];
    rest[..rest.find('"')?].parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{load_workbook, parse_all_worksheets};
    use nitro_xml_opc::opc::Package;

    #[test]
    fn a_reference_that_cannot_be_read_keeps_its_cache_and_a_matching_cache_is_left() {
        // Catches: a series whose sheet is gone (or in another workbook) losing its cache on save, and a
        // cache that already matches the cells being rewritten.
        let bytes = std::fs::read(format!(
            "{}/../../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("fixture");
        let wb = load_workbook(&bytes).expect("load");
        let sheets: Vec<ActiveWorksheet> = parse_all_worksheets(&bytes, &wb)
            .expect("sheets")
            .into_iter()
            .map(|s| s.expect("every sheet loads"))
            .collect();
        let mut pkg = Package::open(&bytes).expect("open");
        let xml = String::from_utf8(
            pkg.read("xl/charts/chart1.xml")
                .expect("read")
                .expect("part"),
        )
        .expect("utf8");
        assert_eq!(refresh(&xml, &wb, &sheets, Some(1)), None, "matches: left");
        for gone in ["Gone!$B$2:$B$5", "[1]Second!$B$2:$B$5", "Second!$ZZ"] {
            // A stale cache whose reference cannot be read stays as it is.
            let stale = xml
                .replace("Second!$B$2:$B$5", gone)
                .replace("<c:v>125</c:v>", "<c:v>999</c:v>");
            assert_eq!(refresh(&stale, &wb, &sheets, Some(1)), None, "{gone}");
        }
        // The same stale cache under a readable reference is replaced.
        let stale = xml.replace("<c:v>125</c:v>", "<c:v>999</c:v>");
        let fixed = refresh(&stale, &wb, &sheets, Some(1)).expect("rewritten");
        assert_eq!(fixed, xml);
    }

    #[test]
    fn a_title_whose_reference_cannot_be_read_keeps_its_cache() {
        // Catches: a title on a missing sheet losing its text on save, and a title cache never written.
        let bytes = std::fs::read(format!(
            "{}/../../../fixtures/real/xlsx/poi-dataValidationTableRange.xlsx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("fixture");
        let wb = load_workbook(&bytes).expect("load");
        let sheets: Vec<ActiveWorksheet> = parse_all_worksheets(&bytes, &wb)
            .expect("sheets")
            .into_iter()
            .map(|s| s.expect("every sheet loads"))
            .collect();
        let mut pkg = Package::open(&bytes).expect("open");
        let xml = String::from_utf8(
            pkg.read("xl/charts/chart1.xml")
                .expect("read")
                .expect("part"),
        )
        .expect("utf8");
        let title = "<c:f>'County Ranking'!$B$7</c:f>";
        assert_eq!(refresh(&xml, &wb, &sheets, Some(0)), None, "matches: left");
        let gone = xml.replace(title, "<c:f>Gone!$B$7</c:f>");
        assert_eq!(refresh(&gone, &wb, &sheets, Some(0)), None);
        // Without its cache a readable title gets one.
        let start = xml.find(title).expect("title") + title.len();
        let end =
            start + xml[start..].find("</c:strCache>").expect("cache") + "</c:strCache>".len();
        let bare = format!("{}{}", &xml[..start], &xml[end..]);
        assert_eq!(
            refresh(&bare, &wb, &sheets, Some(0)).expect("cache added"),
            xml
        );
    }
}
