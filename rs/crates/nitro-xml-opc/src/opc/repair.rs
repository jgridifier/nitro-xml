// SPDX-License-Identifier: MIT
//! Office-style repair on open.
//!
//! Office, given a package with unreadable content, offers to "recover as much as we can" and then
//! opens what it could read. This module is the shared half of that: a note sink every format crate
//! writes to, and [`repair_package`], which rewrites a package without the content that could not
//! be read so that saving yields a valid file.
//!
//! Every repair produces a [`RepairNote`] naming the part and what happened (`dropped`,
//! `defaulted` or `truncated`). Nothing is dropped silently. Zip-level safety limits are not
//! repairs: a hostile file is still refused with its named error.

use crate::small_sort::SmallSort;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::opc::relationships::{parse_relationships, relationships_part_for, resolve_part_path};
use crate::opc::{limits, relationship_types, RelMode};
use crate::write::{PackageWriter, WriteError};
use crate::xml::{self, EnumRule};
use crate::zip::{ZipError, ZipPackage};

/// What a repair did to the content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    /// The content was removed (an unreadable part, a dangling relationship).
    Dropped,
    /// An invalid value was replaced by the default.
    Defaulted,
    /// Only the readable beginning of a damaged part was kept.
    Truncated,
}

impl What {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dropped => "dropped",
            Self::Defaulted => "defaulted",
            Self::Truncated => "truncated",
        }
    }
}

/// One repair, as shown to the user and given to the host (`nitro-repaired`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepairNote {
    /// Always `repaired`.
    pub code: &'static str,
    pub part: String,
    pub what: What,
    pub detail: String,
}

thread_local! {
    static NOTES: RefCell<Vec<RepairNote>> = const { RefCell::new(Vec::new()) };
    static OMITTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Most notes kept per open; a file with thousands of bad parts must not make the notice the
/// memory problem. `take_notes` ends with a note that says how many were left out.
const MAX_NOTES: usize = 100;

/// Record that `part` was repaired. The same `(part, what, detail)` is recorded once.
pub fn note(part: impl Into<String>, what: What, detail: impl Into<String>) {
    let part = part.into();
    let detail = detail.into();
    NOTES.with(|n| {
        let mut n = n.borrow_mut();
        if n.iter()
            .any(|x| x.part == part && x.what == what && x.detail == detail)
        {
            return;
        }
        if n.len() < MAX_NOTES {
            n.push(RepairNote {
                code: "repaired",
                part,
                what,
                detail,
            });
        } else {
            OMITTED.with(|o| o.set(o.get() + 1));
        }
    });
}

thread_local! {
    static CONTEXT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Name the part the parser is working on, for code that has the XML but not the part name (cell
/// parsing). Set it before the parse; [`note_in_context`] uses it.
pub fn set_context(part: &str) {
    CONTEXT.with(|c| {
        let mut c = c.borrow_mut();
        c.clear();
        c.push_str(part);
    });
}

/// [`note`] against the part named by [`set_context`].
pub fn note_in_context(what: What, detail: impl Into<String>) {
    let part = CONTEXT.with(|c| c.borrow().clone());
    note(part, what, detail);
}

/// Take (and clear) the notes recorded since the last call.
pub fn take_notes() -> Vec<RepairNote> {
    let mut notes = NOTES.with(|n| std::mem::take(&mut *n.borrow_mut()));
    let omitted = OMITTED.with(|o| o.replace(0));
    if omitted > 0 {
        notes.push(RepairNote {
            code: "repaired",
            part: "(package)".into(),
            what: What::Dropped,
            detail: format!("{omitted} more repairs were not listed"),
        });
    }
    notes
}

/// Whether notes are waiting.
pub fn has_notes() -> bool {
    NOTES.with(|n| !n.borrow().is_empty())
}

/// Parts whose text is checked and repaired on read.
pub(crate) fn is_xml_part(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".xml") || lower.ends_with(".rels")
}

/// Whether a zip error means the stored data is damaged (as opposed to a safety limit, which
/// refuses the file instead).
pub(crate) fn is_damage(e: &ZipError) -> bool {
    matches!(
        e,
        ZipError::InvalidArchive(_) | ZipError::SizeMismatch { .. }
    )
}

/// Whether an OPC read error means damaged stored data (not a safety limit).
pub fn is_damaged(e: &crate::opc::OpcError) -> bool {
    matches!(e, crate::opc::OpcError::Zip(z) if is_damage(z))
}

/// Read as much of a damaged part as the deflate stream gives. Returns the bytes and the reason
/// the stream stopped.
pub(crate) fn salvage(zip: &mut ZipPackage<'_>, name: &str, cause: &ZipError) -> (Vec<u8>, String) {
    let mut out = Vec::new();
    // The chunks delivered before the failure are the readable beginning; the error itself is the
    // `cause` already in hand.
    let streamed = zip.stream_part(name, |chunk| {
        out.extend_from_slice(chunk);
        true
    });
    let reason = match streamed {
        Err(e) => e.to_string(),
        Ok(_) => cause.to_string(),
    };
    (out, reason)
}

/// Check an XML part's text on read. Returns the text to use (possibly the recovered prefix), or
/// `None` when nothing could be kept. Records a note for any change.
pub(crate) fn vet_text(part: &str, text: String, stream_error: Option<String>) -> Option<String> {
    vet_text_with(part, text, stream_error, false)
}

/// [`vet_text`]. With `drop_hostile` a DTD or nesting bomb is dropped (saving); without it the
/// text is passed on so the parser refuses it by name, as the hostile-file policy says.
pub(crate) fn vet_text_with(
    part: &str,
    text: String,
    stream_error: Option<String>,
    drop_hostile: bool,
) -> Option<String> {
    let damage = xml::damage_of(&text);
    if !drop_hostile && damage.as_ref().is_some_and(|d| d.hostile) {
        return Some(text);
    }
    let why = damage.map(|d| d.reason);
    let Some(why) = why else {
        if let Some(reason) = stream_error {
            note(
                part,
                What::Truncated,
                format!(
                    "the stored data is damaged ({reason}); the readable {} bytes were kept",
                    text.len()
                ),
            );
        }
        return Some(text);
    };
    match xml::recover_prefix(&text) {
        Some(rec) => {
            note(
                part,
                What::Truncated,
                format!(
                    "the XML is damaged ({why}); only the first {} of {} bytes were kept",
                    rec.kept,
                    text.len()
                ),
            );
            Some(rec.text)
        }
        None => {
            note(
                part,
                What::Dropped,
                format!("the XML could not be read ({why}); the part was dropped"),
            );
            None
        }
    }
}

/// An empty stand-in for a part that cannot be read, when the package cannot do without one.
fn default_part(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("xl/worksheets/") && lower.ends_with(".xml") && !lower.contains("/_rels/")
    {
        return Some(EMPTY_WORKSHEET);
    }
    if lower.starts_with("ppt/slides/") && lower.ends_with(".xml") && !lower.contains("/_rels/") {
        return Some(EMPTY_SLIDE);
    }
    None
}

/// The empty part and content type for a missing sheet or slide target.
fn placeholder_for(rel_type: &str, target: &str) -> Option<(&'static str, &'static str)> {
    let empty = default_part(target)?;
    if rel_type.ends_with("/worksheet") {
        Some((
            empty,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
        ))
    } else if rel_type == relationship_types::SLIDE {
        Some((
            empty,
            "application/vnd.openxmlformats-officedocument.presentationml.slide+xml",
        ))
    } else {
        None
    }
}

const EMPTY_WORKSHEET: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>";
const EMPTY_SLIDE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><p:sld xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sld>";

/// Whether an internal relationship names a part. A target that is only a fragment (`#Sheet1!A1`,
/// a link to a place in the document) and a hyperlink are not part references, whatever the mode.
pub(crate) fn names_a_part(rel: &crate::opc::Relationship) -> bool {
    !rel.target.starts_with('#') && !rel.type_.ends_with("/hyperlink")
}

/// Relationship types that point at parts nobody needs to render; a dangling one is not worth a
/// notice (Office opens such files without complaint).
pub(crate) fn is_ignorable_rel(type_: &str) -> bool {
    const IGNORED: [&str; 8] = [
        "printerSettings",
        "thumbnail",
        "customXml",
        "customXmlProps",
        "extended-properties",
        "core-properties",
        "custom-properties",
        "metadata/",
    ];
    IGNORED.iter().any(|s| type_.contains(s))
}

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const S: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// Enumerated attributes the repair checks. An invalid value is removed so the default applies.
/// A table, not a schema: it holds the attributes whose bad values the viewers already ignore.
pub const ENUM_RULES: &[EnumRule] = &[
    EnumRule {
        ns: W,
        element: "jc",
        attr: "val",
        allowed: &[
            "start",
            "center",
            "end",
            "both",
            "mediumKashida",
            "distribute",
            "numTab",
            "highKashida",
            "lowKashida",
            "thaiDistribute",
            "left",
            "right",
        ],
    },
    EnumRule {
        ns: A,
        element: "pPr",
        attr: "algn",
        allowed: &["l", "ctr", "r", "just", "justLow", "dist", "thaiDist"],
    },
    EnumRule {
        ns: A,
        element: "bodyPr",
        attr: "anchor",
        allowed: &["t", "ctr", "b", "just", "dist"],
    },
    EnumRule {
        ns: S,
        element: "c",
        attr: "t",
        allowed: &["b", "d", "e", "inlineStr", "n", "s", "str"],
    },
    EnumRule {
        ns: S,
        element: "sheet",
        attr: "state",
        allowed: &["visible", "hidden", "veryHidden"],
    },
    EnumRule {
        ns: S,
        element: "sheetView",
        attr: "view",
        allowed: &["normal", "pageBreakPreview", "pageLayout"],
    },
];

/// Record that an enumerated attribute held an invalid value and the default was used.
pub fn note_invalid_enum(part: &str, element: &str, attr: &str, value: &str) {
    note(
        part,
        What::Defaulted,
        format!("<{element} {attr}=\"{value}\"> is not a valid value; the default was used"),
    );
}

/// Walk a parsed part and note every attribute that breaks an [`ENUM_RULES`] entry. For formats
/// that parse a part into a tree and then read attributes leniently.
pub fn note_invalid_enums(part: &str, root: &crate::xml::Element) {
    let mut stack = vec![root];
    while let Some(el) = stack.pop() {
        for rule in ENUM_RULES {
            if el.local != rule.element || el.ns.as_deref() != Some(rule.ns) {
                continue;
            }
            for a in &el.attrs {
                if a.ns.is_none()
                    && a.local == rule.attr
                    && !rule.allowed.contains(&a.value.as_str())
                {
                    note_invalid_enum(part, rule.element, rule.attr, &a.value);
                }
            }
        }
        for child in &el.children {
            if let crate::xml::Node::Element(e) = child {
                stack.push(e);
            }
        }
    }
}

/// [`note_invalid_enum`] against the part named by [`set_context`].
pub fn note_invalid_enum_in_context(element: &str, attr: &str, value: &str) {
    let part = CONTEXT.with(|c| c.borrow().clone());
    note_invalid_enum(&part, element, attr, value);
}

/// The value of a part read, or `None` with a note when the read failed (a safety limit, an
/// unreadable stream). A cancelled open is not a repair and passes through as `None` unnoted.
pub fn ok_or_note<T>(part: &str, read: Result<Option<T>, crate::opc::OpcError>) -> Option<T> {
    match read {
        Ok(value) => value,
        Err(crate::opc::OpcError::Aborted) => None,
        Err(e) => {
            note(
                part,
                What::Dropped,
                format!("the part could not be read ({e}); it was dropped"),
            );
            None
        }
    }
}

/// Why a package could not be repaired. The file is then refused or kept as it is.
#[derive(Debug)]
pub enum RepairError {
    /// The main document part cannot be read at all.
    MainPartUnreadable(String),
    /// A zip safety limit or an unreadable container.
    Zip(ZipError),
    Write(WriteError),
}

impl std::fmt::Display for RepairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MainPartUnreadable(p) => write!(f, "the main document part {p} cannot be read"),
            Self::Zip(e) => write!(f, "{e}"),
            Self::Write(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for RepairError {}

fn norm(name: &str) -> String {
    name.trim_start_matches('/').to_owned()
}

fn owner_of_rels(rels_part: &str) -> String {
    if rels_part == "_rels/.rels" {
        return String::new();
    }
    let (dir, file) = rels_part.rsplit_once('/').unwrap_or(("", rels_part));
    let dir = dir.strip_suffix("_rels").unwrap_or(dir);
    let file = file.strip_suffix(".rels").unwrap_or(file);
    format!("{dir}{file}")
}

/// Read every XML part, recover or drop the damaged ones, remove relationships whose target is
/// gone, remove the elements that used those relationships, and reset invalid enum values. Returns
/// the rewritten package, or `None` when nothing needed repair. Records a note for every change.
pub fn repair_package(bytes: &[u8]) -> Result<Option<Vec<u8>>, RepairError> {
    let mut zip =
        ZipPackage::open_with_limits(bytes, limits::current().zip).map_err(RepairError::Zip)?;
    let names: Vec<String> = zip.part_names().map(str::to_owned).collect();
    let present: HashSet<String> = names.iter().map(|n| norm(n)).collect();

    // Pass 1: the text of every XML part, as far as it can be read.
    let mut texts: HashMap<String, String> = HashMap::new();
    let mut replaced: HashSet<String> = HashSet::new();
    let mut removed: HashSet<String> = HashSet::new();
    for name in &names {
        if !is_xml_part(name) {
            continue;
        }
        let key = norm(name);
        let (data, stream_error) = match zip.read(name) {
            Ok(Some(d)) => (d, None),
            Ok(None) => continue,
            Err(e) if is_damage(&e) => {
                let (d, reason) = salvage(&mut zip, name, &e);
                (d, Some(reason))
            }
            Err(e) => return Err(RepairError::Zip(e)),
        };
        let mut text = String::from_utf8_lossy(&data).into_owned();
        if let Some(rest) = text.strip_prefix('\u{feff}') {
            text = rest.to_owned();
        }
        let before = text.clone();
        match vet_text_with(&key, text, stream_error.clone(), true) {
            Some(kept) => {
                if kept != before || stream_error.is_some() {
                    replaced.insert(key.clone());
                }
                texts.insert(key, kept);
            }
            None => match default_part(&key) {
                // A sheet or slide the workbook or deck lists is replaced by an empty one, so the
                // others keep their positions (and defined names keep their sheet indexes).
                Some(empty) => {
                    note(
                        &key,
                        What::Defaulted,
                        "the part was replaced by an empty one so the rest keeps its place",
                    );
                    replaced.insert(key.clone());
                    texts.insert(key, empty.to_owned());
                }
                None => {
                    removed.insert(key);
                }
            },
        }
    }

    // A dropped part takes its own relationships with it.
    for key in removed.clone() {
        let rels = relationships_part_for(&key);
        if present.contains(&rels) {
            removed.insert(rels.clone());
            texts.remove(&rels);
        }
    }

    // Pass 2: relationships whose target is missing or was dropped.
    let mut drop_ids: HashMap<String, HashSet<String>> = HashMap::new();
    let mut gone: HashSet<String> = HashSet::new();
    let mut placeholders: HashMap<String, (&'static str, &'static str)> = HashMap::new();
    let rels_parts: Vec<String> = texts
        .keys()
        .filter(|k| k.ends_with(".rels"))
        .cloned()
        .collect();
    for rels_part in rels_parts {
        let owner = owner_of_rels(&rels_part);
        let Ok(rels) = parse_relationships(texts.get(&rels_part).map(String::as_str)) else {
            removed.insert(rels_part.clone());
            note(
                &rels_part,
                What::Dropped,
                "the relationships could not be read; they were dropped",
            );
            continue;
        };
        for rel in rels.values() {
            if rel.mode == RelMode::External || !names_a_part(rel) {
                continue;
            }
            let base = if owner.is_empty() {
                "/"
            } else {
                owner.as_str()
            };
            let target = resolve_part_path(base, &rel.target);
            let lacking = if removed.contains(&target) {
                "was unreadable"
            } else if !present.contains(&target)
                && !names.iter().any(|n| n.eq_ignore_ascii_case(&target))
            {
                "is missing"
            } else {
                continue;
            };
            if owner.is_empty() && rel.type_ == relationship_types::OFFICE_DOCUMENT {
                return Err(RepairError::MainPartUnreadable(target));
            }
            // A sheet or slide that is missing is replaced by an empty one, as Office does, so the
            // later sheets and slides keep their positions: defined-name sheet scopes, the active
            // tab, custom shows and pivot caches all index by position.
            if lacking == "is missing" && !removed.contains(&target) {
                if let Some((empty, content_type)) = placeholder_for(&rel.type_, &target) {
                    note(
                        &target,
                        What::Defaulted,
                        "the part is missing; an empty one stands in so the rest keeps its place",
                    );
                    placeholders.insert(target, (empty, content_type));
                    continue;
                }
            }
            if !is_ignorable_rel(&rel.type_) {
                let shown = if owner.is_empty() { "package" } else { &owner };
                note(
                    shown,
                    What::Dropped,
                    format!(
                        "relationship {} to {target} was removed: the part {lacking}",
                        rel.id
                    ),
                );
            }
            gone.insert(target.clone());
            drop_ids
                .entry(owner.clone())
                .or_default()
                .insert(rel.id.clone());
        }
    }

    // Pass 3: rewrite the owners (and their .rels), and apply the enum rules everywhere else.
    let none: HashSet<String> = HashSet::new();
    let mut keys: Vec<String> = texts.keys().cloned().collect();
    keys.small_sort();
    for key in keys {
        if removed.contains(&key) {
            continue;
        }
        let is_rels = key.ends_with(".rels");
        let ids = if is_rels {
            drop_ids.get(&owner_of_rels(&key))
        } else {
            drop_ids.get(&key)
        }
        .unwrap_or(&none);
        let rules: &[EnumRule] = if is_rels { &[] } else { ENUM_RULES };
        let Some(text) = texts.get(&key) else {
            continue;
        };
        if ids.is_empty() && (is_rels || !text_may_need_enum_fix(text)) {
            continue;
        }
        let rewritten = match xml::rewrite(text, ids, rules) {
            Ok(r) => r,
            Err(why) => {
                note(
                    &key,
                    What::Dropped,
                    format!("the part could not be rewritten ({why}); it was dropped"),
                );
                removed.insert(key.clone());
                continue;
            }
        };
        if !rewritten.changed() {
            continue;
        }
        if !rewritten.dropped_elements.is_empty() && !is_rels {
            note(
                &key,
                What::Dropped,
                format!(
                    "removed {} that pointed at content that could not be read",
                    rewritten.dropped_elements.join(", ")
                ),
            );
        }
        for attr in &rewritten.defaulted_attrs {
            note(
                &key,
                What::Defaulted,
                format!("{attr} is not a valid value; the attribute was removed"),
            );
        }
        replaced.insert(key.clone());
        texts.insert(key, rewritten.text);
    }

    if replaced.is_empty() && removed.is_empty() && gone.is_empty() && placeholders.is_empty() {
        return Ok(None);
    }
    let mut writer = PackageWriter::open(bytes).map_err(RepairError::Write)?;
    for key in removed.iter().chain(gone.iter()) {
        writer.remove(key);
        writer
            .content_types_mut()
            .overrides
            .remove(&format!("/{key}"));
    }
    for (key, (empty, content_type)) in &placeholders {
        writer.add_text(key, *empty, Some(content_type));
    }
    for key in &replaced {
        if removed.contains(key) {
            continue;
        }
        if let Some(text) = texts.get(key) {
            writer.replace(key, text.clone().into_bytes());
        }
    }
    writer
        .finish_rebuild()
        .map(Some)
        .map_err(RepairError::Write)
}

/// A cheap gate so the rewrite only runs over parts that carry one of the checked attributes.
fn text_may_need_enum_fix(text: &str) -> bool {
    ENUM_RULES
        .iter()
        .any(|r| text.contains(&format!("{}=\"", r.attr)))
}

/// The `.rels` part that lists `part`'s relationships (re-exported for callers building notes).
pub fn rels_part_for(part: &str) -> String {
    if part.is_empty() {
        "_rels/.rels".into()
    } else {
        relationships_part_for(part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_past_the_cap_are_counted_not_lost() {
        // Catches: notes beyond the cap vanishing without a trace, so the notice understates the damage.
        take_notes();
        for i in 0..150 {
            note(format!("part{i}.xml"), What::Dropped, "gone");
        }
        let notes = take_notes();
        assert_eq!(notes.len(), 101);
        assert_eq!(notes[100].part, "(package)");
        assert!(
            notes[100].detail.starts_with("50 more"),
            "{}",
            notes[100].detail
        );
        assert!(take_notes().is_empty(), "the count resets with the notes");
    }
}
