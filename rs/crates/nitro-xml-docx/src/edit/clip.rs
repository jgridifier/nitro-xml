// SPDX-License-Identifier: MIT
//! Text on the clipboard with its look: what Copy picks up from a selection, and what a paste puts back.
//!
//! The text itself goes in as [`super::paste::paste_text`] puts plain text in, one undo step; this module says which
//! characters, which paragraphs and which links then look like the source. The same shape carries text from another
//! program: the loader reads its HTML into it.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Map, Value};

use super::home::{self, Command, Pos, Span};
use super::host::DocxHost;
use super::insert::set_link;
use super::numbering::{apply_numbering, paragraph_list, set_list, ListStyle};
use super::paste::{same_story, LINE_BREAK, PAGE_BREAK};
use super::restore_format::{DIRECT_RUN_PROPERTY_KEYS, PARAGRAPH_FORMAT_KEYS};
use super::text::is_atom_run;

/// Text that looks the same from end to end.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichRun {
    pub text: String,
    pub look: Map<String, Value>,
    pub link: Option<Value>,
}

/// One pasted paragraph.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichLine {
    pub runs: Vec<RichRun>,
    /// Paragraph properties.
    pub paragraph: Map<String, Value>,
    /// Every character of its paragraph was copied.
    pub whole: bool,
    /// `true` bullets, `false` numbers, and the level.
    pub list: Option<(bool, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RichText {
    pub lines: Vec<RichLine>,
    /// The looks are complete, from a document with these styles and lists; otherwise they say only what stands out.
    pub exact: bool,
}

/// Properties of plain text another program's text does not take over from the text it lands in.
const EMPHASIS: &[&str] = &[
    "bold",
    "italic",
    "boldComplexScript",
    "italicComplexScript",
    "strike",
    "doubleStrike",
    "underline",
    "underlineStyle",
    "underlineColor",
    "verticalAlign",
    "highlight",
];

fn known(value: Option<&Value>, keys: &[&str]) -> Map<String, Value> {
    let all = value.and_then(Value::as_object).cloned();
    let mut all = all.unwrap_or_default();
    all.retain(|k, _| keys.contains(&k.as_str()));
    all
}

impl RichText {
    /// Read the JSON [`capture`] writes. `None` when it is not one.
    pub fn parse(value: &Value) -> Option<Self> {
        let mut lines = Vec::new();
        for line in value.get("lines")?.as_array()? {
            let mut out = RichLine {
                paragraph: known(line.get("paragraph"), PARAGRAPH_FORMAT_KEYS),
                whole: line.get("whole").and_then(Value::as_bool) == Some(true),
                ..RichLine::default()
            };
            if let Some([kind, level]) = line
                .get("list")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            {
                let level = level.as_u64().unwrap_or(0).min(8) as u32;
                out.list = Some((kind.as_str() == Some("bullet"), level));
            }
            for run in line.get("runs")?.as_array()? {
                let text = run.get("text")?.as_str()?;
                out.runs.push(RichRun {
                    // A break inside a paragraph stays inside it; what XML cannot carry goes, as in plain text.
                    text: text
                        .replace("\r\n", "\n")
                        .replace(['\r', '\n'], "\u{B}")
                        .replace(
                            |c: char| {
                                c.is_control() && !matches!(c, '\t' | LINE_BREAK | PAGE_BREAK)
                            },
                            "",
                        ),
                    look: known(run.get("look"), DIRECT_RUN_PROPERTY_KEYS),
                    link: run.get("link").filter(|l| l.is_object()).cloned(),
                });
            }
            lines.push(out);
        }
        (!lines.is_empty()).then_some(Self {
            lines,
            exact: value.get("exact").and_then(Value::as_bool) == Some(true),
        })
    }

    /// The text to insert: one line per paragraph.
    pub fn text(&self) -> String {
        let line = |l: &RichLine| l.runs.iter().map(|r| r.text.as_str()).collect::<String>();
        self.lines.iter().map(line).collect::<Vec<_>>().join("\n")
    }
}

/// The selected text with its look. `None` when the selection crosses a table cell edge or holds no text.
pub fn capture(host: &DocxHost, a: Pos, b: Pos) -> Option<Value> {
    if !same_story(host, a.0, b.0) {
        return None;
    }
    let span = Span::between(host, a, b);
    if span.slices.is_empty() {
        return None;
    }
    let last = if a <= b { b } else { a };
    let mut lines = Vec::new();
    for &p in &span.paragraphs {
        let block = host.paragraph(p).ok()?;
        let runs = block.get("runs").and_then(Value::as_array)?;
        let slice = span.slices.iter().find(|s| s.0 == p);
        let (start, stop) = slice.map_or((0, 0), |s| (s.1, s.2));
        let (mut pos, mut out) = (0, Vec::<Value>::new());
        for (i, run) in runs.iter().enumerate() {
            let text = run.get("text").and_then(Value::as_str).unwrap_or_default();
            let (from, to) = (start.max(pos), stop.min(pos + text.len()));
            let part = (from < to)
                .then(|| text.get(from - pos..to - pos))
                .flatten();
            pos += text.len();
            let struck = run.pointer("/revision/kind").and_then(Value::as_str) == Some("delete");
            let Some(part) = part.filter(|_| !struck && !is_atom_run(run)) else {
                continue;
            };
            let (look, link) = (home::look_of(host, p, i), run.get("link"));
            match out.last_mut() {
                Some(prev) if prev["look"] == json!(look) && prev.get("link") == link => {
                    prev["text"] = json!(format!(
                        "{}{part}",
                        prev["text"].as_str().unwrap_or_default()
                    ));
                }
                _ => {
                    let mut run = json!({ "text": part, "look": look });
                    if let Some(link) = link {
                        run["link"] = link.clone();
                    }
                    out.push(run);
                }
            }
        }
        lines.push(json!({
            "runs": out,
            "paragraph": home::paragraph_look(host, p),
            "whole": start == 0 && stop == pos,
            "list": super::numbering::paragraph_list_kind(host, p).map(|bullet| {
                let level = paragraph_list(host, p).map_or(0, |(_, level)| level);
                json!([if bullet { "bullet" } else { "number" }, level])
            }),
        }));
    }
    // The selection ends at the start of a paragraph: the mark before it is in, that paragraph is not.
    if span.paragraphs.last() != Some(&last.0) {
        lines.push(json!({ "runs": [], "paragraph": {}, "whole": false }));
    }
    Some(json!({ "exact": true, "lines": lines }))
}

/// Give pasted text its look. `at` is where each line went in; `own` says whether a line's paragraph is the paste's own.
pub(super) fn dress(
    host: &mut DocxHost,
    rich: &RichText,
    at: &[Pos],
    own: impl Fn(usize) -> bool,
) -> Result<(), EditError> {
    let ours: Vec<(usize, &RichLine)> = rich
        .lines
        .iter()
        .enumerate()
        .filter(|(i, _)| own(*i))
        .filter_map(|(i, line)| Some((at.get(i)?.0, line)))
        .collect();
    for (p, line) in &ours {
        // Another program's style is set as a style is, so that the document gets it when it lacks it.
        let mut patch = line.paragraph.clone();
        if let Some(Value::String(style)) = patch.remove("style") {
            Command::Style(style).apply(host, Span::paragraph(host, *p))?;
        } else if rich.exact {
            patch.insert("style".into(), Value::Null);
        }
        home::patch_paragraph(host, *p, &patch)?;
    }
    if !rich.exact {
        lists(host, &ours)?;
    }
    for (line, &(p, start)) in rich.lines.iter().zip(at) {
        let mut from = start;
        for run in &line.runs {
            // A page break is a run of its own and takes no room in the text; the line break takes its one byte.
            let to = from + run.text.replace(PAGE_BREAK, "").len();
            if from < to {
                if rich.exact {
                    home::dress_text(host, p, from, to, &run.look)?;
                } else {
                    let mut look: Map<String, Value> = EMPHASIS
                        .iter()
                        .map(|k| ((*k).to_owned(), Value::Null))
                        .collect();
                    look.extend(run.look.clone());
                    home::format_typed(host, p, from, to, &look)?;
                }
                if let Some(link) = &run.link {
                    let slices = vec![(p, from, to)];
                    let span = Span {
                        slices,
                        paragraphs: vec![p],
                        whole: false,
                    };
                    set_link(host, &span, Some(link))?;
                }
            }
            from = to;
        }
    }
    Ok(())
}

/// Put another program's list items in lists of this document: items that follow each other share one.
fn lists(host: &mut DocxHost, ours: &[(usize, &RichLine)]) -> Result<(), EditError> {
    let mut i = 0;
    while i < ours.len() {
        let Some((bullet, _)) = ours[i].1.list else {
            i += 1;
            continue;
        };
        let same = |(_, line): &&(usize, &RichLine)| line.list.is_some_and(|(b, _)| b == bullet);
        let group: Vec<_> = ours[i..].iter().take_while(same).collect();
        let paragraphs: Vec<usize> = group.iter().map(|(p, _)| *p).collect();
        let style = ListStyle::named(if bullet {
            "filled-round"
        } else {
            "arabicPeriod"
        });
        let style = style.ok_or_else(|| home::error("no list style"))?;
        set_list(host, &paragraphs, &style)?;
        for (p, line) in &group {
            let (num, level) = (paragraph_list(host, *p), line.list.map_or(0, |(_, l)| l));
            if let Some((num, _)) = num.filter(|_| level > 0) {
                apply_numbering(host, *p, num as u32, level)?;
            }
        }
        i += group.len();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::paste::paste_text;
    use super::*;

    fn host() -> DocxHost {
        let mut host = DocxHost::stub(vec![
            json!({ "type": "paragraph", "id": "h", "style": "Heading1", "align": "center", "runs": [{ "text": "Head" }] }),
            json!({ "type": "paragraph", "id": "a", "runs": [
                { "text": "plain " }, { "text": "bold", "bold": true }, { "text": " red", "color": "#FF0000" },
            ] }),
            json!({ "type": "paragraph", "id": "e", "runs": [] }),
            json!({ "type": "paragraph", "id": "z", "align": "right", "runs": [{ "text": "abcd", "bold": true }] }),
        ]);
        host.paragraph_styles = Some(json!({ "styles": {
            "Heading1": { "formatting": { "bold": true, "fontSize": 16.0 } },
        } }));
        host
    }

    fn put(host: &mut DocxHost, rich: &Value, at: Pos, to: Option<Pos>) {
        let rich = RichText::parse(rich).expect("rich");
        paste_text(host, at, to, &rich.text(), Some(&rich)).expect("paste");
    }

    fn runs(host: &DocxHost, p: usize) -> Vec<(String, bool)> {
        let runs = host.blocks[p]["runs"].as_array().unwrap();
        let on = |r: &Value| r["bold"].as_bool().unwrap_or(false);
        let text = |r: &Value| r["text"].as_str().unwrap_or_default().to_owned();
        runs.iter()
            .map(|r| (text(r), on(r)))
            .filter(|r| !r.0.is_empty())
            .collect()
    }

    #[test]
    fn copied_text_keeps_its_look_and_the_paragraph_it_lands_in_keeps_its_own() {
        // Catches: copy and paste inside a document dropping bold and colour (it was plain text), or the pasted words
        // taking on the bold of the text around them, or bringing their paragraph's alignment into the middle of another.
        let mut h = host();
        let rich = capture(&h, (1, 3), (1, 12)).expect("text");
        put(&mut h, &rich, (3, 2), None);
        let s = |t: &str, b| (t.to_owned(), b);
        assert_eq!(
            runs(&h, 3),
            [
                s("ab", true),
                s("in ", false),
                s("bold", true),
                s(" r", false),
                s("cd", true)
            ]
        );
        assert_eq!(h.blocks[3]["align"], "right");
        let red = h.blocks[3]["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["text"] == " r")
            .unwrap();
        assert_eq!(red["color"], "#FF0000");
    }

    #[test]
    fn whole_paragraphs_bring_their_style() {
        // Catches: a copied heading pasted as body text, the paragraph after the paste turning into a heading, or a
        // heading's look written on every run instead of coming from its style.
        let mut h = host();
        let rich = capture(&h, (0, 0), (1, 14)).expect("text");
        put(&mut h, &rich, (2, 0), None);
        assert_eq!(
            (&h.blocks[2]["style"], &h.blocks[2]["align"]),
            (&json!("Heading1"), &json!("center"))
        );
        assert!(h.blocks[2]["runs"][0]
            .get("fontSize")
            .is_none_or(Value::is_null));
        assert!(
            h.blocks[3].get("style").is_none_or(Value::is_null),
            "{}",
            h.blocks[3]
        );
        assert_eq!(h.blocks[4]["align"], "right");

        // Up to the start of the next paragraph: the mark of the heading comes along, the text after keeps its format.
        let mut h = host();
        let rich = capture(&h, (0, 0), (1, 0)).expect("text");
        put(&mut h, &rich, (3, 0), None);
        assert_eq!(
            (h.blocks.len(), &h.blocks[3]["style"]),
            (5, &json!("Heading1"))
        );
        assert_eq!(
            (&h.blocks[4]["align"], runs(&h, 4)),
            (&json!("right"), vec![("abcd".to_owned(), true)])
        );
    }

    #[test]
    fn a_paste_over_a_selection_dresses_only_the_new_text() {
        // Catches: offsets of the look counted from before the old text went, so that it lands on the text around it.
        let mut h = host();
        let rich = capture(&h, (1, 6), (1, 10)).expect("text");
        put(&mut h, &rich, (1, 0), Some((1, 6)));
        assert_eq!(runs(&h, 1)[0], ("bold".to_owned(), true));
        assert_eq!(
            h.blocks[1]["runs"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["bold"] == true)
                .count(),
            2
        );
    }

    #[test]
    fn text_from_another_program_gets_lists_links_and_styles() {
        // Catches: a web page's list, link or heading pasted as plain lines, two list items in two lists, or the bold
        // of the text at the cursor spreading over it; also that unknown properties never reach the file.
        let mut h = host();
        let rich = json!({ "lines": [
            { "runs": [{ "text": "Title" }], "paragraph": { "style": "Heading1", "evil": 1 } },
            { "runs": [{ "text": "one", "look": { "italic": true, "evil": 1 } }], "list": ["bullet", 0] },
            { "runs": [{ "text": "two\nmore\u{7}", "link": { "target": "https://example.com/" } }], "list": ["bullet", 1] },
            { "runs": [] },
        ] });
        put(&mut h, &rich, (3, 0), None);
        assert_eq!(
            (h.blocks.len(), &h.blocks[3]["style"]),
            (7, &json!("Heading1"))
        );
        let list = |p: usize| h.blocks[p]["numbering"].clone();
        assert_eq!(
            (&list(4)["numId"], &list(4)["level"]),
            (&list(5)["numId"], &json!(0))
        );
        assert_eq!(list(5)["level"], 1);
        assert_eq!(h.blocks[5]["runs"][0]["text"], "two\nmore");
        assert_eq!(
            h.blocks[5]["runs"][0]["link"]["target"],
            "https://example.com/"
        );
        assert_eq!(
            (h.blocks[4]["runs"][0]["italic"].clone(), runs(&h, 4)[0].1),
            (json!(true), false)
        );
        assert!(!h.blocks.iter().any(|b| b.to_string().contains("evil")));
        assert_eq!(runs(&h, 6), [("abcd".to_owned(), true)]);
    }
}
