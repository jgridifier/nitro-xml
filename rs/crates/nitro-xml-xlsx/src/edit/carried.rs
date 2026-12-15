// SPDX-License-Identifier: MIT
//! Tables and the autofilter are copied from the source package on save, not modelled. Their ranges are read once
//! at open so a cell shift (Insert / Delete Cells, #728) can refuse to move cells under them instead of leaving the
//! file with a table that no longer matches its cells (Excel would offer to repair it).

use std::collections::BTreeMap;

use nitro_xml_opc::opc::{relationship_types, Package, RelMode};

use crate::address::{format_range, parse_range};
use crate::model::{ActiveWorksheet, CellRange};

/// A copied-through object that owns a cell range.
#[derive(Debug, Clone, PartialEq)]
pub struct Carried {
    /// `table "Name"` or `autofilter`.
    pub what: String,
    pub range: CellRange,
    /// Header rows at the top of `range` (a table's `headerRowCount`, 1 by default and for an autofilter).
    pub header_rows: u32,
    /// Totals rows at the bottom of `range` (a table's `totalsRowCount`).
    pub totals_rows: u32,
}

impl Carried {
    pub fn describe(&self) -> String {
        format!("{} ({})", self.what, format_range(&self.range))
    }
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let at = tag.find(&key)? + key.len();
    let end = tag[at..].find('"')?;
    Some(tag[at..at + end].to_owned())
}

/// The first `<tag ...>` opening tag of `xml`.
fn open_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let at = xml.find(&format!("<{tag}"))?;
    let end = xml[at..].find('>')?;
    Some(&xml[at..at + end])
}

/// Table and autofilter ranges per sheet id (not index: Delete, Insert and Move Sheet reorder the list).
pub fn scan(
    bytes: &[u8],
    sheets: &[ActiveWorksheet],
) -> Result<BTreeMap<u32, Vec<Carried>>, String> {
    let mut package = Package::open(bytes).map_err(|e| e.to_string())?;
    let mut out: BTreeMap<u32, Vec<Carried>> = BTreeMap::new();
    for sheet in sheets {
        let Some(part) = sheet.part_name.as_deref() else {
            continue;
        };
        let Some(xml) = package
            .text(part)
            .map_err(|e| e.to_string())?
            .map(str::to_owned)
        else {
            continue;
        };
        let mut found = Vec::new();
        if let Some(range) = open_tag(&xml, "autoFilter")
            .and_then(|t| attr(t, "ref"))
            .and_then(|r| parse_range(&r))
        {
            found.push(Carried {
                what: "autofilter".into(),
                range,
                header_rows: 1,
                totals_rows: 0,
            });
        }
        let rels: Vec<_> = package
            .rels(part)
            .map_err(|e| e.to_string())?
            .values()
            .filter(|r| r.type_ == relationship_types::TABLE && r.mode == RelMode::Internal)
            .cloned()
            .collect();
        for rel in rels {
            let Some(target) = package.target(part, &rel) else {
                continue;
            };
            let Some(table) = package
                .text(&target)
                .map_err(|e| e.to_string())?
                .map(str::to_owned)
            else {
                continue;
            };
            let Some(tag) = open_tag(&table, "table") else {
                continue;
            };
            if let Some(range) = attr(tag, "ref").and_then(|r| parse_range(&r)) {
                let name = attr(tag, "displayName")
                    .or_else(|| attr(tag, "name"))
                    .unwrap_or_default();
                found.push(Carried {
                    what: format!("table \"{name}\""),
                    range,
                    header_rows: attr(tag, "headerRowCount")
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(1),
                    totals_rows: attr(tag, "totalsRowCount")
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(0),
                });
            }
        }
        if !found.is_empty() {
            out.insert(sheet.sheet_id, found);
        }
    }
    Ok(out)
}
