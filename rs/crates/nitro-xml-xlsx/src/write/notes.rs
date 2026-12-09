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
//! A threaded comment's shadow note moves with its cell when rows or columns shift; the `ref` of its conversation
//! (`threadedComments`) follows, and the conversation goes with a deleted row.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::opc::{relationship_types as rt, relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::address::format_address;
use crate::edit::XlsxHost;
use crate::notes::{
    comments_foreign_content, comments_xml, comments_xml_from, read_sheet_notes,
    vml_has_other_content, vml_xml, Note, SheetNotes, CT_COMMENTS, CT_VML,
};

use super::charts::SheetPlanCharts;
use super::cross_markup::rels_for;
use super::fragments::direct_child_xml;
use super::table_parts::TablePlan;
use super::xml_out::relative_target;
use super::{owned_rels, part_text, RelSet};

/// What the source package holds for one sheet whose notes changed.
pub(super) struct Source {
    rels: Vec<Relationship>,
    read: SheetNotes,
    /// The sheet's threaded comments part and its text.
    threaded: Option<(String, String)>,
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
pub(super) fn gather(
    package: &mut Package<'_>,
    host: &XlsxHost,
) -> Result<HashMap<usize, Source>, String> {
    let mut out = HashMap::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        if !host.dirty_sheets.contains(&(index as u32)) {
            continue;
        }
        let Some(part) = sheet.part_name.as_deref() else {
            continue;
        };
        let read = read_sheet_notes(package, part);
        if read.notes == sheet.notes {
            continue;
        }
        let rels = owned_rels(package, part)?;
        let threaded = match package
            .target_of_type(part, rt::THREADED_COMMENT)
            .map_err(|e| e.to_string())?
        {
            Some(name) => part_text(package, Some(&name))?.map(|text| (name, text)),
            None => None,
        };
        out.insert(
            index,
            Source {
                rels,
                read,
                threaded,
            },
        );
    }
    Ok(out)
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

/// The conversation part with the `ref`s of the shadow notes that moved, and without the ones that went.
fn threaded_text(text: &str, was: &[Note], now: &[Note]) -> Option<String> {
    let mut moves: Vec<(String, Option<String>)> = Vec::new();
    for note in was.iter().filter(|n| n.is_threaded()) {
        let at = format_address(&note.address());
        match now.iter().find(|n| n.author == note.author) {
            Some(n) if (n.row, n.col) == (note.row, note.col) => {}
            Some(n) => moves.push((at, Some(format_address(&n.address())))),
            None => moves.push((at, None)),
        }
    }
    if moves.is_empty() {
        return None;
    }
    let mut out = text.to_owned();
    // Gone first (their chunks are matched by the old ref), then the moved ones through a placeholder so a chain of
    // moves (A3 to A4, A4 to A5) does not collide.
    for (at, to) in &moves {
        if to.is_none() {
            for (name, chunk) in direct_child_xml(text) {
                if name == "threadedComment" && chunk.contains(&format!(" ref=\"{at}\"")) {
                    out = out.replacen(&chunk, "", 1);
                }
            }
        }
    }
    for (i, (at, to)) in moves.iter().enumerate() {
        if to.is_some() {
            out = out.replace(&format!(" ref=\"{at}\""), &format!(" ref=\"@{i}@\""));
        }
    }
    for (i, (_, to)) in moves.iter().enumerate() {
        if let Some(to) = to {
            out = out.replace(&format!(" ref=\"@{i}@\""), &format!(" ref=\"{to}\""));
        }
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn plan(
    host: &XlsxHost,
    sources: HashMap<usize, Source>,
    sheet_sources: &HashMap<String, String>,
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
    let mut indexes: Vec<usize> = sources.keys().copied().collect();
    indexes.sort_unstable();
    let mut sources = sources;
    for index in indexes {
        let Some(source) = sources.remove(&index) else {
            continue;
        };
        let sheet = &host.sheets[index];
        let sheet_part = parts[index];
        // A sheet written to a new part has none of the source's parts.
        let (read, src_rels, threaded) = if reused[index] {
            (source.read, source.rels, source.threaded)
        } else {
            (
                SheetNotes {
                    notes: Vec::new(),
                    comments_part: None,
                    vml_part: None,
                    vml: None,
                    comments: None,
                },
                Vec::new(),
                None,
            )
        };
        let rels = rels_for(index, sheet_part, &src_rels, chart_plans, table_plans, own);
        let ct_of = |part: &str, fallback: &str| {
            part_ct
                .get(part)
                .cloned()
                .unwrap_or_else(|| fallback.to_owned())
        };
        let mut sheet_plan = SheetNotesPlan::default();
        if let Some((name, text)) = &threaded {
            if let Some(next) = threaded_text(text, &read.notes, &sheet.notes) {
                plan.writes.push((name.clone(), next, ct_of(name, "")));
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
