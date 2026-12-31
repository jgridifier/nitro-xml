// SPDX-License-Identifier: MIT
//! The Home tab. The commands are the docx crate's (`nitro_xml_docx::edit::home`); this says what they act on: the
//! selection, else the word the caret is in, else the next typed text.

use nitro_xml_docx::edit::home::{paragraph_value, pick_up, theme_palette, Command, Pos, Span};
use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::multilevel::multilevel_name;
use nitro_xml_docx::edit::numbering::paragraph_list_name;
use serde_json::Value;

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::{esc, OfficeEffect};

pub(super) const ITEMS: &[Item] = &[
    ("home.style-apply", "Apply Style"),
    ("home.clear-format", "Clear All Formatting"),
    ("home.change-case", "Change Case"),
    ("home.char-spacing", "Character Spacing"),
    ("home.borders", "Borders"),
    ("home.paragraph", "Paragraph"),
    ("home.format-painter", "Format Painter"),
    ("home.format-copy", "Copy Formatting"),
    ("home.format-paste", "Paste Formatting"),
];

/// A view position: `(block id, rendered chars before it, rendered chars in the block)`.
type ViewPos<'a> = (&'a str, usize, usize);

impl DocxState {
    pub(super) fn home_command(
        &mut self,
        name: &str,
        arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        self.home_on(name, arg, None)
    }

    /// A Home command on the text between two view positions, as one undo step; the selection keeps its ends. `None` for
    /// a command that is not Home's, or a position that is not in the document.
    pub fn format_selection(
        &mut self,
        id: &str,
        start: ViewPos,
        end: ViewPos,
    ) -> Option<Result<OfficeEffect, String>> {
        if let Some(story) = self.story_mut() {
            return story.format_selection(id, start, end);
        }
        let a = self.view_to_block(start.0, start.1, start.2)?;
        let b = self.view_to_block(end.0, end.1, end.2)?;
        self.typing = None;
        self.stamp_track_date();
        let (name, arg) = match id.split_once('=') {
            Some((name, arg)) => (name, Some(arg)),
            None => (id, None),
        };
        let done = match (name, arg) {
            ("insert.link", Some(arg)) => self.link(arg, Some((a, b))),
            _ if name.starts_with("table") => return self.table_on(name, arg, Some((a, b))),
            _ => self.home_on(name, arg, Some((a, b)))?,
        };
        // The runs were cut at the selection's edges: the ribbon shows the run the caret is in now.
        self.set_caret(b.0, b.1);
        Some(done)
    }

    fn home_on(
        &mut self,
        name: &str,
        arg: Option<&str>,
        selection: Option<(Pos, Pos)>,
    ) -> Option<Result<OfficeEffect, String>> {
        let command = match (name, arg) {
            ("home.format-painter" | "home.format-copy", None) => {
                self.pick_up_format(selection)?;
                return Some(Ok(OfficeEffect::Chrome));
            }
            ("home.format-paste", None) => match self.edit.as_ref()?.painted.clone() {
                Some(from) => Command::Paint(from),
                None => return Some(Ok(OfficeEffect::Refused {
                    code: "painter_empty".into(),
                    message:
                        "Copy a format first: click in the text that has it, then Format Painter."
                            .into(),
                })),
            },
            _ => match Command::parse(name, arg, self.session.model.theme.as_ref())? {
                Ok(command) => command,
                Err(e) => return Some(Err(e)),
            },
        };
        if let Command::Style(id) = &command {
            let host = &self.edit.as_ref()?.session.host;
            let known = nitro_xml_docx::paragraph_style_defined(host.paragraph_styles.as_ref(), id);
            // The gallery's id has to exist; the writer adds the built-in styles behind the fixed buttons.
            if name == "home.style-apply" && !known {
                return Some(Err(format!(
                    "paragraph style \"{id}\" is not defined in this document"
                )));
            }
        }
        let caret = self.caret_paragraph().map(|(bi, off, _)| (bi, off))?;
        let edit = self.edit.as_mut()?;
        let host = &edit.session.host;
        // A host that runs commands before any caret was placed means the first paragraph.
        let unplaced = edit.caret().block_id.is_empty();
        let span = match selection {
            Some((a, b)) => Span::between(host, a, b),
            None => match &command {
                Command::ClearFormat => Span::paragraph(host, caret.0),
                Command::Paint(from) if from.is_paragraph() => Span::paragraph(host, caret.0),
                Command::Paint(_) => word_at(host, caret, crate::word_nav::word_under_click),
                _ if unplaced => Span::paragraph(host, caret.0),
                c if c.is_character() || matches!(c, Command::ChangeCase(_)) => {
                    word_at(host, caret, crate::word_nav::word_around_caret)
                }
                _ => Span::paragraph(host, caret.0),
            },
        };
        if span.slices.is_empty() && command.is_character() {
            // Nothing to format: hold it for what is typed here.
            edit.hold(&command);
            return Some(Ok(OfficeEffect::Chrome));
        }
        if span.slices.is_empty() && span.paragraphs.is_empty() {
            return Some(Ok(OfficeEffect::Chrome));
        }
        // The style they already have: nothing to undo.
        if let Command::Style(id) = &command {
            let has = |&p: &usize| {
                let paragraph = host.paragraph(p).ok();
                paragraph.and_then(|b| b.get("style")?.as_str()) == Some(id)
            };
            if span.paragraphs.iter().all(has) {
                return Some(Ok(OfficeEffect::Chrome));
            }
        }
        let done = edit
            .session
            .batch(command.label(), |host: &mut DocxHost| {
                command.apply(host, span.clone())
            })
            .map_err(|e| e.to_string());
        if !unplaced {
            self.set_caret(caret.0, caret.1);
        }
        Some(done.map(|_| OfficeEffect::Applied))
    }

    /// Format Painter: remember the look of the selection's first text, or of the caret's paragraph.
    fn pick_up_format(&mut self, selection: Option<(Pos, Pos)>) -> Option<()> {
        let caret = self.caret_paragraph().map(|(bi, off, _)| (bi, off))?;
        let edit = self.edit.as_mut()?;
        let host = &edit.session.host;
        let span = match selection {
            Some((a, b)) => Span::between(host, a, b),
            None => Span::paragraph(host, caret.0),
        };
        let from = match (selection, span.slices.first()) {
            (Some(_), Some(&(p, start, _))) => (p, start + 1),
            _ => caret,
        };
        let run = run_index(host, from);
        edit.painted = Some(pick_up(host, &span, run));
        Some(())
    }

    /// `data-ptheme`: the theme's ten palette colours. `data-pspacing` / `data-pcharspacing`: the line spacing (lines)
    /// and character spacing (points) at the caret, for the menus' checks. `data-pp*`: what the Paragraph dialog opens
    /// with, in points. `data-plist`: the gallery name of the caret's list, `data-pmulti` that of its multilevel list.
    pub(super) fn home_state(&self) -> String {
        let Some(edit) = self.edit.as_ref() else {
            return String::new();
        };
        let theme = theme_palette(self.session.model.theme.as_ref())
            .unwrap_or_default()
            .join(",");
        let host = &edit.session.host;
        let p = edit.caret().block_index;
        let twips = |key: &str| {
            paragraph_value(host, p, key, false)
                .as_ref()
                .and_then(Value::as_f64)
        };
        let pt = |n: Option<f64>| n.map_or(String::new(), |n| trim(n / 20.0));
        let line = twips("lineSpacingTwips");
        let rule = paragraph_value(host, p, "lineSpacingRule", false);
        let exact = matches!(
            rule.as_ref().and_then(Value::as_str),
            Some("exact" | "atLeast")
        );
        let multiple = match line {
            _ if exact => String::new(),
            Some(n) => trim(n / 240.0),
            None => "1".into(),
        };
        let first = match (twips("hangingTwips"), twips("firstLineTwips")) {
            (Some(n), _) if n > 0.0 => -n,
            (_, n) => n.unwrap_or(0.0),
        };
        let look = edit.caret_look();
        let spacing = look.get("characterSpacingTwips").and_then(Value::as_f64);
        let left = twips("indentLeftTwips").or_else(|| twips("indentStartTwips"));
        let right = twips("indentRightTwips").or_else(|| twips("indentEndTwips"));
        format!(
            "<span hidden data-ptheme=\"{}\" data-pspacing=\"{}\" data-pcharspacing=\"{}\" data-plist=\"{}\" data-pmulti=\"{}\" data-pmarks=\"{}\" \
             data-ppb=\"{}\" data-ppa=\"{}\" data-ppx=\"{}\" data-ppm=\"{}\" data-ppi=\"{}\" data-ppr=\"{}\" data-ppf=\"{}\"></span>",
            esc(&theme),
            multiple,
            trim(spacing.unwrap_or(0.0) / 20.0),
            paragraph_list_name(host, p),
            multilevel_name(host, p),
            u8::from(self.session.marks()),
            pt(twips("spacingBeforeTwips").or(Some(0.0))),
            pt(twips("spacingAfterTwips").or(Some(0.0))),
            if exact { pt(line) } else { String::new() },
            multiple,
            pt(left.or(Some(0.0))),
            pt(right.or(Some(0.0))),
            pt(Some(first)),
        )
    }
}

/// Two decimals at most, none that are zero.
fn trim(n: f64) -> String {
    let n = (n * 100.0).round() / 100.0;
    if n == 0.0 {
        "0".into()
    } else {
        n.to_string()
    }
}

/// The word `find` gives for the caret, as a span of its own; empty when there is none.
fn word_at(
    host: &DocxHost,
    (p, off): Pos,
    find: fn(&str, usize) -> Option<(usize, usize)>,
) -> Span {
    let Ok(block) = host.paragraph(p) else {
        return Span::default();
    };
    let text = crate::docx_edit::paragraph_text(block);
    let byte = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    let at = text.get(..off).map_or(0, |t| t.chars().count());
    match find(&text, at) {
        Some((a, b)) => Span {
            slices: vec![(p, byte(a), byte(b))],
            paragraphs: vec![p],
            whole: false,
        },
        None => Span::default(),
    }
}

/// The run that holds the character before byte `off`.
fn run_index(host: &DocxHost, (p, off): Pos) -> usize {
    let runs = host.paragraph(p).ok().and_then(|b| b.get("runs"));
    let mut end = 0;
    let mut last = 0;
    for (i, run) in runs
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let len = run.get("text").and_then(Value::as_str).map_or(0, str::len);
        if len == 0 {
            continue;
        }
        end += len;
        last = i;
        if off <= end {
            break;
        }
    }
    last
}
