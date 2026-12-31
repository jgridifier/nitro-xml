// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/parse.ts, block-parser.ts and
// document-parts.ts; changes listed in PROVENANCE.md.

use std::collections::{BTreeSet, HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::{json, Value};

use nitro_xml_opc::opc::parse_content_types;
use nitro_xml_opc::opc::{AllowedFormat, OpcError, Package, Relationship};
use nitro_xml_opc::xml::{parse_xml_str, Element, Node};

use crate::breaks::{classify_break, BreakKind};
use crate::chart_host::resolve_loaded_charts;
use crate::comments::parse_comments;
use crate::drawing::DrawingContext;
use crate::equation::parse_equation;
use crate::field_runs::{field_placeholder_text, story_field_results, FieldTracker};
use crate::hyperlink::{parse_simple_hyperlink_field, resolve_hyperlink};
use crate::layout::SpacingRule;
use crate::notes::{parse_notes_part, NoteKind};
use crate::numbering::parse_numbering_catalog;
use crate::revisions::{
    collect_paragraph_runs, paragraph_format_revision, paragraph_mark_revision, OpenMoves,
    RunCollector,
};
use crate::run::parse_run;
use crate::sections::{parse_raw_sections, RawHeaderFooterRef};
use crate::settings::parse_track_review;
use crate::simple_types::on_off_element;
use crate::styles::{
    default_style_catalogs as default_cats, parse_paragraph_style_catalog, parse_run_style_catalog,
};
use crate::table::parse_table;
use crate::table_styles::parse_table_style_catalog;
use crate::theme::{parse_color_scheme_mapping, parse_theme};
use crate::warnings::{
    diagram_warnings, for_each_paragraph, image_and_bookmark_warnings, paragraph_bookmark_names,
    warnings_from, WordScan,
};
use crate::xml_util::{by_name_w, children_w, first_w, get_w, named_w};

const PX_PER_TWIP: f64 = 96.0 / 1440.0;

pub struct DocumentModel {
    pub format: String,
    pub blocks: Vec<Value>,
    pub page: Value,
    pub warnings: Vec<String>,
    pub paragraph_styles: Option<Value>,
    pub character_styles: Option<Value>,
    pub table_styles: Option<Value>,
    pub numbering_catalog: Option<Value>,
    pub theme: Option<Value>,
    pub sections: Option<Vec<Value>>,
    pub footnotes: Option<Vec<Value>>,
    pub endnotes: Option<Vec<Value>>,
    pub footnote_num_fmt: Option<String>,
    pub endnote_num_fmt: Option<String>,
    pub even_and_odd_headers: bool,
    pub auto_hyphenation: bool,
    pub paragraph_spacing: SpacingRule,
    /// Lay hidden text out too: the formatting marks are on.
    pub show_hidden: bool,
    /// The colour Word paints the pages in (Design > Page Color), as `#RRGGBB`.
    pub page_background: Option<String>,
    pub comments: Option<Vec<Value>>,
    pub track_changes: Option<bool>,
    pub track_formatting: Option<bool>,
    pub track_moves: Option<bool>,
    pub media_part_names: Vec<String>,
    /// Raw `word/document.xml` retained from package open (avoids a second zip read on edit soft-share).
    pub source_document_xml: Option<String>,
}

impl DocumentModel {
    /// Whether `other` is this model with, at most, different top-level blocks and a different raw
    /// document text.
    pub fn same_apart_from_blocks(&self, other: &DocumentModel) -> bool {
        self.format == other.format
            && self.page == other.page
            && self.warnings == other.warnings
            && self.paragraph_styles == other.paragraph_styles
            && self.character_styles == other.character_styles
            && self.table_styles == other.table_styles
            && self.numbering_catalog == other.numbering_catalog
            && self.theme == other.theme
            && self.sections == other.sections
            && self.footnotes == other.footnotes
            && self.endnotes == other.endnotes
            && self.footnote_num_fmt == other.footnote_num_fmt
            && self.endnote_num_fmt == other.endnote_num_fmt
            && self.even_and_odd_headers == other.even_and_odd_headers
            && self.auto_hyphenation == other.auto_hyphenation
            && self.paragraph_spacing == other.paragraph_spacing
            && self.show_hidden == other.show_hidden
            && self.page_background == other.page_background
            && self.comments == other.comments
            && self.track_changes == other.track_changes
            && self.track_formatting == other.track_formatting
            && self.track_moves == other.track_moves
            && self.media_part_names == other.media_part_names
    }
}

pub struct LoadedDocument<'a> {
    pub model: DocumentModel,
    pub(crate) package: Package<'a>,
    media_parts: BTreeSet<String>,
    media_cache: HashMap<String, Vec<u8>>,
}

/// How far into `w:body` a first-view open may parse.
#[derive(Debug, Clone, Copy, Default)]
pub struct BodyViewOpts {
    /// Stop after this many hard page-break paragraphs (`w:br w:type="page"`).
    /// `None` parses the full body (same as [`read_package`]).
    pub max_hard_page_breaks: Option<usize>,
    /// Stop after this many top-level blocks even when no hard page break was seen
    /// (flowing documents such as reports and contracts). `None` leaves only the
    /// page-break limit in force.
    pub max_blocks: Option<usize>,
}

/// Counters for O(visible) body opens (mirrors xlsx `rows_visited`).
#[derive(Debug, Clone, Copy, Default)]
pub struct BodyParseStats {
    pub blocks_parsed: usize,
    pub hard_page_breaks_seen: usize,
    pub body_truncated: bool,
    /// Truncation came from the block cap, so the last laid-out page may be partial.
    pub truncated_by_block_cap: bool,
}

pub fn read_package(bytes: &[u8]) -> Result<LoadedDocument<'_>, OpcError> {
    Ok(read_package_with_opts(bytes, BodyViewOpts::default())?.0)
}

/// Like [`read_package`], but may stop after the first N hard page breaks.
pub fn read_package_first_view(
    bytes: &[u8],
    max_hard_page_breaks: usize,
    max_blocks: Option<usize>,
) -> Result<(LoadedDocument<'_>, BodyParseStats), OpcError> {
    read_package_with_opts(
        bytes,
        BodyViewOpts {
            max_hard_page_breaks: Some(max_hard_page_breaks),
            max_blocks,
        },
    )
}

/// Top-level body children kept per block of the first-view cap. Non-block children (bookmark
/// markers, proofing marks) are rare; this keeps the cap, not the cut, the limit that stops parsing.
const PREFIX_CHILDREN_PER_BLOCK: usize = 3;
const PREFIX_CHILDREN_SLACK: usize = 16;
/// The trailing `w:sectPr` of any real document is far smaller than this.
const PREFIX_TAIL_MAX: usize = 64 * 1024;
/// Stop looking for `w:body` after this many head bytes (a namespace prefix we do not handle).
const PREFIX_HEAD_PROBE_MAX: usize = 256 * 1024;

#[derive(Debug, PartialEq, Eq)]
enum CutScan {
    NeedMore,
    Cut(usize),
    Unsupported,
}

/// Incremental scanner that finds the byte offset just after the `keep`-th direct child of
/// `w:body`. Resumes where it stopped, so each head byte is scanned once.
struct BodyCutScanner {
    keep: usize,
    pos: usize,
    depth: usize,
    body_depth: Option<usize>,
    children: usize,
}

impl BodyCutScanner {
    fn new(keep: usize) -> Self {
        Self {
            keep,
            pos: 0,
            depth: 0,
            body_depth: None,
            children: 0,
        }
    }

    fn advance(&mut self, buf: &[u8]) -> CutScan {
        loop {
            let Some(rel) = buf[self.pos..].iter().position(|&b| b == b'<') else {
                self.pos = buf.len();
                return CutScan::NeedMore;
            };
            let lt = self.pos + rel;
            let rest = &buf[lt..];
            if rest.len() < 4 {
                self.pos = lt;
                return CutScan::NeedMore;
            }
            // Comments, CDATA and DOCTYPE would need their own end-of-token rules.
            if rest[1] == b'!' {
                return CutScan::Unsupported;
            }
            // End of the tag: the first `>` outside a quoted attribute value.
            let mut quote = 0u8;
            let mut end = None;
            for (i, &b) in rest.iter().enumerate().skip(1) {
                if quote != 0 {
                    if b == quote {
                        quote = 0;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = b;
                } else if b == b'>' {
                    end = Some(i);
                    break;
                }
            }
            let Some(end) = end else {
                self.pos = lt;
                return CutScan::NeedMore;
            };
            let tag_end = lt + end + 1;
            let tag = &rest[..=end];
            self.pos = tag_end;
            if tag[1] == b'?' {
                continue;
            }
            if tag[1] == b'/' {
                if self.depth == 0 {
                    return CutScan::Unsupported;
                }
                self.depth -= 1;
                match self.body_depth {
                    Some(b) if self.depth == b => {
                        self.children += 1;
                        if self.children >= self.keep {
                            return CutScan::Cut(tag_end);
                        }
                    }
                    Some(b) if self.depth < b => return CutScan::Unsupported,
                    _ => {}
                }
                continue;
            }
            let name_end = tag[1..]
                .iter()
                .position(|&b| {
                    b == b' ' || b == b'>' || b == b'/' || b == b'\t' || b == b'\n' || b == b'\r'
                })
                .map_or(tag.len(), |i| i + 1);
            let name = &tag[1..name_end];
            let self_closing = tag[tag.len() - 2] == b'/';
            if self.body_depth.is_none() {
                if name == b"w:body" {
                    if self_closing {
                        return CutScan::Unsupported;
                    }
                    self.depth += 1;
                    self.body_depth = Some(self.depth);
                } else if !self_closing {
                    self.depth += 1;
                }
                continue;
            }
            if self_closing {
                if Some(self.depth) == self.body_depth {
                    self.children += 1;
                    if self.children >= self.keep {
                        return CutScan::Cut(tag_end);
                    }
                }
            } else {
                self.depth += 1;
            }
        }
    }
}

fn count_needle(buf: &[u8], needle: &[u8]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while let Some(rel) = buf[i..].iter().position(|&b| b == needle[0]) {
        let at = i + rel;
        if buf[at..].starts_with(needle) {
            n += 1;
        }
        i = at + 1;
    }
    n
}

/// Head of `word/document.xml` (through the `keep`-th body child) joined to its trailing body
/// `w:sectPr`, as a well-formed document. Streams the inflate and discards the middle, so memory
/// and parse work follow the prefix. `Ok(None)` when the document does not qualify, in which case
/// the caller takes the full path; a prefix is only valid when:
/// - the body continues past the cut and the head holds no comment, CDATA or DOCTYPE,
/// - the body's only `w:sectPr` is the last child (no mid-document sections whose properties
///   would belong to pages we cut off),
/// - complex fields are balanced inside the head (field results are resolved from the story).
fn first_view_prefix(pkg: &mut Package, keep: usize) -> Result<Option<String>, OpcError> {
    let mut head: Vec<u8> = Vec::new();
    let mut tail: Vec<u8> = Vec::new();
    let mut scanner = BodyCutScanner::new(keep);
    let mut cut: Option<usize> = None;
    let mut unsupported = false;
    // Needles can straddle chunk boundaries: scan `carry + chunk`.
    let mut carry: Vec<u8> = Vec::new();
    let mut sect_pr = 0usize;
    let mut total = 0usize;
    const SECT: &[u8] = b"<w:sectPr";
    let streamed = match pkg.stream_part("word/document.xml", |chunk| {
        total += chunk.len();
        let mut window = std::mem::take(&mut carry);
        window.extend_from_slice(chunk);
        sect_pr += count_needle(&window, SECT);
        let keep_from = window.len().saturating_sub(SECT.len() - 1);
        carry = window[keep_from..].to_vec();
        tail.extend_from_slice(chunk);
        if tail.len() > PREFIX_TAIL_MAX * 2 {
            tail.drain(..tail.len() - PREFIX_TAIL_MAX);
        }
        if cut.is_none() {
            head.extend_from_slice(chunk);
            match scanner.advance(&head) {
                CutScan::Cut(at) => cut = Some(at),
                CutScan::Unsupported => unsupported = true,
                CutScan::NeedMore => {
                    if scanner.body_depth.is_none() && head.len() > PREFIX_HEAD_PROBE_MAX {
                        unsupported = true;
                    }
                }
            }
        }
        !unsupported
    }) {
        Ok(streamed) => streamed,
        // Damaged stored data: the full path re-reads the part, keeps what it can and notes it.
        Err(e) if nitro_xml_opc::opc::repair::is_damaged(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let (Some(_), Some(cut), false) = (streamed, cut, unsupported) else {
        return Ok(None);
    };
    // A sectPr in the cut-off body or in the head means section breaks: not a prefix candidate.
    if sect_pr != 1 {
        return Ok(None);
    }
    head.truncate(cut);
    let begin = count_needle(&head, b"w:fldCharType=\"begin\"");
    let end = count_needle(&head, b"w:fldCharType=\"end\"");
    if begin != end {
        return Ok(None);
    }
    let Some(sect_at) = tail.windows(SECT.len()).rposition(|w| w == SECT) else {
        return Ok(None);
    };
    // The sectPr must lie after the cut, or the head already contains it.
    if total - tail.len() + sect_at < cut {
        return Ok(None);
    }
    let Ok(tail_xml) = std::str::from_utf8(&tail[sect_at..]) else {
        return Ok(None);
    };
    let after_sect = if let Some(open_end) = tail_xml.find('>') {
        if tail_xml.as_bytes()[open_end - 1] == b'/' {
            &tail_xml[open_end + 1..]
        } else if let Some(close) = tail_xml.find("</w:sectPr>") {
            &tail_xml[close + "</w:sectPr>".len()..]
        } else {
            return Ok(None);
        }
    } else {
        return Ok(None);
    };
    let closers: String = after_sect.split_whitespace().collect();
    if closers != "</w:body></w:document>" {
        return Ok(None);
    }
    let Ok(head_xml) = std::str::from_utf8(&head) else {
        return Ok(None);
    };
    let head_xml = head_xml.strip_prefix('\u{feff}').unwrap_or(head_xml);
    let mut xml = String::with_capacity(head_xml.len() + tail_xml.len());
    xml.push_str(head_xml);
    xml.push_str(tail_xml);
    Ok(Some(xml))
}

#[inline(never)]
pub fn read_package_with_opts(
    bytes: &[u8],
    opts: BodyViewOpts,
) -> Result<(LoadedDocument<'_>, BodyParseStats), OpcError> {
    let mut pkg = Package::open(bytes)?;
    let allowed = pkg.format();
    if !matches!(
        allowed,
        AllowedFormat::Docx | AllowedFormat::Docm | AllowedFormat::Dotx | AllowedFormat::Dotm
    ) {
        return Err(OpcError::UnsupportedFormat {
            detected: allowed.as_str().to_string(),
        });
    }
    let format = match allowed {
        AllowedFormat::Docx => "docx",
        AllowedFormat::Docm => "docm",
        AllowedFormat::Dotx => "dotx",
        AllowedFormat::Dotm => "dotm",
        other => {
            return Err(OpcError::UnsupportedFormat {
                detected: other.as_str().to_string(),
            })
        }
    }
    .to_string();
    // First view (a block cap is set): stream-inflate document.xml without building a DOM for the
    // whole body and parse only the head plus the closing sectPr (O(prefix) parse, not O(document)).
    // `None` means the document does not qualify (see `first_view_prefix`); it takes the full path.
    let prefix = match opts.max_blocks {
        Some(cap) => first_view_prefix(
            &mut pkg,
            cap.saturating_mul(PREFIX_CHILDREN_PER_BLOCK) + PREFIX_CHILDREN_SLACK,
        )?,
        None => None,
    };
    let mut prefix_mode = false;
    let mut doc_xml = String::new();
    let mut document = None;
    if let Some(prefix_xml) = prefix {
        // A malformed prefix is not an error of the document: the full path below re-reads the
        // whole part and reports any real parse failure itself.
        if let Ok(parsed) = parse_xml_str(&prefix_xml) {
            prefix_mode = true;
            doc_xml = prefix_xml;
            document = Some(parsed);
        }
    }
    let mut document = match document {
        Some(d) => d,
        None => {
            doc_xml = pkg
                .take_text("word/document.xml")?
                .ok_or_else(|| OpcError::MissingPart {
                    name: "word/document.xml".into(),
                })?;
            parse_xml_str(&doc_xml)?
        }
    };
    nitro_xml_opc::opc::repair::set_context("word/document.xml");
    let (mut warnings, has_numbering) = {
        let scan = WordScan::of(&document.root);
        (warnings_from(&scan), scan.has("numPr"))
    };
    let page_background = get_w(first_w(Some(&document.root), "background"), "color")
        .filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|c| format!("#{}", c.to_ascii_uppercase()));
    let body = first_body_mut(&mut document.root).ok_or_else(|| OpcError::MissingPart {
        name: "w:body".into(),
    })?;

    let media_parts: HashSet<String> = pkg.part_names().map(str::to_owned).collect();
    let ct_xml = pkg.text("[Content_Types].xml")?;
    let content_types = parse_content_types(ct_xml)?;
    let doc_rels = pkg.rels("word/document.xml")?.clone();

    let drawings = DrawingContext {
        rels: doc_rels,
        content_types,
        media_parts,
    };

    let sect_children = children_w(body, "sectPr");
    let section = sect_children.last().copied();
    let size = first_w(section, "pgSz");
    let margins = first_w(section, "pgMar");
    let page = json!({
        "width": px(get_w(size, "w"), 816.0),
        "height": px(get_w(size, "h"), 1056.0),
        "marginTop": px(get_w(margins, "top"), 96.0),
        "marginRight": px(get_w(margins, "right"), 96.0),
        "marginBottom": px(get_w(margins, "bottom"), 96.0),
        "marginLeft": px(get_w(margins, "left"), 96.0),
    });

    let (mut blocks, parse_stats) = ParseState {
        context: Some(&drawings),
    }
    .parse_container_consuming(body, opts.max_hard_page_breaks, opts.max_blocks);
    crate::para_ids::ensure_para_ids(&mut blocks);
    nitro_xml_opc::opc::cancel::checkpoint()?;
    let mut parse_stats = parse_stats;
    if prefix_mode && !parse_stats.body_truncated {
        // The prefix ran out before the cap; the real body continues past the cut.
        parse_stats.body_truncated = true;
        parse_stats.truncated_by_block_cap = true;
    }

    let settings_xml = pkg.take_text("word/settings.xml")?;

    nitro_xml_opc::opc::repair::set_context("word/styles.xml");
    let (default_p, default_c, default_t) = default_cats();
    let (paragraph_styles, character_styles, table_styles) = if let Some(styles_xml) =
        pkg.take_text("word/styles.xml")?
    {
        let styles_ref = styles_xml.as_str();
        warnings.push(
                "Paragraph style, character style and docDefaults inheritance resolve for rendering, including toggle-property XOR semantics and basedOn chains. Linked styles beyond a basedOn chain, numbering-derived formatting and font metric substitution are not modeled; display can still differ from Word.".to_string(),
            );
        let table = parse_table_style_catalog(styles_ref);
        if let Some(extra) = table.get("warnings").and_then(|v| v.as_array()) {
            for w in extra {
                if let Some(s) = w.as_str() {
                    warnings.push(s.to_string());
                }
            }
        }
        (
            Some(parse_paragraph_style_catalog(styles_ref)),
            Some(parse_run_style_catalog(styles_ref)),
            Some(table),
        )
    } else {
        (Some(default_p), Some(default_c), Some(default_t))
    };

    let mut theme = None;
    if let Some(theme_xml) = pkg.take_text("word/theme/theme1.xml")? {
        theme = Some(parse_theme(&theme_xml));
        if let Some(settings_ref) = settings_xml.as_deref() {
            if let Some(t) = theme.as_mut() {
                if let Some(obj) = t.as_object_mut() {
                    obj.insert(
                        "colorMapping".into(),
                        parse_color_scheme_mapping(settings_ref),
                    );
                }
            }
        }
        warnings.push(
            "Theme colors and fonts resolve for rendering through a separate layer; direct theme references are preserved and never flattened onto runs.".to_string(),
        );
    }

    let mut numbering_catalog = None;
    if let Some(num_xml) = pkg.take_text("word/numbering.xml")? {
        let catalog = parse_numbering_catalog(&num_xml);
        numbering_catalog = Some(catalog.clone());
        warnings.push(
            "Numbering is resolved for decimal, Roman numeral, letter, ordinal, cardinal/ordinal text and bullet formats, including multilevel lvlText and legal numbering. Picture bullets, style-linked numbering and other custom formats fall back to Decimal Number and are not rendered as Word would.".to_string(),
        );
        if let Some(extra) = catalog.get("warnings").and_then(|v| v.as_array()) {
            for w in extra {
                if let Some(s) = w.as_str() {
                    warnings.push(s.to_string());
                }
            }
        }
    } else if has_numbering {
        warnings.push(
            "Paragraphs reference list numbering, but the package has no word/numbering.xml part; numbering is preserved as paragraph XML but not rendered.".to_string(),
        );
    }

    if blocks
        .iter()
        .any(|b| b.get("type").and_then(|v| v.as_str()) == Some("table"))
    {
        warnings.push(
            "Table grid widths, merges, borders, shading, cell alignment/margins and table style conditional formatting resolve for rendering; row/column fragmentation and full table-style precedence are not modeled.".to_string(),
        );
    }

    let parts = parse_document_parts(&mut pkg, body, &blocks, &drawings, settings_xml.as_deref())?;
    warnings.extend(parts.warnings);
    // No later step reads the document tree; release it before scanning the model.
    drop(document);

    if blocks.iter().any(|b| {
        b.get("type").and_then(|v| v.as_str()) == Some("table")
            && b.get("structureEditable").and_then(|v| v.as_bool()) == Some(false)
    }) {
        warnings.push(
            "Merged, nested, or complex tables can be read, but their row and column structure cannot be edited safely.".to_string(),
        );
    }

    if pkg.part_names().any(|p| p == "word/comments.xml") {
        warnings.push(
            "Comment ranges are modeled at run granularity (they may span paragraphs); a range edge outside any run, such as around an empty paragraph or a table, moves to the nearest commented text when that paragraph is edited.".to_string(),
        );
    }

    let (track_changes, track_formatting, track_moves) =
        if let Some(settings_ref) = settings_xml.as_deref() {
            let (tc, tf, tm) = parse_track_review(settings_ref);
            (Some(tc), Some(tf), Some(tm))
        } else {
            (None, None, None)
        };

    if blocks.iter().any(table_has_nested) {
        warnings.push(
            "Nested tables render as a read-only text preview; edit their content from the original document.".to_string(),
        );
    }

    // Header/footer/note blocks only; the main blocks are visited in place (a clone doubled
    // the peak memory on very large bodies).
    let mut extra_blocks: Vec<Value> = Vec::new();
    if let Some(sections) = &parts.sections {
        for section in sections {
            for key in ["headers", "footers"] {
                if let Some(slots) = section.get(key).and_then(|v| v.as_object()) {
                    for (_, content) in slots {
                        if let Some(b) = content.get("blocks").and_then(|v| v.as_array()) {
                            extra_blocks.extend(b.clone());
                        }
                    }
                }
            }
        }
    }
    if let Some(notes) = &parts.footnotes {
        for note in notes {
            if let Some(b) = note.get("blocks").and_then(|v| v.as_array()) {
                extra_blocks.extend(b.clone());
            }
        }
    }
    if let Some(notes) = &parts.endnotes {
        for note in notes {
            if let Some(b) = note.get("blocks").and_then(|v| v.as_array()) {
                extra_blocks.extend(b.clone());
            }
        }
    }

    warnings.extend(image_and_bookmark_warnings(&blocks));
    warnings.extend(diagram_warnings(&[&blocks, &extra_blocks]));

    let mut image_part_names = BTreeSet::new();
    for group in [&blocks, &extra_blocks] {
        for_each_paragraph(group, &mut |paragraph| {
            if let Some(runs) = paragraph.get("runs").and_then(|v| v.as_array()) {
                for run in runs {
                    if let Some(image) = run.get("image") {
                        if let Some(p) = image.get("partName").and_then(|v| v.as_str()) {
                            if !p.is_empty() {
                                image_part_names.insert(p.to_string());
                            }
                        }
                        if let Some(p) = image.get("svgPartName").and_then(|v| v.as_str()) {
                            image_part_names.insert(p.to_string());
                        }
                    }
                }
            }
        });
    }

    let comments = if let Some(comments_xml) = pkg.take_text("word/comments.xml")? {
        let extended = pkg.take_text("word/commentsExtended.xml")?;
        Some(parse_comments(&comments_xml, extended.as_deref()))
    } else {
        None
    };

    let mut model = DocumentModel {
        format,
        blocks,
        page,
        warnings,
        paragraph_styles,
        character_styles,
        table_styles,
        numbering_catalog,
        theme,
        sections: parts.sections,
        footnotes: parts.footnotes,
        endnotes: parts.endnotes,
        footnote_num_fmt: parts.footnote_num_fmt,
        endnote_num_fmt: parts.endnote_num_fmt,
        even_and_odd_headers: parts.even_and_odd_headers,
        auto_hyphenation: parts.auto_hyphenation,
        paragraph_spacing: parts.paragraph_spacing,
        show_hidden: false,
        page_background: page_background.filter(|_| parts.display_background),
        comments,
        track_changes,
        track_formatting,
        track_moves,
        media_part_names: image_part_names.into_iter().collect(),
        // A prefix is not the document: the editor re-reads the part when it needs the source.
        source_document_xml: if prefix_mode { None } else { Some(doc_xml) },
    };

    // Layout labels need title / undrawn family; full chartSpace parse is #28.
    {
        let mut read_text = |name: &str| -> Option<String> {
            match pkg.text(name) {
                Ok(text) => text.map(|s| s.to_string()),
                Err(e) => {
                    nitro_xml_opc::opc::repair::note(
                        name,
                        nitro_xml_opc::opc::repair::What::Dropped,
                        format!("the chart could not be read ({e}); it is not shown"),
                    );
                    None
                }
            }
        };
        resolve_loaded_charts(
            &mut model.blocks,
            model.footnotes.as_mut(),
            model.endnotes.as_mut(),
            model.sections.as_mut(),
            &mut read_text,
        );
    }

    let media_set: BTreeSet<String> = model.media_part_names.iter().cloned().collect();
    Ok((
        LoadedDocument {
            model,
            package: pkg,
            media_parts: media_set,
            media_cache: HashMap::new(),
        },
        parse_stats,
    ))
}

/// A picture whose bytes cannot be inflated is left out; say so.
pub(crate) fn note_unreadable_media(part_name: &str, e: &OpcError) {
    nitro_xml_opc::opc::repair::note(
        part_name,
        nitro_xml_opc::opc::repair::What::Dropped,
        format!("the picture could not be read ({e}); it is not shown"),
    );
}

pub fn get_media<'a>(doc: &'a mut LoadedDocument<'a>, part_name: &str) -> Option<&'a [u8]> {
    if !doc.media_parts.contains(part_name) {
        return None;
    }
    if !doc.media_cache.contains_key(part_name) {
        match doc.package.read(part_name) {
            Ok(Some(bytes)) => {
                doc.media_cache.insert(part_name.to_string(), bytes);
            }
            Ok(None) => {}
            Err(e) => note_unreadable_media(part_name, &e),
        }
    }
    doc.media_cache.get(part_name).map(|v| v.as_slice())
}

#[inline(never)]
pub fn parse_blocks_from_container(
    container: &Element,
    id_prefix: &str,
    context: Option<&DrawingContext>,
) -> Vec<Value> {
    parse_blocks_from_container_limited(container, id_prefix, context, None).0
}

/// Like [`parse_blocks_from_container`], optionally stopping after N hard page breaks.
#[inline(never)]
pub fn parse_blocks_from_container_limited(
    container: &Element,
    id_prefix: &str,
    context: Option<&DrawingContext>,
    max_hard_page_breaks: Option<usize>,
) -> (Vec<Value>, BodyParseStats) {
    let state = ParseState { context };
    state.parse_container_limited(container, id_prefix, max_hard_page_breaks)
}

/// True when a paragraph element contains a hard page break run.
fn paragraph_element_has_page_break(p: &Element) -> bool {
    for el in by_name_w(p, "br") {
        if matches!(classify_break(el), BreakKind::Page) {
            return true;
        }
    }
    false
}

// Find the same first body as first_body(), while retaining exclusive ownership
// so parsed subtrees can be released without cloning them.
fn first_body_mut(el: &mut Element) -> Option<&mut Element> {
    if named_w(el, "body") {
        return Some(el);
    }
    for node in &mut el.children {
        if let Node::Element(child) = node {
            if let Some(body) = first_body_mut(child) {
                return Some(body);
            }
        }
    }
    None
}

// Body parsing needs only paragraph section properties after a block has been
// converted. Keep the paragraph/table positions for parse_raw_sections, and
// release run/table subtrees as we go instead of holding two complete models.
enum ParseNode<'a> {
    Borrowed(&'a Element),
    Consumed(&'a mut Element),
}
impl std::ops::Deref for ParseNode<'_> {
    type Target = Element;
    fn deref(&self) -> &Element {
        match self {
            Self::Borrowed(el) => el,
            Self::Consumed(el) => el,
        }
    }
}
impl Drop for ParseNode<'_> {
    fn drop(&mut self) {
        let Self::Consumed(el) = self else {
            return;
        };
        if named_w(el, "p") {
            el.children.retain_mut(|node| {
                let Node::Element(props) = node else {
                    return false;
                };
                if !named_w(props, "pPr") {
                    return false;
                }
                props
                    .children
                    .retain(|node| matches!(node, Node::Element(e) if named_w(e, "sectPr")));
                !props.children.is_empty()
            });
            if el.children.is_empty() {
                el.children = Vec::new();
            }
        } else if named_w(el, "tbl") {
            el.children = Vec::new();
        }
    }
}

struct ParseState<'a> {
    context: Option<&'a DrawingContext>,
}

impl<'a> ParseState<'a> {
    #[inline(never)]
    fn parse_container_limited(
        &self,
        container: &Element,
        id_prefix: &str,
        max_hard_page_breaks: Option<usize>,
    ) -> (Vec<Value>, BodyParseStats) {
        let field_meta = story_field_results(container);
        // Blocks inside block-level content controls and custom XML count, in reading order (#1390).
        let blocks = crate::body_blocks::blocks(container);
        let total_story = blocks.len();
        self.parse_nodes_limited(
            blocks.into_iter().map(ParseNode::Borrowed),
            id_prefix,
            max_hard_page_breaks,
            None,
            field_meta,
            total_story,
        )
    }

    fn parse_container_consuming(
        &self,
        container: &mut Element,
        max_hard_page_breaks: Option<usize>,
        max_blocks: Option<usize>,
    ) -> (Vec<Value>, BodyParseStats) {
        // Metadata keys are addresses of existing run elements. No child buffer
        // is moved or grown during this pass, so unparsed run addresses stay valid.
        let field_meta = story_field_results(container);
        // Blocks inside block-level content controls and custom XML count, in reading order (#1390).
        let blocks = crate::body_blocks::blocks_mut(container);
        let total_story = blocks.len();
        let nodes = blocks.into_iter().map(ParseNode::Consumed);
        self.parse_nodes_limited(
            nodes,
            "",
            max_hard_page_breaks,
            max_blocks,
            field_meta,
            total_story,
        )
    }

    fn parse_nodes_limited<'b>(
        &self,
        nodes: impl Iterator<Item = ParseNode<'b>>,
        id_prefix: &str,
        max_hard_page_breaks: Option<usize>,
        max_blocks: Option<usize>,
        field_meta: HashMap<usize, (Value, Option<Value>)>,
        total_story: usize,
    ) -> (Vec<Value>, BodyParseStats) {
        let mut blocks = Vec::with_capacity(total_story);
        let mut open_comments = Vec::new();
        let mut open_moves = OpenMoves::default();
        let mut index = 0;
        let mut hard_page_breaks_seen = 0usize;
        let mut truncated = false;
        let mut capped = false;
        for node in nodes {
            // Cooperative cancel: stop between blocks; the caller's checkpoint reports it.
            if nitro_xml_opc::opc::cancel::checkpoint().is_err() {
                break;
            }
            if max_blocks.is_some_and(|max| blocks.len() >= max) {
                truncated = true;
                capped = true;
                break;
            }
            if named_w(&node, "p") {
                let is_page_break = paragraph_element_has_page_break(&node);
                blocks.push(self.parse_paragraph(
                    &node,
                    format!("{}p{}", id_prefix, index),
                    &field_meta,
                    &mut open_comments,
                    &mut open_moves,
                ));
                index += 1;
                if is_page_break {
                    hard_page_breaks_seen += 1;
                    if let Some(max) = max_hard_page_breaks {
                        if hard_page_breaks_seen >= max {
                            truncated = true;
                            break;
                        }
                    }
                }
            } else if named_w(&node, "tbl") {
                let table_id = format!("{}t{}", id_prefix, index);
                blocks.push(self.parse_table(&node, &table_id, &field_meta));
                index += 1;
            }
        }
        // If we stopped early, trailing body children (including final sectPr) were not
        // visited as blocks — sectPr is read separately via children_w(body, "sectPr").
        if truncated {
            // Confirm there is more body content beyond the stop point.
            truncated = blocks.len() < total_story;
            capped = capped && truncated;
        }
        let stats = BodyParseStats {
            blocks_parsed: blocks.len(),
            hard_page_breaks_seen,
            body_truncated: truncated,
            truncated_by_block_cap: capped,
        };
        (blocks, stats)
    }

    #[inline(never)]
    fn parse_table(
        &self,
        node: &Element,
        id: &str,
        field_meta: &HashMap<usize, (Value, Option<Value>)>,
    ) -> Value {
        let mut open_comments = Vec::new();
        let mut open_moves = OpenMoves::default();
        let mut parse_para = |p: &Element, pid: &str| {
            self.parse_paragraph(
                p,
                pid.to_string(),
                field_meta,
                &mut open_comments,
                &mut open_moves,
            )
        };
        parse_table(node, id, &mut parse_para)
    }

    #[inline(never)]
    fn parse_paragraph(
        &self,
        node: &Element,
        id: String,
        field_meta: &HashMap<usize, (Value, Option<Value>)>,
        open_comments: &mut Vec<String>,
        open_moves: &mut OpenMoves,
    ) -> Value {
        let props = first_w(Some(node), "pPr");
        let mut collector = ParagraphCollector {
            context: self.context,
            field_meta,
            field_tracker: FieldTracker::new(),
            paragraph_id: id.clone(),
            simple_field_index: 0,
        };
        let (runs, _) = collect_paragraph_runs(node, &mut collector, open_comments, open_moves);
        let runs = if runs.is_empty() {
            vec![json!({ "text": "" })]
        } else {
            runs
        };
        // Built by moving `runs` in: `json!` would serialise (deep-copy) them and drop the original.
        let mut paragraph = crate::json_util::object([
            ("type", Value::from("paragraph")),
            ("id", Value::from(id)),
            ("runs", Value::Array(runs)),
        ]);
        if let Some(obj) = paragraph.as_object_mut() {
            if let Some(pid) = crate::xml_util::attr_ns(node, crate::para_ids::W14, "paraId") {
                obj.insert("paraId".into(), json!(pid));
            }
            let direct = crate::styles::parse_direct_paragraph_formatting(props);
            if let Value::Object(d) = direct {
                obj.extend(d);
            }
            if let Some(style) = get_w(first_w(props, "pStyle"), "val") {
                obj.insert("style".into(), json!(style));
            }
            let bookmarks = paragraph_bookmark_names(node);
            if !bookmarks.is_empty() {
                obj.insert("bookmarks".into(), json!(bookmarks));
            }
            if let Some(mr) = paragraph_mark_revision(props) {
                obj.insert("markRevision".into(), mr);
            }
            if let Some(fr) = paragraph_format_revision(props) {
                obj.insert("formatRevision".into(), fr);
            }
        }
        paragraph
    }
}

/// Parse one paragraph element the way the whole-body parse does when no comment range, field or
/// tracked move is open around it and it holds no drawing or hyperlink (see
/// [`crate::view_refresh`], which checks those conditions before calling).
pub(crate) fn parse_isolated_paragraph(node: &Element, id: String) -> Value {
    ParseState { context: None }.parse_paragraph(
        node,
        id,
        &HashMap::new(),
        &mut Vec::new(),
        &mut OpenMoves::default(),
    )
}

/// Parse one table element the way the whole-body parse does when no comment range, field or
/// tracked move is open around it or inside it (see [`crate::view_refresh`], which checks those
/// conditions before calling).
pub(crate) fn parse_isolated_table(node: &Element, id: &str) -> Value {
    ParseState { context: None }.parse_table(node, id, &HashMap::new())
}

struct DocumentPartsResult {
    sections: Option<Vec<Value>>,
    footnotes: Option<Vec<Value>>,
    endnotes: Option<Vec<Value>>,
    footnote_num_fmt: Option<String>,
    endnote_num_fmt: Option<String>,
    even_and_odd_headers: bool,
    auto_hyphenation: bool,
    paragraph_spacing: SpacingRule,
    display_background: bool,
    warnings: Vec<String>,
}

#[inline(never)]
fn parse_document_parts(
    pkg: &mut Package<'_>,
    body: &Element,
    blocks: &[Value],
    drawings: &DrawingContext,
    settings_xml: Option<&str>,
) -> Result<DocumentPartsResult, OpcError> {
    let mut warnings = Vec::new();
    let raw = parse_raw_sections(body, blocks);
    let relationships = pkg.rels("word/document.xml")?.clone();
    let settings = parse_doc_settings(settings_xml);
    let mut cache: HashMap<String, Vec<Value>> = HashMap::new();
    let mut field_markup = false;
    let mut sections = Vec::new();
    for raw_section in raw.into_iter() {
        let headers = resolve_slots(
            pkg,
            &relationships,
            &raw_section.header_refs,
            &mut cache,
            &mut field_markup,
            drawings,
            &mut warnings,
        )?;
        let footers = resolve_slots(
            pkg,
            &relationships,
            &raw_section.footer_refs,
            &mut cache,
            &mut field_markup,
            drawings,
            &mut warnings,
        )?;
        let mut section = raw_section.props.as_object().cloned().unwrap_or_default();
        if let Some(h) = headers {
            section.insert("headers".into(), h);
        }
        if let Some(f) = footers {
            section.insert("footers".into(), f);
        }
        sections.push(Value::Object(section));
    }
    let footnotes_xml = pkg.take_text("word/footnotes.xml")?;
    let endnotes_xml = pkg.take_text("word/endnotes.xml")?;
    let footnotes = if let Some(xml) = footnotes_xml {
        let ctx = part_context(pkg, "word/footnotes.xml", drawings)?;
        let mut parser = |container: &Element, prefix: &str| {
            parse_blocks_from_container(container, prefix, ctx.as_ref())
        };
        Some(parse_notes_part(&xml, NoteKind::Footnote, &mut parser))
    } else {
        None
    };
    let endnotes = if let Some(xml) = endnotes_xml {
        let ctx = part_context(pkg, "word/endnotes.xml", drawings)?;
        let mut parser = |container: &Element, prefix: &str| {
            parse_blocks_from_container(container, prefix, ctx.as_ref())
        };
        Some(parse_notes_part(&xml, NoteKind::Endnote, &mut parser))
    } else {
        None
    };
    if sections.iter().any(|s| {
        s.get("columns")
            .and_then(|c| c.get("count"))
            .and_then(|v| v.as_u64())
            .unwrap_or(1)
            > 1
    }) {
        warnings.push(
            "Columns render in Print Layout and, for single-section documents, on the editing surface; column breaks balance approximately.".to_string(),
        );
    }
    if field_markup {
        warnings.push(
            "PAGE, NUMPAGES, SECTIONPAGES, DATE and TIME fields are recalculated in Print Layout; other fields show the result Word last saved. Field results are editable and field codes are preserved.".to_string(),
        );
    }
    Ok(DocumentPartsResult {
        sections: if sections.is_empty() {
            None
        } else {
            Some(sections)
        },
        footnotes,
        endnotes,
        footnote_num_fmt: settings.footnote_num_fmt,
        endnote_num_fmt: settings.endnote_num_fmt,
        even_and_odd_headers: settings.even_and_odd_headers,
        auto_hyphenation: settings.auto_hyphenation,
        paragraph_spacing: settings.paragraph_spacing,
        display_background: settings.display_background,
        warnings,
    })
}

struct DocSettings {
    even_and_odd_headers: bool,
    auto_hyphenation: bool,
    paragraph_spacing: SpacingRule,
    display_background: bool,
    footnote_num_fmt: Option<String>,
    endnote_num_fmt: Option<String>,
}

fn parse_doc_settings(xml: Option<&str>) -> DocSettings {
    if xml.is_none() {
        return DocSettings {
            even_and_odd_headers: false,
            auto_hyphenation: false,
            paragraph_spacing: SpacingRule::Larger,
            display_background: false,
            footnote_num_fmt: None,
            endnote_num_fmt: None,
        };
    }
    let document = crate::xml_util::parse_part(xml.unwrap_or_default(), "word/settings.xml");
    let root = &document.root;
    DocSettings {
        even_and_odd_headers: on_off_element(first_w(Some(root), "evenAndOddHeaders"))
            == Some(true),
        auto_hyphenation: on_off_element(first_w(Some(root), "autoHyphenation")) == Some(true),
        paragraph_spacing: match on_off_element(first_w(
            first_w(Some(root), "compat"),
            "doNotUseHTMLParagraphAutoSpacing",
        )) {
            Some(true) => SpacingRule::Added,
            _ => SpacingRule::Larger,
        },
        display_background: on_off_element(first_w(Some(root), "displayBackgroundShape"))
            == Some(true),
        footnote_num_fmt: get_w(first_w(first_w(Some(root), "footnotePr"), "numFmt"), "val"),
        endnote_num_fmt: get_w(first_w(first_w(Some(root), "endnotePr"), "numFmt"), "val"),
    }
}

fn part_context(
    pkg: &mut Package<'_>,
    path: &str,
    base: &DrawingContext,
) -> Result<Option<DrawingContext>, OpcError> {
    let rels = pkg.rels(path)?.clone();
    Ok(Some(DrawingContext {
        rels,
        content_types: base.content_types.clone(),
        media_parts: base.media_parts.clone(),
    }))
}

/// What the ids of the blocks of a header or footer start with.
pub fn story_id_prefix(part: &str) -> String {
    format!(
        "{}-",
        part.replace(|c: char| !c.is_ascii_alphanumeric(), "")
    )
}

/// The relationships and media of `word/document.xml` in a story's own package (`write::package_ops::story`).
pub(crate) fn story_context(pkg: &mut Package<'_>) -> Result<DrawingContext, OpcError> {
    Ok(DrawingContext {
        media_parts: pkg.part_names().map(str::to_owned).collect(),
        content_types: pkg.content_types().clone(),
        rels: pkg.rels("word/document.xml")?.clone(),
    })
}

#[inline(never)]
fn resolve_slots(
    pkg: &mut Package<'_>,
    relationships: &IndexMap<String, Relationship>,
    refs: &[RawHeaderFooterRef],
    cache: &mut HashMap<String, Vec<Value>>,
    field_markup: &mut bool,
    drawings: &DrawingContext,
    _warnings: &mut Vec<String>,
) -> Result<Option<Value>, OpcError> {
    if refs.is_empty() {
        return Ok(None);
    }
    let mut slots = serde_json::Map::new();
    for ref_item in refs {
        let relationship = relationships.get(&ref_item.r_id);
        if relationship.is_none() {
            nitro_xml_opc::opc::repair::note(
                "word/document.xml",
                nitro_xml_opc::opc::repair::What::Dropped,
                format!(
                    "the header or footer reference {} has no relationship; the {} was dropped",
                    ref_item.r_id, ref_item.slot
                ),
            );
            continue;
        }
        let path = pkg
            .target("word/document.xml", relationship.unwrap())
            .unwrap_or_default();
        let blocks = if let Some(b) = cache.get(&path) {
            b.clone()
        } else {
            let xml = pkg.text(&path)?;
            if xml.is_none() {
                continue;
            }
            let xml = xml.unwrap();
            if xml.contains("fldSimple") || xml.contains("instrText") || xml.contains("fldChar") {
                *field_markup = true;
            }
            let root = parse_xml_str(xml)?.root;
            let prefix = story_id_prefix(&path);
            let ctx = part_context(pkg, &path, drawings)?;
            let blocks = parse_blocks_from_container(&root, &prefix, ctx.as_ref());
            cache.insert(path.clone(), blocks.clone());
            blocks
        };
        slots.insert(
            ref_item.slot.clone(),
            crate::json_util::object([
                ("blocks", Value::Array(blocks)),
                ("partName", Value::from(path)),
            ]),
        );
    }
    if slots.is_empty() {
        Ok(None)
    } else {
        Ok(Some(Value::Object(slots)))
    }
}

fn px(twips: Option<String>, fallback: f64) -> f64 {
    twips
        .and_then(|t| t.parse::<f64>().ok())
        .map(|v| v * PX_PER_TWIP)
        .unwrap_or(fallback)
}

struct ParagraphCollector<'a> {
    context: Option<&'a DrawingContext>,
    field_meta: &'a HashMap<usize, (Value, Option<Value>)>,
    field_tracker: FieldTracker,
    paragraph_id: String,
    simple_field_index: usize,
}

impl RunCollector for ParagraphCollector<'_> {
    fn parse_run(&mut self, run_el: &Element, revision: Option<Value>) -> Value {
        let mut run = parse_run(run_el, revision, self.context);
        self.field_tracker.track(run_el, &mut run);
        let key = run_el as *const Element as usize;
        if let Some((field, flags)) = self.field_meta.get(&key) {
            if let Some(obj) = run.as_object_mut() {
                obj.insert("field".into(), field.clone());
                if let Some(f) = flags {
                    obj.insert("fieldFlags".into(), f.clone());
                }
            }
        }
        run
    }

    fn parse_other(&mut self, item: &Element) -> Option<Vec<Value>> {
        if let Some(eq) = parse_equation(item) {
            return Some(vec![eq]);
        }
        if !named_w(item, "fldSimple") {
            return None;
        }
        let instr = get_w(Some(item), "instr").unwrap_or_default();
        let link = parse_simple_hyperlink_field(&instr);
        let field = json!({ "instr": instr.trim(), "simple": true });
        let flags = crate::field_runs::parse_field_flags(item);
        let field_instance_id = format!(
            "{}:simple-field-{}",
            self.paragraph_id, self.simple_field_index
        );
        self.simple_field_index += 1;
        let text = field_placeholder_text(Some(&instr));
        let mut run = json!({
            "text": text,
            "field": field,
            "fieldInstanceId": field_instance_id,
        });
        if let Some(f) = flags {
            if let Some(obj) = run.as_object_mut() {
                obj.insert("fieldFlags".into(), f);
            }
        }
        if let Some(l) = link {
            if let Some(obj) = run.as_object_mut() {
                obj.insert("link".into(), l);
            }
        }
        Some(vec![run])
    }

    fn resolve_link(&self, hyperlink: &Element) -> Option<Value> {
        self.context.map(|c| resolve_hyperlink(hyperlink, &c.rels))
    }
}

fn table_has_nested(block: &Value) -> bool {
    if block.get("type").and_then(|v| v.as_str()) != Some("table") {
        return false;
    }
    block
        .get("rows")
        .and_then(|v| v.as_array())
        .map(|rows| {
            rows.iter().any(|row| {
                row.as_array()
                    .map(|cells| {
                        cells.iter().any(|cell| {
                            cell.get("nestedTables")
                                .and_then(|v| v.as_array())
                                .map(|a| !a.is_empty())
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: retained one-shot parse parts doubling peak during open.
    // footnotes.xml / endnotes.xml use take_text too when present (not in pages_10 fixture).
    #[test]
    fn one_shot_parse_parts_not_retained_in_package_text_cache() {
        let bytes = include_bytes!("../../../../fixtures/generated/docx/pages_10.docx");
        let (loaded, _) =
            read_package_with_opts(bytes, BodyViewOpts::default()).expect("open minimal docx");
        for part in [
            "word/document.xml",
            "word/styles.xml",
            "word/theme/theme1.xml",
            "word/numbering.xml",
            "word/settings.xml",
        ] {
            assert!(
                !loaded.package.text_is_cached(part),
                "{part} should not stay in Package text_cache after body parse"
            );
        }
    }

    #[test]
    fn catches_edit_soft_share_reuses_cached_document_xml() {
        // Catches: ensure_edit soft-share re-opening the zip for word/document.xml when the print
        // session already parsed the package.
        use crate::edit::host::DocxHost;
        let bytes = include_bytes!("../../../../fixtures/generated/docx/pages_10.docx");
        let loaded = read_package(bytes).expect("open");
        let xml = loaded
            .model
            .source_document_xml
            .as_deref()
            .expect("model retains document xml");
        let host = DocxHost::from_document_model_with_xml(
            &loaded.model,
            loaded.model.source_document_xml.clone(),
            &[],
        )
        .expect("host without zip bytes when xml cached");
        assert_eq!(&*host.source_document_xml, xml);
    }

    fn scan_all(xml: &str, keep: usize, step: usize) -> CutScan {
        // Feed the scanner `step` bytes at a time, like inflate chunks.
        let bytes = xml.as_bytes();
        let mut scanner = BodyCutScanner::new(keep);
        let mut end = 0;
        loop {
            end = (end + step).min(bytes.len());
            match scanner.advance(&bytes[..end]) {
                CutScan::NeedMore if end < bytes.len() => {}
                other => return other,
            }
        }
    }

    #[test]
    fn body_cut_scanner_cuts_after_the_nth_child_whatever_the_chunking() {
        // Catches: a first-view prefix cut inside a paragraph (a '>' in an attribute value, a
        // self-closing child, or a tag split across inflate chunks miscounted as a child boundary).
        let xml = concat!(
            r#"<?xml version="1.0"?><w:document xmlns:w="w"><w:body>"#,
            r#"<w:p w:rsidR="a>b"><w:r><w:t>one</w:t></w:r></w:p>"#,
            r#"<w:bookmarkStart w:id="0" w:name="x"/>"#,
            r#"<w:p><w:pPr/><w:r><w:t>three</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>four</w:t></w:r></w:p>"#,
            r#"<w:sectPr/></w:body></w:document>"#,
        );
        let third_end =
            xml.find("three</w:t></w:r></w:p>").unwrap() + "three</w:t></w:r></w:p>".len();
        for step in [1, 3, 7, 64, xml.len()] {
            assert_eq!(
                scan_all(xml, 3, step),
                CutScan::Cut(third_end),
                "step {step}"
            );
        }
        // Fewer children than asked for: the body ends first, so there is nothing to cut.
        assert_eq!(scan_all(xml, 9, 5), CutScan::Unsupported);
        // Comments need their own end-of-token rules: refuse rather than guess.
        let commented = xml.replace("<w:bookmarkStart", "<!-- c --><w:bookmarkStart");
        assert_eq!(scan_all(&commented, 3, 11), CutScan::Unsupported);
    }

    #[test]
    fn first_view_prefix_parses_the_same_head_as_the_full_body() {
        // Catches: the O(prefix) first-view open diverging from a full-DOM open, i.e. different
        // blocks, ids, page geometry or sections on the first screenful, or a document with
        // mid-body section breaks wrongly taking the prefix path.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../fixtures");
        let mut prefix_used = 0;
        let mut fallback_used = 0;
        for dir in ["real/docx", "generated/docx"] {
            let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            let mut paths: Vec<_> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "docx"))
                .collect();
            paths.sort();
            for path in paths {
                let bytes = std::fs::read(&path).expect("fixture");
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                let Ok((full, _)) = read_package_with_opts(&bytes, BodyViewOpts::default()) else {
                    continue;
                };
                let (first, stats) = read_package_first_view(&bytes, usize::MAX, Some(10))
                    .unwrap_or_else(|e| panic!("{name}: first view failed: {e}"));
                let parsed = stats.blocks_parsed.min(first.model.blocks.len());
                assert_eq!(
                    first.model.blocks[..parsed],
                    full.model.blocks[..parsed],
                    "{name}: first-view blocks"
                );
                assert_eq!(first.model.page, full.model.page, "{name}: page geometry");
                // `endsAtBlockId` is the last parsed block, which differs for any truncated open.
                let strip = |sections: &Option<Vec<Value>>| {
                    let mut v = sections.clone();
                    for s in v.iter_mut().flatten() {
                        if let Some(o) = s.as_object_mut() {
                            o.remove("endsAtBlockId");
                        }
                    }
                    v
                };
                // Sections are derived positionally from parsed blocks (parse_raw_sections
                // only emits a section whose paragraph was parsed), so a truncated first
                // view can only know the sections covering the parsed head plus the trailing
                // one. Compare exactly those: the full sections whose end block was parsed,
                // plus the trailing section (same sectPr element in both models). Sections
                // past the cut arrive with flush_pending_body; final equality is guarded by
                // block_capped_first_view_converges_to_full_model.
                let parsed_ids: std::collections::HashSet<&str> = first.model.blocks[..parsed]
                    .iter()
                    .filter_map(|b| b.get("id").and_then(|v| v.as_str()))
                    .collect();
                let mut expected: Vec<Value> = full
                    .model
                    .sections
                    .clone()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|s| {
                        s.get("endsAtBlockId")
                            .and_then(|v| v.as_str())
                            .is_some_and(|id| parsed_ids.contains(id))
                    })
                    .collect();
                if let Some(last) = full.model.sections.clone().unwrap_or_default().last() {
                    // The trailing section only exists in the first view when at least one
                    // block was parsed to anchor it (parse_raw_sections needs blocks.last()).
                    if !first.model.blocks.is_empty() && !expected.iter().any(|s| s == last) {
                        expected.push(last.clone());
                    }
                }
                assert_eq!(
                    strip(&first.model.sections),
                    strip(&Some(expected)),
                    "{name}: sections"
                );
                if full.model.blocks.len() > parsed {
                    assert!(stats.body_truncated, "{name}: truncation not reported");
                }
                if first.model.source_document_xml.is_none() {
                    prefix_used += 1;
                } else {
                    fallback_used += 1;
                }
            }
        }
        assert!(prefix_used > 0, "no fixture exercised the prefix path");
        assert!(
            fallback_used > 0,
            "no fixture exercised the full-DOM fallback"
        );
    }
}
