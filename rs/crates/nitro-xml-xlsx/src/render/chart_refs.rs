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

use nitro_xml_opc::chart::{
    ChartCachePoint, ChartDataCache, ChartDataSource, ChartGroupKind, ChartSpace, ChartTitle,
};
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

/// The `c:strRef` a chart or axis title takes its text from (a rich title has its own text).
fn title_source(title: &ChartTitle) -> Option<&ChartDataSource> {
    let tx = title.tx.as_ref().filter(|t| t.rich.is_none())?;
    tx.reference
        .as_ref()
        .filter(|r| r.kind.as_deref() == Some("strRef"))
}

fn for_each_source(space: &ChartSpace, f: &mut dyn FnMut(&str, &ChartDataSource)) {
    for (slot, title) in std::iter::once(("chart title", space.title.as_ref())).chain(
        space
            .plot_area
            .axes
            .iter()
            .map(|a| ("axis title", a.title.as_ref())),
    ) {
        if let Some(src) = title.and_then(title_source) {
            f(slot, src);
        }
    }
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
    // Titles drawn from a cell: the same rule as a series name. The text is the cell's displayed text; a
    // blank cell is an empty title (not the series-name fallback of a title with no text).
    let fill_title = |label: &str, title: Option<&mut ChartTitle>| {
        let Some(title) = title else { return };
        if title_source(title).is_none() {
            return;
        }
        let Some(tx) = title.tx.as_mut() else { return };
        let Some(src) = tx.reference.as_mut() else {
            return;
        };
        if fill(label, src, Slot::Name) {
            let text = src
                .cache
                .as_ref()
                .and_then(|c| c.points.first())
                .map(|p| p.value.clone())
                .unwrap_or_default();
            tx.text = Some(text.clone());
            title.text = Some(text);
        }
    };
    fill_title("chart title", space.title.as_mut());
    for axis in &mut space.plot_area.axes {
        fill_title("axis title", axis.title.as_mut());
    }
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

/// What a chart does at a blank (`c:dispBlanksAs`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Blanks {
    Gap,
    Zero,
    Span,
}

impl Blanks {
    /// The chart's mode. An absent element is `gap`: Excel reads it so (XlsxWriter omits the element for
    /// `gap`), although the schema's default for the `val` attribute is `zero`.
    pub(crate) fn of(space: &ChartSpace) -> Blanks {
        match space.display_blanks_as.as_deref() {
            Some("zero") => Blanks::Zero,
            Some("span") => Blanks::Span,
            _ => Blanks::Gap,
        }
    }
}

/// Make the painted copy show blanks as `blanks` says; true when line points must be joined across
/// them (the painter does that; every other type, and a scatter that draws markers only, has no line to
/// join, so `span` is `gap` there). `zero` gives every missing value point of a bar, line, area, scatter
/// or radar series the value 0, whether the blank comes from a cell or from a `c:pt` the cache left out.
pub(crate) fn apply_blanks(space: &mut ChartSpace) -> bool {
    let mode = Blanks::of(space);
    if mode == Blanks::Zero {
        for group in &mut space.plot_area.groups {
            if !matches!(
                group.kind,
                ChartGroupKind::Bar
                    | ChartGroupKind::Line
                    | ChartGroupKind::Area
                    | ChartGroupKind::Scatter
                    | ChartGroupKind::Radar
            ) {
                continue;
            }
            for s in &mut group.series {
                let len = [&s.categories, &s.x_values, &s.values, &s.y_values]
                    .into_iter()
                    .filter_map(|src| src.as_ref()?.cache.as_ref())
                    .map(cache_len)
                    .max()
                    .unwrap_or(0);
                for src in [&mut s.values, &mut s.y_values] {
                    if let Some(cache) = src.as_mut().and_then(|s| s.cache.as_mut()) {
                        if cache.cache_type == "number" {
                            zero_blanks(cache, len);
                        }
                    }
                }
            }
        }
    }
    mode == Blanks::Span
}

fn cache_len(cache: &ChartDataCache) -> i64 {
    let mut next = 0;
    for p in &cache.points {
        next = p.index.unwrap_or(next) + 1;
    }
    cache.point_count.unwrap_or(0).max(next)
}

/// Every index below `len` (and the cache's own count) holds a number: a missing or empty point is 0.
fn zero_blanks(cache: &mut ChartDataCache, len: i64) {
    let len = len.max(cache_len(cache));
    let mut next = 0;
    let mut seen = vec![false; len.max(0) as usize];
    for p in &mut cache.points {
        let idx = p.index.unwrap_or(next);
        next = idx + 1;
        p.index = Some(idx);
        if p.value.trim().is_empty() {
            p.value = "0".into();
        }
        if let Some(slot) = usize::try_from(idx).ok().and_then(|i| seen.get_mut(i)) {
            *slot = true;
        }
    }
    for (i, present) in seen.iter().enumerate() {
        if !present {
            cache.points.push(ChartCachePoint {
                index: Some(i as i64),
                value: "0".into(),
                format_code: None,
            });
        }
    }
    cache.point_count = Some(len);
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
    // A sheet's name may hold a parenthesis ("Sheet1 (2)", every copy); outside quotes it is a calculation.
    let mut calculated = false;
    for c in inner.chars() {
        match c {
            '\'' => {
                quoted = !quoted;
                cur.push(c);
            }
            ',' if !quoted => areas.push(std::mem::take(&mut cur)),
            _ => {
                calculated |= c == '(' && !quoted;
                cur.push(c);
            }
        }
    }
    areas.push(cur);
    if quoted || calculated || areas.iter().any(|a| a.trim().is_empty()) {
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
        // The name every duplicated sheet gets, alone and in a union.
        wb.sheets[1].name = "Table (2)".into();
        for f in [
            "'Table (2)'!$B$2:$B$4",
            "('Table (2)'!$B$2:$B$3,'Table (2)'!$B$4)",
        ] {
            let xml = chart_xml(&sheets, 1).replace("'Table'!$B$2:$B$4", f);
            assert_eq!(filled(&xml, &wb, &sheets)[0].2, ["10", "7", "4"], "{f}");
        }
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
            (
                "'Table'!$B$2:$B$4",
                "OFFSET('Table'!$B$2,0,0)",
                "not a valid reference",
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

    /// A chart of one series over five categories whose third value is a `c:pt` the cache leaves out.
    fn blank_chart(kind: &str, blanks: Option<&str>) -> String {
        let blanks = blanks
            .map(|b| format!("<c:dispBlanksAs val=\"{b}\"/>"))
            .unwrap_or_default();
        format!(
            "<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart><c:plotArea><c:{kind}Chart><c:grouping val=\"standard\"/><c:ser><c:idx val=\"0\"/><c:order val=\"0\"/><c:cat><c:strLit><c:ptCount val=\"5\"/><c:pt idx=\"0\"><c:v>a</c:v></c:pt><c:pt idx=\"1\"><c:v>b</c:v></c:pt><c:pt idx=\"2\"><c:v>c</c:v></c:pt><c:pt idx=\"3\"><c:v>d</c:v></c:pt><c:pt idx=\"4\"><c:v>e</c:v></c:pt></c:strLit></c:cat><c:val><c:numRef><c:f>S!$A$1:$A$5</c:f><c:numCache><c:ptCount val=\"5\"/><c:pt idx=\"0\"><c:v>4</c:v></c:pt><c:pt idx=\"1\"><c:v>6</c:v></c:pt><c:pt idx=\"3\"><c:v>5</c:v></c:pt><c:pt idx=\"4\"><c:v>8</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser><c:axId val=\"1\"/><c:axId val=\"2\"/></c:{kind}Chart><c:catAx><c:axId val=\"1\"/><c:crossAx val=\"2\"/></c:catAx><c:valAx><c:axId val=\"2\"/><c:crossAx val=\"1\"/></c:valAx></c:plotArea>{blanks}</c:chart></c:chartSpace>"
        )
    }

    /// The painted copy of `xml`, as the viewer draws it.
    fn painted(xml: &str) -> String {
        let mut space = parse_chart_space_xml(xml).chart_space;
        let span_blanks = apply_blanks(&mut space);
        nitro_xml_render::chart::render_chart_space_svg(
            &space,
            &nitro_xml_render::chart::RenderChartSpaceOptions {
                width: 400,
                height: 300,
                svg: nitro_xml_render::chart::ChartSvgOptions {
                    span_blanks,
                    ..Default::default()
                },
            },
        )
    }

    /// The point counts of the polylines of `svg`, and how many markers it has.
    fn line_shape(svg: &str) -> (Vec<usize>, usize) {
        let runs = svg
            .split("<polyline points=\"")
            .skip(1)
            .map(|p| p[..p.find('"').expect("quote")].split(' ').count())
            .collect();
        (runs, svg.matches("<circle").count())
    }

    #[test]
    fn each_blank_mode_draws_its_line_and_span_on_bars_is_a_gap() {
        // Catches: dispBlanksAs being ignored (a blank always breaking the line), span or zero applied to
        // the wrong chart types, and the element's absence reading as zero (the schema attribute default)
        // when Excel reads it as gap.
        let line = |m: Option<&str>| line_shape(&painted(&blank_chart("line", m)));
        assert_eq!(line(Some("gap")), (vec![2, 2], 4), "a break at the blank");
        assert_eq!(line(Some("zero")), (vec![5], 5), "the blank is a 0 point");
        assert_eq!(
            line(Some("span")),
            (vec![4], 4),
            "joined, no marker at the blank"
        );
        assert_eq!(line(None), line(Some("gap")), "absent element is gap");
        let bar = |m: &str| painted(&blank_chart("bar", Some(m)));
        assert_eq!(bar("span"), bar("gap"), "span has no line to join on bars");
    }

    fn title_chart(f: &str, cache: Option<&str>) -> String {
        let cache = cache
            .map(|c| {
                format!("<strCache><ptCount val=\"1\"/><pt idx=\"0\"><v>{c}</v></pt></strCache>")
            })
            .unwrap_or_default();
        let sheets = book().1;
        chart_xml(&sheets, 1).replace(
            "<chart>",
            &format!("<chart><title><tx><strRef><f>{f}</f>{cache}</strRef></tx></title>"),
        )
    }

    fn fill_title(xml: &str, follow: bool) -> Option<String> {
        let (wb, sheets) = book();
        let mut space = parse_chart_space_xml(xml).chart_space;
        fill_from_cells(
            PART,
            &mut space,
            &wb,
            AllSheetsRef::Sparse(&sheets),
            Some(1),
            follow,
        );
        space.title.and_then(|t| t.text)
    }

    #[test]
    fn a_title_reference_reads_its_cell_without_a_cache_then_follows_edits_and_keeps_an_unreadable_cache(
    ) {
        // Catches: a cache-less title drawing nothing, a cached title ignoring the edited cell (or an
        // untouched file's cache being replaced), and an unresolvable reference losing its cached text.
        let _ = notices();
        assert_eq!(
            fill_title(&title_chart("'Table'!B1", None), false).as_deref(),
            Some("Q1")
        );
        let cached = title_chart("'Table'!B1", Some("Old"));
        assert_eq!(fill_title(&cached, false).as_deref(), Some("Old"));
        assert_eq!(fill_title(&cached, true).as_deref(), Some("Q1"));
        let gone = title_chart("Gone!B1", Some("Old"));
        assert_eq!(fill_title(&gone, true).as_deref(), Some("Old"));
        assert!(notices().is_empty(), "a kept cache is not a notice");
        assert_eq!(fill_title(&title_chart("Gone!B1", None), true), None);
        assert!(notices()
            .iter()
            .any(|m| m.contains("chart title") && m.contains("Gone!B1")));
        // A blank cell is an empty title, not the single series' name.
        assert_eq!(
            fill_title(&title_chart("'Table'!Z99", None), true).as_deref(),
            Some("")
        );
    }
}
