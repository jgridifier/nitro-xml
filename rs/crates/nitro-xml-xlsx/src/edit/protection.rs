// SPDX-License-Identifier: MIT
//! Sheet protection (Review > Protect Sheet, #1466): what a protected sheet refuses, the `protectSheet` command, and the
//! password check.
//!
//! A sheet keeps its `sheetProtection` element as the source wrote it ([`crate::page_layout::PageLayout`]). A flag there
//! says what is *not* allowed (`sort="0"` allows sorting). Locked cells (every cell, unless its format says otherwise)
//! refuse a change; cells with Locked off, and the ranges the file leaves open without a password, take it.
//!
//! A password never enters an edit: the page asks [`password_hash`] or [`matching_hash`] for its hash, and the command
//! carries that. Like Excel's, this keeps people from changing a sheet by accident. It is no encryption.

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::collections::HashMap;

use super::cells::{base_style_id, get_cell, host_mut};
use super::host::{parse_edit_scope_range, XlsxHost};
use crate::address::{parse_range, MAX_COL, MAX_ROW};
use crate::model::{ActiveWorksheet, CellAddress, CellRange, WorkbookSlice};
use crate::page_layout::PageLayout;
use crate::print::attr;

/// An edit the sheet's protection does not allow.
pub const SHEET_PROTECTED: &str = "sheet_protected";
/// Unprotect with no password, or a wrong one.
pub const SHEET_PASSWORD: &str = "sheet_password_wrong";
/// Codes of the refusals this module raises; the code leads the message (`code: message`).
pub const PROTECTION_REFUSAL_CODES: &[&str] =
    &[SHEET_PROTECTED, SHEET_PASSWORD, "protect_sheet_invalid"];

const MESSAGE: &str = "The cell or chart you're trying to change is on a protected sheet. To make a change, unprotect the sheet (Review > Unprotect Sheet). You might be requested to enter a password.";
const WRONG_PASSWORD: &str = "The password you supplied is not correct. Verify that the CAPS LOCK key is off and be sure to use the correct capitalization.";

/// What Excel hashes a new password with.
const SPIN_COUNT: u32 = 100_000;
/// The most rounds a file may ask for (the format's own limit).
const MAX_SPIN_COUNT: u32 = 10_000_000;

/// The flags of `sheetProtection`, and whether the file format protects the thing when the flag is absent.
const FLAGS: &[(&str, bool)] = &[
    ("selectLockedCells", false),
    ("selectUnlockedCells", false),
    ("formatCells", true),
    ("formatColumns", true),
    ("formatRows", true),
    ("insertColumns", true),
    ("insertRows", true),
    ("insertHyperlinks", true),
    ("deleteColumns", true),
    ("deleteRows", true),
    ("sort", true),
    ("autoFilter", true),
    ("pivotTables", true),
    ("objects", false),
    ("scenarios", false),
];

fn refused(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

fn protected() -> EditError {
    refused(SHEET_PROTECTED, MESSAGE)
}

fn on(value: Option<&str>, absent: bool) -> bool {
    match value {
        None => absent,
        Some(v) => matches!(v.trim(), "1" | "true" | "on"),
    }
}

/// The sheet's `sheetProtection` tag while it protects the sheet. The element can be there with `sheet` off, which
/// protects nothing.
fn active(layout: &PageLayout) -> Option<&str> {
    layout
        .protection
        .as_deref()
        .filter(|tag| on(attr(tag, "sheet"), false))
}

pub fn is_protected(sheet: &ActiveWorksheet) -> bool {
    active(&sheet.page_layout).is_some()
}

/// Whether unprotecting asks for a password.
pub fn has_password(sheet: &ActiveWorksheet) -> bool {
    active(&sheet.page_layout).is_some_and(|tag| stored_hash(tag).is_some())
}

fn allows(tag: &str, flag: &str) -> bool {
    let absent = FLAGS
        .iter()
        .find(|(name, _)| *name == flag)
        .is_none_or(|(_, absent)| *absent);
    !on(attr(tag, flag), absent)
}

/// What an edit needs from the protection of the sheets it changes.
enum Needs {
    /// Nothing: it changes the sheet's place, name, view or print setup, or the workbook.
    Nothing,
    /// The cells it writes are unlocked.
    OpenCells,
    /// This flag allows it.
    Flag(&'static str),
    /// The flag allows it, and the cells it changes are unlocked.
    FlagAndOpenCells(&'static str),
    /// Excel has no allowance for it: the sheet must be unprotected.
    Unprotected,
}

fn needs(id: &str, args: &Value) -> Needs {
    let columns = || {
        args.get("axis")
            .and_then(Value::as_str)
            .is_some_and(|a| a.starts_with("col"))
    };
    match id {
        "protectSheet" | "setSheetView" | "setPageLayout" | "setPrintArea" | "setPrintTitles"
        | "defineName" | "addSheet" | "renameSheet" | "deleteSheet" | "moveSheet"
        | "duplicateSheet" | "setSheetState" | "setTabColor" | "showAllNotes" => Needs::Nothing,
        "pasteCells" if super::paste_special::sizes_columns(args) => {
            if args.get("mode").and_then(Value::as_str) == Some("columnWidths") {
                Needs::Flag("formatColumns")
            } else {
                Needs::FlagAndOpenCells("formatColumns")
            }
        }
        "setCellInput" | "setCellValue" | "setCellBlock" | "replaceCells" | "convertToNumber"
        | "fillRange" | "fillSeries" | "pasteCells" | "moveCells" => Needs::OpenCells,
        // Turning Locked off would be a way round the protection, and Excel has no merging on a protected sheet:
        // neither is part of "Format cells".
        "applyStyle" | "applyCellStyle" | "formatCells"
            if args
                .get("patch")
                .is_some_and(|p| p.get("protection").is_some())
                || args.get("merge").is_some_and(|m| !m.is_null()) =>
        {
            Needs::Unprotected
        }
        "applyStyle"
        | "applyCellStyle"
        | "formatCells"
        | "applyBorders"
        | "paintFormat"
        | "addConditionalFormat"
        | "clearConditionalFormats"
        | "updateCfRule"
        | "deleteCfRule"
        | "moveCfRule"
        | "setCfRuleRange"
        | "applyCfChanges" => Needs::Flag("formatCells"),
        "setColumnWidth" | "setDefaultColumnWidth" => Needs::Flag("formatColumns"),
        "setRowHeight" | "autoFitRowHeight" => Needs::Flag("formatRows"),
        "setHidden" if columns() => Needs::Flag("formatColumns"),
        "setHidden" => Needs::Flag("formatRows"),
        "insertRows" => Needs::Flag("insertRows"),
        "insertColumns" => Needs::Flag("insertColumns"),
        "deleteRows" => Needs::FlagAndOpenCells("deleteRows"),
        "deleteColumns" => Needs::FlagAndOpenCells("deleteColumns"),
        // A new PivotTable goes on a sheet of its own; one put on a protected sheet is refused as it is placed.
        "createPivotTable" | "showPivotDetails" => Needs::Nothing,
        "setPivotTable" | "refreshPivotTables" | "removePivotTable" => Needs::Flag("pivotTables"),
        "sortRange" | "sortTable" => Needs::FlagAndOpenCells("sort"),
        "applyColumnFilter" | "clearAutoFilter" | "filterByCellValue" | "reapplyAutoFilter"
        | "applyTableFilter" => Needs::Flag("autoFilter"),
        "setHyperlink" | "removeHyperlink" => Needs::FlagAndOpenCells("insertHyperlinks"),
        "setNote" | "deleteNote" | "showNote" | "addComment" | "replyToComment" | "editComment"
        | "resolveComment" | "deleteComment" | "insertChart" | "setChartBox" | "nudgeChart"
        | "deleteChart" | "setChartType" | "setChartLook" | "setChartRange" | "setChartTitle" => {
            Needs::Flag("objects")
        }
        _ => Needs::Unprotected,
    }
}

fn num(args: &Value, key: &str) -> Option<u32> {
    args.get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

fn span(row: u32, col: u32, rows: u32, cols: u32) -> CellRange {
    CellRange {
        start: CellAddress { row, col },
        end: CellAddress {
            row: row.saturating_add(rows.max(1) - 1).min(MAX_ROW),
            col: col.saturating_add(cols.max(1) - 1).min(MAX_COL),
        },
    }
}

/// The cells `id` changes, by sheet. `None` when its arguments do not say (the command then refuses them itself, or
/// the protected sheet refuses the edit).
fn target_cells(
    host: &XlsxHost,
    id: &str,
    args: &Value,
    scopes: &[EditScope],
) -> Option<Vec<(u32, CellRange)>> {
    let sheet = num(args, "sheet");
    let of_scopes = || {
        let mut out = Vec::new();
        for scope in scopes {
            if let EditScope::Cells { sheet, ranges } = scope {
                for r in ranges {
                    out.push((*sheet, parse_edit_scope_range(r)?));
                }
            }
        }
        (!out.is_empty()).then_some(out)
    };
    match id {
        "moveCells" => {
            let from = parse_range(args.get("range")?.as_str()?)?;
            let sheet = sheet?;
            let to = num(args, "toSheet").unwrap_or(sheet);
            let landed = span(
                num(args, "row")?,
                num(args, "col")?,
                from.end.row - from.start.row + 1,
                from.end.col - from.start.col + 1,
            );
            Some(vec![(sheet, from), (to, landed)])
        }
        "deleteRows" => Some(vec![(
            sheet?,
            span(num(args, "at")?, 0, num(args, "count")?, MAX_COL + 1),
        )]),
        "deleteColumns" => Some(vec![(
            sheet?,
            span(0, num(args, "at")?, MAX_ROW + 1, num(args, "count")?),
        )]),
        "setCellBlock" => {
            let rows = args.get("rows")?.as_array()?;
            let cols = rows
                .iter()
                .map(|r| r.as_array().map_or(0, Vec::len))
                .max()?;
            Some(vec![(
                sheet?,
                span(
                    num(args, "row")?,
                    num(args, "col")?,
                    rows.len() as u32,
                    cols as u32,
                ),
            )])
        }
        "pasteCells" => super::paste_cells::target(args).map(|t| vec![t]),
        "sortRange" => super::sort::target(host, args).map(|t| vec![t]),
        "sortTable" => {
            let (sheet, table) = (sheet?, num(args, "table")?);
            let table = host
                .sheet(sheet)
                .ok()?
                .tables
                .iter()
                .find(|t| !t.removed && t.id == table)
                .map(|t| t.range.clone())?;
            Some(vec![(sheet, table)])
        }
        _ => of_scopes(),
    }
}

/// Whether each cell style of the workbook leaves its cells unlocked.
fn open_styles(book: &WorkbookSlice) -> Vec<bool> {
    book.styles
        .iter()
        .map(|s| s.protection.as_ref().and_then(|p| p.locked) == Some(false))
        .collect()
}

fn covers(outer: &CellRange, inner: &CellRange) -> bool {
    outer.start.row <= inner.start.row
        && outer.start.col <= inner.start.col
        && outer.end.row >= inner.end.row
        && outer.end.col >= inner.end.col
}

/// Whether every cell of `range` may be changed.
fn all_open(sheet: &ActiveWorksheet, open: &[bool], range: &CellRange) -> bool {
    if sheet
        .page_layout
        .open_ranges
        .iter()
        .any(|r| covers(r, range))
    {
        return true;
    }
    let is_open = |id: u32| open.get(id as usize).copied().unwrap_or(false);
    // Most workbooks have no unlocked cell at all.
    if !open.contains(&true) {
        return false;
    }
    if range.start == range.end {
        let (row, col) = (range.start.row, range.start.col);
        return is_open(match get_cell(sheet, row, col) {
            Some(cell) => cell.style_id.unwrap_or(0),
            None => base_style_id(sheet, row, col).unwrap_or(0),
        });
    }
    let inside = |row: u32, col: u32| {
        (range.start.row..=range.end.row).contains(&row)
            && (range.start.col..=range.end.col).contains(&col)
    };
    let mut stored: HashMap<(u32, u32), ()> = HashMap::new();
    for cell in &sheet.cells {
        if inside(cell.row, cell.col) {
            if !is_open(cell.style_id.unwrap_or(0)) {
                return false;
            }
            stored.insert((cell.row, cell.col), ());
        }
    }
    // Cells nobody stored take their row's format, then their column's.
    let row_formats = sheet
        .row_info
        .range(range.start.row..=range.end.row)
        .any(|(_, info)| info.style_id.is_some_and(|id| !is_open(id)));
    let column_open = |col: u32| {
        sheet
            .columns
            .iter()
            .find(|c| (c.min..=c.max).contains(&col))
            .and_then(|c| c.style_id)
            .is_some_and(is_open)
    };
    if !row_formats && (range.start.col..=range.end.col).all(column_open) {
        return true;
    }
    (range.start.row..=range.end.row).all(|row| {
        (range.start.col..=range.end.col).all(|col| {
            stored.contains_key(&(row, col)) || is_open(base_style_id(sheet, row, col).unwrap_or(0))
        })
    })
}

/// Whether the formula of a cell is kept from view: its format says Hidden and its sheet is protected.
pub fn hides_formula(book: &WorkbookSlice, sheet: &ActiveWorksheet, row: u32, col: u32) -> bool {
    is_protected(sheet)
        && get_cell(sheet, row, col)
            .filter(|cell| cell.formula.is_some())
            .and_then(|cell| book.styles.get(cell.style_id.unwrap_or(0) as usize))
            .and_then(|style| style.protection.as_ref())
            .is_some_and(|p| p.hidden == Some(true))
}

/// Where Tab goes on a protected sheet: the next unlocked cell in reading order, or with `back` the one before, going
/// round at the ends as Excel does. `None` on an open sheet, or when no cell that holds or formats anything is unlocked.
pub fn next_open_cell(
    host: &XlsxHost,
    sheet: u32,
    row: u32,
    col: u32,
    back: bool,
) -> Option<(u32, u32)> {
    let ws = host.sheet(sheet).ok().filter(|ws| is_protected(ws))?;
    let open = open_styles(&host.workbook);
    let shown = |at: &(u32, u32)| {
        let row = ws.row_info.get(&at.0);
        row.is_none_or(|info| info.hidden != Some(true))
            && !(ws.columns.iter()).any(|c| (c.min..=c.max).contains(&at.1) && c.hidden == Some(true))
            // Of a merged block only its first cell can be stood on.
            && !(ws.merges.iter()).any(|m| {
                (m.start.row, m.start.col) != *at
                    && (m.start.row..=m.end.row).contains(&at.0)
                    && (m.start.col..=m.end.col).contains(&at.1)
            })
    };
    let from = (row, col);
    // The nearest one past `from`, and the first of all for going round.
    let (mut near, mut first) = (None::<(u32, u32)>, None::<(u32, u32)>);
    let better =
        |a: (u32, u32), b: Option<(u32, u32)>| b.is_none_or(|b| if back { a > b } else { a < b });
    for cell in &ws.cells {
        let at = (cell.row, cell.col);
        let ahead = if back { at < from } else { at > from };
        if !(ahead && better(at, near) || better(at, first)) {
            continue;
        }
        if !all_open(ws, &open, &span(at.0, at.1, 1, 1)) || !shown(&at) {
            continue;
        }
        if ahead && better(at, near) {
            near = Some(at);
        }
        if better(at, first) {
            first = Some(at);
        }
    }
    near.or(first)
}

/// Refuse a change to the locked cells of `range` on a protected sheet.
pub fn refuse_locked(host: &XlsxHost, sheet: u32, range: &CellRange) -> Result<(), EditError> {
    match host.sheet(sheet) {
        Ok(ws) if is_protected(ws) && !all_open(ws, &open_styles(&host.workbook), range) => {
            Err(protected())
        }
        _ => Ok(()),
    }
}

pub fn refuse_locked_cell(
    host: &XlsxHost,
    sheet: u32,
    row: u32,
    col: u32,
) -> Result<(), EditError> {
    refuse_locked(host, sheet, &span(row, col, 1, 1))
}

/// Refuse the command `id` when the protection of a sheet it changes does not allow it. `scopes` are the cells and
/// sheets its undo step covers.
pub(crate) fn check(
    host: &XlsxHost,
    id: &str,
    args: &Value,
    scopes: &[EditScope],
) -> Result<(), EditError> {
    if !host.sheets.iter().any(is_protected) {
        return Ok(());
    }
    let tag = |sheet: u32| host.sheet(sheet).ok().and_then(|s| active(&s.page_layout));
    let open_cells = || match target_cells(host, id, args, scopes) {
        Some(cells) => cells
            .iter()
            .try_for_each(|(sheet, range)| refuse_locked(host, *sheet, range)),
        None => match num(args, "sheet").and_then(tag) {
            Some(_) => Err(protected()),
            None => Ok(()),
        },
    };
    let mine = num(args, "sheet").and_then(tag);
    match (needs(id, args), mine) {
        (Needs::Nothing, _) => Ok(()),
        (Needs::OpenCells, _) => open_cells(),
        (_, None) => Ok(()),
        (Needs::Flag(flag), Some(t)) if allows(t, flag) => Ok(()),
        (Needs::FlagAndOpenCells(flag), Some(t)) if allows(t, flag) => open_cells(),
        (_, Some(_)) => Err(protected()),
    }
}

/// How the Review button and the dialog see a sheet: `""` when it is not protected, `"1"` when it is, `"2"` when a
/// password unprotects it.
pub fn state(sheet: &ActiveWorksheet) -> &'static str {
    match (is_protected(sheet), has_password(sheet)) {
        (false, _) => "",
        (true, false) => "1",
        (true, true) => "2",
    }
}

/// The hash a file stores: the SHA one (`hashValue`), or the 16-bit one older files have (`password`).
fn stored_hash(tag: &str) -> Option<&str> {
    attr(tag, "hashValue")
        .or_else(|| attr(tag, "password"))
        .filter(|h| !h.is_empty())
}

fn base64(bytes: &[u8]) -> String {
    const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .chain(&[0, 0])
            .take(3)
            .fold(0u32, |n, b| (n << 8) | u32::from(*b));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(SET[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut n, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        n = (n << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits) as u8);
            n &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The iterated hash of ECMA-376 part 1, 18.3.1.85: the salt and the UTF-16 password, then the hash and the round's
/// number, `spins` times.
fn spun<D: Digest>(password: &str, salt: &[u8], spins: u32) -> String {
    let mut first = D::new();
    first.update(salt);
    for unit in password.encode_utf16() {
        first.update(unit.to_le_bytes());
    }
    let mut hash = first.finalize();
    for i in 0..spins {
        let mut next = D::new();
        next.update(&hash);
        next.update(i.to_le_bytes());
        hash = next.finalize();
    }
    base64(&hash)
}

/// The 16-bit hash of files from Excel 2010 and earlier.
fn short_hash(password: &str) -> String {
    let mut hash: u16 = 0;
    // Excel hashed the characters of the machine's code page: those past Latin-1 cannot be told from here.
    let bytes: Vec<u8> = password
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
        .collect();
    for b in bytes.iter().rev() {
        hash = ((hash >> 14) & 1) | ((hash << 1) & 0x7fff);
        hash ^= u16::from(*b);
    }
    hash = ((hash >> 14) & 1) | ((hash << 1) & 0x7fff);
    hash ^= bytes.len() as u16;
    hash ^= 0xCE4B;
    format!("{hash:04X}")
}

/// What `protectSheet` stores for a new password: `{algorithmName, hashValue, saltValue, spinCount}`.
pub fn password_hash(password: &str, salt: &[u8]) -> Value {
    json!({
        "algorithmName": "SHA-512",
        "hashValue": spun::<Sha512>(password, salt, SPIN_COUNT),
        "saltValue": base64(salt),
        "spinCount": SPIN_COUNT,
    })
}

/// The hash that unprotects `sheet` when `password` is right: what `protectSheet` takes with `protect: false`.
pub fn matching_hash(sheet: &ActiveWorksheet, password: &str) -> Result<String, EditError> {
    let wrong = || refused(SHEET_PASSWORD, WRONG_PASSWORD);
    let tag = active(&sheet.page_layout).ok_or_else(wrong)?;
    let Some(stored) = attr(tag, "hashValue") else {
        let hash = short_hash(password);
        return match attr(tag, "password") {
            Some(p)
                if p.trim_start_matches('0')
                    .eq_ignore_ascii_case(hash.trim_start_matches('0')) =>
            {
                Ok(p.to_owned())
            }
            _ => Err(wrong()),
        };
    };
    let unknown = || {
        refused(
            "protect_sheet_invalid",
            "This sheet's password is stored in a way that can't be checked here.",
        )
    };
    let salt = unbase64(attr(tag, "saltValue").unwrap_or("")).ok_or_else(unknown)?;
    let spins = attr(tag, "spinCount")
        .unwrap_or("0")
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= MAX_SPIN_COUNT)
        .ok_or_else(unknown)?;
    let hash = match attr(tag, "algorithmName") {
        Some("SHA-512") => spun::<Sha512>(password, &salt, spins),
        Some("SHA-384") => spun::<Sha384>(password, &salt, spins),
        Some("SHA-256") => spun::<Sha256>(password, &salt, spins),
        _ => return Err(unknown()),
    };
    if hash == stored {
        Ok(hash)
    } else {
        Err(wrong())
    }
}

/// `sheetProtection` for `allow` (`{flag: bool}`; Excel's own choice, selecting cells only, for a flag left out) and
/// `hash` ([`password_hash`]).
fn protection_tag(allow: Option<&Value>, hash: Option<&Value>) -> Result<String, EditError> {
    let bad = |why: String| refused("protect_sheet_invalid", why);
    let empty = Map::new();
    let allow = match allow {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(m)) => m,
        Some(_) => return Err(bad("`allow` must be an object of true or false.".to_owned())),
    };
    if let Some(key) = allow.keys().find(|k| !FLAGS.iter().any(|(f, _)| f == k)) {
        let names: Vec<&str> = FLAGS.iter().map(|(f, _)| *f).collect();
        return Err(bad(format!(
            "`allow` has no `{key}`; it takes {}.",
            names.join(", ")
        )));
    }
    let mut out = String::from("<sheetProtection");
    if let Some(hash) = hash.filter(|h| !h.is_null()) {
        let text = |key: &str| {
            hash.get(key)
                .and_then(Value::as_str)
                .filter(|s| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"+/=-".contains(&b))
                })
                .ok_or_else(|| bad(format!("`hash.{key}` is missing or not valid.")))
        };
        let spins = num(hash, "spinCount")
            .filter(|n| *n <= MAX_SPIN_COUNT)
            .ok_or_else(|| bad("`hash.spinCount` is missing or not valid.".to_owned()))?;
        out.push_str(&format!(
            " algorithmName=\"{}\" hashValue=\"{}\" saltValue=\"{}\" spinCount=\"{spins}\"",
            text("algorithmName")?,
            text("hashValue")?,
            text("saltValue")?
        ));
    }
    out.push_str(" sheet=\"1\"");
    for (flag, absent) in FLAGS {
        let allowed = match allow.get(*flag) {
            None => flag.starts_with("select"),
            Some(v) => v
                .as_bool()
                .ok_or_else(|| bad(format!("`allow.{flag}` must be true or false.")))?,
        };
        // Written only where it differs from what an absent flag means.
        if allowed == *absent {
            out.push_str(&format!(" {flag}=\"{}\"", u8::from(!allowed)));
        }
    }
    out.push_str("/>");
    Ok(out)
}

/// Register `protectSheet`: `{sheet, allow?: {formatCells?: bool, ...}, hash?}` protects a sheet, and
/// `{sheet, protect: false, hash?}` unprotects it. One undo step.
pub fn register_protection_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("protectSheet", "protectSheet").with_runner(|host, args| {
            let h = host_mut(host)?;
            let bad = |why: String| refused("protect_sheet_invalid", why);
            let index = num(args, "sheet")
                .filter(|n| (*n as usize) < h.sheets.len())
                .ok_or_else(|| {
                    bad("protectSheet needs the `sheet` index of a sheet that exists.".to_owned())
                })?;
            let sheet = &h.sheets[index as usize];
            let protect = match args.get("protect") {
                None => true,
                Some(v) => v
                    .as_bool()
                    .ok_or_else(|| bad("`protect` must be true or false.".to_owned()))?,
            };
            let next = if protect {
                if is_protected(sheet) {
                    return Err(bad(
                        "This sheet is protected already. Unprotect it to choose again.".to_owned(),
                    ));
                }
                Some(protection_tag(args.get("allow"), args.get("hash"))?)
            } else {
                let stored = active(&sheet.page_layout).and_then(stored_hash);
                if stored.is_some() && stored != args.get("hash").and_then(Value::as_str) {
                    return Err(refused(SHEET_PASSWORD, WRONG_PASSWORD));
                }
                None
            };
            let layout = &mut h.sheets[index as usize].page_layout;
            layout.protection = next;
            layout.protection_authored = true;
            layout.authored = true;
            h.dirty_sheets.insert(index);
            Ok(ChangeSet::new(ChangeKind::Meta, "protectSheet").with_sheet(index))
        }),
    );
}

#[cfg(test)]
#[path = "protection_tests.rs"]
mod tests;
