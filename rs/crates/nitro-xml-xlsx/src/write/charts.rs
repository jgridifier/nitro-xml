// SPDX-License-Identifier: MIT
//! Save charts made by Insert Chart (#606): chart parts, drawing anchors and their relationships.

use std::collections::{HashMap, HashSet};

use nitro_xml_opc::opc::{relationship_types as rt, relationships_part_for, Package, Relationship};
use nitro_xml_opc::write::PackageWriter;

use crate::edit::chart::{chart_space_xml, InsertedChart};
use crate::edit::chart_refs::{anchored_chunk, map_anchors, settle_anchor_chunk};
use crate::edit::XlsxHost;
use crate::model::{DrawingAnchor, DrawingMarker, DrawingObject};

use super::sheet_source::SheetSources;
use super::xml_out::{escape_attr, relative_target, XML_HEADER};
use super::{internal_target, owned_rels, part_text, RelSet};

const CT_CHART: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
const CT_DRAWING: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";
const NS_XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// What the source package already holds for one chart-bearing sheet.
pub(super) struct SheetSource {
    sheet_rels: Vec<Relationship>,
    /// `(part, xml, rels)` of the sheet's existing drawing.
    drawing: Option<(String, String, Vec<Relationship>)>,
}

/// The carried drawing part of the sheet whose XML is `sheet_xml`: `(part, text, relationships)`.
pub(super) fn source_drawing(
    package: &mut Package<'_>,
    part: &str,
    sheet_xml: &str,
    sheet_rels: &[Relationship],
) -> Result<Option<(String, String, Vec<Relationship>)>, String> {
    let Some(rid) = drawing_rid(sheet_xml) else {
        return Ok(None);
    };
    let rel = sheet_rels
        .iter()
        .find(|r| r.id == rid)
        .ok_or_else(|| format!("{part} drawing {rid} has no relationship"))?;
    let target =
        internal_target(part, rel).ok_or_else(|| format!("{part} drawing {rid} is external"))?;
    let dxml = part_text(package, Some(&target))?
        .ok_or_else(|| format!("drawing part {target} is missing"))?;
    let drels = owned_rels(package, &target)?;
    Ok(Some((target, dxml, drels)))
}

/// The carried drawing part of a sheet whose charts moved or went.
pub(super) struct Settled {
    pub part: String,
    pub xml: String,
    /// Its relationships, when a chart was deleted.
    rels: Option<Vec<Relationship>>,
    /// The parts of the deleted charts.
    gone: Vec<String>,
}

/// The relationship id a chart's anchor names its part by.
pub(super) fn chart_rid(chunk: &str) -> Option<&str> {
    let at = chunk.find("chart\"")?;
    let tag = chunk[at..].find("chart ").map(|i| at + i)?;
    let end = chunk[tag..].find('>')? + tag;
    let id = chunk[tag..end].find(":id=\"")? + tag + 5;
    Some(&chunk[id..id + chunk[id..end].find('"')?])
}

/// Everything a deleted chart had to itself: its part and the style, colour and data parts only it names.
fn parts_of_chart(package: &mut Package<'_>, part: &str) -> Result<Vec<String>, String> {
    let mut out = vec![part.to_owned()];
    for rel in owned_rels(package, part)? {
        let beside = [
            "/chartStyle",
            "/chartColorStyle",
            "/chartUserShapes",
            "/themeOverride",
        ];
        if beside.iter().any(|t| rel.type_.ends_with(t)) {
            out.extend(internal_target(part, &rel));
        }
    }
    Ok(out)
}

/// For every sheet whose rows or columns were shifted this session, or that holds a chart of the file a command moved or
/// deleted: the carried drawing part with its chart anchors where they are now, by sheet index. Sheets whose anchors do
/// not move are left out.
pub(super) fn shifted_drawings(
    package: &mut Package<'_>,
    host: &XlsxHost,
    sheet_sources: &SheetSources<'_>,
) -> Result<HashMap<usize, Settled>, String> {
    let mut out = HashMap::new();
    for (index, sheet) in host.sheets.iter().enumerate() {
        let shifts: Vec<_> = host
            .axis_shifts
            .iter()
            // A block move leaves a chart's box where it is (its data is checked by the move itself).
            .filter(|rec| rec.sheet as usize == index && rec.rect.is_none())
            .map(|rec| crate::edit::shift::BandedShift {
                shift: crate::edit::shift::AxisShift {
                    axis: if rec.row {
                        crate::edit::shift::Axis::Row
                    } else {
                        crate::edit::shift::Axis::Col
                    },
                    at: rec.at,
                    count: rec.count,
                },
                band: rec.band,
                rect: None,
            })
            .collect();
        let deleted = host.file_charts.removed_from(sheet.sheet_id);
        let held: HashMap<&str, &DrawingAnchor> = sheet
            .drawings
            .iter()
            .filter_map(|d| match d {
                DrawingObject::Chart {
                    part_name, anchor, ..
                } if host.file_charts.is_changed(part_name) => Some((part_name.as_str(), anchor)),
                _ => None,
            })
            .collect();
        let slicers = super::slicers::boxes(host, index);
        let still =
            shifts.is_empty() && deleted.is_empty() && held.is_empty() && slicers.is_empty();
        let (Some(part), false) = (&sheet.part_name, still) else {
            continue;
        };
        let Some(xml) = sheet_sources.get(part) else {
            continue;
        };
        let rels = owned_rels(package, part)?;
        let Some((drawing, dxml, drels)) = source_drawing(package, part, xml, &rels)? else {
            continue;
        };
        let target = |rid: &str| {
            let rel = drels.iter().find(|r| r.id == rid)?;
            internal_target(&drawing, rel)
        };
        // A chart a command moved stands where the model has it: the shifts before and after are in that already.
        let settled = map_anchors(&dxml, |chunk, _| {
            if let Some(name) = super::slicers::name_in(chunk) {
                return match slicers.get(&name) {
                    None => Ok(None),
                    Some(None) => Ok(Some(String::new())),
                    Some(Some(now)) => anchored_chunk(chunk, now).map(Some),
                };
            }
            let Some(chart) = chart_rid(chunk).and_then(target) else {
                return Ok(None);
            };
            if deleted.contains(&chart.as_str()) {
                return Ok(Some(String::new()));
            }
            match held.get(chart.as_str()) {
                Some(now) if host.file_charts.anchor_at_open(&chart) != Some(*now) => {
                    anchored_chunk(chunk, now).map(Some)
                }
                _ => Ok(None),
            }
        })
        .map_err(|e| format!("{drawing}: {e}"))?;
        let base = settled.as_deref().unwrap_or(&dxml);
        let moved = if shifts.is_empty() {
            None
        } else {
            map_anchors(base, |chunk, one| {
                // The model knows where the slicers it has read are; one it could not read follows the shifts here.
                if super::slicers::name_in(chunk).is_some_and(|n| host.slicers.was_read(&n)) {
                    return Ok(None);
                }
                let chart = chart_rid(chunk).and_then(target);
                if chart.is_some_and(|c| held.contains_key(c.as_str())) {
                    return Ok(None);
                }
                settle_anchor_chunk(chunk, one, &shifts)
            })
            .map_err(|e| format!("{drawing}: {e}"))?
        };
        let Some(xml) = moved.or(settled) else {
            continue;
        };
        let mut gone = Vec::new();
        for chart in &deleted {
            gone.extend(parts_of_chart(package, chart)?);
        }
        let rels = (!deleted.is_empty()).then(|| {
            let lost = |r: &Relationship| {
                internal_target(&drawing, r).is_some_and(|t| deleted.contains(&t.as_str()))
            };
            drels.iter().filter(|r| !lost(r)).cloned().collect()
        });
        out.insert(
            index,
            Settled {
                part: drawing,
                xml,
                rels,
                gone,
            },
        );
    }
    Ok(out)
}

/// Write the drawings of sheets with no chart made this session (`charted` has one, and [`write`] writes its drawing
/// from the same text), and drop the parts of deleted charts.
pub(super) fn write_settled(
    writer: &mut PackageWriter<'_>,
    settled: HashMap<usize, Settled>,
    charted: &HashSet<usize>,
) {
    for (index, s) in settled {
        if !charted.contains(&index) {
            writer.replace(&s.part, s.xml.into_bytes());
            if let Some(source) = &s.rels {
                let mut rels = RelSet::reserving(source);
                source.iter().for_each(|r| rels.keep(r));
                writer.add_text(relationships_part_for(&s.part), rels.xml(), None);
            }
        }
        for part in &s.gone {
            let ct = writer.content_types_mut();
            ct.overrides.remove(&format!("/{part}"));
            writer.remove(part);
            writer.remove(&relationships_part_for(part));
        }
    }
}

/// Read, before the package is dropped, what each charted sheet already has.
pub(super) fn gather(
    package: &mut Package<'_>,
    host: &XlsxHost,
    sheet_sources: &SheetSources<'_>,
    shifted: &HashMap<usize, Settled>,
) -> Result<HashMap<usize, SheetSource>, String> {
    let mut out = HashMap::new();
    let mut indexes = HashSet::new();
    for chart in &host.charts {
        // Deleting a sheet removes its charts, so a chart always has a sheet; never drop one silently.
        let index = host.sheet_index_by_id(chart.sheet_id).ok_or_else(|| {
            format!(
                "chart {} belongs to a sheet that no longer exists",
                chart.id
            )
        })?;
        indexes.insert(index);
    }
    indexes.extend(super::slicers::sheets_with_new(host));
    for index in indexes {
        // A sheet added this session has no part in the source package, hence nothing to carry.
        let Some(part) = host.sheets[index].part_name.clone() else {
            continue;
        };
        let xml = sheet_sources.get(&part).ok_or_else(|| {
            format!("sheet part {part} is missing from the package; its charts cannot be saved")
        })?;
        let sheet_rels = owned_rels(package, &part)?;
        let mut drawing = source_drawing(package, &part, xml, &sheet_rels)?;
        if let (Some((_, dxml, drels)), Some(next)) = (&mut drawing, shifted.get(&index)) {
            dxml.clone_from(&next.xml);
            if let Some(rels) = &next.rels {
                drels.clone_from(rels);
            }
        }
        out.insert(
            index,
            SheetSource {
                sheet_rels,
                drawing,
            },
        );
    }
    Ok(out)
}

fn drawing_rid(sheet_xml: &str) -> Option<String> {
    let chunk = super::fragments::direct_child_xml(sheet_xml)
        .into_iter()
        .find(|(name, _)| name == "drawing")?
        .1;
    let at = chunk.find("id=\"")? + 4;
    let end = chunk[at..].find('"')?;
    Some(chunk[at..at + end].to_owned())
}

/// Names and ids settled before the worksheet XML is rendered.
pub(super) struct SheetPlanCharts {
    sheet_part: String,
    /// Drawing part and whether it is new.
    drawing_part: String,
    drawing_new: bool,
    /// Relationship id the sheet uses for a new drawing.
    pub new_drawing_rid: Option<String>,
    sheet_rels: RelSet,
    sheet_rels_changed: bool,
    drawing_xml: Option<String>,
    drawing_rels: RelSet,
}

impl SheetPlanCharts {
    /// The sheet's relationships, for another part type (tables) that changes them; the chart
    /// writer then writes the changed set.
    pub(super) fn rels_mut(&mut self) -> &mut RelSet {
        self.sheet_rels_changed = true;
        &mut self.sheet_rels
    }

    pub(super) fn drawing_part(&self) -> &str {
        &self.drawing_part
    }

    /// The new drawing of a duplicated sheet starts as `xml`, with the relationships `rels`.
    pub(super) fn start_from(&mut self, xml: String, rels: RelSet) {
        self.drawing_xml = Some(xml);
        self.drawing_rels = rels;
    }
}

pub(super) fn unique_part(taken: &mut HashSet<String>, dir: &str, stem: &str) -> String {
    let mut n = 1;
    loop {
        let name = format!("{dir}/{stem}{n}.xml");
        if taken.insert(name.clone()) {
            return name;
        }
        n += 1;
    }
}

/// Decide part names and relationship ids for the sheet at `index` (written to `sheet_part`).
pub(super) fn plan(
    source: Option<&SheetSource>,
    sheet_part: &str,
    reused: bool,
    taken: &mut HashSet<String>,
) -> SheetPlanCharts {
    let source = source.filter(|_| reused);
    let mut sheet_rels = match source {
        Some(s) => RelSet::reserving(&s.sheet_rels),
        None => RelSet::new(),
    };
    if let Some(s) = source {
        for rel in &s.sheet_rels {
            sheet_rels.keep(rel);
        }
    }
    match source.and_then(|s| s.drawing.as_ref()) {
        Some((part, xml, rels)) => {
            let mut drawing_rels = RelSet::reserving(rels);
            for rel in rels {
                drawing_rels.keep(rel);
            }
            SheetPlanCharts {
                sheet_part: sheet_part.to_owned(),
                drawing_part: part.clone(),
                drawing_new: false,
                new_drawing_rid: None,
                sheet_rels,
                sheet_rels_changed: false,
                drawing_xml: Some(xml.clone()),
                drawing_rels,
            }
        }
        None => {
            let drawing_part = unique_part(taken, "xl/drawings", "drawing");
            let rid = sheet_rels.add(
                rt::DRAWING,
                relative_target(sheet_part, &drawing_part),
                false,
            );
            SheetPlanCharts {
                sheet_part: sheet_part.to_owned(),
                drawing_part,
                drawing_new: true,
                new_drawing_rid: Some(rid),
                sheet_rels,
                sheet_rels_changed: true,
                drawing_xml: None,
                drawing_rels: RelSet::new(),
            }
        }
    }
}

pub(super) fn marker_xml(tag: &str, m: &DrawingMarker) -> String {
    format!(
        "<xdr:{tag}><xdr:col>{}</xdr:col><xdr:colOff>{}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:{tag}>",
        m.col, m.col_offset, m.row, m.row_offset
    )
}

fn anchor_xml(chart: &InsertedChart, shape_id: u32, rid: &str) -> Result<String, String> {
    let a = &chart.anchor;
    let to =
        a.to.as_ref()
            .ok_or_else(|| format!("chart {} has no two-cell anchor", chart.id))?;
    Ok(format!(
        "<xdr:twoCellAnchor xmlns:xdr=\"{NS_XDR}\" xmlns:a=\"{NS_A}\">{}{}<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{shape_id}\" name=\"{}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm><a:graphic><a:graphicData uri=\"{NS_C}\"><c:chart xmlns:c=\"{NS_C}\" xmlns:r=\"{NS_R}\" r:id=\"{rid}\"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor>",
        marker_xml("from", &a.from),
        marker_xml("to", to),
        escape_attr(&chart.display_name()),
    ))
}

/// Highest `cNvPr id` already in a drawing part.
fn max_shape_id(xml: &str) -> u32 {
    let mut max = 0;
    let mut rest = xml;
    while let Some(at) = rest.find("cNvPr ") {
        rest = &rest[at + 6..];
        let tag_end = rest.find('>').unwrap_or(rest.len());
        if let Some(i) = rest[..tag_end]
            .find(" id=\"")
            .map(|i| i + 5)
            .or_else(|| rest[..tag_end].starts_with("id=\"").then_some(4))
        {
            let digits: String = rest[i..tag_end]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(id) = digits.parse::<u32>() {
                max = max.max(id);
            }
        }
    }
    max
}

/// Write the chart parts, the drawing, and the relationships for one sheet.
pub(super) fn write(
    writer: &mut PackageWriter<'_>,
    mut plan: SheetPlanCharts,
    charts: &[&InsertedChart],
    host: &XlsxHost,
    index: usize,
    taken: &mut HashSet<String>,
) -> Result<(), String> {
    let sheet = &host.sheets[index];
    let first_shape = plan.drawing_xml.as_deref().map_or(1, max_shape_id) + 1;
    let mut anchors = String::new();
    for (shape_id, chart) in (first_shape..).zip(charts) {
        let cpart = unique_part(taken, "xl/charts", "chart");
        writer.add_text(
            &cpart,
            chart_space_xml(&host.sheets, sheet, chart),
            Some(CT_CHART),
        );
        let rid = plan.drawing_rels.add(
            rt::CHART,
            relative_target(&plan.drawing_part, &cpart),
            false,
        );
        anchors.push_str(&anchor_xml(chart, shape_id, &rid)?);
    }
    let next_shape = first_shape + charts.len() as u32;
    for (shape_id, slicer) in (next_shape..).zip(super::slicers::new_on(host, index)) {
        anchors.push_str(&super::slicers::anchor_xml(host, slicer, shape_id)?);
    }
    let xml = match plan.drawing_xml.take() {
        Some(src) => match src.rfind("</").filter(|&i| src[i..].contains("wsDr")) {
            Some(close) => format!("{}{anchors}{}", &src[..close], &src[close..]),
            // An empty drawing is written as a self-closing root: `<xdr:wsDr .../>`.
            None => {
                let open = src
                    .trim_end()
                    .strip_suffix("/>")
                    .filter(|head| head.contains("wsDr"))
                    .ok_or_else(|| format!("{} has no wsDr root", plan.drawing_part))?;
                let tag = open[open.rfind('<').map_or(0, |i| i + 1)..]
                    .split_whitespace()
                    .next()
                    .ok_or_else(|| format!("{} has no wsDr root", plan.drawing_part))?;
                format!("{open}>{anchors}</{tag}>")
            }
        },
        None => format!(
            "{XML_HEADER}<xdr:wsDr xmlns:xdr=\"{NS_XDR}\" xmlns:a=\"{NS_A}\">{anchors}</xdr:wsDr>"
        ),
    };
    writer.add_text(&plan.drawing_part, xml, Some(CT_DRAWING));
    writer.add_text(
        relationships_part_for(&plan.drawing_part),
        plan.drawing_rels.xml(),
        None,
    );
    if plan.sheet_rels_changed || plan.drawing_new {
        writer.add_text(
            relationships_part_for(&plan.sheet_part),
            plan.sheet_rels.xml(),
            None,
        );
    }
    Ok(())
}
