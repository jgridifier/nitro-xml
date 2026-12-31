// SPDX-License-Identifier: MIT
//! The source text of worksheet parts, as a save needs it.
//!
//! A save copies what the model does not hold (page setup, extensions, protection and the like) out of a sheet's source
//! part, but never its cells: those are written from the model. The cells are nearly all of a large sheet (83 MB of the
//! text of 2 million cells), so [`SheetSources::get`] skips them while the part inflates and keeps only the rest.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;

use memchr::memmem::{self, Finder};
use nitro_xml_opc::opc::Package;
use nitro_xml_opc::xml::parse_xml_str;

use crate::row_blocks::{local_name, next_tag, Scan, TagKind};

/// Worksheet parts by name, read on first use.
pub(super) struct SheetSources<'a> {
    package: RefCell<Package<'a>>,
    shells: HashMap<String, OnceCell<Option<String>>>,
    failed: RefCell<Option<String>>,
}

impl<'a> SheetSources<'a> {
    pub fn new<'n>(
        original: &'a [u8],
        parts: impl Iterator<Item = &'n String>,
    ) -> Result<Self, String> {
        Ok(Self {
            package: RefCell::new(Package::open(original).map_err(|e| e.to_string())?),
            shells: parts.map(|part| (part.clone(), OnceCell::new())).collect(),
            failed: RefCell::new(None),
        })
    }

    /// The part with an empty `<sheetData/>` in place of its rows; `None` when the package has no such sheet.
    pub fn get(&self, part: &str) -> Option<&String> {
        self.shells
            .get(part)?
            .get_or_init(|| match read_shell(&mut self.package.borrow_mut(), part) {
                Ok(shell) => shell,
                Err(e) => {
                    self.failed.borrow_mut().get_or_insert(e);
                    None
                }
            })
            .as_ref()
    }

    /// The whole part, rows included. Not kept.
    pub fn whole(&self, part: &str) -> Result<Option<String>, String> {
        self.package
            .borrow_mut()
            .take_text(part)
            .map_err(|e| e.to_string())
    }

    /// The first part [`Self::get`] could not read. A save must not go on without it.
    pub fn check(&self) -> Result<(), String> {
        match self.failed.borrow_mut().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

fn read_shell(package: &mut Package<'_>, part: &str) -> Result<Option<String>, String> {
    let mut skip = RowSkipper::default();
    // A part that does not inflate cleanly is read again below, where damage is repaired and noted.
    if let Ok(Some(true)) = package.stream_part(part, |chunk| skip.feed(chunk)) {
        if let Some(shell) = skip.finish() {
            return Ok(Some(shell));
        }
    }
    package.take_text(part).map_err(|e| e.to_string())
}

/// Drops the rows of a worksheet part that arrives in chunks. Anything it is not sure about ends in `None`, and the
/// caller keeps the whole text.
#[derive(Default)]
struct RowSkipper {
    /// What is kept: everything before the rows, then an empty `<sheetData/>`, then everything after them.
    kept: Vec<u8>,
    scanned: usize,
    depth: i32,
    rows: Option<Rows>,
    /// Where in `kept` the close tag starts, once it is found.
    close_at: Option<usize>,
    unsure: bool,
}

struct Rows {
    /// `</sheetData`, with the prefix the start tag has.
    close: Finder<'static>,
    /// The end of the last chunk, for a close tag split between two.
    seam: Vec<u8>,
    done: bool,
}

impl RowSkipper {
    /// `false` stops the read.
    fn feed(&mut self, chunk: &[u8]) -> bool {
        match &self.rows {
            Some(rows) if rows.done => self.kept.extend_from_slice(chunk),
            Some(_) => self.skip(chunk),
            None => {
                self.kept.extend_from_slice(chunk);
                self.head();
            }
        }
        !self.unsure
    }

    fn head(&mut self) {
        loop {
            let tag = match next_tag(&self.kept, self.scanned) {
                Scan::NeedMore(resume) => {
                    self.scanned = resume;
                    return;
                }
                Scan::Tag(tag) => tag,
            };
            self.scanned = tag.end;
            let name = &self.kept[tag.name.0..tag.name.1];
            if local_name(name) == b"sheetData" {
                // Only the sheet's own child, not one inside an alternate content block.
                if self.depth != 1 || memmem::find(&self.kept[..tag.start], b"<!DOCTYPE").is_some()
                {
                    self.unsure = true;
                    return;
                }
                let empty = matches!(tag.kind, TagKind::Empty);
                let close = Finder::new(&[b"</", name].concat()).into_owned();
                self.rows = Some(Rows {
                    close,
                    seam: Vec::new(),
                    done: empty,
                });
                if !empty {
                    let first = self.kept.split_off(tag.end);
                    // `<sheetData>` becomes `<sheetData/>`.
                    self.kept.truncate(tag.end - 1);
                    self.kept.extend_from_slice(b"/>");
                    self.skip(&first);
                }
                return;
            }
            match tag.kind {
                TagKind::Start => self.depth += 1,
                TagKind::End => self.depth -= 1,
                TagKind::Empty => {}
            }
        }
    }

    fn skip(&mut self, chunk: &[u8]) {
        let Some(rows) = &mut self.rows else { return };
        let seam = rows.seam.len();
        let longest = rows.close.needle().len();
        // The close tag may start in the last chunk: look at the join first, then at this chunk alone.
        rows.seam
            .extend_from_slice(&chunk[..chunk.len().min(longest)]);
        let at_join = rows.close.find(&rows.seam);
        let (before, after): (&[u8], Vec<u8>) = if let Some(at) = at_join {
            let mut after = rows.seam[at..].to_vec();
            after.extend_from_slice(&chunk[rows.seam.len() - seam..]);
            (&rows.seam[..at], after)
        } else if let Some(at) = rows.close.find(chunk) {
            (&chunk[..at], chunk[at..].to_vec())
        } else {
            // A comment or CDATA section among the rows could hold a close tag of its own.
            self.unsure =
                memmem::find(&rows.seam, b"<!").is_some() || memmem::find(chunk, b"<!").is_some();
            let from = chunk.len().saturating_sub(longest);
            if chunk.len() < longest {
                let drop = rows.seam.len().saturating_sub(longest);
                rows.seam.drain(..drop);
            } else {
                rows.seam.clear();
                rows.seam.extend_from_slice(&chunk[from..]);
            }
            return;
        };
        self.unsure =
            memmem::find(before, b"<!").is_some() || memmem::find(&rows.seam, b"<!").is_some();
        rows.done = true;
        self.close_at = Some(self.kept.len());
        self.kept.extend_from_slice(&after);
    }

    fn finish(mut self) -> Option<String> {
        let rows = self.rows.take()?;
        if self.unsure || !rows.done {
            return None;
        }
        if let Some(at) = self.close_at {
            let end = at + rows.close.needle().len();
            let gt = end + memchr::memchr(b'>', &self.kept[end..])?;
            // Not `</sheetDataX>`.
            if !self.kept[end..gt].iter().all(u8::is_ascii_whitespace) {
                return None;
            }
            self.kept.drain(at..=gt);
        }
        let mut text = String::from_utf8(self.kept).ok()?;
        if text.starts_with('\u{feff}') {
            text.drain(..'\u{feff}'.len_utf8());
        }
        parse_xml_str(&text).ok()?;
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::RowSkipper;

    fn shell(xml: &str, chunk: usize) -> Option<String> {
        let mut skip = RowSkipper::default();
        for part in xml.as_bytes().chunks(chunk) {
            if !skip.feed(part) {
                break;
            }
        }
        skip.finish()
    }

    #[test]
    fn the_rows_go_and_the_rest_stays_wherever_the_chunks_break() {
        // Catches: a close tag split between two chunks being missed, or bytes at the join lost or doubled, so a saved
        // sheet loses its page setup or is not well-formed.
        for (open, close) in [
            ("<sheetData>", "</sheetData>"),
            ("<x:sheetData a=\"1\">", "</x:sheetData >"),
        ] {
            let head = "\u{feff}<?xml version=\"1.0\"?><!-- <sheetData> --><x:worksheet xmlns:x=\"M\"><x:cols><x:col min=\"1\"/></x:cols>";
            let tail = "<x:pageMargins left=\"0.7\"/><x:extLst/></x:worksheet>";
            let rows =
                "<x:row r=\"1\"><x:c r=\"A1\"><x:v>é &lt;/sheetData</x:v></x:c></x:row>".repeat(5);
            let xml = format!("{head}{open}{rows}{close}{tail}");
            let want = format!(
                "{}{}/>{tail}",
                head.trim_start_matches('\u{feff}'),
                open.trim_end_matches('>')
            );
            for chunk in 1..=xml.len() {
                assert_eq!(
                    shell(&xml, chunk).as_deref(),
                    Some(want.as_str()),
                    "{chunk}"
                );
            }
        }
        let empty = "<worksheet><sheetData/><pageMargins/></worksheet>";
        assert_eq!(shell(empty, 7).as_deref(), Some(empty));
    }

    #[test]
    fn a_part_it_cannot_be_sure_of_is_left_whole() {
        // Catches: rows cut at a close tag that is only text in a comment, or a nested or missing `<sheetData>` taken
        // for the sheet's own.
        for xml in [
            "<worksheet><sheetData><row/><!-- </sheetData> --><row/></sheetData></worksheet>",
            "<worksheet><a><sheetData><row/></sheetData></a><sheetData/></worksheet>",
            "<worksheet><cols/></worksheet>",
            "<worksheet><sheetData><row/>",
            "<worksheet><sheetData><row/></sheetData><cols></worksheet>",
            "<!DOCTYPE worksheet []><worksheet><sheetData><row/></sheetData></worksheet>",
        ] {
            for chunk in [1, 5, 64, 1024] {
                assert_eq!(shell(xml, chunk), None, "{xml}");
            }
        }
    }
}
