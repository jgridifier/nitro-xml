// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/edit/sheets.ts,
// src/core/xlsx/edit/dimensions.ts, src/core/xlsx/edit/columns.ts, and
// sheet-name helpers in src/core/xlsx/workbook.ts; changes listed in PROVENANCE.md.
//! Row/column size and hide; sheet add, rename, delete and reorder (#67).
//!
//! Formula sheet-ref rewrite (`renameSheetInFormula` / `deleteSheetInFormula`) waits on the
//! formula transform port — the #50 structure scripts do not exercise cross-sheet refs.

use nitro_xml_opc::small_sort::SmallSort;
use std::any::Any;
use std::collections::{BTreeMap, HashMap, HashSet};

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::Value;

use crate::model::{
    ActiveWorksheet, CellAddress, ColumnInfo, DefinedName, FreezePane, RowInfo, SheetState,
    SheetStub,
};
use crate::sheet_props::default_sheet_view;

use super::host::XlsxHost;

const MAX_WIDTH: f64 = 255.0;
const MAX_HEIGHT: f64 = 409.0;
const INVALID_SHEET_CHARS: &[char] = &['\\', '/', '?', '*', '[', ']', ':'];

fn host_mut(host: &mut dyn Any) -> Result<&mut XlsxHost, EditError> {
    host.downcast_mut::<XlsxHost>()
        .ok_or_else(|| EditError::Other {
            message: "expected XlsxHost".into(),
        })
}

fn arg_u32(args: &Value, key: &str) -> Result<u32, EditError> {
    args.get(key)
        .and_then(|v| v.as_u64())
        .map(|n| n as u32)
        .ok_or_else(|| EditError::Other {
            message: format!("missing or invalid `{key}`"),
        })
}

fn assert_unlocked(host: &XlsxHost) -> Result<(), EditError> {
    if host.workbook.structure_locked == Some(true) {
        return Err(EditError::Other {
            message: "The workbook structure is protected.".into(),
        });
    }
    Ok(())
}

/// Why a sheet name is invalid, or `None` when acceptable (Excel rules).
pub fn validate_sheet_name(
    host: &XlsxHost,
    name: &str,
    except_index: Option<usize>,
) -> Option<String> {
    if name.trim().is_empty() {
        return Some("A sheet name cannot be blank.".into());
    }
    if name.len() > 31 {
        return Some("A sheet name can have at most 31 characters.".into());
    }
    if name.chars().any(|c| INVALID_SHEET_CHARS.contains(&c)) {
        return Some("A sheet name cannot contain \\ / ? * [ ] or :".into());
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Some("A sheet name cannot start or end with an apostrophe.".into());
    }
    if name.eq_ignore_ascii_case("history") {
        return Some("\"History\" is reserved by Excel.".into());
    }
    let lower = name.to_ascii_lowercase();
    for (i, sh) in host.sheets.iter().enumerate() {
        if except_index == Some(i) {
            continue;
        }
        if sh.name.to_ascii_lowercase() == lower {
            return Some("That name is already taken.".into());
        }
    }
    None
}

/// A sheet deleted in this session keeps its id: undo brings it back by it, and the rules journal names it.
fn next_sheet_id(host: &XlsxHost) -> u32 {
    let mut id = host
        .sheets
        .iter()
        .map(|s| s.sheet_id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    while host.cf_log.mentions(id) {
        id = id.saturating_add(1);
    }
    id
}

fn next_sheet_name(host: &XlsxHost, base: &str) -> String {
    let mut n = host.sheets.len() + 1;
    loop {
        let name = format!("{base}{n}");
        if validate_sheet_name(host, &name, None).is_none() {
            return name;
        }
        n += 1;
    }
}

pub(crate) fn empty_worksheet(name: String, sheet_id: u32) -> ActiveWorksheet {
    ActiveWorksheet {
        name,
        sheet_id,
        state: SheetState::Visible,
        part_name: None,
        default_row_height: 15.0,
        default_col_width: None,
        format: None,
        view: default_sheet_view(),
        columns: Vec::new(),
        merges: Vec::new(),
        row_info: BTreeMap::new(),
        cell_store: None,
        cells: Vec::new(),
        cell_pos: Default::default(),
        data_validations: Vec::new(),
        notes: Vec::new(),
        hyperlinks: Vec::new(),
        ext_lst: Vec::new(),
        sparkline_groups: Vec::new(),
        drawings: Vec::new(),
        conditional_formats: Vec::new(),
        auto_filter: None,
        pivot_tables: Vec::new(),
        tables: Vec::new(),
        data_tables: Vec::new(),
        dimension: None,
        fitted: Default::default(),
        ignored_errors: Vec::new(),
        page_layout: Default::default(),
    }
}

fn stub_from_ws(ws: &ActiveWorksheet) -> SheetStub {
    SheetStub {
        name: ws.name.clone(),
        sheet_id: ws.sheet_id,
        state: ws.state,
        part_name: ws.part_name.clone(),
        page_setup: None,
    }
}

fn sync_workbook_stubs(host: &mut XlsxHost) {
    host.workbook.sheets = host.sheets.iter().map(stub_from_ws).collect();
}

/// Remap sheet-scoped defined names after sheet order changes (`undefined` → drop).
fn remap_defined_names(host: &mut XlsxHost, map: impl Fn(u32) -> Option<u32>) {
    let mut kept = Vec::with_capacity(host.workbook.defined_names.len());
    for mut name in host.workbook.defined_names.drain(..) {
        if let Some(local) = name.local_sheet {
            match map(local) {
                Some(next) => {
                    name.local_sheet = Some(next);
                    kept.push(name);
                }
                None => { /* drop sheet-scoped name */ }
            }
        } else {
            kept.push(name);
        }
    }
    host.workbook.defined_names = kept;
}

fn visible_count(host: &XlsxHost) -> usize {
    host.sheets
        .iter()
        .filter(|s| s.state == SheetState::Visible)
        .count()
}

fn nearest_visible(host: &XlsxHost, index: usize) -> u32 {
    for i in index..host.sheets.len() {
        if host.sheets[i].state == SheetState::Visible {
            return i as u32;
        }
    }
    for i in (0..index).rev() {
        if host.sheets[i].state == SheetState::Visible {
            return i as u32;
        }
    }
    0
}

/// Adds an empty sheet (appended by default), makes it active, returns its index.
pub fn add_sheet(
    host: &mut XlsxHost,
    name: Option<&str>,
    at: Option<u32>,
) -> Result<u32, EditError> {
    assert_unlocked(host)?;
    let sheet_name = match name {
        Some(n) => n.to_owned(),
        None => next_sheet_name(host, "Sheet"),
    };
    if let Some(problem) = validate_sheet_name(host, &sheet_name, None) {
        return Err(EditError::Other { message: problem });
    }
    let index = {
        let len = host.sheets.len();
        let at = at.map(|a| a as usize).unwrap_or(len);
        at.min(len)
    };
    let ws = empty_worksheet(sheet_name, next_sheet_id(host));
    insert_sheet_at(host, index, ws);
    Ok(index as u32)
}

/// Insert `ws` at `index`, shifting sheet-indexed bookkeeping, and make it the active sheet.
fn insert_sheet_at(host: &mut XlsxHost, index: usize, ws: ActiveWorksheet) {
    // The id may be one an undone insert gave out.
    host.cf_log.forget(ws.sheet_id);
    host.file_charts.forget_sheet(ws.sheet_id);
    host.sheets.insert(index, ws);
    sync_workbook_stubs(host);
    remap_defined_names(host, |i| {
        let i = i as usize;
        Some(if i >= index { (i + 1) as u32 } else { i as u32 })
    });
    // Retarget touched cells whose sheet index shifted.
    let shifted: Vec<_> = host
        .touched
        .iter()
        .copied()
        .map(|(s, r, c)| {
            if s as usize >= index {
                (s + 1, r, c)
            } else {
                (s, r, c)
            }
        })
        .collect();
    host.touched = shifted.into_iter().collect();
    host.remap_sheet_indexes(|i| Some(if (i as usize) >= index { i + 1 } else { i }));
    host.mark_structure_dirty();
    host.dirty_sheets.insert(index as u32);
    host.workbook.active_sheet = index as u32;
}

/// Copies the sheet at `index` to just after it (`Name (2)`), makes the copy active.
///
/// As in Excel, the copy has tables, charts, pictures and sheet-scoped names of its own: its formulas name the copied
/// tables, and its charts read the copied cells. A formula that spells out the source's name still reads the source.
pub fn duplicate_sheet(host: &mut XlsxHost, index: u32, at: Option<u32>) -> Result<u32, EditError> {
    assert_unlocked(host)?;
    let src = host
        .sheets
        .get(index as usize)
        .ok_or_else(|| EditError::Other {
            message: format!("No sheet at index {index}"),
        })?
        .clone();
    let mut n = 2;
    let name = loop {
        let suffix = format!(" ({n})");
        let base: String = src
            .name
            .chars()
            .take(31usize.saturating_sub(suffix.chars().count()))
            .collect();
        let candidate = format!("{base}{suffix}");
        if validate_sheet_name(host, &candidate, None).is_none() {
            break candidate;
        }
        n += 1;
    };
    let src_id = src.sheet_id;
    let src_name = src.name.clone();
    let src_part = src.part_name.clone();
    let mut copy = src;
    copy.name = name;
    copy.sheet_id = next_sheet_id(host);
    copy.part_name = None;
    // The copy has no part to carry these from.
    for rule in &mut copy.data_validations {
        rule.from_ext = false;
    }
    copy.page_layout.authored = true;
    copy.page_layout.protection_authored = true;
    for f in copy
        .sparkline_groups
        .iter_mut()
        .flat_map(|g| g.sparklines.iter_mut().map(|l| &mut l.formula))
        .flatten()
    {
        if let Some(own) = super::sheet_refs::rename_sheet_in_formula(f, &src_name, &copy.name) {
            *f = own;
        }
    }
    let sparklines = !copy.sparkline_groups.is_empty();
    let old_tables: Vec<(u32, String)> = crate::table::live_tables(&copy)
        .map(|t| (t.id, t.display_name.clone()))
        .collect();
    copy.tables = super::tables::duplicate_tables(host, &copy.tables);
    let (mut table_ids, mut table_names) = (Vec::new(), Vec::new());
    for ((id, name), new) in old_tables.into_iter().zip(&copy.tables) {
        table_ids.push((id, new.id));
        table_names.push((name, new.display_name.clone()));
    }
    super::tables::point_at_copies(&mut copy.cells, &table_names);
    let own_names: Vec<DefinedName> = host
        .workbook
        .defined_names
        .iter()
        .filter(|n| n.local_sheet == Some(index))
        .map(|n| {
            let named =
                super::sheet_refs::rename_sheet_in_formula(&n.formula, &src_name, &copy.name)
                    .unwrap_or_else(|| n.formula.clone());
            DefinedName {
                formula: super::tables::with_copies(&named, &table_names).unwrap_or(named),
                ..n.clone()
            }
        })
        .collect();
    let mut pivot_names = Vec::new();
    copy.pivot_tables = super::pivots::duplicate(host, &copy.pivot_tables, &mut pivot_names);
    let drawing = super::file_charts::copy_charts(
        host,
        &src_name,
        &mut copy,
        (src_id, src_part),
        &pivot_names,
    );
    // The copy has no drawing to take a note's shape from, and a conversation there is one of its own.
    for note in &mut copy.notes {
        note.shape_at = None;
        if let Some(thread) = &note.thread {
            let seed = format!("sheet|{}", copy.sheet_id);
            *note = crate::notes::Note::of_thread(
                note.row,
                note.col,
                super::comments::copy_of(host, thread, &seed),
            );
        }
    }
    copy.state = SheetState::Visible;
    // Selection and scroll belong to the original.
    copy.view = crate::sheet_props::default_sheet_view();
    let color = host
        .tab_color_edits
        .get(&src_id)
        .cloned()
        .or_else(|| host.tab_color_base.get(&src_id).cloned().map(Some));
    let at = at
        .map_or(index as usize + 1, |a| a as usize)
        .min(host.sheets.len());
    insert_sheet_at(host, at, copy);
    let id = host.sheets[at].sheet_id;
    if let Some(drawing) = drawing {
        super::file_charts::keep_copied(host, id, drawing);
    }
    super::chart::copy_sheet(host, src_id, id);
    host.workbook
        .defined_names
        .extend(own_names.into_iter().map(|n| DefinedName {
            local_sheet: Some(at as u32),
            ..n
        }));
    if let Some(color) = color {
        host.tab_color_edits.insert(id, color);
    }
    if sparklines {
        host.spark_authored.insert(id);
    }
    host.cf_record(
        super::cf_journal::CfEvent::Duplicate {
            from: src_id,
            to: id,
        },
        Vec::new(),
    );
    host.dv_authored.insert(id);
    host.link_authored.insert(id);
    if !host.sheets[at].ignored_errors.is_empty() {
        host.ignored_authored.insert(id);
    }
    super::slicers::copy_sheet(host, src_id, id, &table_ids, &pivot_names);
    Ok(at as u32)
}

/// Hide or unhide the sheet at `index`. The last visible sheet cannot be hidden.
pub fn set_sheet_state(
    host: &mut XlsxHost,
    index: u32,
    state: SheetState,
) -> Result<(), EditError> {
    assert_unlocked(host)?;
    let idx = index as usize;
    let cur = host
        .sheets
        .get(idx)
        .ok_or_else(|| EditError::Other {
            message: format!("No sheet at index {index}"),
        })?
        .state;
    if cur == state {
        return Ok(());
    }
    if state != SheetState::Visible && cur == SheetState::Visible && visible_count(host) <= 1 {
        return Err(EditError::Other {
            message: "A workbook must contain at least one visible sheet.".into(),
        });
    }
    host.sheets[idx].state = state;
    sync_workbook_stubs(host);
    host.mark_structure_dirty();
    if state == SheetState::Visible {
        host.workbook.active_sheet = index;
    } else if host.workbook.active_sheet as usize == idx {
        host.workbook.active_sheet = nearest_visible(host, idx);
    }
    Ok(())
}

/// Set (`#RRGGBB` / `RRGGBB`) or clear (`None`) the tab colour of the sheet at `index`.
pub fn set_tab_color(
    host: &mut XlsxHost,
    index: u32,
    color: Option<&str>,
) -> Result<(), EditError> {
    let sheet_id = host
        .sheets
        .get(index as usize)
        .ok_or_else(|| EditError::Other {
            message: format!("No sheet at index {index}"),
        })?
        .sheet_id;
    let color = match color {
        None => None,
        Some(c) => {
            let hex = c.trim_start_matches('#').to_ascii_uppercase();
            if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(EditError::Other {
                    message: format!("Tab colour must be #RRGGBB, got {c}"),
                });
            }
            Some(hex)
        }
    };
    host.tab_color_edits.insert(sheet_id, color);
    host.dirty_sheets.insert(index);
    Ok(())
}

/// View settings one `setSheetView` edit changes; `None` leaves a field as it is.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SheetViewPatch {
    pub show_grid_lines: Option<bool>,
    pub show_headers: Option<bool>,
    pub show_formulas: Option<bool>,
    /// `Some(None)` restores the automatic gridline colour.
    pub grid_color_id: Option<Option<u32>>,
    pub zoom: Option<f64>,
    pub freeze: Option<FreezeRequest>,
}

/// A freeze at the viewer's scroll position: `rows` / `cols` frozen from the first visible row /
/// column `(top_row, top_col)`, the way Excel freezes. `rows == 0 && cols == 0` removes the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreezeRequest {
    pub rows: u32,
    pub cols: u32,
    pub top_row: u32,
    pub top_col: u32,
}

/// `freezeRows` / `freezeCols` of a `setSheetView` edit: absent means "leave the pane", present means
/// the new split (a missing half is 0). A value that is not a count is an error, never an unfreeze.
/// A freeze must also say where the view is scrolled to (`topLeftRow` / `topLeftCol`, 0-based).
fn freeze_arg(args: &Value) -> Result<Option<FreezeRequest>, EditError> {
    let count = |key: &str| -> Result<Option<u32>, EditError> {
        match args.get(key) {
            None => Ok(None),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| EditError::Other {
                    message: format!("{key} must be a non-negative integer"),
                }),
        }
    };
    let (rows, cols) = (count("freezeRows")?, count("freezeCols")?);
    if rows.is_none() && cols.is_none() {
        return Ok(None);
    }
    let top = |key: &str| -> Result<u32, EditError> {
        count(key)?.ok_or_else(|| EditError::Other {
            message: format!("{key} is required to freeze panes"),
        })
    };
    Ok(Some(FreezeRequest {
        rows: rows.unwrap_or(0),
        cols: cols.unwrap_or(0),
        top_row: top("topLeftRow")?,
        top_col: top("topLeftCol")?,
    }))
}

/// View > Show / Zoom for the sheet at `index`: only that sheet's `sheetView` attributes change.
pub fn set_sheet_view(
    host: &mut XlsxHost,
    index: u32,
    patch: &SheetViewPatch,
) -> Result<(), EditError> {
    let sheet = host
        .sheets
        .get_mut(index as usize)
        .ok_or_else(|| EditError::Other {
            message: format!("No sheet at index {index}"),
        })?;
    if let Some(id) = patch.grid_color_id.flatten() {
        if crate::view::colors::INDEXED_COLORS
            .get(id as usize)
            .is_none()
        {
            return Err(EditError::Other {
                message: format!("gridColorId {id} is not an indexed colour"),
            });
        }
    }
    if let Some(f) = patch.freeze {
        // The split is the first scrolling row / column, so it must still be a cell.
        if f.top_row > crate::address::MAX_ROW
            || f.top_col > crate::address::MAX_COL
            || u64::from(f.top_row) + u64::from(f.rows) > u64::from(crate::address::MAX_ROW)
            || u64::from(f.top_col) + u64::from(f.cols) > u64::from(crate::address::MAX_COL)
        {
            return Err(EditError::Other {
                message: format!(
                    "cannot freeze {} rows and {} columns from row {} / column {} (0-based)",
                    f.rows, f.cols, f.top_row, f.top_col
                ),
            });
        }
    }
    if let Some(z) = patch.zoom {
        if !(10.0..=400.0).contains(&z) {
            return Err(EditError::Other {
                message: format!("zoom must be 10..400, got {z}"),
            });
        }
        sheet.view.zoom = z;
    }
    if let Some(v) = patch.show_grid_lines {
        sheet.view.show_grid_lines = v;
    }
    if let Some(v) = patch.show_headers {
        sheet.view.show_headers = v;
    }
    if let Some(v) = patch.show_formulas {
        sheet.view.show_formulas = v.then_some(true);
    }
    if let Some(c) = patch.grid_color_id {
        sheet.view.grid_color_id = c;
    }
    if let Some(f) = patch.freeze {
        if f.rows > 0 || f.cols > 0 {
            // Rows scrolled out of view above the band stay hidden behind it, as in Excel. An axis
            // that is not frozen keeps scrolling from the view's first visible row / column.
            let origin_row = if f.rows > 0 { f.top_row } else { 0 };
            let origin_col = if f.cols > 0 { f.top_col } else { 0 };
            let rows = if f.rows > 0 { f.top_row + f.rows } else { 0 };
            let cols = if f.cols > 0 { f.top_col + f.cols } else { 0 };
            sheet.view.freeze = Some(FreezePane {
                rows,
                cols,
                origin_row,
                origin_col,
            });
            // The scrolling pane starts right after the band.
            sheet.view.top_left = Some(CellAddress {
                row: if f.rows > 0 { rows } else { f.top_row },
                col: if f.cols > 0 { cols } else { f.top_col },
            });
        } else {
            sheet.view.freeze = None;
            // The saved pane origin described the old split.
            sheet.view.top_left = None;
        }
    }
    host.dirty_sheets.insert(index);
    Ok(())
}

/// Deletes a sheet. Sheet-scoped names go with it.
///
/// Formulas that referenced it read `#REF!` (lexical rewrite; charts and hyperlinks are carried verbatim).
pub fn delete_sheet(host: &mut XlsxHost, index: u32) -> Result<(), EditError> {
    assert_unlocked(host)?;
    let idx = index as usize;
    let sheet = host.sheets.get(idx).ok_or_else(|| EditError::Other {
        message: format!("No sheet at index {index}"),
    })?;
    if sheet.state == SheetState::Visible && visible_count(host) <= 1 {
        return Err(EditError::Other {
            message: "A workbook must contain at least one visible sheet.".into(),
        });
    }
    let removed = host.sheets.remove(idx);
    // Charts go with their sheet (undo brings both back from the snapshot).
    host.charts.retain(|c| c.sheet_id != removed.sheet_id);
    host.removed_sheets
        .insert(removed.sheet_id, removed.clone());
    sync_workbook_stubs(host);
    let mut ref_dirty: Vec<u32> = Vec::new();
    {
        use super::sheet_refs::delete_sheet_in_formula;
        for name in &mut host.workbook.defined_names {
            if let Some(next) = delete_sheet_in_formula(&name.formula, &removed.name) {
                name.formula = next;
            }
        }
        let dirty = &mut ref_dirty;
        for (si, sheet) in host.sheets.iter_mut().enumerate() {
            let mut any = false;
            for cell in &mut sheet.cells {
                if let Some(next) = cell
                    .formula
                    .as_deref()
                    .and_then(|f| delete_sheet_in_formula(f, &removed.name))
                {
                    cell.formula = Some(next);
                    any = true;
                }
            }
            if any {
                dirty.push(si as u32);
            }
        }
        host.all_formulas_stale = true;
    }
    remap_defined_names(host, |i| {
        let i = i as usize;
        if i == idx {
            None
        } else if i > idx {
            Some((i - 1) as u32)
        } else {
            Some(i as u32)
        }
    });
    let shifted: Vec<_> = host
        .touched
        .iter()
        .copied()
        .filter_map(|(s, r, c)| {
            let si = s as usize;
            if si == idx {
                None
            } else if si > idx {
                Some((s - 1, r, c))
            } else {
                Some((s, r, c))
            }
        })
        .collect();
    host.touched = shifted.into_iter().collect();
    host.remap_sheet_indexes(|i| {
        let i = i as usize;
        if i == idx {
            None
        } else if i > idx {
            Some((i - 1) as u32)
        } else {
            Some(i as u32)
        }
    });
    host.dirty_sheets.extend(ref_dirty);
    host.delete_in_rules(removed.sheet_id, &removed.name);
    host.mark_structure_dirty();
    let active = host.workbook.active_sheet as usize;
    if active > idx {
        host.workbook.active_sheet -= 1;
    } else if active == idx {
        host.workbook.active_sheet =
            nearest_visible(host, idx.min(host.sheets.len().saturating_sub(1)));
    }
    Ok(())
}

/// Renames a sheet.
///
/// Formulas, defined names, links and charts follow the new name.
pub fn rename_sheet(host: &mut XlsxHost, index: u32, name: &str) -> Result<(), EditError> {
    assert_unlocked(host)?;
    let idx = index as usize;
    let sheet = host.sheets.get(idx).ok_or_else(|| EditError::Other {
        message: format!("No sheet at index {index}"),
    })?;
    if sheet.name == name {
        return Ok(());
    }
    if let Some(problem) = validate_sheet_name(host, name, Some(idx)) {
        return Err(EditError::Other { message: problem });
    }
    let old = std::mem::replace(&mut host.sheets[idx].name, name.to_owned());
    sync_workbook_stubs(host);
    rewrite_formula_refs(host, &old, name);
    let id = host.sheets[idx].sheet_id;
    host.rename_in_rules(id, &old, name);
    super::file_charts::rename_sheet(host, &old, name);
    host.sheet_renames.push((old, name.to_owned()));
    host.mark_structure_dirty();
    Ok(())
}

/// Point every formula and defined name that names sheet `old` at `new`.
fn rewrite_formula_refs(host: &mut XlsxHost, old: &str, new: &str) {
    use super::sheet_refs::rename_sheet_in_formula;
    for name in &mut host.workbook.defined_names {
        if let Some(next) = rename_sheet_in_formula(&name.formula, old, new) {
            name.formula = next;
        }
    }
    let mut touched = Vec::new();
    for (si, sheet) in host.sheets.iter_mut().enumerate() {
        let mut any = false;
        for cell in &mut sheet.cells {
            if let Some(next) = cell
                .formula
                .as_deref()
                .and_then(|f| rename_sheet_in_formula(f, old, new))
            {
                cell.formula = Some(next);
                any = true;
            }
        }
        if any {
            touched.push(si as u32);
        }
    }
    host.dirty_sheets.extend(touched);
    super::sparkline_ops::rewrite_refs(host, &|f, _| {
        rename_sheet_in_formula(f, old, new).unwrap_or_else(|| f.to_owned())
    });
    super::pivots::rewrite_sources(host, &|f, _| {
        rename_sheet_in_formula(f, old, new).unwrap_or_else(|| f.to_owned())
    });
    // Links to a place in the workbook follow; their sheets re-render so the carried `<hyperlinks>` can too.
    let mut linked: Vec<u32> = Vec::new();
    for (i, sheet) in host.sheets.iter_mut().enumerate() {
        let mut any = false;
        for place in sheet
            .hyperlinks
            .iter_mut()
            .filter_map(|h| h.location.as_mut())
        {
            any = true;
            if let Some(next) = rename_sheet_in_formula(place, old, new) {
                *place = next;
            }
        }
        if any {
            linked.push(i as u32);
        }
    }
    host.dirty_sheets.extend(linked);
}

/// Moves the sheet at `from` so it ends up at index `to`.
pub fn move_sheet(host: &mut XlsxHost, from: u32, to: u32) -> Result<(), EditError> {
    assert_unlocked(host)?;
    let from_i = from as usize;
    if from_i >= host.sheets.len() {
        return Err(EditError::Other {
            message: format!("No sheet at index {from}"),
        });
    }
    let target = (to as usize).min(host.sheets.len().saturating_sub(1));
    if target == from_i {
        return Ok(());
    }
    let mut order: Vec<usize> = (0..host.sheets.len()).collect();
    let moved = order.remove(from_i);
    order.insert(target, moved);
    let sheets: Vec<_> = order.iter().map(|&i| host.sheets[i].clone()).collect();
    host.sheets = sheets;
    sync_workbook_stubs(host);
    let new_index =
        |old: u32| -> u32 { order.iter().position(|&i| i == old as usize).unwrap_or(0) as u32 };
    remap_defined_names(host, |i| Some(new_index(i)));
    let shifted: Vec<_> = host
        .touched
        .iter()
        .copied()
        .map(|(s, r, c)| (new_index(s), r, c))
        .collect();
    host.touched = shifted.into_iter().collect();
    host.remap_sheet_indexes(|i| Some(new_index(i)));
    host.mark_structure_dirty();
    host.workbook.active_sheet = new_index(host.workbook.active_sheet);
    Ok(())
}

fn props_key(info: &ColumnInfo) -> String {
    // Match upstream: properties without min/max, sorted entries, undefined omitted.
    let mut parts: Vec<String> = Vec::new();
    if let Some(w) = info.width {
        parts.push(format!("[\"width\",{w}]"));
    }
    if info.custom_width == Some(true) {
        parts.push("[\"customWidth\",true]".into());
    }
    if info.hidden == Some(true) {
        parts.push("[\"hidden\",true]".into());
    }
    if let Some(s) = info.style_id {
        parts.push(format!("[\"styleId\",{s}]"));
    }
    if let Some(o) = info.outline_level {
        parts.push(format!("[\"outlineLevel\",{o}]"));
    }
    if info.collapsed == Some(true) {
        parts.push("[\"collapsed\",true]".into());
    }
    if info.best_fit == Some(true) {
        parts.push("[\"bestFit\",true]".into());
    }
    parts.small_sort();
    format!("[{}]", parts.join(","))
}

fn has_props(info: &ColumnInfo) -> bool {
    props_key(info) != "[]"
}

/// Sorts entries, drops empty ones and joins adjacent entries with equal properties.
pub fn normalize_columns(columns: Vec<ColumnInfo>) -> Vec<ColumnInfo> {
    let mut sorted: Vec<ColumnInfo> = columns.into_iter().filter(has_props).collect();
    sorted.small_sort_by_key(|c| c.min);
    let mut out: Vec<ColumnInfo> = Vec::new();
    for info in sorted {
        if let Some(last) = out.last_mut() {
            if last.max + 1 == info.min && props_key(last) == props_key(&info) {
                last.max = info.max;
                continue;
            }
        }
        out.push(info);
    }
    out
}

/// Splits column spans, edits each target column, then normalizes.
pub fn edit_columns(
    sheet: &mut ActiveWorksheet,
    cols: &[u32],
    mut edit: impl FnMut(&mut ColumnInfo),
) {
    let targets: HashSet<u32> = cols.iter().copied().collect();
    let mut singles: HashMap<u32, ColumnInfo> = HashMap::new();
    let mut kept: Vec<ColumnInfo> = Vec::new();
    for info in &sheet.columns {
        let mut run_start = info.min;
        let end = info.max + 1;
        for c in info.min..=end {
            let is_target = c <= info.max && targets.contains(&c);
            if c > info.max || is_target {
                if c > run_start {
                    kept.push(ColumnInfo {
                        min: run_start,
                        max: c - 1,
                        ..info.clone()
                    });
                }
                run_start = c + 1;
            }
            if is_target {
                singles.insert(
                    c,
                    ColumnInfo {
                        min: c,
                        max: c,
                        ..info.clone()
                    },
                );
            }
        }
    }
    for &c in &targets {
        let mut info = singles.remove(&c).unwrap_or(ColumnInfo {
            min: c,
            max: c,
            width: None,
            custom_width: None,
            hidden: None,
            style_id: None,
            outline_level: None,
            collapsed: None,
            best_fit: None,
        });
        edit(&mut info);
        singles.insert(c, info);
    }
    let mut combined = kept;
    combined.extend(singles.into_values());
    sheet.columns = normalize_columns(combined);
}

/// Sets column widths in characters (`None` clears custom width).
pub fn set_column_width(
    host: &mut XlsxHost,
    sheet: u32,
    cols: &[u32],
    width: Option<f64>,
) -> Result<(), EditError> {
    let pairs: Vec<(u32, Option<f64>)> = cols.iter().map(|&c| (c, width)).collect();
    set_column_widths(host, sheet, &pairs)
}

/// Sets each `(column, width)` pair in one edit (one undo step). `None` clears the override;
/// a width of `0` hides the column (Excel's drag-to-zero).
pub fn set_column_widths(
    host: &mut XlsxHost,
    sheet: u32,
    pairs: &[(u32, Option<f64>)],
) -> Result<(), EditError> {
    {
        let sh = host
            .sheet_mut(sheet)
            .map_err(|e| EditError::Other { message: e })?;
        if pairs.is_empty() {
            return Ok(());
        }
        let cols: Vec<u32> = pairs.iter().map(|p| p.0).collect();
        let widths: HashMap<u32, Option<f64>> = pairs
            .iter()
            .map(|&(c, w)| (c, w.map(|w| w.clamp(0.0, MAX_WIDTH))))
            .collect();
        edit_columns(sh, &cols, |info| {
            let next = widths.get(&info.min).copied().flatten();
            match next {
                None => {
                    info.width = None;
                    info.custom_width = None;
                    info.best_fit = None;
                }
                Some(w) => {
                    info.width = Some(w);
                    info.custom_width = Some(true);
                    info.best_fit = None;
                    if w == 0.0 {
                        info.hidden = Some(true);
                    } else {
                        info.hidden = None;
                    }
                }
            }
        });
    }
    host.dirty_sheets.insert(sheet);
    Ok(())
}

/// Sets row heights in points.
pub fn set_row_height(
    host: &mut XlsxHost,
    sheet: u32,
    rows: &[u32],
    height: f64,
) -> Result<(), EditError> {
    {
        let sh = host
            .sheet_mut(sheet)
            .map_err(|e| EditError::Other { message: e })?;
        if rows.is_empty() {
            return Ok(());
        }
        let h = height.clamp(0.0, MAX_HEIGHT);
        for &row in rows {
            let mut info = sh.row_info.get(&row).cloned().unwrap_or_default();
            info.height = Some(h);
            info.custom_height = Some(true);
            if h == 0.0 {
                info.hidden = Some(true);
            } else {
                info.hidden = None;
            }
            if info == RowInfo::default() {
                sh.row_info.remove(&row);
            } else {
                sh.row_info.insert(row, info);
            }
        }
    }
    host.dirty_sheets.insert(sheet);
    Ok(())
}

/// Hide or unhide rows or columns.
pub fn set_hidden(
    host: &mut XlsxHost,
    sheet: u32,
    axis: &str,
    indices: &[u32],
    hidden: bool,
) -> Result<(), EditError> {
    {
        let sh = host
            .sheet_mut(sheet)
            .map_err(|e| EditError::Other { message: e })?;
        if indices.is_empty() {
            return Ok(());
        }
        match axis {
            "col" => {
                edit_columns(sh, indices, |info| {
                    if hidden {
                        info.hidden = Some(true);
                    } else {
                        info.hidden = None;
                        // A column hidden by a zero width (drag to zero, Column Width 0) comes back at the default.
                        if info.width == Some(0.0) {
                            info.width = None;
                            info.custom_width = None;
                        }
                    }
                });
            }
            "row" => {
                for &row in indices {
                    let mut info = sh.row_info.get(&row).cloned().unwrap_or_default();
                    if hidden {
                        info.hidden = Some(true);
                    } else {
                        info.hidden = None;
                        // A row hidden by a zero height comes back at the default.
                        if info.height == Some(0.0) {
                            info.height = None;
                            info.custom_height = None;
                        }
                    }
                    if info == RowInfo::default() {
                        sh.row_info.remove(&row);
                    } else {
                        sh.row_info.insert(row, info);
                    }
                }
            }
            other => {
                return Err(EditError::Other {
                    message: format!("setHidden axis must be row|col, got {other}"),
                });
            }
        }
    }
    host.dirty_sheets.insert(sheet);
    Ok(())
}

/// Home > Format > Default Width: the width of every column nobody sized, in characters (Excel's "Standard column
/// width"). The file stores it with the cell padding added, as for any column width.
pub fn set_default_column_width(
    host: &mut XlsxHost,
    sheet: u32,
    chars: f64,
) -> Result<(), EditError> {
    if !chars.is_finite() || chars <= 0.0 || chars > MAX_WIDTH {
        return Err(size_err(
            "setDefaultColumnWidth",
            format!("width must be a number above 0 and up to {MAX_WIDTH}"),
        ));
    }
    let width = crate::view::units::characters_to_column_width(
        chars,
        crate::view::units::DEFAULT_MAX_DIGIT_WIDTH,
    );
    host.sheet_mut(sheet)
        .map_err(|e| EditError::Other { message: e })?
        .default_col_width = Some(width);
    host.dirty_sheets.insert(sheet);
    Ok(())
}

/// Register `addSheet`, `renameSheet`, `deleteSheet`, `setColumnWidth`, `setRowHeight`, `setHidden` and
/// `setDefaultColumnWidth` runners.
pub fn register_structure_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setHidden", "setHidden").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let axis = args
                .get("axis")
                .and_then(|v| v.as_str())
                .ok_or_else(|| size_err("setHidden", "axis must be row or col".into()))?;
            let indices = index_list(args, "indices", "setHidden")?;
            let hidden = args
                .get("hidden")
                .and_then(|v| v.as_bool())
                .ok_or_else(|| size_err("setHidden", "hidden must be true or false".into()))?;
            set_hidden(h, sheet, axis, &indices, hidden)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "setHidden").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setDefaultColumnWidth", "setDefaultColumnWidth").with_runner(
            |host, args| {
                let h = host_mut(host)?;
                let sheet = arg_u32(args, "sheet")?;
                let width = args.get("width").and_then(|v| v.as_f64()).ok_or_else(|| {
                    size_err("setDefaultColumnWidth", "width must be a number".into())
                })?;
                set_default_column_width(h, sheet, width)?;
                Ok(
                    ChangeSet::new(ChangeKind::Structure, "setDefaultColumnWidth")
                        .with_sheet(sheet),
                )
            },
        ),
    );
    registry.register(
        Command::stub("addSheet", "addSheet").with_runner(|host, args| {
            let h = host_mut(host)?;
            let name = args.get("name").and_then(|v| v.as_str()).map(str::to_owned);
            let at = args.get("at").and_then(|v| v.as_u64()).map(|n| n as u32);
            let index = add_sheet(h, name.as_deref(), at)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "addSheet").with_sheet(index))
        }),
    );
    registry.register(
        Command::stub("renameSheet", "renameSheet").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = arg_u32(args, "index")?;
            let name =
                args.get("name")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| EditError::Other {
                        message: "renameSheet missing name".into(),
                    })?;
            rename_sheet(h, index, name)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "renameSheet").with_sheet(index))
        }),
    );
    registry.register(
        Command::stub("moveSheet", "moveSheet").with_runner(|host, args| {
            let h = host_mut(host)?;
            let (from, to) = (arg_u32(args, "from")?, arg_u32(args, "to")?);
            move_sheet(h, from, to)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "moveSheet").with_sheet(to))
        }),
    );
    registry.register(
        Command::stub("duplicateSheet", "duplicateSheet").with_runner(|host, args| {
            let h = host_mut(host)?;
            let at = args.get("at").and_then(|v| v.as_u64()).map(|n| n as u32);
            let at = duplicate_sheet(h, arg_u32(args, "index")?, at)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "duplicateSheet").with_sheet(at))
        }),
    );
    registry.register(
        Command::stub("setSheetState", "setSheetState").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = arg_u32(args, "index")?;
            let state = match args.get("state").and_then(|v| v.as_str()) {
                Some("visible") => SheetState::Visible,
                Some("hidden") => SheetState::Hidden,
                other => {
                    return Err(EditError::Other {
                        message: format!(
                            "setSheetState state must be visible|hidden, got {other:?}"
                        ),
                    })
                }
            };
            set_sheet_state(h, index, state)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "setSheetState").with_sheet(index))
        }),
    );
    registry.register(
        Command::stub("setTabColor", "setTabColor").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = arg_u32(args, "index")?;
            set_tab_color(h, index, args.get("color").and_then(|v| v.as_str()))?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "setTabColor").with_sheet(index))
        }),
    );
    registry.register(
        Command::stub("setSheetView", "setSheetView").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = arg_u32(args, "sheet")?;
            let flag = |k: &str| args.get(k).and_then(|v| v.as_bool());
            let patch = SheetViewPatch {
                show_grid_lines: flag("showGridLines"),
                show_headers: flag("showHeaders"),
                show_formulas: flag("showFormulas"),
                // `null` (or a missing id) restores the automatic colour.
                grid_color_id: args
                    .get("gridColorId")
                    .map(|v| v.as_u64().map(|n| n as u32)),
                zoom: args.get("zoom").and_then(|v| v.as_f64()),
                freeze: freeze_arg(args)?,
            };
            set_sheet_view(h, index, &patch)?;
            Ok(ChangeSet::new(ChangeKind::Meta, "setSheetView").with_sheet(index))
        }),
    );
    registry.register(
        Command::stub("deleteSheet", "deleteSheet").with_runner(|host, args| {
            let h = host_mut(host)?;
            let index = arg_u32(args, "index")?;
            delete_sheet(h, index)?;
            Ok(ChangeSet::new(ChangeKind::Sheets, "deleteSheet"))
        }),
    );
    registry.register(
        Command::stub("setColumnWidth", "setColumnWidth").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let cols = index_list(args, "cols", "setColumnWidth")?;
            match args.get("widths") {
                // Per-column widths (multi-column AutoFit) in one undo step.
                Some(w) => {
                    let widths = w.as_array().ok_or_else(|| {
                        size_err("setColumnWidth", "widths must be an array".into())
                    })?;
                    if widths.len() != cols.len() {
                        return Err(size_err("setColumnWidth", "widths must match cols".into()));
                    }
                    let pairs = cols
                        .iter()
                        .copied()
                        .zip(widths)
                        .map(|(c, w)| Ok((c, optional_size(w, "setColumnWidth", "width")?)))
                        .collect::<Result<Vec<_>, EditError>>()?;
                    set_column_widths(h, sheet, &pairs)?;
                }
                None => {
                    let width = match args.get("width") {
                        None => None,
                        Some(w) => optional_size(w, "setColumnWidth", "width")?,
                    };
                    set_column_width(h, sheet, &cols, width)?;
                }
            }
            Ok(ChangeSet::new(ChangeKind::Structure, "setColumnWidth").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("setRowHeight", "setRowHeight").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            let rows = index_list(args, "rows", "setRowHeight")?;
            let height = args
                .get("height")
                .map(|v| optional_size(v, "setRowHeight", "height"))
                .transpose()?
                .flatten()
                .ok_or_else(|| size_err("setRowHeight", "missing height".into()))?;
            set_row_height(h, sheet, &rows, height)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "setRowHeight").with_sheet(sheet))
        }),
    );
    registry.register(
        Command::stub("autoFitRowHeight", "autoFitRowHeight").with_runner(|host, args| {
            let h = host_mut(host)?;
            let sheet = arg_u32(args, "sheet")?;
            super::autosize::autofit_command(h, args)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "autoFitRowHeight").with_sheet(sheet))
        }),
    );
}

fn size_err(cmd: &str, what: String) -> EditError {
    EditError::Other {
        message: format!("{cmd}: {what}"),
    }
}

/// A non-empty array of non-negative integers (`cols` / `rows`).
fn index_list(args: &Value, key: &str, cmd: &str) -> Result<Vec<u32>, EditError> {
    let arr = args
        .get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| size_err(cmd, format!("{key} must be an array")))?;
    if arr.is_empty() {
        return Err(size_err(cmd, format!("{key} must not be empty")));
    }
    arr.iter()
        .map(|x| {
            x.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| {
                    size_err(cmd, format!("{key} entries must be non-negative integers"))
                })
        })
        .collect()
}

/// `null` means "reset to default" (`None`); otherwise a finite number >= 0.
fn optional_size(v: &Value, cmd: &str, what: &str) -> Result<Option<f64>, EditError> {
    if v.is_null() {
        return Ok(None);
    }
    match v.as_f64() {
        Some(n) if n.is_finite() && n >= 0.0 => Ok(Some(n)),
        _ => Err(size_err(
            cmd,
            format!("{what} must be a finite number >= 0 (or null to reset)"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nitro_xml_opc::edit::commands::CommandRegistry;

    #[test]
    fn catches_set_column_width_and_set_row_height_registered() {
        // Catches: setColumnWidth / setRowHeight not registered in register_structure_commands
        let mut registry = CommandRegistry::new();
        register_structure_commands(&mut registry);
        assert!(
            registry.get("setColumnWidth").is_some(),
            "setColumnWidth must be registered"
        );
        assert!(
            registry.get("setRowHeight").is_some(),
            "setRowHeight must be registered"
        );
    }
}
