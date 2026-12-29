// SPDX-License-Identifier: MIT
//! The drawing of a duplicated sheet: the charts, pictures and shapes of the sheet it was made from, in parts of their
//! own.
//!
//! The model does not hold all a drawing says (a picture's crop, a shape's text), so the copy is made from the drawing
//! part of the opened file: each anchor as it stands there, at the place the model has it. A chart gets the text the model
//! has for the copy. What a chart or a diagram needs beside it (its style, its colours, its data) is copied with it, and
//! picture files are shared.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};
use nitro_xml_opc::write::{PackageWriter, PartWrite};

use crate::edit::chart_refs::{anchored_chunk, rewrite_chart_xml, tag_at};
use crate::edit::sheet_refs::rename_sheet_in_formula;
use crate::edit::XlsxHost;
use crate::model::{ActiveWorksheet, DrawingObject};

use super::charts::{chart_rid, source_drawing, SheetPlanCharts};
use super::fragments::direct_child_xml;
use super::xml_out::relative_target;
use super::{internal_target, owned_rels, part_text, RelSet};

/// A copied drawing, before its parts have names.
pub(super) struct CopiedDrawing {
    xml: String,
    rels: Vec<CopiedRel>,
    parts: Vec<CopiedPart>,
}

struct CopiedPart {
    /// The part it is a copy of.
    origin: String,
    data: Vec<u8>,
    content_type: Option<String>,
    rels: Vec<CopiedRel>,
}

struct CopiedRel {
    rel: Relationship,
    to: Goes,
}

enum Goes {
    /// Out of the package, or nowhere: written as it is.
    AsWritten,
    /// To a part both sheets use.
    Shared(String),
    /// To a part of the copy's own, by its place in the list.
    Own(usize),
}

/// Whether a part reached by a relationship of this type belongs to the one drawing that names it.
fn is_own(type_: &str) -> bool {
    let last = type_.rsplit('/').next().unwrap_or(type_).to_lowercase();
    ["chart", "diagram", "themeoverride", "package", "customxml"]
        .iter()
        .any(|kind| last.starts_with(kind))
}

struct Carrier<'a, 'p> {
    package: &'a mut Package<'p>,
    /// New text for some parts.
    texts: HashMap<String, String>,
    parts: Vec<CopiedPart>,
    seen: HashMap<String, usize>,
}

impl Carrier<'_, '_> {
    fn carry(&mut self, base: &str, rels: Vec<Relationship>) -> Result<Vec<CopiedRel>, String> {
        let mut out = Vec::with_capacity(rels.len());
        for rel in rels {
            let target = internal_target(base, &rel)
                .filter(|t| !rel.target.starts_with('#') && self.package.has(t));
            let to = match target {
                None => Goes::AsWritten,
                Some(t) if !is_own(&rel.type_) => Goes::Shared(t),
                Some(t) => Goes::Own(self.part(t)?),
            };
            out.push(CopiedRel { rel, to });
        }
        Ok(out)
    }

    fn part(&mut self, origin: String) -> Result<usize, String> {
        if let Some(at) = self.seen.get(&origin) {
            return Ok(*at);
        }
        let data = match self.texts.remove(&origin) {
            Some(text) => text.into_bytes(),
            None => self
                .package
                .read(&origin)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| format!("part {origin} is missing"))?
                .to_vec(),
        };
        let at = self.parts.len();
        self.seen.insert(origin.clone(), at);
        self.parts.push(CopiedPart {
            origin: origin.clone(),
            data,
            content_type: self.package.content_type(&origin).map(str::to_owned),
            rels: Vec::new(),
        });
        let rels = owned_rels(self.package, &origin)?;
        let rels = self.carry(&origin, rels)?;
        self.parts[at].rels = rels;
        Ok(at)
    }
}

/// The root element's opening tag with all before it, and its name.
fn root_of(xml: &str) -> Option<(&str, &str)> {
    let mut at = 0;
    loop {
        let open = xml[at..].find('<')? + at;
        if let Some((_, false, gt)) = tag_at(xml, open) {
            let name = xml[open + 1..gt]
                .split([' ', '\t', '\r', '\n', '/'])
                .next()?;
            return (!xml[..gt].ends_with('/')).then_some((&xml[..=gt], name));
        }
        at = open + 1;
    }
}

/// Read, before the package is dropped, the drawing of every duplicated sheet. `text` gives the part of a chart on the
/// sheet at an index.
pub(super) fn gather(
    package: &mut Package<'_>,
    host: &XlsxHost,
    text: &dyn Fn(usize, &str) -> String,
) -> Result<HashMap<usize, CopiedDrawing>, String> {
    let mut out = HashMap::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        let Some(from) = host.file_charts.copied_from(sheet.sheet_id) else {
            continue;
        };
        if sheet.part_name.is_some() || sheet.drawings.is_empty() {
            continue;
        }
        let Some(xml) = part_text(package, Some(&from.part))? else {
            continue;
        };
        let rels = owned_rels(package, &from.part)?;
        let Some((drawing, dxml, drels)) = source_drawing(package, &from.part, &xml, &rels)? else {
            continue;
        };
        let (kept, gone) =
            anchors(host, sheet, &drawing, &dxml, &drels).map_err(|e| format!("{drawing}: {e}"))?;
        let Some((root, name)) = root_of(&dxml).filter(|_| !kept.is_empty()) else {
            continue;
        };
        let mut texts: HashMap<String, String> = HashMap::new();
        for d in &sheet.drawings {
            if let DrawingObject::Chart {
                part_name,
                chart_xml,
                ..
            } = d
            {
                let origin = host.file_charts.origin(part_name).to_owned();
                texts.insert(origin, text(index, chart_xml));
            }
        }
        // A chart of a newer type is only carried: its formulas still have the name the file gave the sheet.
        for rel in drels.iter().filter(|r| r.type_.ends_with("/chartEx")) {
            let Some(part) = internal_target(&drawing, rel) else {
                continue;
            };
            let Some(old) = part_text(package, Some(&part))? else {
                continue;
            };
            let next = rewrite_chart_xml(&old, &|f| {
                rename_sheet_in_formula(f, &from.name, &sheet.name).unwrap_or_else(|| f.to_owned())
            });
            if let Ok(Some(next)) = next {
                texts.insert(part, next);
            }
        }
        let names = |chunks: &[String], id: &str| {
            let quoted = format!("\"{id}\"");
            chunks.iter().any(|c| c.contains(&quoted))
        };
        let wanted: Vec<Relationship> = drels
            .into_iter()
            .filter(|r| names(&kept, &r.id) || !names(&gone, &r.id))
            .collect();
        let mut carrier = Carrier {
            package,
            texts,
            parts: Vec::new(),
            seen: HashMap::new(),
        };
        let rels = carrier.carry(&drawing, wanted)?;
        out.insert(
            index,
            CopiedDrawing {
                xml: format!("{root}{}</{name}>", kept.concat()),
                rels,
                parts: carrier.parts,
            },
        );
    }
    Ok(out)
}

/// The anchors of the drawing `dxml` that `sheet`, a duplicate, still has, each where it is there, and the pieces it has
/// not.
fn anchors(
    host: &XlsxHost,
    sheet: &ActiveWorksheet,
    drawing: &str,
    dxml: &str,
    drels: &[Relationship],
) -> Result<(Vec<String>, Vec<String>), String> {
    let (mut kept, mut gone) = (Vec::new(), Vec::new());
    let charts: HashMap<&str, &DrawingObject> = sheet
        .drawings
        .iter()
        .filter_map(|d| match d {
            DrawingObject::Chart { part_name, .. } => Some((host.file_charts.origin(part_name), d)),
            _ => None,
        })
        .collect();
    // Commands neither delete pictures and shapes nor change their order.
    let mut pictures = sheet.drawings.iter().filter(|d| {
        matches!(
            d,
            DrawingObject::Image { .. } | DrawingObject::Unsupported { .. }
        )
    });
    for (local, chunk) in direct_child_xml(dxml) {
        let is_anchor = matches!(
            local.as_str(),
            "twoCellAnchor" | "oneCellAnchor" | "absoluteAnchor"
        );
        let holds_something = || {
            direct_child_xml(&chunk)
                .iter()
                .any(|(n, _)| !matches!(n.as_str(), "from" | "to" | "ext" | "pos" | "clientData"))
        };
        // Form controls and embedded objects stand outside the anchors, and need markup in the sheet that is not copied.
        if !is_anchor || !holds_something() {
            gone.push(chunk);
            continue;
        }
        // The copy's slicers are new ones, written from the model. One that wasn't read, or a timeline, needs parts the
        // copy has not.
        if let Some(name) = super::slicers::name_in(&chunk) {
            if !host.slicers.was_read(&name) {
                pictures.next();
            }
            gone.push(chunk);
            continue;
        }
        if chunk.contains(":timeslicer ") {
            pictures.next();
            gone.push(chunk);
            continue;
        }
        let chart = chart_rid(&chunk).and_then(|rid| {
            let rel = drels.iter().find(|r| r.id == rid)?;
            internal_target(drawing, rel)
        });
        let now = match chart {
            Some(part) => match charts.get(part.as_str()) {
                Some(d) => Some(*d),
                None => {
                    // Deleted on the sheet, or never read and so held as a shape.
                    if !host.file_charts.was_read(&part) {
                        pictures.next();
                    }
                    None
                }
            },
            None => pictures.next(),
        };
        match now {
            Some(d) => kept.push(anchored_chunk(&chunk, d.anchor())?),
            None => gone.push(chunk),
        }
    }
    Ok((kept, gone))
}

/// Name the parts of `copied`, write them, and give the drawing to the sheet's plan, which writes it with the charts and
/// slicers made this session.
pub(super) fn write(
    writer: &mut PackageWriter<'_>,
    copied: CopiedDrawing,
    plan: &mut SheetPlanCharts,
    taken: &mut HashSet<String>,
) {
    let names: Vec<String> = copied
        .parts
        .iter()
        .map(|p| free_name(&p.origin, taken))
        .collect();
    let rels_of = |base: &str, rels: &[CopiedRel]| {
        let mut out = RelSet::new();
        for CopiedRel { rel, to } in rels {
            let target = match to {
                Goes::AsWritten => rel.target.clone(),
                Goes::Shared(part) => relative_target(base, part),
                Goes::Own(at) => relative_target(base, &names[*at]),
            };
            let mode = match to {
                Goes::AsWritten => rel.mode,
                _ => RelMode::Internal,
            };
            out.keep(&Relationship {
                target,
                mode,
                ..rel.clone()
            });
        }
        out
    };
    let drawing_rels = rels_of(plan.drawing_part(), &copied.rels);
    plan.start_from(copied.xml, drawing_rels);
    for (part, name) in copied.parts.into_iter().zip(&names) {
        if !part.rels.is_empty() {
            let rels = rels_of(name, &part.rels);
            writer.add_text(relationships_part_for(name), rels.xml(), None);
        }
        let mut new = PartWrite::bytes(part.data);
        if let Some(ct) = part.content_type {
            new = new.with_content_type(ct);
        }
        writer.add(name.as_str(), new);
    }
}

/// A name no part has, beside `origin` and like it: `xl/charts/chart1.xml` gives `xl/charts/chart2.xml`.
fn free_name(origin: &str, taken: &mut HashSet<String>) -> String {
    let file = origin.rfind('/').map_or(0, |i| i + 1);
    let dot = origin[file..].rfind('.').map_or(origin.len(), |i| i + file);
    let stem = origin[..dot].trim_end_matches(|c: char| c.is_ascii_digit());
    let mut n = 1;
    loop {
        let name = format!("{stem}{n}{}", &origin[dot..]);
        if taken.insert(name.clone()) {
            return name;
        }
        n += 1;
    }
}
