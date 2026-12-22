// SPDX-License-Identifier: MIT
//! Read-only PivotTable definitions: the layout facts needed to show a pivot the way Excel does.
//!
//! The cells of a pivot are stored in the sheet as cached values and are shown as they are. This
//! module reads `xl/pivotTables/pivotTableN.xml` (and the field names of its cache definition)
//! to know which cells are header band, row labels, subtotals and grand totals, then
//! [`super::pivot_style`] turns that into the built-in PivotTable style. The parts of a PivotTable no
//! command changed are not rewritten, so save keeps them byte for byte. What it takes to work one out
//! again is in [`crate::pivot_xml::PivotDef`]; the commands are in `edit::pivots`.

use std::collections::BTreeMap;
use std::sync::Arc;

use nitro_xml_opc::edit::EditError;
use nitro_xml_opc::opc::{relationship_types, Package};
use nitro_xml_opc::xml::{parse_xml_str, Document, Element};

use crate::address::parse_range;
use crate::edit::shift::{shift_range, Axis, AxisShift};
use crate::model::{ActiveWorksheet, CellRange};
use crate::pivot_engine::{CacheField, PivotCache};
use crate::pivot_style::{look_for_style, PivotLook};
use crate::pivot_xml::{custom_formats, listed_items, read_def, PivotDef};
use crate::xml_util::{att, bool_attr_or, x_children, x_first};

/// Stable code of the refusal for an edit that lands inside a PivotTable.
pub const PIVOT_CELL_READ_ONLY: &str = "pivot_cell_read_only";
/// Refusal codes of this module, for hosts that map an error string back to its code.
pub const PIVOT_REFUSAL_CODES: &[&str] = &[PIVOT_CELL_READ_ONLY, PIVOT_WOULD_MOVE];
/// Stable code of the refusal for a structural edit that would move or cut through a PivotTable.
pub const PIVOT_WOULD_MOVE: &str = "pivot_would_move";
/// Excel's own wording for a change that would affect a PivotTable.
pub const PIVOT_WOULD_MOVE_MESSAGE: &str =
    "We can't make this change for the selected cells because it will affect a PivotTable.";
/// Excel's own wording for typing into a PivotTable.
pub const PIVOT_READ_ONLY_MESSAGE: &str = "We can't change this part of the PivotTable.";

/// How the row fields of a pivot share columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PivotLayout {
    /// All row fields in the first column, one indent level per field.
    Compact,
    /// One column per row field, subtotals above their items.
    Outline,
    /// One column per row field, subtotals below their items.
    Tabular,
}

/// What a `rowItems` / `colItems` entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// An item of a field (the default).
    Data,
    /// A subtotal of a field (`t="default"`, `sum`, `avg`, ...).
    Subtotal,
    /// The grand total (`t="grand"`).
    Grand,
    /// A blank separator row (`t="blank"`).
    Blank,
}

/// One entry of `rowItems` or `colItems`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PivotItem {
    pub kind: ItemKind,
    /// Field depth: the `r` attribute (members repeated from the item above).
    pub depth: u32,
    /// The item is collapsed (`sd="0"` on its field item), so its children are not listed.
    pub collapsed: bool,
    /// The entry names an item plus a data field (`<x/><x/>`): it carries a value, not children.
    pub with_data_field: bool,
}

/// `pivotTableStyleInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PivotStyleInfo {
    pub name: Option<String>,
    pub show_row_headers: bool,
    pub show_col_headers: bool,
    pub show_row_stripes: bool,
    pub show_col_stripes: bool,
    pub show_last_column: bool,
}

/// A PivotTable as laid out on its sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotTable {
    pub name: String,
    /// `location/@ref`: the body only (report filters sit above it).
    pub location: CellRange,
    /// Offset of the first data row from `location` top; rows before it are the header band.
    pub first_data_row: u32,
    /// Offset of the first data column from `location` left; columns before it are row labels.
    pub first_data_col: u32,
    /// Report-filter rows above the body (`rowPageCount`) and filter columns pairs (`colPageCount`).
    pub row_page_count: u32,
    pub col_page_count: u32,
    pub layout: PivotLayout,
    /// `indent`: characters of indent per level in compact form.
    pub indent: u32,
    /// `showDrill`: expand/collapse buttons beside row items.
    pub show_drill: bool,
    pub row_caption: Option<String>,
    pub col_caption: Option<String>,
    /// Number of real row fields (the `-2` data-field marker excluded) and column fields.
    pub row_field_count: u32,
    pub col_field_count: u32,
    pub row_items: Vec<PivotItem>,
    pub col_items: Vec<PivotItem>,
    pub style: PivotStyleInfo,
    /// Resolved built-in style; `None` when the pivot names no built-in style.
    pub look: Option<PivotLook>,
    /// Captions of the value fields (`dataField/@name`).
    pub data_fields: Vec<String>,
    /// Page (report filter) field indexes into `pivotFields`.
    pub page_fields: Vec<u32>,
    /// Name of each `pivotFields` entry (the pivot's own caption, else the cache field name).
    pub field_names: Vec<String>,
    /// Row-field index (into `pivotFields`) per row-field level; `None` for the data-field marker.
    pub row_fields: Vec<Option<u32>>,
    /// What the engine works it out from; `Err` says (after "because") what it does not do.
    pub def: Result<Arc<PivotDef>, String>,
    /// The rows it was last worked out from here; `None` until it is.
    pub cache: Option<Arc<PivotCache>>,
    /// The package parts it was read from; `None` for one made this session.
    pub part: Option<String>,
    pub cache_part: Option<String>,
    /// Worked out this session: save writes its parts.
    pub authored: bool,
    /// The items the file lists for each field a slicer filters by.
    pub listed: BTreeMap<String, CacheField>,
}

/// What a cell is inside a pivot, from its position alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PivotCellRole {
    /// Inside the column-header band (rows above the first data row).
    pub header: bool,
    /// The last row of the header band (the rule under the header sits here).
    pub last_header_row: bool,
    /// In the row-label columns.
    pub label_col: bool,
    /// Index into `row_items` of the row, when the row is a data-region row.
    pub row_item: Option<usize>,
    /// Index into `col_items` of the column, when the column is a data-region column.
    pub col_item: Option<usize>,
    /// Row offset inside the data region (stripe parity), when below the header band.
    pub data_row: Option<u32>,
    /// Column offset inside the data region (stripe parity), when right of the row labels.
    pub data_col: Option<u32>,
    pub on_top_edge: bool,
    pub on_bottom_edge: bool,
    pub on_left_edge: bool,
    pub on_right_edge: bool,
}

/// The two header-caption cells of a compact pivot and what they say when the sheet has no text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PivotCaption {
    pub row: u32,
    pub col: u32,
    pub text: String,
}

impl PivotTable {
    pub fn contains(&self, row: u32, col: u32) -> bool {
        let r = &self.location;
        row >= r.start.row && row <= r.end.row && col >= r.start.col && col <= r.end.col
    }

    /// The report-filter block above the body (label and value cells), if the pivot has page fields.
    pub fn page_area(&self) -> Option<CellRange> {
        if self.row_page_count == 0 || self.col_page_count == 0 {
            return None;
        }
        let top = self.location.start.row;
        let rows = self.row_page_count;
        // The block ends one blank row above the body.
        let end_row = top.checked_sub(2)?;
        let start_row = (end_row + 1).checked_sub(rows)?;
        Some(CellRange {
            start: crate::model::CellAddress {
                row: start_row,
                col: self.location.start.col,
            },
            end: crate::model::CellAddress {
                row: end_row,
                col: self.location.start.col + self.col_page_count * 2 - 1,
            },
        })
    }

    pub fn contains_page_area(&self, row: u32, col: u32) -> bool {
        self.page_area().is_some_and(|a| {
            row >= a.start.row && row <= a.end.row && col >= a.start.col && col <= a.end.col
        })
    }

    pub fn role(&self, row: u32, col: u32) -> Option<PivotCellRole> {
        if !self.contains(row, col) {
            return None;
        }
        let r = &self.location;
        let dr = row - r.start.row;
        let dc = col - r.start.col;
        let data_row = dr.checked_sub(self.first_data_row);
        let data_col = dc.checked_sub(self.first_data_col);
        let item_at = |items: &[PivotItem], offset: Option<u32>| {
            offset.map(|o| o as usize).filter(|o| *o < items.len())
        };
        Some(PivotCellRole {
            header: dr < self.first_data_row,
            last_header_row: dr + 1 == self.first_data_row,
            label_col: dc < self.first_data_col,
            row_item: item_at(&self.row_items, data_row),
            col_item: item_at(&self.col_items, data_col),
            data_row,
            data_col,
            on_top_edge: row == r.start.row,
            on_bottom_edge: row == r.end.row,
            on_left_edge: col == r.start.col,
            on_right_edge: col == r.end.col,
        })
    }

    /// The column a row label of `depth` sits in.
    pub fn label_column(&self, depth: u32) -> u32 {
        let left = self.location.start.col;
        match self.layout {
            PivotLayout::Compact => left,
            _ => left + depth.min(self.first_data_col.saturating_sub(1)),
        }
    }

    /// Compact form: indent levels the label of `item` takes (the field depth).
    pub fn indent_levels(&self, item: &PivotItem) -> u32 {
        match self.layout {
            PivotLayout::Compact if item.kind == ItemKind::Data => item.depth * self.indent.max(1),
            _ => 0,
        }
    }

    /// The row item at `index` has rows below it (expanded) or hides them (collapsed).
    pub fn has_children(&self, index: usize) -> bool {
        let Some(item) = self.row_items.get(index) else {
            return false;
        };
        if item.kind != ItemKind::Data || item.with_data_field {
            return false;
        }
        item.collapsed
            || self
                .row_items
                .get(index + 1)
                .is_some_and(|next| next.depth > item.depth && next.kind != ItemKind::Grand)
    }

    /// Whether the row item at `index` gets an expand/collapse button, and its state.
    /// `Some(true)` is expanded (a minus), `Some(false)` is collapsed (a plus).
    pub fn drill_state(&self, index: usize) -> Option<bool> {
        if !self.show_drill || !self.has_children(index) {
            return None;
        }
        Some(!self.row_items[index].collapsed)
    }

    /// The caption cells of the header band, for when the sheet has no text there.
    pub fn captions(&self) -> Vec<PivotCaption> {
        let mut out = Vec::new();
        let top = self.location.start.row;
        let left = self.location.start.col;
        if self.first_data_col >= 1 && self.row_field_count > 0 && self.first_data_row >= 1 {
            let row = top + self.first_data_row - 1;
            if self.layout == PivotLayout::Compact {
                let text = self
                    .row_caption
                    .clone()
                    .unwrap_or_else(|| "Row Labels".to_owned());
                out.push(PivotCaption {
                    row,
                    col: left,
                    text,
                });
            } else {
                for (level, field) in self.row_fields.iter().enumerate() {
                    let Some(name) = field.and_then(|f| self.field_names.get(f as usize)) else {
                        continue;
                    };
                    out.push(PivotCaption {
                        row,
                        col: self.label_column(level as u32),
                        text: name.clone(),
                    });
                }
            }
        }
        if self.col_field_count > 0 && self.first_data_row >= 2 {
            out.push(PivotCaption {
                row: top,
                col: left + self.first_data_col,
                text: self
                    .col_caption
                    .clone()
                    .unwrap_or_else(|| "Column Labels".to_owned()),
            });
        }
        out
    }
}

impl PivotTable {
    /// No row, column or value field in it yet.
    pub fn is_empty_report(&self) -> bool {
        self.def.as_ref().is_ok_and(|d| {
            let r = &d.report;
            r.rows.is_empty() && r.cols.is_empty() && r.values.is_empty()
        })
    }

    /// Body plus report-filter block: every cell the pivot owns.
    pub fn extent(&self) -> CellRange {
        let mut r = self.location.clone();
        if let Some(a) = self.page_area() {
            r.start.row = r.start.row.min(a.start.row);
            r.end.col = r.end.col.max(a.end.col);
        }
        r
    }
}

fn would_move() -> EditError {
    EditError::refused(PIVOT_WOULD_MOVE, PIVOT_WOULD_MOVE_MESSAGE)
}

/// Refuse an edit that touches a range overlapping a PivotTable (sort, filter, merge, fill source).
pub fn refuse_pivot_range(sheet: &ActiveWorksheet, range: &CellRange) -> Result<(), EditError> {
    let (r0, r1) = (
        range.start.row.min(range.end.row),
        range.start.row.max(range.end.row),
    );
    let (c0, c1) = (
        range.start.col.min(range.end.col),
        range.start.col.max(range.end.col),
    );
    let hit = sheet.pivot_tables.iter().any(|p| {
        let e = p.extent();
        r0 <= e.end.row && r1 >= e.start.row && c0 <= e.end.col && c1 >= e.start.col
    });
    if hit {
        Err(would_move())
    } else {
        Ok(())
    }
}

/// Refuse a shift that cuts a PivotTable: rows or columns inserted between its own or deleted from it, or cells moved
/// under a part of its width. One that is wholly past the shift moves with its cells (see [`shifted_pivots`]).
pub fn refuse_pivot_shift(
    sheet: &ActiveWorksheet,
    shift: &AxisShift,
    band: Option<(u32, u32)>,
) -> Result<(), EditError> {
    for p in &sheet.pivot_tables {
        pivot_shift(p, shift, band)?;
    }
    Ok(())
}

/// Where the body of `p` goes under `shift`: `None` when it stays.
fn pivot_shift(
    p: &PivotTable,
    shift: &AxisShift,
    band: Option<(u32, u32)>,
) -> Result<Option<CellRange>, EditError> {
    let e = p.extent();
    let ((first, last), across) = match shift.axis {
        Axis::Row => ((e.start.row, e.end.row), (e.start.col, e.end.col)),
        Axis::Col => ((e.start.col, e.end.col), (e.start.row, e.end.row)),
    };
    if last < shift.at || band.is_some_and(|b| b.0 > across.1 || b.1 < across.0) {
        return Ok(None);
    }
    let whole = if shift.count > 0 {
        first >= shift.at
    } else {
        first >= shift.at + shift.count.unsigned_abs()
    };
    if !whole || band.is_some_and(|b| across.0 < b.0 || across.1 > b.1) {
        return Err(would_move());
    }
    shift_range(&p.location, shift)
        .map(Some)
        .ok_or_else(would_move)
}

/// The sheet's PivotTables where `shift` takes them; `None` when all of them stay. The shift was not refused.
pub(crate) fn shifted_pivots(
    sheet: &ActiveWorksheet,
    shift: &AxisShift,
    band: Option<(u32, u32)>,
) -> Result<Option<Vec<PivotTable>>, EditError> {
    let mut list = sheet.pivot_tables.clone();
    let mut any = false;
    for p in &mut list {
        if let Some(next) = pivot_shift(p, shift, band)? {
            any |= next != p.location;
            p.location = next;
        }
    }
    Ok(any.then_some(list))
}

/// The pivot (if any) whose body or report-filter block covers the cell.
pub fn pivot_covering(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<&PivotTable> {
    sheet
        .pivot_tables
        .iter()
        .find(|p| p.contains(row, col) || p.contains_page_area(row, col))
}

/// Refuse an edit of a cell that belongs to a PivotTable, with Excel's own message.
pub fn refuse_pivot_cell(sheet: &ActiveWorksheet, row: u32, col: u32) -> Result<(), EditError> {
    match pivot_covering(sheet, row, col) {
        Some(_) => Err(EditError::refused(
            PIVOT_CELL_READ_ONLY,
            PIVOT_READ_ONLY_MESSAGE,
        )),
        None => Ok(()),
    }
}

fn u32_attr(element: &Element, name: &str, default: u32) -> Result<u32, String> {
    match att(Some(element), name) {
        None => Ok(default),
        Some(v) => v
            .parse::<u32>()
            .map_err(|_| format!("{}/@{name} is '{v}', not a count", element.local)),
    }
}

fn item_kind(t: Option<&str>) -> ItemKind {
    match t {
        None | Some("data") => ItemKind::Data,
        Some("grand") => ItemKind::Grand,
        Some("blank") => ItemKind::Blank,
        Some(_) => ItemKind::Subtotal,
    }
}

/// One `pivotField`'s items: whether each is collapsed (`sd="0"`).
fn field_collapsed_flags(field: &Element) -> Vec<bool> {
    x_first(Some(field), "items")
        .map(|items| {
            x_children(items, "item")
                .iter()
                .map(|i| !bool_attr_or(Some(i), "sd", true))
                .collect()
        })
        .unwrap_or_default()
}

fn read_items(
    list: Option<&Element>,
    collapsed: &dyn Fn(u32, usize) -> bool,
    fields: &[Option<u32>],
) -> Result<Vec<PivotItem>, String> {
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for i in x_children(list, "i") {
        let depth = u32_attr(i, "r", 0)?;
        let xs = x_children(i, "x");
        let kind = item_kind(att(Some(i), "t"));
        let first_v = match xs.first() {
            Some(x) => u32_attr(x, "v", 0)?,
            None => 0,
        };
        let field_of_level = fields.get(depth as usize).copied().flatten();
        out.push(PivotItem {
            kind,
            depth,
            collapsed: kind == ItemKind::Data
                && field_of_level.is_some_and(|f| collapsed(f, first_v as usize)),
            with_data_field: xs.len() > 1,
        });
    }
    Ok(out)
}

fn read_field_list(list: Option<&Element>) -> Result<Vec<Option<u32>>, String> {
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    x_children(list, "field")
        .iter()
        .map(|f| match att(Some(f), "x") {
            Some(v) => {
                let n: i64 = v
                    .parse()
                    .map_err(|_| format!("field/@x is '{v}', not an index"))?;
                Ok(u32::try_from(n).ok())
            }
            None => Err("a pivot field list entry has no x".to_owned()),
        })
        .collect()
}

/// Parse one `pivotTableDefinition`. `cache_names` are the cache definition's field names.
pub fn parse_pivot_table(
    xml: &str,
    cache_names: &[String],
    warn: &mut dyn FnMut(String),
) -> Result<PivotTable, String> {
    let root = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let name = att(Some(&root), "name").unwrap_or_default().to_owned();
    let location =
        x_first(Some(&root), "location").ok_or("pivotTableDefinition has no location")?;
    let location_ref = att(Some(location), "ref").ok_or("pivot location has no ref")?;
    let range = parse_range(location_ref)
        .ok_or_else(|| format!("pivot location ref '{location_ref}' is not a range"))?;

    let fields: Vec<&Element> = x_first(Some(&root), "pivotFields")
        .map(|f| x_children(f, "pivotField"))
        .unwrap_or_default();
    let collapsed_flags: Vec<Vec<bool>> = fields.iter().map(|f| field_collapsed_flags(f)).collect();
    let collapsed = |field: u32, item: usize| {
        collapsed_flags
            .get(field as usize)
            .and_then(|f| f.get(item))
            .copied()
            .unwrap_or(false)
    };
    let field_names: Vec<String> = fields
        .iter()
        .enumerate()
        .map(|(i, f)| {
            att(Some(f), "name")
                .map(str::to_owned)
                .or_else(|| cache_names.get(i).cloned())
                .unwrap_or_default()
        })
        .collect();

    let row_fields = read_field_list(x_first(Some(&root), "rowFields"))?;
    let col_fields = read_field_list(x_first(Some(&root), "colFields"))?;
    let row_items = read_items(x_first(Some(&root), "rowItems"), &collapsed, &row_fields)?;
    let col_items = read_items(x_first(Some(&root), "colItems"), &collapsed, &col_fields)?;

    let compact = bool_attr_or(Some(&root), "compact", true);
    let outline = bool_attr_or(Some(&root), "outline", false);
    let layout = if compact {
        PivotLayout::Compact
    } else if outline {
        PivotLayout::Outline
    } else {
        PivotLayout::Tabular
    };

    let style_el = x_first(Some(&root), "pivotTableStyleInfo");
    let style = PivotStyleInfo {
        name: att(style_el, "name").map(str::to_owned),
        show_row_headers: bool_attr_or(style_el, "showRowHeaders", true),
        show_col_headers: bool_attr_or(style_el, "showColHeaders", true),
        show_row_stripes: bool_attr_or(style_el, "showRowStripes", false),
        show_col_stripes: bool_attr_or(style_el, "showColStripes", false),
        show_last_column: bool_attr_or(style_el, "showLastColumn", false),
    };
    let look = match style.name.as_deref() {
        None => None,
        Some(n) => match look_for_style(n) {
            Some(l) => Some(l),
            None => {
                warn(format!(
                    "PivotTable {name} uses the style '{n}', which is not a built-in PivotTable style; it is shown without a style."
                ));
                None
            }
        },
    };

    Ok(PivotTable {
        name,
        location: range,
        first_data_row: u32_attr(location, "firstDataRow", 1)?,
        first_data_col: u32_attr(location, "firstDataCol", 1)?,
        row_page_count: u32_attr(location, "rowPageCount", 0)?,
        col_page_count: u32_attr(location, "colPageCount", 0)?,
        layout,
        indent: u32_attr(&root, "indent", 1)?,
        show_drill: bool_attr_or(Some(&root), "showDrill", true),
        row_caption: att(Some(&root), "rowHeaderCaption").map(str::to_owned),
        col_caption: att(Some(&root), "colHeaderCaption").map(str::to_owned),
        row_field_count: row_fields.iter().flatten().count() as u32,
        col_field_count: col_fields.iter().flatten().count() as u32,
        row_items,
        col_items,
        style,
        look,
        data_fields: x_first(Some(&root), "dataFields")
            .map(|d| {
                x_children(d, "dataField")
                    .iter()
                    .filter_map(|f| att(Some(f), "name").map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
        page_fields: x_first(Some(&root), "pageFields")
            .map(|d| {
                x_children(d, "pageField")
                    .iter()
                    .filter_map(|f| att(Some(f), "fld").and_then(|v| v.parse().ok()))
                    .collect()
            })
            .unwrap_or_default(),
        field_names,
        row_fields,
        def: Err("its data can't be read".to_owned()),
        cache: None,
        part: None,
        cache_part: None,
        listed: BTreeMap::new(),
        authored: false,
    })
}

fn cache_field_names(root: &Element) -> Vec<String> {
    x_first(Some(root), "cacheFields")
        .map(|f| {
            x_children(f, "cacheField")
                .iter()
                .map(|c| att(Some(c), "name").unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The cache definition a pivot part points at. One that cannot be read is a warning (its field names
/// back the header captions), never a silent skip.
fn read_cache(
    pkg: &mut Package,
    pivot_part: &str,
    warn: &mut dyn FnMut(String),
) -> Option<(String, Document)> {
    let cache_part =
        match pkg.target_of_type(pivot_part, relationship_types::PIVOT_CACHE_DEFINITION) {
            Ok(Some(p)) => p,
            Ok(None) => return None,
            Err(e) => {
                warn(format!(
                    "The cache of pivot table {pivot_part} could not be read: {e}"
                ));
                return None;
            }
        };
    let parsed = match pkg.text(&cache_part) {
        Ok(Some(xml)) => parse_xml_str(xml).map_err(|e| e.to_string()),
        Ok(None) => Err("part is missing".to_owned()),
        Err(e) => Err(e.to_string()),
    };
    match parsed {
        Ok(doc) => Some((cache_part, doc)),
        Err(e) => {
            warn(format!(
                "The cache {cache_part} of pivot table {pivot_part} could not be read: {e}"
            ));
            None
        }
    }
}

/// The workbook's own number formats: a data field names its format by id.
fn style_formats(pkg: &mut Package) -> BTreeMap<u32, String> {
    let mut read = || {
        let book = pkg
            .target_of_type("", relationship_types::OFFICE_DOCUMENT)
            .ok()??;
        let styles = pkg
            .target_of_type(&book, relationship_types::STYLES)
            .ok()??;
        let doc = parse_xml_str(pkg.text(&styles).ok()??).ok()?;
        Some(custom_formats(&doc))
    };
    read().unwrap_or_default()
}

/// The pivot tables a worksheet part owns (`pivotTable` relationships). A part that cannot be
/// read becomes a warning, never a silent skip.
///
/// `sheet_id` is the sheet's own id: a slicer names a PivotTable by it.
pub fn read_pivot_tables(
    pkg: &mut Package,
    worksheet_part: &str,
    sheet_id: u32,
    date1904: bool,
    warn: &mut dyn FnMut(String),
) -> Vec<PivotTable> {
    let rels: Vec<_> = match pkg.rels(worksheet_part) {
        Ok(m) => m
            .values()
            .filter(|r| r.type_ == relationship_types::PIVOT_TABLE)
            .cloned()
            .collect(),
        Err(e) => {
            warn(format!(
                "Pivot tables on {worksheet_part} could not be read: {e}"
            ));
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    if rels.is_empty() {
        return out;
    }
    // A timeline, or a slicer that can't be read, holds a filter in a part of its own: worked out without it, the
    // report would show other rows than it says.
    let links = crate::slicer::pivot_links(pkg);
    let custom = style_formats(pkg);
    for rel in rels {
        let Some(part) = pkg.target(worksheet_part, &rel) else {
            warn(format!(
                "A pivot table of {worksheet_part} points outside the package and is not shown."
            ));
            continue;
        };
        let cache = read_cache(pkg, &part, warn);
        let cache_names = cache
            .as_ref()
            .map(|(_, c)| cache_field_names(c))
            .unwrap_or_default();
        let xml = match pkg.text(&part) {
            Ok(Some(xml)) => xml.to_owned(),
            Ok(None) => {
                warn(format!(
                    "Pivot table {part} is kept on save but not shown: part is missing"
                ));
                continue;
            }
            Err(e) => {
                warn(format!(
                    "Pivot table {part} is kept on save but not shown: {e}"
                ));
                continue;
            }
        };
        match parse_pivot_table(&xml, &cache_names, warn) {
            Ok(mut p) => {
                if let (Some((cache_part, cache)), Ok(root)) = (cache, parse_xml_str(&xml)) {
                    p.def = links.clone().and_then(|links| {
                        let sliced: Vec<String> = links
                            .into_iter()
                            .filter(|l| l.tables.iter().any(|t| *t == (sheet_id, p.name.clone())))
                            .map(|l| l.field)
                            .collect();
                        p.listed = sliced
                            .iter()
                            .filter_map(|f| {
                                Some((f.clone(), listed_items(&cache, f, date1904, &custom)?))
                            })
                            .collect();
                        read_def(&root, &xml, &cache, date1904, &custom, &sliced).map(Arc::new)
                    });
                    p.cache_part = Some(cache_part);
                }
                p.part = Some(part);
                out.push(p);
            }
            Err(e) => warn(format!(
                "Pivot table {part} is kept on save but not shown: {e}"
            )),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::parse_address;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/../../../fixtures/real/xlsx/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn pivots(file: &str, sheet_part: &str) -> Vec<PivotTable> {
        let bytes = fixture(file);
        let mut pkg = Package::open(&bytes).unwrap();
        let mut warnings = Vec::new();
        let out = read_pivot_tables(&mut pkg, sheet_part, 1, false, &mut |w| warnings.push(w));
        assert!(warnings.is_empty(), "{warnings:?}");
        out
    }

    fn sheet_with_pivots(file: &str, index: usize) -> ActiveWorksheet {
        let bytes = fixture(file);
        let wb = crate::load_workbook(&bytes).unwrap();
        let mut sheets = crate::parse_all_worksheets(&bytes, &wb).unwrap();
        sheets.remove(index).unwrap()
    }

    fn at(p: &PivotTable, a: &str) -> PivotCellRole {
        let a = parse_address(a).unwrap();
        p.role(a.row, a.col).unwrap()
    }

    #[test]
    fn style_info_and_layout_are_read_from_the_definition() {
        // Catches: pivotTableStyleInfo flags and the compact/tabular choice being dropped, which
        // would show every pivot with the same default look.
        let p = &pivots("poi-ExcelPivotTableSample.xlsx", "xl/worksheets/sheet2.xml")[0];
        assert_eq!(p.location, parse_range("A3:D7").unwrap());
        assert_eq!((p.first_data_row, p.first_data_col), (2, 1));
        assert_eq!(p.style.name.as_deref(), Some("PivotStyleLight16"));
        assert!(p.style.show_row_headers && p.style.show_col_headers);
        assert!(!p.style.show_row_stripes && !p.style.show_col_stripes);
        assert!(p.style.show_last_column);
        assert_eq!(p.layout, PivotLayout::Compact);
        assert!(p.look.is_some());
        let tabular = &pivots("poi-WithChartSheet.xlsx", "xl/worksheets/sheet2.xml")[0];
        assert_eq!(tabular.layout, PivotLayout::Tabular);
        // Field names come from the cache definition when the pivot field has no name of its own.
        assert_eq!(tabular.field_names[1], "Category");
    }

    #[test]
    fn row_label_depths_follow_the_r_attribute() {
        // Catches: reading every rowItems entry as depth 0, which flattens the compact-form
        // indentation of a two-level pivot (months under years).
        let p = &pivots("poi-WithChartSheet.xlsx", "xl/worksheets/sheet4.xml")[0];
        assert_eq!(p.layout, PivotLayout::Compact);
        let depths: Vec<u32> = p.row_items.iter().map(|i| i.depth).collect();
        assert_eq!(&depths[..5], &[0, 1, 1, 1, 0]);
        assert_eq!(p.indent_levels(&p.row_items[1]), 1);
        assert_eq!(p.indent_levels(&p.row_items[0]), 0);
        // Only items that have rows below them get a minus button.
        assert_eq!(p.drill_state(0), Some(true));
        assert_eq!(p.drill_state(1), None);
    }

    #[test]
    fn grand_total_rows_and_columns_are_detected() {
        // Catches: the grand-total row/column being found from the last row alone, which misses
        // the two total rows of a pivot with two value fields on rows (dataOnRows).
        let one = &pivots("poi-ExcelPivotTableSample.xlsx", "xl/worksheets/sheet2.xml")[0];
        let last_row = one.row_items.len() - 1;
        assert_eq!(one.row_items[last_row].kind, ItemKind::Grand);
        assert_eq!(one.col_items.last().unwrap().kind, ItemKind::Grand);
        let two = &pivots("poi-WithChartSheet.xlsx", "xl/worksheets/sheet5.xml")[0];
        let grand = two
            .row_items
            .iter()
            .filter(|i| i.kind == ItemKind::Grand)
            .count();
        assert_eq!(grand, 2);
        // D7 of A3:D7 is the grand-total column, A7 the grand-total row; B5 is plain data.
        assert_eq!(one.role(6, 3).unwrap().col_item, Some(2));
        assert_eq!(at(one, "A7").row_item, Some(2));
        assert!(at(one, "A3").header && at(one, "A4").header && !at(one, "A5").header);
    }

    #[test]
    fn page_filter_block_and_edit_refusal_cover_the_report_filter_cells() {
        // Catches: only the body being read-only, so the report-filter cells above it could be
        // typed over while the pivot part still describes them.
        let p = pivots("poi-ExcelPivotTableSample.xlsx", "xl/worksheets/sheet3.xml");
        assert_eq!(p[0].page_fields, vec![2]);
        assert_eq!(p[0].page_area(), Some(parse_range("A1:B1").unwrap()));
        let sheet = sheet_with_pivots("poi-ExcelPivotTableSample.xlsx", 2);
        let cell = |a: &str| {
            let a = parse_address(a).unwrap();
            refuse_pivot_cell(&sheet, a.row, a.col)
        };
        assert!(cell("B1").is_err() && cell("A4").is_err() && cell("B6").is_err());
        assert!(cell("A2").is_ok() && cell("A8").is_ok() && cell("C1").is_ok());
        let err = cell("B4").unwrap_err();
        assert_eq!(err.kind(), PIVOT_CELL_READ_ONLY);
        assert!(err.to_string().contains(PIVOT_READ_ONLY_MESSAGE));
    }

    #[test]
    fn unknown_style_name_warns_instead_of_silently_defaulting() {
        // Catches: a custom or misspelled style name silently taking the default look.
        let xml = r#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="P"><location ref="A1:B2" firstDataRow="1" firstDataCol="1"/><pivotTableStyleInfo name="MyCustomPivot"/></pivotTableDefinition>"#;
        let mut warnings = Vec::new();
        let p = parse_pivot_table(xml, &[], &mut |w| warnings.push(w)).unwrap();
        assert!(p.look.is_none());
        assert!(
            warnings.iter().any(|w| w.contains("MyCustomPivot")),
            "{warnings:?}"
        );
    }
}
