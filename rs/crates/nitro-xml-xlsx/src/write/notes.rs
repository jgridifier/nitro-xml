// SPDX-License-Identifier: MIT
//! Save the notes of the sheets whose notes changed this session (insert, edit, delete, show, a cut-paste or a copy-paste
//! of notes, rows or columns shifted under them).
//!
//! A sheet whose notes are what the source file holds is not touched: its comments and drawing parts are carried byte
//! for byte. Otherwise `commentsN.xml` is written from the model (each note's own `<comment>` element, so rich text
//! survives), the VML drawing keeps the shapes of the notes that stay (moved, shown or hidden as the note now is) and
//! of everything that is not a note, and gains one shape per new note. The parts, their relationships, the sheet's
//! `<legacyDrawing>` and the content types follow: a sheet with its first note gets all of them, a sheet whose last note
//! went loses them (a drawing that holds anything but note shapes stays).
//!
//! A threaded comment is a note with a conversation: `threadedCommentN.xml` is written from the conversations of the
//! sheet's notes (each message as read unless it was edited), and authors the workbook's person list does not name are
//! added to it.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::opc::{relationship_types as rt, relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::edit::XlsxHost;
use crate::notes::{
    comments_foreign_content, comments_xml, comments_xml_from, read_sheet_notes,
    vml_has_other_content, vml_xml, SheetNotes, CT_COMMENTS, CT_VML,
};
use crate::threads::{
    persons_part, persons_xml, read_persons, threaded_xml, ThreadMessage, CT_PERSON, CT_THREADED,
};

use super::charts::SheetPlanCharts;
use super::cross_markup::rels_for;
use super::fragments::direct_child_xml;
use super::sheet_source::SheetSources;
use super::table_parts::TablePlan;
use super::xml_out::relative_target;
use super::{owned_rels, RelSet};

/// What the source package holds for one sheet whose notes changed.
pub(super) struct Source {
    rels: Vec<Relationship>,
    read: SheetNotes,
}

/// The note parts of the sheets to write, and the workbook's person list when one of them has a conversation.
pub(super) struct Sources {
    sheets: HashMap<usize, Source>,
    persons: Option<(String, String)>,
}

fn no_parts() -> SheetNotes {
    SheetNotes {
        notes: Vec::new(),
        comments_part: None,
        vml_part: None,
        vml: None,
        comments: None,
        threaded: None,
    }
}

/// What the worksheet part itself needs: a `<legacyDrawing>` for a drawing the sheet gained or lost.
#[derive(Default)]
pub(super) struct SheetNotesPlan {
    pub legacy_rid: Option<String>,
    pub drop_legacy: bool,
}

pub(super) struct NotesPlan {
    pub sheets: HashMap<usize, SheetNotesPlan>,
    writes: Vec<(String, String, String)>,
    removes: Vec<String>,
}

/// The note parts of every dirty sheet whose notes are not what the source holds, read before the package is dropped.
pub(super) fn gather(package: &mut Package<'_>, host: &XlsxHost) -> Result<Sources, String> {
    let mut sheets = HashMap::new();
    let mut threaded = false;
    for (index, sheet) in host.sheets.iter().enumerate() {
        let Some(part) = sheet.part_name.as_deref() else {
            // A sheet made this session: all of its notes are new.
            if !sheet.notes.is_empty() {
                threaded |= sheet.notes.iter().any(|n| n.thread.is_some());
                sheets.insert(
                    index,
                    Source {
                        rels: Vec::new(),
                        read: no_parts(),
                    },
                );
            }
            continue;
        };
        if !host.dirty_sheets.contains(&(index as u32)) {
            continue;
        }
        let read = read_sheet_notes(package, part);
        if read.notes == sheet.notes {
            continue;
        }
        threaded |= sheet.notes.iter().any(|n| n.thread.is_some());
        let rels = owned_rels(package, part)?;
        sheets.insert(index, Source { rels, read });
    }
    let persons = if threaded {
        persons_part(package)
    } else {
        None
    };
    Ok(Sources { sheets, persons })
}

fn unique(taken: &mut HashSet<String>, stem: &str, ext: &str) -> String {
    let mut n = 1;
    loop {
        let name = format!("{stem}{n}{ext}");
        if taken.insert(name.clone()) {
            return name;
        }
        n += 1;
    }
}

fn rel_id(rels: &RelSet, type_: &str) -> Option<String> {
    rels.entries
        .iter()
        .find(|(_, r)| r.type_ == type_)
        .map(|(id, _)| id.clone())
}

/// The person list with every author of `host`'s conversations that it lacks, and the id each author id is saved as: an
/// author made here takes the entry the list already has under their name.
struct People {
    known: HashMap<String, String>,
    added: Vec<(String, String)>,
    renamed: HashMap<String, String>,
}

impl People {
    fn of(host: &XlsxHost, source: Option<&str>) -> Self {
        let mut out = Self {
            known: source.map(read_persons).unwrap_or_default(),
            added: Vec::new(),
            renamed: HashMap::new(),
        };
        for m in host
            .sheets
            .iter()
            .flat_map(|s| &s.notes)
            .filter_map(|n| n.thread.as_ref())
            .flat_map(|t| &t.messages)
        {
            if m.person.is_empty() || m.xml.is_some() || out.known.contains_key(&m.person) {
                continue;
            }
            let same = out
                .known
                .iter()
                .filter(|(_, name)| **name == m.author)
                .map(|(id, _)| id.clone())
                .min();
            match same {
                Some(id) => {
                    out.renamed.insert(m.person.clone(), id);
                }
                None => {
                    out.known.insert(m.person.clone(), m.author.clone());
                    out.added.push((m.person.clone(), m.author.clone()));
                }
            }
        }
        out
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    host: &XlsxHost,
    sources: Sources,
    book_part: &str,
    book_rels: &mut RelSet,
    sheet_sources: &SheetSources<'_>,
    parts: &[&str],
    reused: &[bool],
    part_ct: &HashMap<String, String>,
    taken: &mut HashSet<String>,
    chart_plans: &mut HashMap<usize, SheetPlanCharts>,
    table_plans: &mut HashMap<usize, TablePlan>,
    own: &mut HashMap<usize, (String, RelSet)>,
) -> Result<NotesPlan, String> {
    let mut plan = NotesPlan {
        sheets: HashMap::new(),
        writes: Vec::new(),
        removes: Vec::new(),
    };
    let Sources {
        sheets: mut sources,
        persons,
    } = sources;
    let mut indexes: Vec<usize> = sources.keys().copied().collect();
    indexes.sort_unstable();
    let people = People::of(host, persons.as_ref().map(|(_, xml)| xml.as_str()));
    if !people.added.is_empty() {
        let part = match &persons {
            Some((part, _)) => part.clone(),
            None => {
                let part = if taken.insert("xl/persons/person.xml".to_owned()) {
                    "xl/persons/person.xml".to_owned()
                } else {
                    unique(taken, "xl/persons/person", ".xml")
                };
                book_rels.add(rt::PERSON, relative_target(book_part, &part), false);
                part
            }
        };
        let xml = persons_xml(persons.as_ref().map(|(_, xml)| xml.as_str()), &people.added);
        let ct = part_ct
            .get(&part)
            .cloned()
            .unwrap_or_else(|| CT_PERSON.to_owned());
        plan.writes.push((part, xml, ct));
    }
    for index in indexes {
        let Some(source) = sources.remove(&index) else {
            continue;
        };
        let sheet = &host.sheets[index];
        let sheet_part = parts[index];
        // A sheet written to a new part has none of the source's parts.
        let (read, src_rels) = if reused[index] {
            (source.read, source.rels)
        } else {
            (no_parts(), Vec::new())
        };
        let rels = rels_for(index, sheet_part, &src_rels, chart_plans, table_plans, own);
        let ct_of = |part: &str, fallback: &str| {
            part_ct
                .get(part)
                .cloned()
                .unwrap_or_else(|| fallback.to_owned())
        };
        let mut sheet_plan = SheetNotesPlan::default();
        if read.threaded.is_some() || sheet.notes.iter().any(|n| n.thread.is_some()) {
            let person_of = |m: &ThreadMessage| {
                people
                    .renamed
                    .get(&m.person)
                    .unwrap_or(&m.person)
                    .to_owned()
            };
            let xml = threaded_xml(
                read.threaded.as_ref().map(|(_, xml)| xml.as_str()),
                &read.notes,
                &sheet.notes,
                &person_of,
            );
            let part = read.threaded.as_ref().map(|(part, _)| part.clone());
            match (xml, part) {
                (Some(xml), part) => {
                    let part = part.unwrap_or_else(|| {
                        unique(taken, "xl/threadedComments/threadedComment", ".xml")
                    });
                    if rel_id(rels, rt::THREADED_COMMENT).is_none() {
                        rels.add(
                            rt::THREADED_COMMENT,
                            relative_target(sheet_part, &part),
                            false,
                        );
                    }
                    let ct = ct_of(&part, CT_THREADED);
                    plan.writes.push((part, xml, ct));
                }
                (None, Some(part)) => {
                    if let Some(id) = rel_id(rels, rt::THREADED_COMMENT) {
                        rels.remove(&id);
                    }
                    plan.removes.push(part);
                }
                (None, None) => {}
            }
        }
        if !sheet.notes.is_empty() {
            let comments_part = read
                .comments_part
                .clone()
                .unwrap_or_else(|| unique(taken, "xl/comments", ".xml"));
            let vml_part = read
                .vml_part
                .clone()
                .unwrap_or_else(|| unique(taken, "xl/drawings/vmlDrawing", ".vml"));
            // The part as it was, with only its authors and comments replaced; what cannot be kept is refused.
            let comments = match &read.comments {
                Some(source) => comments_xml_from(source, &sheet.notes)?,
                None => comments_xml(&sheet.notes),
            };
            plan.writes.push((
                comments_part.clone(),
                comments,
                ct_of(&comments_part, CT_COMMENTS),
            ));
            plan.writes.push((
                vml_part.clone(),
                vml_xml(read.vml.as_deref(), &sheet.notes, index),
                ct_of(&vml_part, CT_VML),
            ));
            if rel_id(rels, rt::COMMENTS).is_none() {
                rels.add(
                    rt::COMMENTS,
                    relative_target(sheet_part, &comments_part),
                    false,
                );
            }
            let vml_rid = match rel_id(rels, rt::VML_DRAWING) {
                Some(id) => id,
                None => rels.add(
                    rt::VML_DRAWING,
                    relative_target(sheet_part, &vml_part),
                    false,
                ),
            };
            let has_legacy = reused[index]
                && sheet
                    .part_name
                    .as_deref()
                    .and_then(|p| sheet_sources.get(p))
                    .is_some_and(|xml| {
                        direct_child_xml(xml)
                            .iter()
                            .any(|(name, _)| name == "legacyDrawing")
                    });
            if !has_legacy {
                sheet_plan.legacy_rid = Some(vml_rid);
            }
        } else {
            if let Some(part) = &read.comments_part {
                if read
                    .comments
                    .as_deref()
                    .is_some_and(comments_foreign_content)
                {
                    return Err(format!(
                        "note_comments_unknown_content: {part} holds content besides the notes (an extension list), which deleting the last note would drop"
                    ));
                }
                if let Some(id) = rel_id(rels, rt::COMMENTS) {
                    rels.remove(&id);
                }
                plan.removes.push(part.clone());
            }
            if let (Some(part), Some(vml)) = (&read.vml_part, &read.vml) {
                if vml_has_other_content(vml) {
                    plan.writes.push((
                        part.clone(),
                        vml_xml(Some(vml), &[], index),
                        ct_of(part, CT_VML),
                    ));
                } else {
                    if let Some(id) = rel_id(rels, rt::VML_DRAWING) {
                        rels.remove(&id);
                    }
                    plan.removes.push(part.clone());
                    sheet_plan.drop_legacy = true;
                }
            }
        }
        plan.sheets.insert(index, sheet_plan);
    }
    Ok(plan)
}

pub(super) fn write(writer: &mut PackageWriter<'_>, plan: NotesPlan) {
    for (part, xml, ct) in plan.writes {
        let ct = (!ct.is_empty()).then_some(ct);
        writer.add_text(&part, xml, ct.as_deref());
    }
    for part in plan.removes {
        let rels = relationships_part_for(&part);
        {
            let types = writer.content_types_mut();
            types.overrides.remove(&format!("/{part}"));
            types.overrides.remove(&format!("/{rels}"));
        }
        writer.remove(&part);
        writer.remove(&rels);
    }
}
