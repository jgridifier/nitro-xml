// SPDX-License-Identifier: MIT
//! Slicers (#1466): the filter buttons that stand beside a table or a PivotTable.
//!
//! A slicer is three things in the file: its look (`xl/slicers/slicerN.xml`), what it filters
//! (`xl/slicerCaches/slicerCacheN.xml`) and its box on the sheet (a graphic frame of the drawing that names it). They are
//! read into one [`Slicer`], which is a drawing of its sheet. The buttons and which of them are pressed are not kept
//! here: they are worked out from the cells and the filter ([`crate::edit::slicers`]).

use std::collections::HashMap;

use nitro_xml_opc::opc::{relationship_types as rt, Package};
use nitro_xml_opc::xml::{parse_xml_str, Element};

use crate::model::{ActiveWorksheet, DrawingAnchor, DrawingMarker, EditAs};
use crate::table::{live_tables, Table};
use crate::view::sheets_ref::AllSheetsRef;
use crate::xml_util::{att, bool_attr_or, elements};

pub const NS_X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";
pub const NS_X15: &str = "http://schemas.microsoft.com/office/spreadsheetml/2010/11/main";
pub const REL_SLICER: &str = "http://schemas.microsoft.com/office/2007/relationships/slicer";
pub const REL_SLICER_CACHE: &str =
    "http://schemas.microsoft.com/office/2007/relationships/slicerCache";
/// `graphicData/@uri` of a slicer's frame, and the namespace of the element in it.
pub const NS_DRAWING_SLICER: &str = "http://schemas.microsoft.com/office/drawing/2010/slicer";

/// The height of a button when a file or a command gives none, in EMU.
pub const ROW_HEIGHT: i64 = 251_883;

/// What the buttons filter.
#[derive(Debug, Clone, PartialEq)]
pub enum SlicerSource {
    /// A table, by its workbook-wide id, and the id (`tableColumn/@id`) of the column.
    Table { table: u32, column: u32 },
    /// A field of PivotTables.
    Pivot(PivotLink),
}

/// What a slicer of PivotTables filters, and what its cache says of the buttons.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PivotLink {
    /// The PivotTables (id of their sheet, name) it filters together; they share their data.
    pub tables: Vec<(u32, String)>,
    pub field: String,
    /// The number the file gives their data for slicers.
    pub cache_id: Option<u32>,
    /// The buttons as the file has them: which item of the data, pressed, with rows left. They hold until the PivotTable
    /// is worked out here.
    pub seen: Vec<(u32, bool, bool)>,
    /// "Hide items with no data".
    pub hide_no_data: bool,
    /// "Show items deleted from the data source", kept as it came.
    pub show_missing: bool,
}

/// What becomes of a button whose rows another filter hides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrossFilter {
    /// Dimmed, after the others.
    #[default]
    Last,
    /// Dimmed, in its place.
    InPlace,
    /// Looks like the others.
    Off,
}

impl CrossFilter {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Last => "showItemsWithDataAtTop",
            Self::InPlace => "showItemsWithNoData",
            Self::Off => "none",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Last, Self::InPlace, Self::Off]
            .into_iter()
            .find(|c| c.as_str() == s)
    }
}

/// One slicer of a sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Slicer {
    /// Unique in the workbook: the drawing names the slicer by it.
    pub name: String,
    /// The name of its cache; slicers that share one are pressed together.
    pub cache: String,
    pub source: SlicerSource,
    pub caption: String,
    pub show_caption: bool,
    pub columns: u32,
    /// `SlicerStyleLight1` and so on; `None` is the workbook's default.
    pub style: Option<String>,
    /// Height of a button, in EMU.
    pub row_height: i64,
    pub descending: bool,
    pub cross_filter: CrossFilter,
    /// Attributes kept as they came: the first button shown, the level, the lock and the custom-list sort.
    pub start_item: Option<u32>,
    pub level: u32,
    pub locked: bool,
    pub custom_list_sort: bool,
    /// Stable id of the sheet it stands on (0 until an edit session has it).
    pub sheet_id: u32,
    pub anchor: DrawingAnchor,
    /// The parts it was read from; `None` when it was made here.
    pub part: Option<String>,
    pub cache_part: Option<String>,
}

impl Slicer {
    pub fn is_pivot(&self) -> bool {
        self.pivot().is_some()
    }

    pub fn pivot(&self) -> Option<&PivotLink> {
        match &self.source {
            SlicerSource::Pivot(link) => Some(link),
            SlicerSource::Table { .. } => None,
        }
    }
}

/// The PivotTables a slicer filters, as the index of their sheet and their place on it. The ones that are gone, or have
/// lost the field, are left out.
pub fn pivots_of(sheets: AllSheetsRef<'_>, link: &PivotLink) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (id, name) in &link.tables {
        for i in 0..sheets.len() {
            let Some(sheet) = sheets.get(i).filter(|s| s.sheet_id == *id) else {
                continue;
            };
            let at = sheet.pivot_tables.iter().position(|p| {
                p.name == *name
                    && match &p.def {
                        Ok(def) => def.fields.contains(&link.field),
                        Err(_) => p.listed.contains_key(&link.field),
                    }
            });
            out.extend(at.map(|at| (i, at)));
        }
    }
    out
}

/// Whether what a slicer filters is still in the workbook; one that lost it is not drawn and not saved.
pub fn is_live(sheets: AllSheetsRef<'_>, slicer: &Slicer) -> bool {
    match slicer.pivot() {
        Some(link) => !pivots_of(sheets, link).is_empty(),
        None => table_of(sheets, slicer).is_some(),
    }
}

/// The table a slicer filters: the index of its sheet, the table and the offset of the column in it. `None` once the
/// table or the column is gone; such a slicer is not drawn and not saved.
pub fn table_of<'a>(
    sheets: AllSheetsRef<'a>,
    slicer: &Slicer,
) -> Option<(usize, &'a ActiveWorksheet, &'a Table, u32)> {
    let SlicerSource::Table { table, column } = slicer.source else {
        return None;
    };
    (0..sheets.len()).find_map(|i| {
        let sheet = sheets.get(i)?;
        let t = live_tables(sheet).find(|t| t.id == table)?;
        let at = t.column_ids.iter().position(|c| *c == column)?;
        Some((i, sheet, t, at as u32))
    })
}

/// The name of the slicer a drawing's frame shows, wherever in `content` the frame is.
pub fn slicer_name(content: &Element) -> Option<&str> {
    if content.local == "slicer" && content.ns.as_deref() == Some(NS_DRAWING_SLICER) {
        return att(Some(content), "name");
    }
    elements(content).find_map(slicer_name)
}

struct Cache {
    part: String,
    source: SlicerSource,
    descending: bool,
    cross_filter: CrossFilter,
    custom_list_sort: bool,
}

/// What the slicers of PivotTables filter, workbook-wide. The error says, after "because", what this module can't read.
pub fn pivot_links(pkg: &mut Package) -> Result<Vec<PivotLink>, String> {
    let has = |pkg: &Package, dir: &str| pkg.part_names().any(|n| n.contains(dir));
    if has(pkg, "timelineCaches/") {
        return Err("the workbook has a timeline".to_owned());
    }
    if !has(pkg, "slicerCaches/") {
        return Ok(Vec::new());
    }
    let unread = || "one of the workbook's slicers can't be read".to_owned();
    let book = pkg.target_of_type("", rt::OFFICE_DOCUMENT).ok().flatten();
    let book = book.ok_or_else(unread)?;
    let mut out = Vec::new();
    for part in parts_of_type(pkg, &book, REL_SLICER_CACHE) {
        let doc = text_of(pkg, &part).and_then(|x| parse_xml_str(&x).ok());
        let cache = doc.and_then(|d| read_cache(&part, &d.root));
        if let SlicerSource::Pivot(link) = cache.ok_or_else(unread)?.source {
            out.push(link);
        }
    }
    Ok(out)
}

fn text_of(pkg: &mut Package, part: &str) -> Option<String> {
    nitro_xml_opc::opc::repair::ok_or_note(part, pkg.text(part)).map(str::to_owned)
}

fn parts_of_type(pkg: &mut Package, from: &str, kind: &str) -> Vec<String> {
    let rels: Vec<_> = match pkg.rels(from) {
        Ok(m) => m.values().filter(|r| r.type_ == kind).cloned().collect(),
        Err(_) => return Vec::new(),
    };
    rels.iter().filter_map(|r| pkg.target(from, r)).collect()
}

fn find<'a>(from: &'a Element, local: &str) -> Option<&'a Element> {
    elements(from).find_map(|e| {
        if e.local == local {
            Some(e)
        } else {
            find(e, local)
        }
    })
}

fn num<T: std::str::FromStr>(e: &Element, name: &str) -> Option<T> {
    att(Some(e), name)?.trim().parse().ok()
}

/// A cache of a kind this module knows; `None` for a data-model (OLAP) one.
fn read_cache(part: &str, root: &Element) -> Option<Cache> {
    let sorted = |e: &Element| {
        (
            att(Some(e), "sortOrder") == Some("descending"),
            att(Some(e), "crossFilter")
                .and_then(CrossFilter::parse)
                .unwrap_or_default(),
            bool_attr_or(Some(e), "customListSort", true),
        )
    };
    let (source, at) = if let Some(t) = find(root, "tableSlicerCache") {
        let source = SlicerSource::Table {
            table: num(t, "tableId")?,
            column: num(t, "column")?,
        };
        (source, t)
    } else {
        let tab = find(root, "tabular")?;
        let tables = find(root, "pivotTables")?;
        let link = PivotLink {
            tables: elements(tables)
                .filter_map(|p| Some((num(p, "tabId")?, att(Some(p), "name")?.to_owned())))
                .collect(),
            field: att(Some(root), "sourceName")?.to_owned(),
            cache_id: num(tab, "pivotCacheId"),
            seen: find(tab, "items")
                .into_iter()
                .flat_map(elements)
                .filter_map(|i| {
                    let is = |k: &str| bool_attr_or(Some(i), k, false);
                    Some((num(i, "x")?, is("s"), !is("nd")))
                })
                .collect(),
            hide_no_data: find(root, "slicerCacheHideItemsWithNoData").is_some(),
            show_missing: bool_attr_or(Some(tab), "showMissing", true),
        };
        (SlicerSource::Pivot(link), tab)
    };
    let (descending, cross_filter, custom_list_sort) = sorted(at);
    Some(Cache {
        part: part.to_owned(),
        source,
        descending,
        cross_filter,
        custom_list_sort,
    })
}

/// The slicers of a worksheet by name, without their boxes (those are in the drawing).
pub fn read_slicers(pkg: &mut Package, worksheet_part: &str) -> HashMap<String, Slicer> {
    let mut out = HashMap::new();
    let parts = parts_of_type(pkg, worksheet_part, REL_SLICER);
    if parts.is_empty() {
        return out;
    }
    let Some(book) = pkg.target_of_type("", rt::OFFICE_DOCUMENT).ok().flatten() else {
        return out;
    };
    let mut caches = HashMap::new();
    for part in parts_of_type(pkg, &book, REL_SLICER_CACHE) {
        let Some(doc) = text_of(pkg, &part).and_then(|x| parse_xml_str(&x).ok()) else {
            continue;
        };
        if let (Some(name), Some(c)) = (att(Some(&doc.root), "name"), read_cache(&part, &doc.root))
        {
            caches.insert(name.to_owned(), c);
        }
    }
    for part in parts {
        let Some(doc) = text_of(pkg, &part).and_then(|x| parse_xml_str(&x).ok()) else {
            continue;
        };
        for e in elements(&doc.root).filter(|e| e.local == "slicer") {
            let text = |k: &str| att(Some(e), k).map(str::to_owned);
            let (Some(name), Some(cache)) = (text("name"), text("cache")) else {
                continue;
            };
            let Some(c) = caches.get(&cache) else {
                continue;
            };
            out.insert(
                name.clone(),
                Slicer {
                    caption: text("caption").unwrap_or_else(|| name.clone()),
                    name,
                    cache,
                    source: c.source.clone(),
                    show_caption: bool_attr_or(Some(e), "showCaption", true),
                    columns: num(e, "columnCount").unwrap_or(1).clamp(1, 20_000),
                    style: text("style"),
                    row_height: num(e, "rowHeight").filter(|h| *h > 0).unwrap_or(ROW_HEIGHT),
                    descending: c.descending,
                    cross_filter: c.cross_filter,
                    start_item: num(e, "startItem"),
                    level: num(e, "level").unwrap_or(0),
                    locked: bool_attr_or(Some(e), "lockedPosition", false),
                    custom_list_sort: c.custom_list_sort,
                    sheet_id: 0,
                    anchor: DrawingAnchor {
                        from: DrawingMarker::default(),
                        to: None,
                        ext: None,
                        edit_as: EditAs::OneCell,
                    },
                    part: Some(part.clone()),
                    cache_part: Some(c.part.clone()),
                },
            );
        }
    }
    out
}
