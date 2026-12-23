// SPDX-License-Identifier: MIT
//! Charts from the file that changed this session (#1449), at save time: the chart part is rewritten in place, and the
//! workbook embedded beside it gets the new numbers. A part that more than one chart shows (a copied chart or slide)
//! stays as it is and the changed chart gets a part of its own, as PowerPoint gives every chart.

use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;
use nitro_xml_opc::chart::{add_data_sheet, data_cells, patch_workbook, sheet_count, ChartData};
use nitro_xml_opc::opc::{relationships_part_for, Package, RelMode, Relationship};

use super::comments_xml::resolve;
use super::pictures::{alloc_numbered, rels_xml, PlannedPicture};
use crate::edit::chart::{FileChart, NewChart, CHART_CT, CHART_REL, XLSX_CT};
use crate::edit::host::{EditableElement, EditableSlide, PptxHost};

/// Whether another chart of the deck shows the same part as `el` does.
fn shared(
    host: &PptxHost,
    slide: &EditableSlide,
    el: &EditableElement,
    file: &FileChart,
    pkg: &mut Package<'_>,
) -> Result<bool, String> {
    let users = host
        .slides
        .iter()
        .flat_map(|s| crate::edit::host::walk_elements(&s.elements))
        .filter(|e| e.file_chart.as_ref().is_some_and(|f| f.part == file.part))
        .count();
    if users > 1 || el.clone_xml || el.xml_share_of.is_some() || !slide.path.starts_with("ppt/") {
        return Ok(true);
    }
    // A chart in a group, a layout or a deleted slide's part names it too.
    let mut named = 0;
    let parts: Vec<String> = pkg
        .part_names()
        .filter(|n| n.starts_with("ppt/slide") && n.ends_with(".xml"))
        .map(str::to_owned)
        .collect();
    for part in parts {
        let Ok(rels) = pkg.rels(&part) else { continue };
        named += rels
            .values()
            .filter(|r| r.type_ == CHART_REL && resolve(&part, &r.target) == file.part)
            .count();
    }
    Ok(named > 1)
}

struct Rewritten {
    chart: Vec<u8>,
    /// The embedded workbook, when its cells changed.
    book: Option<Vec<u8>>,
}

fn rewrite(file: &FileChart, xml: &str, book: Option<&[u8]>) -> Result<Rewritten, String> {
    let Some(data) = &file.data else {
        return Ok(Rewritten {
            chart: file.apply(xml, None)?.into_bytes(),
            book: None,
        });
    };
    let Some(book) = book else {
        return Ok(Rewritten {
            chart: file.apply(xml, None)?.into_bytes(),
            book: None,
        });
    };
    if let Some(cells) = data_cells(xml, data)? {
        if cells.is_empty() {
            return Ok(Rewritten {
                chart: file.apply(xml, None)?.into_bytes(),
                book: None,
            });
        }
        if let Ok(next) = patch_workbook(book, &cells) {
            return Ok(Rewritten {
                chart: file.apply(xml, None)?.into_bytes(),
                book: Some(next),
            });
        }
    }
    // Another shape of data: a sheet laid out for it. PowerPoint's own workbook holds nothing but the chart's numbers;
    // a bigger one keeps its sheets.
    let (next, sheet) = match sheet_count(book) {
        Ok(n) if n > 1 => add_data_sheet(book, data)?,
        _ => (fresh_book(data)?, "Sheet1".to_owned()),
    };
    Ok(Rewritten {
        chart: file.apply(xml, Some(&sheet))?.into_bytes(),
        book: Some(next),
    })
}

fn fresh_book(data: &ChartData) -> Result<Vec<u8>, String> {
    NewChart {
        kind: "column".into(),
        title: None,
        categories: data.categories.clone(),
        series: data.series.clone(),
        look: Default::default(),
    }
    .workbook()
}

/// The parts to replace for the charts of `slide` that changed. A chart that needs a part of its own is added to
/// `planned` instead, and `map` then holds its new relationship, which the slide's `c:chart` takes.
pub(super) fn plan(
    host: &PptxHost,
    slide: &EditableSlide,
    rels: &IndexMap<String, Relationship>,
    pkg: &mut Package<'_>,
    used_parts: &mut BTreeSet<String>,
    map: &mut HashMap<String, String>,
    planned: &mut Vec<PlannedPicture>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    for el in crate::edit::host::walk_elements(&slide.elements) {
        let Some(file) = el.file_chart.as_ref().filter(|f| f.is_changed()) else {
            continue;
        };
        let xml = pkg
            .text(&file.part)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("missing chart part {}", file.part))?
            .to_owned();
        let mut chart_rels = pkg.rels(&file.part).map_err(|e| e.to_string())?.clone();
        let book_rel = chart_rels
            .values()
            .find(|r| {
                r.mode != RelMode::External
                    && r.type_.ends_with("/package")
                    && xml.contains(&format!("\"{}\"", r.id))
            })
            .cloned();
        let book_part = book_rel.as_ref().map(|r| resolve(&file.part, &r.target));
        let book = match &book_part {
            Some(part) => pkg.read(part).map_err(|e| e.to_string())?,
            None => None,
        };
        let new = rewrite(file, &xml, book.as_deref())?;
        let excel = |part: &str| part.to_ascii_lowercase().ends_with(".xlsx");
        if !shared(host, slide, el, file, pkg)? {
            out.push((file.part.clone(), new.chart));
            if let (Some(part), Some(bytes)) = (book_part, new.book) {
                out.push((part, bytes));
            }
            continue;
        }
        let mut next = 1u32;
        for id in rels.keys().map(String::as_str).chain(
            planned
                .iter()
                .flat_map(|p| std::iter::once(&p.rel_id).chain(p.also.iter().map(|(id, _)| id)))
                .map(String::as_str),
        ) {
            if let Some(n) = id.strip_prefix("rId").and_then(|n| n.parse::<u32>().ok()) {
                next = next.max(n + 1);
            }
        }
        let rel_id = format!("rId{next}");
        let part_name = alloc_numbered(used_parts, "ppt/charts/chart", ".xml");
        let mut extra = Vec::new();
        // Its own workbook too: Edit Data on one copy must not change the other.
        if let (Some(rel), Some(part), Some(bytes)) = (book_rel, book_part, new.book.or(book)) {
            if excel(&part) {
                let name = alloc_numbered(
                    used_parts,
                    "ppt/embeddings/Microsoft_Excel_Worksheet",
                    ".xlsx",
                );
                if let Some(own) = chart_rels.get_mut(&rel.id) {
                    own.target = format!("/{name}");
                }
                extra.push((name, bytes, Some(XLSX_CT)));
            }
        }
        // The chart sits in ppt/charts now, wherever the first one was.
        for r in chart_rels.values_mut() {
            if r.mode != RelMode::External && !r.target.starts_with('/') {
                r.target = format!("/{}", resolve(&file.part, &r.target));
            }
        }
        if !chart_rels.is_empty() {
            extra.push((
                relationships_part_for(&part_name),
                rels_xml(&chart_rels).into_bytes(),
                None,
            ));
        }
        map.insert(el.id.clone(), rel_id.clone());
        planned.push(PlannedPicture {
            rel_id,
            part_name,
            bytes: new.chart,
            content_type: CHART_CT,
            rel_type: CHART_REL,
            extra,
            also: Vec::new(),
        });
    }
    Ok(out)
}
