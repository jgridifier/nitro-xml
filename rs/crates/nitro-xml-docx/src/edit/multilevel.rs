// SPDX-License-Identifier: MIT
//! Home > Multilevel List: lists whose levels each have a look of their own, such as 1, 1.1, 1.1.1, and numbered headings.
//!
//! A list for headings belongs to the styles Heading 1 to 9 (`w:pStyle` in the level, `w:numPr` in the style), so every
//! heading of the document is numbered, those typed later too. The styles are outside the body: that half is the package op
//! `headingList` ([`crate::write::package_ops`]).

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Map, Value};

use super::host::DocxHost;
use super::numbering::{
    add_levels, apply_numbering, generated_level_indent, paragraph_list, remove_list, MAX_LEVEL,
};
use crate::numbering::{is_st_number_format, resolve_numbering_level};

/// A level: how it counts, its text (`%2` is the number of level 2), and its left and hanging indents in twips.
type Level = (&'static str, &'static str, i64, i64);

/// The gallery: name, whether it numbers the headings, levels. The last level given goes on for the deeper ones, one more
/// `%n` where its text names all levels above.
const GALLERY: &[(&str, bool, &[Level])] = &[
    (
        "parentheses",
        false,
        &[
            ("decimal", "%1)", 360, 360),
            ("lowerLetter", "%2)", 720, 360),
            ("lowerRoman", "%3)", 1080, 360),
            ("decimal", "(%4)", 1440, 360),
            ("lowerLetter", "(%5)", 1800, 360),
            ("lowerRoman", "(%6)", 2160, 360),
            ("decimal", "%7.", 2520, 360),
            ("lowerLetter", "%8.", 2880, 360),
            ("lowerRoman", "%9.", 3240, 360),
        ],
    ),
    (
        "decimal",
        false,
        &[
            ("decimal", "%1.", 360, 360),
            ("decimal", "%1.%2.", 792, 432),
            ("decimal", "%1.%2.%3.", 1224, 504),
            ("decimal", "%1.%2.%3.%4.", 1728, 648),
            ("decimal", "%1.%2.%3.%4.%5.", 2232, 792),
            ("decimal", "%1.%2.%3.%4.%5.%6.", 2736, 936),
            ("decimal", "%1.%2.%3.%4.%5.%6.%7.", 3240, 1080),
            ("decimal", "%1.%2.%3.%4.%5.%6.%7.%8.", 3744, 1224),
            ("decimal", "%1.%2.%3.%4.%5.%6.%7.%8.%9.", 4320, 1440),
        ],
    ),
    (
        "outline",
        false,
        &[
            ("upperRoman", "%1.", 360, 360),
            ("upperLetter", "%2.", 720, 360),
            ("decimal", "%3.", 1080, 360),
            ("lowerLetter", "%4)", 1440, 360),
            ("decimal", "(%5)", 1800, 360),
            ("lowerLetter", "(%6)", 2160, 360),
            ("lowerRoman", "(%7)", 2520, 360),
            ("lowerLetter", "(%8)", 2880, 360),
            ("lowerRoman", "(%9)", 3240, 360),
        ],
    ),
    (
        "bullets",
        false,
        &[
            ("bullet", "❖", 360, 360),
            ("bullet", "➢", 720, 360),
            ("bullet", "▪", 1080, 360),
            ("bullet", "•", 1440, 360),
            ("bullet", "♦", 1800, 360),
            ("bullet", "➢", 2160, 360),
            ("bullet", "▪", 2520, 360),
            ("bullet", "•", 2880, 360),
            ("bullet", "♦", 3240, 360),
        ],
    ),
    (
        "headings-decimal",
        true,
        &[
            ("decimal", "%1", 432, 432),
            ("decimal", "%1.%2", 576, 576),
            ("decimal", "%1.%2.%3", 720, 720),
            ("decimal", "%1.%2.%3.%4", 864, 864),
            ("decimal", "%1.%2.%3.%4.%5", 1008, 1008),
            ("decimal", "%1.%2.%3.%4.%5.%6", 1152, 1152),
            ("decimal", "%1.%2.%3.%4.%5.%6.%7", 1296, 1296),
            ("decimal", "%1.%2.%3.%4.%5.%6.%7.%8", 1440, 1440),
            ("decimal", "%1.%2.%3.%4.%5.%6.%7.%8.%9", 1584, 1584),
        ],
    ),
    (
        "headings-outline",
        true,
        &[
            ("upperRoman", "%1.", 0, 0),
            ("upperLetter", "%2.", 720, 0),
            ("decimal", "%3.", 1440, 0),
            ("lowerLetter", "%4)", 2160, 0),
            ("decimal", "(%5)", 2880, 0),
            ("lowerLetter", "(%6)", 3600, 0),
            ("lowerRoman", "(%7)", 4320, 0),
            ("lowerLetter", "(%8)", 5040, 0),
            ("lowerRoman", "(%9)", 5760, 0),
        ],
    ),
    (
        "headings-article",
        true,
        &[
            ("upperRoman", "Article %1.", 0, 0),
            ("decimalZero", "Section %1.%2", 0, 0),
            ("lowerLetter", "(%3)", 720, 432),
            ("lowerRoman", "(%4)", 864, 144),
            ("decimal", "%5)", 1008, 432),
            ("lowerLetter", "%6)", 1152, 432),
            ("lowerRoman", "%7)", 1296, 288),
            ("lowerLetter", "%8.", 1440, 432),
            ("lowerRoman", "%9.", 1584, 144),
        ],
    ),
    (
        "headings-chapter",
        true,
        &[
            ("decimal", "Chapter %1", 0, 0),
            ("none", "", 0, 0),
            ("none", "", 0, 0),
            ("none", "", 0, 0),
            ("none", "", 0, 0),
            ("none", "", 0, 0),
            ("none", "", 0, 0),
            ("none", "", 0, 0),
            ("none", "", 0, 0),
        ],
    ),
];

/// A multilevel list to put paragraphs in.
#[derive(Debug, Clone, PartialEq)]
pub struct Multilevel {
    levels: Value,
    /// It numbers the headings.
    pub headings: bool,
}

pub(crate) fn heading_style(level: i64) -> String {
    format!("Heading{}", level + 1)
}

impl Multilevel {
    /// A list of the gallery by its name, or one of the caller's own:
    /// `{"headings":false,"levels":[{"format":"decimal","text":"%1.%2","indent":0.5,"hanging":0.25,"start":1}]}`, with
    /// Word's names for the formats and lengths in inches.
    pub fn parse(arg: &str) -> Result<Self, String> {
        if arg.trim_start().starts_with('{') {
            return Self::custom(arg);
        }
        let (_, headings, levels) = GALLERY
            .iter()
            .find(|(name, ..)| *name == arg)
            .ok_or_else(|| format!("list_invalid: \"{arg}\" is not in the gallery"))?;
        let levels = (0..).zip(levels.iter());
        let levels = levels.map(|(level, (fmt, text, left, hanging))| {
            level_value(level, fmt, text, (*left, *hanging), 1, *headings)
        });
        Ok(Self {
            levels: Value::Object(levels.collect()),
            headings: *headings,
        })
    }

    fn custom(arg: &str) -> Result<Self, String> {
        let bad = |what: &str| format!("list_invalid: {what}");
        let spec: Value = serde_json::from_str(arg).map_err(|_| bad("this is not JSON"))?;
        let headings = spec.get("headings") == Some(&json!(true));
        let given = spec.get("levels").and_then(Value::as_array);
        let given = given.filter(|l| !l.is_empty() && l.len() <= MAX_LEVEL as usize + 1);
        let given = given.ok_or_else(|| bad("give 1 to 9 levels"))?;
        let mut levels = Map::new();
        for level in 0..=MAX_LEVEL {
            // Deeper levels than were given look like the last one.
            let from = given.get(level as usize).or(given.last());
            let from = from.unwrap_or(&Value::Null);
            let fmt = from.get("format").and_then(Value::as_str);
            let fmt = fmt.unwrap_or("decimal");
            if !is_st_number_format(fmt) {
                return Err(bad(&format!("\"{fmt}\" is not a number format of Word's")));
            }
            let text = from.get("text").and_then(Value::as_str);
            let text = match text {
                Some(text) if (level as usize) < given.len() => text.to_owned(),
                Some(text) => {
                    text.replace(&format!("%{}", given.len()), &format!("%{}", level + 1))
                }
                None => format!("%{}.", level + 1),
            };
            let twips = |key: &str, or: i64| {
                let inches = from.get(key).and_then(Value::as_f64);
                inches.map_or(or, |n| (n.clamp(0.0, 22.0) * 1440.0).round() as i64)
            };
            let left = match given.get(level as usize) {
                Some(_) => twips("indent", generated_level_indent(level)),
                None => {
                    twips("indent", generated_level_indent(level))
                        + 360 * (level + 1 - given.len() as i64)
                }
            };
            let indents = (left, twips("hanging", 360));
            let start = from.get("start").and_then(Value::as_i64).unwrap_or(1);
            let (key, value) = level_value(level, fmt, &text, indents, start, headings);
            levels.insert(key, value);
        }
        Ok(Self {
            levels: Value::Object(levels),
            headings,
        })
    }

    /// Whether the document's list `num` looks like this one.
    fn is(&self, host: &DocxHost, num: i64) -> bool {
        let Some(catalog) = host.numbering_catalog.as_ref() else {
            return false;
        };
        let look = |v: &Value| {
            let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
            (text("numFmt"), text("lvlText"), text("paragraphStyleId"))
        };
        (0..=MAX_LEVEL).all(|level| {
            resolve_numbering_level(catalog, &num.to_string(), level).map(|l| look(&l))
                == self.levels.get(level.to_string()).map(look)
        })
    }
}

fn level_value(
    level: i64,
    fmt: &str,
    text: &str,
    (left, hanging): (i64, i64),
    start: i64,
    headings: bool,
) -> (String, Value) {
    let mut value = json!({
        "level": level, "start": start, "numFmt": fmt, "lvlText": text,
        "indentLeftTwips": left, "hangingTwips": hanging,
    });
    if headings {
        value["paragraphStyleId"] = json!(heading_style(level));
    }
    if fmt == "none" {
        value["suffix"] = json!("none");
    } else if text.starts_with("Chapter") {
        value["suffix"] = json!("space");
    }
    if fmt == "decimalZero" {
        // Section 1.01 under Article I.
        value["isLgl"] = json!(true);
    }
    (level.to_string(), value)
}

/// The gallery's name for the list of paragraph `block`; empty for none, or one the gallery does not hold.
pub fn multilevel_name(host: &DocxHost, block: usize) -> &'static str {
    let Some((num, _)) = paragraph_list(host, block) else {
        return "";
    };
    let found = GALLERY
        .iter()
        .find(|(name, ..)| Multilevel::parse(name).is_ok_and(|list| list.is(host, num)));
    found.map_or("", |(name, ..)| name)
}

fn style_of(host: &DocxHost, block: usize) -> Option<&str> {
    host.paragraph(block).ok()?.get("style")?.as_str()
}

/// 0 for Heading 1.
fn heading_level(host: &DocxHost, block: usize) -> Option<i64> {
    let n = style_of(host, block)?.strip_prefix("Heading")?;
    let n: i64 = n.parse().ok()?;
    (1..=MAX_LEVEL + 1).contains(&n).then_some(n - 1)
}

/// The list paragraph `block` gets from its heading style.
fn from_heading_style(host: &DocxHost, block: usize) -> bool {
    heading_level(host, block).is_some()
        && paragraph_list(host, block).is_some()
        && host
            .paragraph(block)
            .is_ok_and(|b| b.get("numbering").is_none_or(Value::is_null))
}

/// Put the paragraphs in `list`. The rest of a list they are in comes along, each item on its level.
pub fn set_multilevel(
    host: &mut DocxHost,
    paragraphs: &[usize],
    list: &Multilevel,
) -> Result<(), EditError> {
    if list.headings {
        return number_headings(host, paragraphs, list);
    }
    let Some(&first) = paragraphs.first() else {
        return Ok(());
    };
    let nums: Vec<i64> = paragraphs
        .iter()
        .filter_map(|&p| paragraph_list(host, p))
        .map(|(num, _)| num)
        .collect();
    let mut all: Vec<usize> = (0..host.blocks.len())
        .filter(|&b| paragraph_list(host, b).is_some_and(|(n, _)| nums.contains(&n)))
        .chain(paragraphs.iter().copied())
        .collect();
    all.sort_unstable();
    all.dedup();
    let above = first.checked_sub(1).filter(|_| first < host.blocks.len());
    let above = above.and_then(|p| paragraph_list(host, p)).map(|(n, _)| n);
    let num = match above.filter(|n| list.is(host, *n)) {
        Some(n) => n as u32,
        None => add_levels(host, list.levels.clone())?,
    };
    for p in all {
        let level = paragraph_list(host, p).map_or(0, |(_, level)| level);
        apply_numbering(host, p, num, level as u32)?;
    }
    Ok(())
}

fn number_headings(
    host: &mut DocxHost,
    paragraphs: &[usize],
    list: &Multilevel,
) -> Result<(), EditError> {
    let headings: Vec<usize> = (0..host.blocks.len())
        .filter(|&b| heading_level(host, b).is_some())
        .collect();
    if headings.is_empty() {
        // As in Word, the paragraph at the cursor becomes the first one.
        for &p in paragraphs {
            super::format::set_paragraph_style(host, p, "Heading1")?;
        }
    }
    for p in headings {
        // A heading with a list of its own joins the others.
        if host
            .paragraph(p)
            .is_ok_and(|b| b.get("numbering").is_some())
        {
            if let Some(block) = host.paragraph_mut(p).ok().and_then(Value::as_object_mut) {
                block.remove("numbering");
            }
            host.mark_touched(p);
        }
    }
    let num = add_levels(host, list.levels.clone())?;
    let catalog = host.numbering_catalog.as_ref().unwrap_or(&Value::Null);
    let xml = crate::write::numbering_part::definition_xml(catalog, num)
        .ok_or_else(|| EditError::refused("list_invalid", "the list has no definition"))?;
    set_heading_numbering(host, Some(num));
    host.package_ops
        .push(json!({ "op": "headingList", "numId": num, "numbering": xml }));
    Ok(())
}

/// `None` in the gallery: out of the list; at a heading numbered by its style, the numbers of all headings go.
pub fn clear_multilevel(host: &mut DocxHost, paragraphs: &[usize]) -> Result<(), EditError> {
    if paragraphs.iter().any(|&p| from_heading_style(host, p)) {
        set_heading_numbering(host, None);
        host.package_ops
            .push(json!({ "op": "headingList", "numId": null }));
    }
    for &p in paragraphs {
        if paragraph_list(host, p).is_some() {
            remove_list(host, p)?;
        }
    }
    Ok(())
}

/// What the op does to the styles, in the styles the session reads.
fn set_heading_numbering(host: &mut DocxHost, num: Option<u32>) {
    let styles = host
        .paragraph_styles
        .as_mut()
        .and_then(|c| c.get_mut("styles")?.as_object_mut());
    let Some(styles) = styles else { return };
    // The title of the contents looks like a heading and is none: list 0 keeps it out.
    let title = ("TOCHeading".to_owned(), 0, num.map(|_| 0));
    let headings = (0..=MAX_LEVEL).map(|level| (heading_style(level), level, num));
    for (id, level, num) in headings.chain([title]) {
        let Some(style) = styles.get_mut(&id).and_then(Value::as_object_mut) else {
            continue;
        };
        match num {
            Some(num) => style.insert("numbering".into(), json!({ "numId": num, "level": level })),
            None => style.remove("numbering"),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::numbering::change_list_level;

    fn host() -> (Vec<u8>, DocxHost) {
        let bytes = include_bytes!("../../../../../demo/samples/notes.docx").to_vec();
        let mut host = DocxHost::open(&bytes).expect("open");
        host.ensure_base_blocks();
        (bytes, host)
    }

    fn labels(host: &DocxHost, bytes: &[u8]) -> Vec<(String, String)> {
        let saved = crate::write::save_docx(host, bytes).expect("save");
        let dump = crate::dump::dump_docx_styles(&saved).expect("dump");
        let dump: Value = serde_json::from_str(&dump).expect("json");
        let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
        let labels = dump["listLabels"].as_array().expect("labels");
        labels
            .iter()
            .map(|l| (text(&l["paragraphId"]), text(&l["text"])))
            .collect()
    }

    #[test]
    fn a_list_counts_1_then_1_1_then_1_1_1_in_the_saved_file() {
        // Catches: every level saved with the look of the first, so that 1.1. reads 1. or b. once the file is opened again.
        let (bytes, mut host) = host();
        let plain: Vec<usize> = (0..host.blocks.len())
            .filter(|&b| {
                host.blocks[b]["type"] == "paragraph"
                    && heading_level(&host, b).is_none()
                    && paragraph_list(&host, b).is_none()
            })
            .take(4)
            .collect();
        let before = labels(&host, &bytes).len();
        let list = Multilevel::parse("decimal").expect("gallery");
        set_multilevel(&mut host, &plain, &list).expect("list");
        for (p, down) in plain.iter().zip([0, 1, 2, 1]) {
            for _ in 0..down {
                assert!(change_list_level(&mut host, *p, 1).expect("level"));
            }
        }
        let texts = |host: &DocxHost| {
            let ids: Vec<&str> = plain
                .iter()
                .filter_map(|&p| host.blocks[p]["id"].as_str())
                .collect();
            let all = labels(host, &bytes);
            assert_eq!(all.len(), before + 4);
            ids.iter()
                .map(|id| {
                    all.iter()
                        .find(|(p, _)| p == id)
                        .expect("label")
                        .1
                        .trim()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(&host), ["1.", "1.1.", "1.1.1.", "1.2."]);
        assert_eq!(multilevel_name(&host, plain[2]), "decimal");
        // Another look for one item is another look for its list.
        let list = Multilevel::parse("parentheses").expect("gallery");
        set_multilevel(&mut host, &plain[2..3], &list).expect("list");
        assert_eq!(texts(&host), ["1)", "a)", "i)", "b)"]);
        let own = r#"{"levels":[{"format":"upperLetter","text":"%1"},{"text":"%1-%2"}]}"#;
        set_multilevel(&mut host, &plain, &Multilevel::parse(own).expect("own")).expect("list");
        assert_eq!(texts(&host), ["A", "A-1", "A-1", "A-2"]);
        assert!(Multilevel::parse("zigzag").is_err());
        assert!(Multilevel::parse(r#"{"levels":[{"format":"klingon"}]}"#).is_err());
    }

    #[test]
    fn numbered_headings_are_numbered_by_their_styles() {
        // Catches: only the heading at the cursor numbered, a heading typed later without a number, or None leaving them.
        let (bytes, mut host) = host();
        let headings: Vec<usize> = (0..host.blocks.len())
            .filter(|&b| heading_level(&host, b).is_some())
            .collect();
        assert!(!headings.is_empty());
        let title = headings[0] - 1;
        crate::edit::format::set_paragraph_style(&mut host, title, "TOCHeading").expect("style");
        let before = labels(&host, &bytes);
        let list = Multilevel::parse("headings-decimal").expect("gallery");
        set_multilevel(&mut host, &headings[..1], &list).expect("list");
        let plain = (headings[0]..host.blocks.len())
            .find(|&b| host.blocks[b]["type"] == "paragraph" && paragraph_list(&host, b).is_none())
            .expect("text");
        crate::edit::format::set_paragraph_style(&mut host, plain, "Heading2").expect("style");
        assert_eq!(multilevel_name(&host, plain), "headings-decimal");
        let after = labels(&host, &bytes);
        assert_eq!(after.len(), before.len() + headings.len() + 1);
        let label = |b: usize| {
            let id = host.blocks[b]["id"].as_str().expect("id");
            after.iter().find(|(p, _)| p == id).map(|(_, t)| t.trim())
        };
        assert_eq!(label(headings[0]), Some("1"));
        assert_eq!(label(title), None, "Contents counted as a heading");
        assert!(
            label(plain).is_some_and(|t| t.contains('.')),
            "{:?}",
            label(plain)
        );
        clear_multilevel(&mut host, &[plain]).expect("none");
        assert_eq!(labels(&host, &bytes), before);
        assert_eq!(multilevel_name(&host, headings[0]), "");
    }
}
