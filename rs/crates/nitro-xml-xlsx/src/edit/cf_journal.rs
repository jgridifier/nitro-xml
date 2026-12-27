// SPDX-License-Identifier: MIT
//! The session's journal of everything that changes conditional formats, in order.
//!
//! The model of a sheet's rules changes at once; the file's own markup (`<conditionalFormatting>`, and the x14 rules
//! Excel keeps in `<extLst>`) is rewritten at save by replaying the journal over it ([`replay`]), so what the model
//! does not carry survives. Sheets are named by sheet id: a sheet that was deleted still takes part in the replay,
//! which is how rules cut from it stay with the cells that moved (#1257).
//!
//! It also keeps the cells Ignore Error was pressed on beside the cells they name.
//!
//! The journal only grows. Each entry knows the one before it, and the entry in force last (`head`) is all an undo
//! snapshot has to remember.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use nitro_xml_opc::edit::EditError;

use crate::cf::author::{
    author_markup_op, max_priority, sqref_of, top_left, CfOp, AUTHORED_UID_BASE,
};
use crate::error_check::IgnoredError;
use crate::formula_translate::translate_formula;
use crate::model::{CellRange, CfvoThreshold, ConditionalFormat, ConditionalRule, DataValidation};
use crate::sheet_props::parse_sqref;

use super::host::XlsxHost;
use super::move_cells::{
    move_hyperlink_range, overlap, range_of, rect_of, shifted, subtract, MoveRect, MoveSpec, Rect,
};
use super::move_cells_cfdv::{Link, IMPORTED_UID_BASE};
use super::sheet_refs::{delete_sheet_in_formula, rename_in_xml, rename_sheet_in_formula};
use super::shift::{
    map_carried_formulas, shift_formula_all, shift_range_banded, Axis, BandedShift, FormulaShift,
};

/// One thing that changed conditional formats.
#[derive(Debug, Clone)]
pub(crate) enum CfEvent {
    /// Rows, columns or cells of a sheet moved on that sheet.
    Shift {
        sheet: u32,
        area: BandedShift,
        formula: FormulaShift,
    },
    /// A block was cut from one sheet and pasted on another.
    Move { from: u32, to: u32, spec: MoveSpec },
    /// A block was copied onto another sheet.
    Copy { from: u32, to: u32, rect: MoveRect },
    /// A rule was added, edited or cleared. `uid` is the first block uid the edit hands out.
    Op { sheet: u32, uid: u32, op: CfOp },
    Rename {
        sheet: u32,
        old: String,
        new: String,
    },
    /// References to the sheet read `#REF!` from here on.
    Delete { sheet: u32, name: String },
    /// A sheet was duplicated: the copy starts with the source's rules.
    Duplicate { from: u32, to: u32 },
}

type Model = Arc<Vec<ConditionalFormat>>;

#[derive(Debug, Clone)]
struct Entry {
    prev: Option<usize>,
    event: CfEvent,
    /// The rules, after this entry, of the sheets (by id) it changed.
    models: Vec<(u32, Model)>,
    /// The error checks left off (Ignore Error) on the sheet whose cells moved, before and after.
    ignored: Option<(u32, Ignored, Ignored)>,
}

type Ignored = Arc<Vec<IgnoredError>>;

#[derive(Debug, Clone, Default)]
pub(crate) struct CfJournal {
    entries: Vec<Entry>,
    head: Option<usize>,
    /// The rules of each sheet the journal ever changed, as they were before that.
    base: BTreeMap<u32, Model>,
}

impl CfJournal {
    fn chain(&self) -> impl Iterator<Item = &Entry> {
        let mut at = self.head;
        std::iter::from_fn(move || {
            let entry = &self.entries[at?];
            at = entry.prev;
            Some(entry)
        })
    }

    /// The events in force, oldest first.
    pub fn events(&self) -> Vec<&CfEvent> {
        let mut out: Vec<&CfEvent> = self.chain().map(|e| &e.event).collect();
        out.reverse();
        out
    }

    pub fn head(&self) -> Option<usize> {
        self.head
    }

    /// Whether an entry of this number exists, so a snapshot naming it can be restored.
    pub fn knows(&self, head: usize) -> bool {
        head < self.entries.len()
    }

    /// Whether the events in force name the sheet `id`. Its id must not be given to a new sheet.
    pub fn mentions(&self, id: u32) -> bool {
        self.chain().any(|e| match &e.event {
            CfEvent::Shift { sheet, .. }
            | CfEvent::Op { sheet, .. }
            | CfEvent::Rename { sheet, .. }
            | CfEvent::Delete { sheet, .. } => *sheet == id,
            CfEvent::Move { from, to, .. }
            | CfEvent::Copy { from, to, .. }
            | CfEvent::Duplicate { from, to } => *from == id || *to == id,
        })
    }

    /// The `dxf`s the edits in force add, in the order the replay numbers them.
    pub fn new_dxfs(&self) -> Vec<&'static str> {
        self.events()
            .into_iter()
            .filter_map(|e| match e {
                CfEvent::Op { op, .. } => {
                    Some(crate::cf::author::dxfs_for(std::slice::from_ref(op)))
                }
                _ => None,
            })
            .flatten()
            .collect()
    }

    /// Forget what a sheet of this id once held: the id belongs to a new sheet now.
    pub fn forget(&mut self, id: u32) {
        self.base.remove(&id);
    }

    fn push(
        &mut self,
        event: CfEvent,
        models: Vec<(u32, Model)>,
        ignored: Option<(u32, Ignored, Ignored)>,
    ) {
        self.entries.push(Entry {
            prev: self.head,
            event,
            models,
            ignored,
        });
        self.head = Some(self.entries.len() - 1);
    }

    /// The error checks left off on each sheet whose cells move when `head` becomes the last entry in force.
    fn ignored_at(&self, head: Option<usize>) -> Vec<(u32, Ignored)> {
        let line = |mut at: Option<usize>| {
            let mut out = Vec::new();
            while let Some(i) = at {
                out.push(i);
                at = self.entries[i].prev;
            }
            out
        };
        // An entry comes after the one before it, so both lines run from high to low.
        let (from, to) = (line(self.head), line(head));
        let undone = from
            .iter()
            .filter(|i| to.binary_search_by(|x| i.cmp(&x)).is_err());
        let mut out: Vec<(u32, Ignored)> = undone
            .filter_map(|i| self.entries[*i].ignored.as_ref())
            .map(|(id, before, _)| (*id, Arc::clone(before)))
            .collect();
        let done = to.iter().rev();
        let done = done.filter(|i| from.binary_search_by(|x| i.cmp(&x)).is_err());
        out.extend(
            done.filter_map(|i| self.entries[*i].ignored.as_ref())
                .map(|(id, _, after)| (*id, Arc::clone(after))),
        );
        out
    }

    /// Make `head` the last entry in force. Back come the rules of every sheet the journal ever changed.
    fn go_to(&mut self, head: Option<usize>) -> BTreeMap<u32, Model> {
        self.head = head;
        let mut now: BTreeMap<u32, Model> = BTreeMap::new();
        for entry in self.chain() {
            for (id, model) in &entry.models {
                now.entry(*id).or_insert_with(|| Arc::clone(model));
            }
        }
        for (id, model) in &self.base {
            now.entry(*id).or_insert_with(|| Arc::clone(model));
        }
        now
    }
}

/// Conditional-format blocks of a sheet, by its index.
type Changed = Vec<(usize, Vec<ConditionalFormat>)>;

impl XlsxHost {
    /// Record `event` and put the rules it leaves on each sheet of `changed` (by index) in place.
    pub(crate) fn cf_record(&mut self, event: CfEvent, changed: Changed) {
        let mut models = Vec::with_capacity(changed.len());
        for (index, blocks) in changed {
            let sheet = &mut self.sheets[index];
            let id = sheet.sheet_id;
            let was = std::mem::replace(&mut sheet.conditional_formats, blocks.clone());
            self.cf_log.base.entry(id).or_insert_with(|| Arc::new(was));
            models.push((id, Arc::new(blocks)));
            self.dirty_sheets.insert(index as u32);
        }
        let ignored = self.move_ignored(&event);
        self.cf_log.push(event, models, ignored);
    }

    /// The cells told to be left alone by the error checks move with the others. Back come both lists of the sheet.
    fn move_ignored(&mut self, event: &CfEvent) -> Option<(u32, Ignored, Ignored)> {
        let CfEvent::Shift {
            sheet: id, area, ..
        } = event
        else {
            return None;
        };
        let sheet = self.sheets.iter_mut().find(|s| s.sheet_id == *id)?;
        let after: Vec<IgnoredError> = sheet
            .ignored_errors
            .iter()
            .map(|e| IgnoredError {
                sqref: e
                    .sqref
                    .iter()
                    .flat_map(|r| shift_range_banded(r, area))
                    .collect(),
                rules: e.rules,
            })
            .filter(|e| !e.sqref.is_empty())
            .collect();
        let before = std::mem::replace(&mut sheet.ignored_errors, after.clone());
        Some((*id, Arc::new(before), Arc::new(after)))
    }

    /// Put every sheet's rules back to what they were with `head` the last entry in force.
    pub(crate) fn cf_go_to(&mut self, head: Option<usize>) {
        if head != self.cf_log.head {
            for (id, list) in self.cf_log.ignored_at(head) {
                if let Some(sheet) = self.sheets.iter_mut().find(|s| s.sheet_id == id) {
                    sheet.ignored_errors = list.as_ref().clone();
                }
            }
        }
        for (id, model) in self.cf_log.go_to(head) {
            if let Some(sheet) = self.sheets.iter_mut().find(|s| s.sheet_id == id) {
                if sheet.conditional_formats != *model {
                    sheet.conditional_formats = model.as_ref().clone();
                }
            }
        }
    }

    /// Author one conditional-format edit on the sheet at `index`: the painter's model and the journal the save
    /// replays change together. On error nothing changes.
    pub fn cf_apply(&mut self, index: u32, op: CfOp) -> Result<(), String> {
        let sheet = self.sheet(index)?;
        let id = sheet.sheet_id;
        let uid = sheet
            .conditional_formats
            .iter()
            .map(|b| b.uid)
            .filter(|u| (AUTHORED_UID_BASE..IMPORTED_UID_BASE).contains(u))
            .max()
            .map_or(AUTHORED_UID_BASE, |u| u + 1);
        let mut blocks = sheet.conditional_formats.clone();
        let mut next = uid;
        crate::cf::author::author_op(&mut blocks, &op, &mut next)?;
        self.cf_record(
            CfEvent::Op { sheet: id, uid, op },
            vec![(index as usize, blocks)],
        );
        Ok(())
    }

    /// The sheets a rename or delete of the sheet `name` reaches through rules only the file's extension data holds:
    /// they are written again at save.
    fn mark_ext_readers(&mut self, name: &str) {
        for (index, sheet) in self.sheets.iter().enumerate() {
            if sheet
                .ext_lst
                .iter()
                .any(|x| x.contains("x14:conditionalFormatting") && x.contains(name))
            {
                self.dirty_sheets.insert(index as u32);
            }
        }
    }

    /// Conditional formats and validations that name the sheet `old` name it `new` from here on.
    pub(crate) fn rename_in_rules(&mut self, sheet: u32, old: &str, new: &str) {
        self.mark_ext_readers(old);
        let map = |f: &str| rename_sheet_in_formula(f, old, new).unwrap_or_else(|| f.to_owned());
        let changed = self.map_rules(&map);
        self.cf_record(
            CfEvent::Rename {
                sheet,
                old: old.to_owned(),
                new: new.to_owned(),
            },
            changed,
        );
    }

    /// The sheet `sheet`, called `name`, is gone: conditional formats and validations that read it read `#REF!`.
    pub(crate) fn delete_in_rules(&mut self, sheet: u32, name: &str) {
        self.mark_ext_readers(name);
        let map = |f: &str| delete_sheet_in_formula(f, name).unwrap_or_else(|| f.to_owned());
        let changed = self.map_rules(&map);
        self.cf_record(
            CfEvent::Delete {
                sheet,
                name: name.to_owned(),
            },
            changed,
        );
    }

    /// Every rule and validation formula through `map`. Validations change in place; the conditional formats of the
    /// sheets that change come back.
    fn map_rules(&mut self, map: &dyn Fn(&str) -> String) -> Changed {
        let mut out = Vec::new();
        for index in 0..self.sheets.len() {
            let sheet = &self.sheets[index];
            let blocks: Vec<ConditionalFormat> = sheet
                .conditional_formats
                .iter()
                .map(|b| ConditionalFormat {
                    uid: b.uid,
                    ranges: b.ranges.clone(),
                    rules: b.rules.iter().map(|r| map_rule(r, map)).collect(),
                })
                .collect();
            if blocks != sheet.conditional_formats {
                out.push((index, blocks));
            }
            let rules: Vec<DataValidation> = sheet
                .data_validations
                .iter()
                .map(|v| map_validation(v, map))
                .collect();
            settle_validations(self, index, rules, true);
        }
        out
    }
}

/// Put `rules` in place as the validations of the sheet at `index`. The save writes them from the model when
/// `authored`, or when a rule of the file's extension data changed: Excel reads such a rule (a list on another sheet)
/// just as well from the sheet's own `<dataValidations>`, so all of them move there. Otherwise the file's markup is
/// carried and follows the recorded shifts.
pub(super) fn settle_validations(
    host: &mut XlsxHost,
    index: usize,
    mut rules: Vec<DataValidation>,
    authored: bool,
) {
    let sheet = &mut host.sheets[index];
    if rules == sheet.data_validations {
        return;
    }
    let ext = |list: &[DataValidation]| -> Vec<DataValidation> {
        list.iter().filter(|r| r.from_ext).cloned().collect()
    };
    if authored {
        if ext(&rules) != ext(&sheet.data_validations) {
            for rule in &mut rules {
                rule.from_ext = false;
            }
        }
        host.dv_authored.insert(sheet.sheet_id);
    }
    sheet.data_validations = rules;
    host.dirty_sheets.insert(index as u32);
}

pub(super) fn map_validation(
    rule: &DataValidation,
    map: &dyn Fn(&str) -> String,
) -> DataValidation {
    let mut next = rule.clone();
    for f in [&mut next.formula1, &mut next.formula2]
        .into_iter()
        .flatten()
    {
        *f = map(f);
    }
    next
}

/// `rule` with every formula through `map`, a formula threshold of a colour scale, data bar or icon set included.
pub(crate) fn map_rule(rule: &ConditionalRule, map: &dyn Fn(&str) -> String) -> ConditionalRule {
    let bound = |t: &mut CfvoThreshold| {
        if let Some(value) = t.value.as_mut().filter(|v| v.parse::<f64>().is_err()) {
            *value = map(value);
        }
    };
    let mut next = rule.clone();
    match &mut next {
        ConditionalRule::CellIs { formulas, .. } => {
            for f in formulas {
                *f = map(f);
            }
        }
        ConditionalRule::Expression { formula, .. } => *formula = map(formula),
        ConditionalRule::ColorScale { thresholds, .. }
        | ConditionalRule::IconSet { thresholds, .. } => thresholds.iter_mut().for_each(bound),
        ConditionalRule::DataBar { min, max, .. } => {
            bound(min);
            bound(max);
        }
        _ => {}
    }
    next
}

/// The markup side of [`map_rule`]: formula elements, and the formula a `<cfvo>` keeps in its `val`.
pub(crate) fn map_cf_formulas(xml: &str, map: &dyn Fn(&str) -> String) -> String {
    let xml = map_carried_formulas(xml, map);
    if !xml.contains("<cfvo ") {
        return xml;
    }
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml.as_str();
    while let Some(at) = rest.find("<cfvo ") {
        let end = rest[at..].find('>').map_or(rest.len(), |e| at + e);
        let value = attr_span(&rest[at..end], "val").map(|(s, e)| (at + s, at + e));
        if let Some((s, e)) = value.filter(|(s, e)| rest[*s..*e].parse::<f64>().is_err()) {
            let old = super::shift::xml_unescape(&rest[s..e]);
            let new = map(&old);
            out.push_str(&rest[..s]);
            if new == old {
                out.push_str(&rest[s..e]);
            } else {
                out.push_str(&crate::write::xml_out::escape_attr(&new));
            }
            out.push_str(&rest[e..end]);
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// What is left of `ranges` once `area` is cut out, and the parts of `ranges` inside `area`.
pub(crate) fn cut(ranges: &[CellRange], area: Rect) -> (Vec<CellRange>, Vec<CellRange>) {
    let mut stay = Vec::new();
    let mut inside = Vec::new();
    for range in ranges {
        let rect = rect_of(range);
        stay.extend(subtract(rect, area).into_iter().map(range_of));
        if let Some(part) = overlap(rect, area) {
            inside.push(range_of(part));
        }
    }
    (stay, inside)
}

/// How far the top-left cell of `after` lies from that of `before`.
pub(crate) fn offset(before: &[CellRange], after: &[CellRange]) -> (i32, i32) {
    match (top_left(before), top_left(after)) {
        (Some(b), Some(a)) => (a.0 as i32 - b.0 as i32, a.1 as i32 - b.1 as i32),
        _ => (0, 0),
    }
}

/// `formula` read at the top-left cell of a piece of its area, `by` away from the cell it was written for.
pub(crate) fn rebased(formula: &str, by: (i32, i32)) -> String {
    if by == (0, 0) {
        formula.to_owned()
    } else {
        translate_formula(formula, by.0, by.1)
    }
}

/// An area after a shift on its own sheet, and how far its formulas must be read again first: deleting the cells its
/// top-left cell is among leaves the formulas to the first cell that stays.
pub(super) fn shifted_area(
    ranges: &[CellRange],
    area: &BandedShift,
) -> (Vec<CellRange>, (i32, i32)) {
    let by = if area.rect.is_none() && area.shift.count < 0 {
        let (at, last) = (
            i64::from(area.shift.at),
            i64::from(area.shift.at) - i64::from(area.shift.count) - 1,
        );
        let (b0, b1) = area.band.map_or((0, i64::from(u32::MAX)), |(a, b)| {
            (i64::from(a), i64::from(b))
        });
        let gone = match area.shift.axis {
            Axis::Row => (at, b0, last, b1),
            Axis::Col => (b0, at, b1, last),
        };
        offset(ranges, &cut(ranges, gone).0)
    } else {
        (0, 0)
    };
    let moved = ranges
        .iter()
        .flat_map(|r| shift_range_banded(r, area))
        .collect();
    (moved, by)
}

/// The first uid free for a block that arrives on a sheet that holds blocks with `uids`.
pub(super) fn next_import_uid(uids: impl Iterator<Item = u32>) -> u32 {
    uids.filter(|u| *u >= IMPORTED_UID_BASE)
        .max()
        .map_or(IMPORTED_UID_BASE, |u| u + 1)
}

// ---- the replay over the carried markup ----------------------------------------------------------------------------

/// What the replay carries of one sheet.
#[derive(Debug, Clone, Default)]
pub(crate) struct SimSheet {
    /// The sheet's name at the event being replayed.
    pub name: String,
    /// `<conditionalFormatting>` elements, each with the uid of its block in the model.
    pub cf: Vec<(u32, String)>,
    /// `<x14:conditionalFormatting>` elements of the extension list.
    pub ext: Vec<String>,
    pub links: Vec<Link>,
    /// The highest rule priority the sheet has had.
    pub priority: i32,
}

/// The span of the value of attribute `name` (written ` name="`) in `tag`.
pub(crate) fn attr_span(tag: &str, name: &str) -> Option<(usize, usize)> {
    let key = format!(" {name}=\"");
    let start = tag.find(&key)? + key.len();
    let len = tag[start..].find('"')?;
    Some((start, start + len))
}

pub(crate) fn with_span(text: &str, span: (usize, usize), value: &str) -> String {
    format!("{}{value}{}", &text[..span.0], &text[span.1..])
}

const X14_OPEN: &str = "<x14:conditionalFormatting";
const X14_CLOSE: &str = "</x14:conditionalFormatting>";
const NS_XM: &str = "http://schemas.microsoft.com/office/excel/2006/main";
const NS_X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";

/// The `<x14:conditionalFormatting>` elements of a worksheet's `<extLst>`.
pub(crate) fn split_ext(ext_lst: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = ext_lst;
    while let Some(at) = rest.find(X14_OPEN) {
        rest = &rest[at..];
        // The list element that holds them has the same name with an `s`.
        if !rest[X14_OPEN.len()..].starts_with([' ', '>', '\n', '\r', '\t']) {
            rest = &rest[X14_OPEN.len()..];
            continue;
        }
        let Some(end) = rest.find(X14_CLOSE) else {
            break;
        };
        let end = end + X14_CLOSE.len();
        out.push(rest[..end].to_owned());
        rest = &rest[end..];
    }
    out
}

/// The `<ext>` that holds `chunks` (empty for none).
pub(crate) fn ext_xml(chunks: &[String]) -> String {
    if chunks.is_empty() {
        return String::new();
    }
    format!(
        "<ext uri=\"{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}\" xmlns:x14=\"{NS_X14}\"><x14:conditionalFormattings xmlns:xm=\"{NS_XM}\">{}</x14:conditionalFormattings></ext>",
        chunks.concat()
    )
}

/// Where a chunk (either kind) names its area, and the area. `None` for one that names none.
type Area = ((usize, usize), Vec<CellRange>);

fn area_of(chunk: &str) -> Result<Option<Area>, String> {
    let span = if chunk.starts_with(X14_OPEN) {
        chunk.find("<xm:sqref>").and_then(|at| {
            let start = at + "<xm:sqref>".len();
            Some((start, start + chunk[start..].find('<')?))
        })
    } else {
        crate::cf::author::block_sqref(chunk)
    };
    let Some(span) = span else {
        return Ok(None);
    };
    let text = &chunk[span.0..span.1];
    let ranges = parse_sqref(text);
    if ranges.len() != text.split_whitespace().count() {
        return Err(format!(
            "the conditional-format area {text:?} cannot be read"
        ));
    }
    Ok(Some((span, ranges)))
}

fn bump_priorities(xml: &str, by: i32) -> String {
    const KEY: &str = " priority=\"";
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(KEY) {
        let value = at + KEY.len();
        out.push_str(&rest[..value]);
        rest = &rest[value..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        match rest[..digits].parse::<i32>() {
            Ok(n) => out.push_str(&(n + by).to_string()),
            Err(_) => out.push_str(&rest[..digits]),
        }
        rest = &rest[digits..];
    }
    out.push_str(rest);
    out
}

fn without_uids(xml: &str) -> String {
    const KEY: &str = " xr:uid=\"";
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(at) = rest.find(KEY) {
        out.push_str(&rest[..at]);
        let value = &rest[at + KEY.len()..];
        rest = value.find('"').map_or("", |q| &value[q + 1..]);
    }
    out.push_str(rest);
    out
}

/// The ids that tie a data bar to its x14 half: `<x14:id>{…}</x14:id>` of the rule, `id="{…}"` of the x14 one.
fn bar_ids(chunk: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["<x14:id>", " id=\""] {
        for tail in chunk.split(key).skip(1) {
            if let Some(id) = tail
                .find('}')
                .map(|e| &tail[..=e])
                .filter(|id| id.starts_with('{'))
            {
                out.push(id.to_owned());
            }
        }
    }
    out
}

/// An id like `old` that is not in `taken`.
fn fresh_id(old: &str, taken: &HashSet<String>) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in old.bytes() {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    let mut n = 0u32;
    loop {
        n += 1;
        let id = format!(
            "{{{n:08X}-{:04X}-4{:03X}-8{:03X}-{:012X}}}",
            hash & 0xffff,
            (hash >> 16) & 0xfff,
            (hash >> 28) & 0xfff,
            (hash >> 16) & 0xffff_ffff_ffff
        );
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// A chunk that stays on its sheet when `area` is cut out of it, its formulas read at the new top-left cell and
/// rewritten by `follow`; `None` when nothing of it is left.
fn trim(
    chunk: &str,
    area: Rect,
    follow: &dyn Fn(&str) -> String,
) -> Result<Option<String>, String> {
    let Some((span, ranges)) = area_of(chunk)? else {
        return Ok(Some(map_cf_formulas(chunk, follow)));
    };
    let (stay, _) = cut(&ranges, area);
    if stay.is_empty() {
        return Ok(None);
    }
    let by = offset(&ranges, &stay);
    let text = if stay == ranges {
        chunk.to_owned()
    } else {
        with_span(chunk, span, &sqref_of(&stay))
    };
    Ok(Some(map_cf_formulas(&text, &|f| follow(&rebased(f, by)))))
}

/// The piece of a chunk inside the block `rect` moves or copies, where it lands. `follow` rewrites a formula read at
/// the piece's own top-left cell on the source sheet. `None` when the chunk has no cell in the block.
fn piece(
    chunk: &str,
    rect: &MoveRect,
    follow: &dyn Fn(&str) -> String,
) -> Result<Option<String>, String> {
    let Some((span, ranges)) = area_of(chunk)? else {
        return Ok(None);
    };
    let (_, inside) = cut(&ranges, rect.src());
    if inside.is_empty() {
        return Ok(None);
    }
    let by = offset(&ranges, &inside);
    let landed: Vec<CellRange> = inside
        .iter()
        .map(|r| range_of(shifted(rect_of(r), rect)))
        .collect();
    let text = without_uids(&with_span(chunk, span, &sqref_of(&landed)));
    Ok(Some(map_cf_formulas(&text, &|f| follow(&rebased(f, by)))))
}

impl SimSheet {
    /// Every chunk through `each`; one it answers `None` for is gone.
    fn each_chunk(
        &mut self,
        each: &dyn Fn(&str) -> Result<Option<String>, String>,
    ) -> Result<(), String> {
        let mut cf = Vec::with_capacity(self.cf.len());
        for (uid, chunk) in &self.cf {
            if let Some(next) = each(chunk)? {
                cf.push((*uid, next));
            }
        }
        self.cf = cf;
        self.ext = self
            .ext
            .iter()
            .filter_map(|chunk| each(chunk).transpose())
            .collect::<Result<_, _>>()?;
        Ok(())
    }

    fn map_formulas(&mut self, map: &dyn Fn(&str) -> String) {
        for (_, chunk) in &mut self.cf {
            *chunk = map_cf_formulas(chunk, map);
        }
        for chunk in &mut self.ext {
            *chunk = map_cf_formulas(chunk, map);
        }
    }

    /// The highest priority in force, kept above every one the sheet ever had.
    fn top_priority(&mut self) -> i32 {
        let now = self
            .cf
            .iter()
            .map(|(_, c)| c)
            .chain(&self.ext)
            .map(|c| max_priority(c))
            .max()
            .unwrap_or(0);
        self.priority = self.priority.max(now);
        now
    }

    /// The pieces of another sheet's rules arrive, ranking below every rule the sheet had.
    fn import(&mut self, below: i32, cf: Vec<String>, ext: Vec<String>) {
        let mut taken: HashSet<String> = self
            .cf
            .iter()
            .map(|(_, c)| c)
            .chain(&self.ext)
            .flat_map(|c| bar_ids(c))
            .collect();
        let mut ids: Vec<(String, String)> = Vec::new();
        for id in cf.iter().chain(&ext).flat_map(|c| bar_ids(c)) {
            if taken.contains(&id) && !ids.iter().any(|(old, _)| *old == id) {
                let new = fresh_id(&id, &taken);
                taken.insert(new.clone());
                ids.push((id, new));
            }
        }
        let settle = |chunk: String| {
            let mut chunk = bump_priorities(&chunk, below);
            for (old, new) in &ids {
                chunk = chunk.replace(old.as_str(), new);
            }
            chunk
        };
        let first = next_import_uid(self.cf.iter().map(|(u, _)| *u));
        self.cf.extend((first..).zip(cf.into_iter().map(settle)));
        self.ext.extend(ext.into_iter().map(settle));
    }
}

type Sim = BTreeMap<u32, SimSheet>;

fn sheet_of(sim: &mut Sim, id: u32) -> Result<&mut SimSheet, String> {
    sim.get_mut(&id)
        .ok_or_else(|| format!("conditional formats changed on an unknown sheet {id}"))
}

/// The pieces of the rules of `from` inside the block, as `follow` leaves them.
fn pieces(
    sheet: &SimSheet,
    rect: &MoveRect,
    follow: &dyn Fn(&str) -> String,
) -> Result<(Vec<String>, Vec<String>), String> {
    let cf = sheet
        .cf
        .iter()
        .filter_map(|(_, c)| piece(c, rect, follow).transpose())
        .collect::<Result<_, _>>()?;
    let ext = sheet
        .ext
        .iter()
        .filter_map(|c| piece(c, rect, follow).transpose())
        .collect::<Result<_, _>>()?;
    Ok((cf, ext))
}

/// The markup of every sheet after `events`. `sheets` holds them as read, by sheet id and under the names they have
/// now; `next_dxf` is the `dxfId` of the first format the edits add.
pub(crate) fn replay(
    events: &[&CfEvent],
    mut sheets: Sim,
    mut next_dxf: usize,
) -> Result<Sim, String> {
    for event in events.iter().rev() {
        if let CfEvent::Rename { sheet, old, .. } = event {
            sheet_of(&mut sheets, *sheet)?.name.clone_from(old);
        }
    }
    for event in events {
        match event {
            CfEvent::Shift {
                sheet,
                area,
                formula,
            } => {
                for (id, held) in &mut sheets {
                    let home = held.name.clone();
                    let follow =
                        |f: &str| shift_formula_all(f, &home, std::slice::from_ref(formula));
                    if id != sheet {
                        held.map_formulas(&follow);
                        continue;
                    }
                    held.each_chunk(&|chunk| {
                        let Some((span, ranges)) = area_of(chunk)? else {
                            return Ok(Some(map_cf_formulas(chunk, &follow)));
                        };
                        let (moved, by) = shifted_area(&ranges, area);
                        if moved.is_empty() {
                            return Ok(None);
                        }
                        let text = if moved == ranges {
                            chunk.to_owned()
                        } else {
                            with_span(chunk, span, &sqref_of(&moved))
                        };
                        Ok(Some(map_cf_formulas(&text, &|f| follow(&rebased(f, by)))))
                    })?;
                    if let Some(rect) = &area.rect {
                        held.links = std::mem::take(&mut held.links)
                            .into_iter()
                            .filter_map(|mut link| {
                                link.range = move_hyperlink_range(&link.range, rect)?;
                                Some(link)
                            })
                            .collect();
                    }
                }
            }
            CfEvent::Move { from, to, spec } => {
                let rect = &spec.rect;
                let moved = FormulaShift::Move(spec.clone());
                let (cf, ext) = pieces(sheet_of(&mut sheets, *from)?, rect, &|f| {
                    super::move_cells::move_formula_moved(f, spec)
                })?;
                let below = sheet_of(&mut sheets, *to)?.top_priority();
                for (id, held) in &mut sheets {
                    let home = held.name.clone();
                    let follow =
                        |f: &str| shift_formula_all(f, &home, std::slice::from_ref(&moved));
                    let area = match *id {
                        id if id == *from => rect.src(),
                        id if id == *to => rect.dest(),
                        _ => {
                            held.map_formulas(&follow);
                            continue;
                        }
                    };
                    held.each_chunk(&|chunk| trim(chunk, area, &follow))?;
                }
                sheet_of(&mut sheets, *to)?.import(below, cf, ext);
                move_links(&mut sheets, *from, *to, rect)?;
            }
            CfEvent::Copy { from, to, rect } => {
                let by = (rect.dr, rect.dc);
                let (cf, ext) = pieces(sheet_of(&mut sheets, *from)?, rect, &|f| rebased(f, by))?;
                let landed = sheet_of(&mut sheets, *to)?;
                let below = landed.top_priority();
                landed.each_chunk(&|chunk| trim(chunk, rect.dest(), &|f| f.to_owned()))?;
                landed.import(below, cf, ext);
            }
            CfEvent::Op { sheet, uid, op } => {
                let held = sheet_of(&mut sheets, *sheet)?;
                held.top_priority();
                let mut next_uid = *uid;
                author_markup_op(
                    &mut held.cf,
                    op,
                    &mut next_dxf,
                    &mut held.priority,
                    &mut next_uid,
                )?;
                if let CfOp::Clear { range } = op {
                    let area = range.as_deref().map(parse_sqref);
                    let mut left = Vec::new();
                    for chunk in std::mem::take(&mut held.ext) {
                        let mut kept = area.is_some().then_some(chunk);
                        for r in area.iter().flatten() {
                            kept = match kept {
                                Some(c) => trim(&c, rect_of(r), &|f| f.to_owned())?,
                                None => None,
                            };
                        }
                        left.extend(kept);
                    }
                    held.ext = left;
                }
            }
            CfEvent::Rename { sheet, old, new } => {
                sheet_of(&mut sheets, *sheet)?.name.clone_from(new);
                let renames = [(old.clone(), new.clone())];
                for held in sheets.values_mut() {
                    held.map_formulas(&|f| {
                        rename_sheet_in_formula(f, old, new).unwrap_or_else(|| f.to_owned())
                    });
                    for link in &mut held.links {
                        if let Some(tag) = rename_in_xml(&link.tag, &renames) {
                            link.tag = tag;
                        }
                    }
                }
            }
            CfEvent::Delete { name, .. } => {
                for held in sheets.values_mut() {
                    held.map_formulas(&|f| {
                        delete_sheet_in_formula(f, name).unwrap_or_else(|| f.to_owned())
                    });
                }
            }
            CfEvent::Duplicate { from, to } => {
                let source = sheet_of(&mut sheets, *from)?.clone();
                let copy = sheet_of(&mut sheets, *to)?;
                copy.cf = source
                    .cf
                    .into_iter()
                    .map(|(uid, c)| (uid, without_uids(&c)))
                    .collect();
                copy.ext = source.ext;
                copy.priority = source.priority;
            }
        }
    }
    Ok(sheets)
}

/// Hyperlinks: the ones inside the block move with it, the ones the paste lands on go.
fn move_links(sheets: &mut Sim, from: u32, to: u32, rect: &MoveRect) -> Result<(), String> {
    let (src, dest) = (rect.src(), rect.dest());
    let mut carried = Vec::new();
    let source = sheet_of(sheets, from)?;
    let mut left = Vec::new();
    for mut link in std::mem::take(&mut source.links) {
        let at = rect_of(&link.range);
        if at.0 >= src.0 && at.1 >= src.1 && at.2 <= src.2 && at.3 <= src.3 {
            link.range = range_of(shifted(at, rect));
            link.native = false;
            carried.push(link);
        } else {
            left.push(link);
        }
    }
    source.links = left;
    let landed = sheet_of(sheets, to)?;
    landed
        .links
        .retain(|link| overlap(rect_of(&link.range), dest).is_none());
    landed.links.extend(carried);
    Ok(())
}

/// The refusal when an area would be split into too many.
pub(super) fn too_many(code: &'static str) -> EditError {
    EditError::refused(
        code,
        "You can't do that here: it would split a conditional format or data validation into too many areas.",
    )
}
