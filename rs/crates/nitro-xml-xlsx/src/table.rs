// SPDX-License-Identifier: MIT
//! Worksheet tables (`xl/tables/tableN.xml`): the facts needed to paint a table the way Excel does
//! (range, header and totals rows, built-in style and its options, filter buttons) and to create or
//! convert one. A table part nobody edits is never rewritten, so save keeps it byte for byte;
//! see [`crate::write`] for the parts a created or converted table adds or drops.
//!
//! The structured-reference engine ([`crate::formula`]) keeps its own small reader of the same
//! parts; this model is for painting and editing.

use nitro_xml_opc::opc::{relationship_types, Package};
use nitro_xml_opc::xml::parse_xml_str;
use serde_json::{json, Value};

use crate::address::parse_range;
use crate::model::{ActiveWorksheet, AutoFilter, CellAddress, CellRange, FilterColumn, SortState};
use crate::sheet_props::{read_auto_filter, read_sort_state};
use crate::xml_util::{att, bool_attr_or, num_attr, x_children, x_first};

/// One table of a worksheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// The table's workbook-unique `id`.
    pub id: u32,
    pub name: String,
    pub display_name: String,
    /// The whole table: header row, data rows and totals row.
    pub range: CellRange,
    pub header_row: bool,
    pub totals_row: bool,
    /// Column names, one per table column.
    pub columns: Vec<String>,
    /// `tableColumn/@id`, one per column and never reused: which column of the table's part each one is, so a save
    /// keeps what the part says about it (its totals, its formula) after columns were added or removed.
    pub column_ids: Vec<u32>,
    /// `tableStyleInfo/@name`; `None` when the table has no style.
    pub style_name: Option<String>,
    pub show_row_stripes: bool,
    pub show_column_stripes: bool,
    pub show_first_column: bool,
    pub show_last_column: bool,
    /// The table part has an `<autoFilter>`: its header cells carry filter buttons.
    pub auto_filter: bool,
    /// The table's own filter criteria (`<autoFilter>/<filterColumn>`), by column offset in the table.
    pub filter_columns: Vec<FilterColumn>,
    /// The last sort of the table (`<autoFilter>/<sortState>`), so Reapply can repeat it.
    pub sort_state: Option<SortState>,
    /// The filter or the style changed this session: save rewrites the `<autoFilter>` and
    /// `<tableStyleInfo>` of the table's existing part (and nothing else in it). A table made this
    /// session has no part yet and is always written whole.
    pub part_edited: bool,
    /// The package part the table was read from; `None` for a table made this session.
    pub part_name: Option<String>,
    /// Converted to a range this session: kept in the list so save knows which part to drop, and
    /// so undo can bring it back. Everything that paints or checks tables skips these.
    pub removed: bool,
}

impl Table {
    /// Whether (`row`, `col`) lies in the table.
    pub fn contains(&self, row: u32, col: u32) -> bool {
        row >= self.range.start.row
            && row <= self.range.end.row
            && col >= self.range.start.col
            && col <= self.range.end.col
    }

    /// First data row (the row after the header row, when there is one).
    pub fn first_data_row(&self) -> u32 {
        self.range.start.row + u32::from(self.header_row)
    }

    /// The last row of the filtered data: the table without its totals row.
    pub fn last_data_row(&self) -> u32 {
        self.range.end.row - u32::from(self.totals_row)
    }

    /// The table's own `<autoFilter>` as the filter engine sees it: the header row over the data
    /// rows (never the totals row). `None` when the table shows no filter buttons.
    pub fn filter_model(&self) -> Option<AutoFilter> {
        (self.auto_filter && self.header_row).then(|| AutoFilter {
            range: CellRange {
                start: self.range.start,
                end: CellAddress {
                    row: self.last_data_row(),
                    col: self.range.end.col,
                },
            },
            filter_columns: self.filter_columns.clone(),
            sort_state: self.sort_state.clone(),
        })
    }

    /// The snapshot undo and redo restore a table from.
    pub fn to_json(&self) -> Value {
        let filter = AutoFilter {
            range: self.range.clone(),
            filter_columns: self.filter_columns.clone(),
            sort_state: self.sort_state.clone(),
        };
        json!({
            "id": self.id,
            "name": self.name,
            "displayName": self.display_name,
            "range": self.range.to_json(),
            "headerRow": self.header_row,
            "totalsRow": self.totals_row,
            "columns": self.columns,
            "columnIds": self.column_ids,
            "styleName": self.style_name,
            "showRowStripes": self.show_row_stripes,
            "showColumnStripes": self.show_column_stripes,
            "showFirstColumn": self.show_first_column,
            "showLastColumn": self.show_last_column,
            "autoFilter": self.auto_filter,
            "filter": crate::edit::host::auto_filter_to_snap(&filter),
            "partEdited": self.part_edited,
            "partName": self.part_name,
            "removed": self.removed,
        })
    }

    /// The inverse of [`Self::to_json`]; every key is written, so a missing or mistyped one is
    /// a corrupt snapshot.
    pub fn from_json(v: &Value) -> Result<Self, String> {
        let get = |key: &str| {
            v.get(key)
                .ok_or_else(|| format!("table snapshot is missing `{key}`"))
        };
        let text = |key: &str| -> Result<String, String> {
            get(key)?
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("table snapshot `{key}` is not a string"))
        };
        let flag = |key: &str| -> Result<bool, String> {
            get(key)?
                .as_bool()
                .ok_or_else(|| format!("table snapshot `{key}` is not a boolean"))
        };
        let optional_text = |key: &str| -> Result<Option<String>, String> {
            match get(key)? {
                Value::Null => Ok(None),
                Value::String(s) => Ok(Some(s.clone())),
                _ => Err(format!("table snapshot `{key}` is not a string or null")),
            }
        };
        let range = get("range")?;
        let corner = |key: &str| -> Result<CellAddress, String> {
            let at = range
                .get(key)
                .ok_or_else(|| format!("table snapshot range is missing `{key}`"))?;
            let n = |k: &str| {
                at.get(k)
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| format!("table snapshot range `{key}.{k}` is not a number"))
            };
            Ok(CellAddress {
                row: n("row")?,
                col: n("col")?,
            })
        };
        let columns = get("columns")?
            .as_array()
            .ok_or("table snapshot `columns` is not a list")?
            .iter()
            .map(|c| {
                c.as_str()
                    .map(str::to_owned)
                    .ok_or("table snapshot column name is not a string")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let column_ids = get("columnIds")?
            .as_array()
            .ok_or("table snapshot `columnIds` is not a list")?
            .iter()
            .map(|n| {
                n.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("table snapshot column id is not a number")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let filter = crate::edit::host::auto_filter_from_snap(get("filter")?)
            .map_err(|e| format!("table snapshot `filter`: {e}"))?;
        Ok(Self {
            id: get("id")?
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("table snapshot `id` is not a number")?,
            name: text("name")?,
            display_name: text("displayName")?,
            range: CellRange {
                start: corner("start")?,
                end: corner("end")?,
            },
            header_row: flag("headerRow")?,
            totals_row: flag("totalsRow")?,
            columns,
            column_ids,
            style_name: optional_text("styleName")?,
            show_row_stripes: flag("showRowStripes")?,
            show_column_stripes: flag("showColumnStripes")?,
            show_first_column: flag("showFirstColumn")?,
            show_last_column: flag("showLastColumn")?,
            auto_filter: flag("autoFilter")?,
            filter_columns: filter.filter_columns,
            sort_state: filter.sort_state,
            part_edited: flag("partEdited")?,
            part_name: optional_text("partName")?,
            removed: flag("removed")?,
        })
    }
}

/// The tables of `sheet` that are still tables (not converted to a range).
pub fn live_tables(sheet: &ActiveWorksheet) -> impl Iterator<Item = &Table> {
    sheet.tables.iter().filter(|t| !t.removed)
}

/// The live table covering (`row`, `col`).
pub fn table_at(sheet: &ActiveWorksheet, row: u32, col: u32) -> Option<&Table> {
    live_tables(sheet).find(|t| t.contains(row, col))
}

/// Reads one table part. `Err` names what is wrong with it.
pub fn parse_table_xml(xml: &str, part_name: &str) -> Result<Table, String> {
    let doc = parse_xml_str(xml).map_err(|e| e.to_string())?;
    let root = Some(&*doc);
    let ref_text = att(root, "ref").ok_or("table has no ref")?;
    let range =
        parse_range(ref_text).ok_or_else(|| format!("table ref '{ref_text}' is not a range"))?;
    let id = num_attr(root, "id")
        .filter(|n| n.fract() == 0.0 && *n >= 0.0)
        .ok_or("table has no id")? as u32;
    let name = att(root, "name")
        .or_else(|| att(root, "displayName"))
        .ok_or("table has no name")?
        .to_owned();
    let display_name = att(root, "displayName").unwrap_or(&name).to_owned();
    // Schema defaults: one header row, no totals row.
    let header_row = num_attr(root, "headerRowCount").unwrap_or(1.0) > 0.0;
    let totals_row = num_attr(root, "totalsRowCount").unwrap_or(0.0) > 0.0;
    let mut columns = Vec::new();
    let mut column_ids: Vec<u32> = Vec::new();
    for c in x_first(root, "tableColumns")
        .map(|list| x_children(list, "tableColumn"))
        .unwrap_or_default()
    {
        columns.push(
            att(Some(c), "name")
                .map(str::to_owned)
                .ok_or("table column has no name")?,
        );
        let id = num_attr(Some(c), "id")
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))
            .map(|n| n as u32)
            .filter(|id| !column_ids.contains(id));
        // An id the file leaves out or repeats is replaced: it only has to tell the columns apart.
        column_ids.push(id.unwrap_or(u32::MAX - column_ids.len() as u32));
    }
    let info = x_first(root, "tableStyleInfo");
    let filter_node = x_first(root, "autoFilter");
    let own_filter = read_auto_filter(filter_node);
    Ok(Table {
        id,
        name,
        display_name,
        range,
        header_row,
        totals_row,
        columns,
        column_ids,
        style_name: att(info, "name").map(str::to_owned),
        show_row_stripes: bool_attr_or(info, "showRowStripes", false),
        show_column_stripes: bool_attr_or(info, "showColumnStripes", false),
        show_first_column: bool_attr_or(info, "showFirstColumn", false),
        show_last_column: bool_attr_or(info, "showLastColumn", false),
        auto_filter: filter_node.is_some(),
        filter_columns: own_filter
            .as_ref()
            .map(|f| f.filter_columns.clone())
            .unwrap_or_default(),
        // Excel writes a table's sort inside its <autoFilter>; CT_Table also allows a sibling <sortState>
        // (ECMA-376 18.5.1.2). The sibling is read as the same sort, and a rewrite moves it into the filter.
        sort_state: own_filter
            .and_then(|f| f.sort_state)
            .or_else(|| x_first(root, "sortState").and_then(read_sort_state)),
        part_edited: false,
        part_name: Some(part_name.to_owned()),
        removed: false,
    })
}

/// The tables a worksheet part owns (`table` relationships). A part that cannot be read becomes
/// a warning, never a silent skip: it is still kept on save, only not shown.
pub fn read_tables(
    pkg: &mut Package,
    worksheet_part: &str,
    warn: &mut dyn FnMut(String),
) -> Vec<Table> {
    let rels: Vec<_> = match pkg.rels(worksheet_part) {
        Ok(m) => m
            .values()
            .filter(|r| r.type_ == relationship_types::TABLE)
            .cloned()
            .collect(),
        Err(e) => {
            warn(format!("Tables on {worksheet_part} could not be read: {e}"));
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for rel in rels {
        let Some(part) = pkg.target(worksheet_part, &rel) else {
            warn(format!(
                "A table of {worksheet_part} points outside the package and is not shown."
            ));
            continue;
        };
        let xml = match pkg.text(&part) {
            Ok(Some(xml)) => xml.to_owned(),
            Ok(None) => {
                warn(format!(
                    "Table {part} is kept on save but not shown: part is missing"
                ));
                continue;
            }
            Err(e) => {
                warn(format!("Table {part} is kept on save but not shown: {e}"));
                continue;
            }
        };
        match parse_table_xml(&xml, &part) {
            Ok(t) => out.push(t),
            Err(e) => warn(format!("Table {part} is kept on save but not shown: {e}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/../../../fixtures/real/xlsx/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    #[test]
    fn snapshot_round_trips_every_field() {
        // Catches: a table field missing from the undo snapshot, so Undo restores a table with
        // the wrong style or stripes (or one that save thinks is still converted).
        let t = Table {
            id: 7,
            name: "Sales".into(),
            display_name: "Sales_".into(),
            range: parse_range("B2:D9").unwrap(),
            header_row: true,
            totals_row: true,
            columns: vec!["A".into(), "B".into(), "C".into()],
            column_ids: vec![1, 5, 2],
            style_name: Some("TableStyleLight9".into()),
            show_row_stripes: true,
            show_column_stripes: true,
            show_first_column: true,
            show_last_column: true,
            auto_filter: true,
            filter_columns: vec![FilterColumn {
                col_id: 1,
                hidden_button: None,
                show_button: None,
                filters: Some(crate::model::AutoFilterValues {
                    blank: true,
                    values: vec!["x".into()],
                }),
                custom: None,
                raw_xml: None,
            }],
            sort_state: None,
            part_edited: true,
            part_name: Some("xl/tables/table3.xml".into()),
            removed: true,
        };
        assert_eq!(Table::from_json(&t.to_json()).unwrap(), t);
        let mut broken = t.to_json();
        broken.as_object_mut().unwrap().remove("removed");
        assert!(Table::from_json(&broken).is_err());
    }

    #[test]
    fn reads_a_real_fixture_table() {
        // Catches: the table part of a real workbook not being read (range, style, stripes, filter).
        let bytes = fixture("poi-DataTableCities.xlsx");
        let mut pkg = Package::open(&bytes).unwrap();
        let sheet_part = "xl/worksheets/sheet2.xml";
        let mut warnings = Vec::new();
        let tables = read_tables(&mut pkg, sheet_part, &mut |w| warnings.push(w));
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(tables.len(), 2, "{tables:?}");
        let t = tables
            .iter()
            .find(|t| &*t.display_name == "BigCity")
            .unwrap();
        assert_eq!(crate::address::format_range(&t.range), "C2:F15");
        assert!(t.header_row && t.totals_row && t.auto_filter);
        assert_eq!(t.style_name.as_deref(), Some("TableStyleMedium2"));
        assert!(!t.show_row_stripes);
        assert_eq!(t.columns, ["City", "Latitude", "Longitude", "Population"]);
    }
}
