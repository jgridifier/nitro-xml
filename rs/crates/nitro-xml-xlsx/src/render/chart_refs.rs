// SPDX-License-Identifier: MIT
//! Chart series are drawn from the cells their `c:f` reference names: the referenced cells are read from
//! the workbook and put in the series' cache slot, so the shared painter draws them. A series with no
//! cache (openpyxl and ExcelJS write none) is always filled. A series with a cache keeps it until the
//! workbook has been edited (`WorkbookSlice::charts_follow_cells`); from then on the cells win, so a typed,
//! pasted, cleared, undone or recalculated value redraws its chart. An untouched file draws exactly its
//! caches. Done at render time, after parsing, so the parsed chart model (and what it reports) is exactly
//! the parser's. A cache is also kept when its cells cannot be read (a sheet that is not loaded, an
//! external workbook, a name that does not resolve) and for a pivot chart (its data is the pivot cache,
//! not the cells); a series with no cache at all is then reported as a notice, and no value is ever
//! invented. The same values are what save writes back as the cache (`write::chart_cache`).

use nitro_xml_opc::chart::{ChartCachePoint, ChartDataCache, ChartDataSource, ChartSpace};
use nitro_xml_opc::opc::notices::{note, Notice};

use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::model::{ActiveWorksheet, CellRange, WorkbookSlice};
use crate::names::{find_name, is_builtin, sheet_index, split_qualifier};
use crate::numfmt::{format_value, CellValue, FormatOptions};
use crate::sheet_access::{dump_value_to_cell_value, used_range, CellIndex};
use crate::styles::style_at;
use crate::view::sheets_ref::AllSheetsRef;

/// What a data source is for: a series name (text), categories (text, or numbers when the reference is a
/// `numRef` onto number cells), or values (numbers).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Name,
    Categories,
    Values,
}

/// One resolved cell: its number (when it is one) and its displayed text.
pub(crate) struct Cell {
    pub(crate) number: Option<f64>,
    pub(crate) text: String,
    pub(crate) num_fmt: String,
}

/// Indexes of the sheets that the cache-less references of `chart_xml` point at (through defined
/// names too), so a host loads only those. References that cannot be resolved are left out: painting
/// reports them.
pub fn chart_ref_sheets(
    workbook: &WorkbookSlice,
    chart_xml: &str,
    scope: Option<u32>,
) -> Vec<usize> {
    let parsed = nitro_xml_opc::chart::parse_chart_space_xml(chart_xml);
    let names: Vec<String> = workbook.sheets.iter().map(|s| s.name.clone()).collect();
    let mut out: Vec<usize> = Vec::new();
    for_each_source(&parsed.chart_space, &mut |_, src| {
        if !wants_cells(src) {
            return;
        }
        let mut pending =
            split_areas(src.formula.as_deref().unwrap_or_default()).unwrap_or_default();
        let mut named = false;
        while let Some(area) = pending.pop() {
            let area = area.trim().to_string();
            match split_qualifier(&area) {
                Ok(Some((sheet, _))) => {
                    if let Some(i) = sheet_index(&names, &sheet) {
                        if !out.contains(&(i as usize)) {
                            out.push(i as usize);
                        }
                    }
                }
                Ok(None) if !named => {
                    named = true;
                    if let Some(n) = find_name(&workbook.defined_names, &area, scope)
                        .filter(|n| !is_builtin(&n.name))
                    {
                        let f = n.formula.trim().trim_start_matches('=').to_string();
                        pending.extend(split_areas(&f).unwrap_or_default());
                    }
                }
                _ => {}
            }
        }
    });
    out
}

fn wants_cells(src: &ChartDataSource) -> bool {
    src.formula.is_some() && src.cache.is_none() && src.levels.is_none()
}

fn for_each_source(space: &ChartSpace, f: &mut dyn FnMut(&str, &ChartDataSource)) {
    for group in &space.plot_area.groups {
        for s in &group.series {
            if let Some(r) = s.tx.as_ref().and_then(|t| t.reference.as_ref()) {
                f("series name", r);
            }
            for (slot, src) in [
                ("categories", &s.categories),
                ("values", &s.values),
                ("x values", &s.x_values),
                ("y values", &s.y_values),
                ("bubble sizes", &s.bubble_sizes),
            ] {
                if let Some(src) = src {
                    f(slot, src);
                }
            }
        }
    }
}

/// Fill every referenced source of `space` from the workbook's cells; note what cannot be, when it has no
/// cache to fall back on. A source with a cache is replaced only when `follow_cells` (the workbook was
/// edited and this is not a pivot chart) and its cells resolve.
pub fn fill_from_cells(
    part: &str,
    space: &mut ChartSpace,
    workbook: &WorkbookSlice,
    sheets: AllSheetsRef<'_>,
    scope: Option<u32>,
    follow_cells: bool,
) {
    let resolver = Resolver {
        workbook,
        sheets,
        scope,
    };
    // True when the source now holds the cells' values.
    let fill = |slot_name: &str, src: &mut ChartDataSource, slot: Slot| -> bool {
        let Some(formula) = src.formula.clone() else {
            return false;
        };
        if src.levels.is_some() || (src.cache.is_some() && !follow_cells) {
            return false;
        }
        let num_ref = src.kind.as_deref() == Some("numRef");
        match resolver.resolve(&formula, slot, num_ref) {
            Ok(cache) => {
                src.cache = Some(cache);
                true
            }
            Err(why) => {
                if src.cache.is_none() {
                    note(Notice {
                        code: "unsupported_content",
                        part: part.to_string(),
                        message: format!(
                            "Chart {part}: {slot_name} reference {formula} is not drawn: {why}."
                        ),
                    });
                }
                false
            }
        }
    };
    for group in &mut space.plot_area.groups {
        for s in &mut group.series {
            if let Some(t) = s.tx.as_mut() {
                if let Some(src) = t.reference.as_mut() {
                    if src.kind.as_deref() != Some("multiLvlStrRef")
                        && fill("series name", src, Slot::Name)
                    {
                        t.text = src
                            .cache
                            .as_ref()
                            .and_then(|c| c.points.first())
                            .map(|p| p.value.clone());
                    }
                }
            }
            for (slot_name, src, slot) in [
                ("categories", &mut s.categories, Slot::Categories),
                ("values", &mut s.values, Slot::Values),
                ("x values", &mut s.x_values, Slot::Values),
                ("y values", &mut s.y_values, Slot::Values),
                ("bubble sizes", &mut s.bubble_sizes, Slot::Values),
            ] {
                let Some(src) = src else { continue };
                if src.kind.as_deref() == Some("multiLvlStrRef") {
                    if src.formula.is_some() && src.cache.is_none() && src.levels.is_none() {
                        note(Notice {
                            code: "unsupported_content",
                            part: part.to_string(),
                            message: format!(
                                "Chart {part}: {slot_name} reference {} is not drawn: multi-level categories have no cached values.",
                                src.formula.as_deref().unwrap_or_default()
                            ),
                        });
                    }
                    continue;
                }
                fill(slot_name, src, slot);
            }
        }
    }
}

pub(crate) struct Resolver<'a> {
    pub(crate) workbook: &'a WorkbookSlice,
    pub(crate) sheets: AllSheetsRef<'a>,
    pub(crate) scope: Option<u32>,
}

impl Resolver<'_> {
    /// The cache the cells of `formula` make for `slot`. `num_ref`: the source is a `numRef`.
    pub(crate) fn resolve(
        &self,
        formula: &str,
        slot: Slot,
        num_ref: bool,
    ) -> Result<ChartDataCache, String> {
        let areas = split_areas(formula)?;
        let mut cells: Vec<Option<Cell>> = Vec::new();
        for area in areas {
            self.read_area(&area, &mut cells, 0)?;
        }
        Ok(to_cache(cells, slot, num_ref))
    }

    fn read_area(&self, area: &str, out: &mut Vec<Option<Cell>>, depth: u8) -> Result<(), String> {
        let area = area.trim();
        let names: Vec<String> = self
            .workbook
            .sheets
            .iter()
            .map(|s| s.name.clone())
            .collect();
        let (sheet, range) = match split_qualifier(area)
            .map_err(|_| format!("{area:?} is not a valid reference"))?
        {
            Some((sheet, rest)) => {
                if sheet.starts_with('[') {
                    return Err("it points into another workbook".into());
                }
                let i = sheet_index(&names, &sheet)
                    .ok_or_else(|| format!("there is no sheet named {sheet:?}"))?;
                let range =
                    parse_range(rest).ok_or_else(|| format!("{rest:?} is not a cell range"))?;
                (i as usize, range)
            }
            None => {
                // No sheet: a defined name (the workbook's, or the chart sheet's own).
                let found = find_name(&self.workbook.defined_names, area, self.scope)
                    .filter(|n| !is_builtin(&n.name));
                let Some(found) = found else {
                    return Err(format!(
                        "{area:?} is neither a sheet reference nor a defined name"
                    ));
                };
                if depth > 0 {
                    return Err(format!("defined name {area:?} refers to another name"));
                }
                let formula = found.formula.trim().trim_start_matches('=').to_string();
                for part in split_areas(&formula)? {
                    self.read_area(&part, out, depth + 1)?;
                }
                return Ok(());
            }
        };
        let Some(sheet_data) = self.sheets.get(sheet) else {
            return Err(format!(
                "sheet {:?} is not loaded",
                names.get(sheet).cloned().unwrap_or_default()
            ));
        };
        read_range(self.workbook, sheet_data, range, out);
        Ok(())
    }
}

/// `(A!$A$1:$A$3,A!$A$5)` or `A!$A$1` as its areas, splitting at commas outside quotes.
fn split_areas(formula: &str) -> Result<Vec<String>, String> {
    let f = formula.trim();
    let inner = match f.strip_prefix('(') {
        Some(rest) => rest
            .strip_suffix(')')
            .ok_or_else(|| format!("{f:?} is not a valid reference"))?,
        None => f,
    };
    let (mut areas, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in inner.chars() {
        match c {
            '\'' => {
                quoted = !quoted;
                cur.push(c);
            }
            ',' if !quoted => areas.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    areas.push(cur);
    if quoted || areas.iter().any(|a| a.trim().is_empty() || a.contains('(')) {
        return Err(format!("{f:?} is not a valid reference"));
    }
    Ok(areas)
}

/// Append the cells of `range` row by row; a whole row or column stops at the sheet's used range.
fn read_range(
    workbook: &WorkbookSlice,
    sheet: &ActiveWorksheet,
    mut range: CellRange,
    out: &mut Vec<Option<Cell>>,
) {
    if range.end.row >= MAX_ROW || range.end.col >= MAX_COL {
        if let Some(used) = used_range(sheet) {
            range.end.row = range.end.row.min(used.end.row);
            range.end.col = range.end.col.min(used.end.col);
        } else {
            return;
        }
    }
    let rebuilt;
    let index = if sheet.cell_pos.synced_len() == sheet.cells.len() {
        &sheet.cell_pos
    } else {
        rebuilt = CellIndex::build(sheet);
        &rebuilt
    };
    for row in range.start.row..=range.end.row {
        for col in range.start.col..=range.end.col {
            out.push(index.get(sheet, row, col).and_then(|c| {
                let value = dump_value_to_cell_value(&c.value);
                if matches!(value, CellValue::Blank) {
                    return None;
                }
                let num_fmt = style_at(&workbook.styles, c.style_id).num_fmt.clone();
                let number = match &value {
                    CellValue::Number(n) if n.is_finite() => Some(*n),
                    _ => None,
                };
                let text = match &value {
                    CellValue::Text(t) => t.clone(),
                    CellValue::Error(e) => e.clone(),
                    CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
                    other => {
                        format_value(
                            other,
                            &num_fmt,
                            &FormatOptions {
                                date1904: workbook.date1904,
                                width: None,
                                measure: None,
                            },
                        )
                        .text
                    }
                };
                Some(Cell {
                    number,
                    text,
                    num_fmt,
                })
            }));
        }
    }
}

/// The cells as a cache: a blank cell (and, for numbers, a non-number) is a missing point, a gap.
/// Categories on a `numRef` are numbers when every cell they have is one, else the cells' text (Excel
/// saves such a reference as a `strRef`).
fn to_cache(cells: Vec<Option<Cell>>, slot: Slot, num_ref: bool) -> ChartDataCache {
    let numbers = match slot {
        Slot::Values => true,
        Slot::Name => false,
        Slot::Categories => {
            num_ref
                && cells.iter().flatten().all(|c| c.number.is_some())
                && cells.iter().any(Option::is_some)
        }
    };
    let mut format_code = None;
    let mut points = Vec::new();
    for (i, cell) in cells.iter().enumerate() {
        let Some(cell) = cell else { continue };
        let value = if numbers {
            match cell.number {
                Some(n) => {
                    if format_code.is_none() && !cell.num_fmt.eq_ignore_ascii_case("General") {
                        format_code = Some(cell.num_fmt.clone());
                    }
                    n.to_string()
                }
                None => continue,
            }
        } else {
            cell.text.clone()
        };
        points.push(ChartCachePoint {
            index: Some(i as i64),
            value,
            format_code: None,
        });
    }
    ChartDataCache {
        cache_type: if numbers { "number" } else { "string" }.into(),
        point_count: Some(cells.len() as i64),
        format_code,
        points,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DrawingObject;
    use crate::{load_workbook, parse_all_worksheets};
    use nitro_xml_opc::chart::parse_chart_space_xml;
    use nitro_xml_opc::opc::notices::take_notices;

    const PART: &str = "xl/charts/chart1.xml";

    fn book() -> (WorkbookSlice, Vec<Option<ActiveWorksheet>>) {
        let bytes = std::fs::read(format!(
            "{}/../../../fixtures/upstream/xlsx/2f38830758e8_openpyxl-features.xlsx",
            env!("CARGO_MANIFEST_DIR")
        ))
        .expect("fixture");
        let wb = load_workbook(&bytes).expect("load");
        let sheets = parse_all_worksheets(&bytes, &wb).expect("sheets");
        (wb, sheets)
    }

    fn chart_xml(sheets: &[Option<ActiveWorksheet>], n: usize) -> String {
        let table = sheets[1].as_ref().expect("Table sheet");
        match &table.drawings[n] {
            DrawingObject::Chart { chart_xml, .. } => chart_xml.clone(),
            other => panic!("not a chart: {other:?}"),
        }
    }

    /// The filled series of `xml` as (name, categories, values).
    fn filled(
        xml: &str,
        wb: &WorkbookSlice,
        sheets: &[Option<ActiveWorksheet>],
    ) -> Vec<(Option<String>, Vec<String>, Vec<String>)> {
        let mut space = parse_chart_space_xml(xml).chart_space;
        fill_from_cells(
            PART,
            &mut space,
            wb,
            AllSheetsRef::Sparse(sheets),
            Some(1),
            false,
        );
        let points = |s: &Option<ChartDataSource>| -> Vec<String> {
            s.as_ref()
                .and_then(|s| s.cache.as_ref())
                .map(|c| c.points.iter().map(|p| p.value.clone()).collect())
                .unwrap_or_default()
        };
        space
            .plot_area
            .groups
            .iter()
            .flat_map(|g| &g.series)
            .map(|s| {
                (
                    s.tx.as_ref().and_then(|t| t.text.clone()),
                    points(&s.categories),
                    points(&s.values),
                )
            })
            .collect()
    }

    fn notices() -> Vec<String> {
        take_notices().into_iter().map(|n| n.message).collect()
    }

    #[test]
    fn openpyxl_chart_without_cache_reads_the_sheet_cells() {
        // Catches: charts written without cached values (openpyxl, ExcelJS) drawing an empty plot.
        let (wb, sheets) = book();
        let _ = notices();
        let series = filled(&chart_xml(&sheets, 0), &wb, &sheets);
        let cats = vec!["North".to_string(), "South".into(), "East".into()];
        assert_eq!(
            series,
            vec![
                (
                    Some("Q1".to_string()),
                    cats.clone(),
                    vec!["10".into(), "7".into(), "4".into()]
                ),
                (
                    Some("Q2".to_string()),
                    cats,
                    vec!["12".into(), "9".into(), "15".into()]
                ),
            ]
        );
        assert!(notices().is_empty());
    }

    #[test]
    fn quoted_sheet_names_and_multi_area_and_defined_names_resolve() {
        // Catches: a sheet name with a space or quote, a union of areas, or a defined name being refused.
        let (mut wb, sheets) = book();
        wb.sheets[1].name = "My 'Sheet'".into();
        let xml = chart_xml(&sheets, 1).replace(
            "'Table'!$B$2:$B$4",
            "('My ''Sheet'''!$B$2:$B$3,'My ''Sheet'''!$B$4)",
        );
        assert_eq!(filled(&xml, &wb, &sheets)[0].2, ["10", "7", "4"]);
        wb.sheets[1].name = "Table".into();
        let named = chart_xml(&sheets, 1).replace("'Table'!$B$2:$B$4", "TaxRate");
        assert_eq!(filled(&named, &wb, &sheets)[0].2, ["10"]);
    }

    #[test]
    fn unresolvable_references_note_and_draw_no_values() {
        // Catches: a missing sheet or an external workbook drawing zeros or failing silently.
        let (wb, sheets) = book();
        let _ = notices();
        for (from, to, why) in [
            ("'Table'!$B$2:$B$4", "Gone!$B$2:$B$4", "no sheet named"),
            (
                "'Table'!$B$2:$B$4",
                "[1]Table!$B$2:$B$4",
                "another workbook",
            ),
            (
                "'Table'!$B$2:$B$4",
                "$B$2:$B$4",
                "neither a sheet reference",
            ),
        ] {
            let xml = chart_xml(&sheets, 1).replace(from, to);
            assert!(filled(&xml, &wb, &sheets)[0].2.is_empty());
            let got = notices();
            assert!(
                got.iter().any(|m| m.contains(to) && m.contains(why)),
                "{to}: {got:?}"
            );
        }
    }

    #[test]
    fn cells_win_over_a_stale_cache_only_once_edited_and_an_unresolved_ref_keeps_it() {
        // Catches: an edited cell leaving its chart on the old cached values, and (the other way) an
        // untouched file's cache being replaced, or replaced by nothing when its reference cannot be read.
        let (wb, sheets) = book();
        let _ = notices();
        let cached = |f: &str| {
            chart_xml(&sheets, 1).replace(
                "<f>'Table'!$B$2:$B$4</f>",
                &format!(
                    "<f>{f}</f><numCache><ptCount val=\"1\"/><pt idx=\"0\"><v>99</v></pt></numCache>"
                ),
            )
        };
        let fill = |xml: &str, follow: bool| {
            let mut space = parse_chart_space_xml(xml).chart_space;
            fill_from_cells(
                PART,
                &mut space,
                &wb,
                AllSheetsRef::Sparse(&sheets),
                Some(1),
                follow,
            );
            let values = space.plot_area.groups[0].series[0].values.clone();
            values
                .and_then(|v| v.cache)
                .map(|c| c.points.into_iter().map(|p| p.value).collect::<Vec<_>>())
                .expect("cache")
        };
        let xml = cached("'Table'!$B$2:$B$4");
        assert_eq!(fill(&xml, true), ["10", "7", "4"]);
        assert_eq!(fill(&xml, false), ["99"]);
        assert_eq!(fill(&cached("Gone!$B$2:$B$4"), true), ["99"]);
        assert!(notices().is_empty(), "a kept cache is not a notice");
    }
}
