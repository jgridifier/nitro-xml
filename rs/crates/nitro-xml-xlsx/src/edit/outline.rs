// SPDX-License-Identifier: MIT
//! Data > Outline: `setOutline` groups and ungroups rows or columns, and shows or hides a group's detail (#1466).
//!
//! The file keeps an outline as a level on each row or column, the hidden flag, and `collapsed` on the summary line of a
//! closed group (the line below or right of it, or above or left when `<outlinePr>` says so). There is no group record:
//! a group at level N is a run of neighbours whose level is N or more.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::BTreeMap;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use serde_json::{json, Value};

use crate::address::{MAX_COL, MAX_ROW};
use crate::model::{ActiveWorksheet, RowInfo};

use super::cells::{host_mut, sheet_err};
use super::filter::{opt_str, req_u32};
use super::host::XlsxHost;
use super::structure::edit_columns;

/// Excel's deepest level.
const MAX_LEVEL: u8 = 7;
/// Rows one command may group: more than any model has, and few enough to answer at once.
const MAX_LINES: u32 = 200_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Row,
    Col,
}

impl Axis {
    fn name(self) -> &'static str {
        match self {
            Self::Row => "row",
            Self::Col => "col",
        }
    }

    fn last(self) -> u32 {
        match self {
            Self::Row => MAX_ROW,
            Self::Col => MAX_COL,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Line {
    level: u8,
    hidden: bool,
    collapsed: bool,
}

type Lines = BTreeMap<u32, Line>;

/// One group: the detail lines `from..=to` and the line its button sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    pub level: u8,
    pub from: u32,
    pub to: u32,
    pub summary: Option<u32>,
    /// Its detail is hidden.
    pub collapsed: bool,
}

fn level_of(level: Option<f64>) -> u8 {
    level.map_or(0, |l| l.clamp(0.0, f64::from(MAX_LEVEL)) as u8)
}

fn lines_of(sheet: &ActiveWorksheet, axis: Axis) -> Lines {
    let mut out = Lines::new();
    let mut put = |at: u32, line: Line| {
        if line != Line::default() {
            out.insert(at, line);
        }
    };
    match axis {
        Axis::Row => {
            for (row, i) in &sheet.row_info {
                put(
                    *row,
                    Line {
                        level: level_of(i.outline_level),
                        hidden: i.hidden == Some(true),
                        collapsed: i.collapsed == Some(true),
                    },
                );
            }
        }
        Axis::Col => {
            for i in &sheet.columns {
                let line = Line {
                    level: level_of(i.outline_level),
                    hidden: i.hidden == Some(true),
                    collapsed: i.collapsed == Some(true),
                };
                for col in i.min..=i.max.min(MAX_COL) {
                    put(col, line);
                }
            }
        }
    }
    out
}

/// Whether the button of a group sits before its detail (above, or left).
fn summary_first(sheet: &ActiveWorksheet, axis: Axis) -> bool {
    let name = match axis {
        Axis::Row => "summaryBelow",
        Axis::Col => "summaryRight",
    };
    sheet.page_layout.outline_pr.as_deref().is_some_and(|tag| {
        [format!("{name}=\"0\""), format!("{name}=\"false\"")]
            .iter()
            .any(|a| tag.contains(a.as_str()))
    })
}

fn groups_in(lines: &Lines, axis: Axis, first: bool) -> Vec<Group> {
    let mut out = Vec::new();
    // Open groups by level: `open[n]` is where the run of level n + 1 or more began.
    let mut open: Vec<u32> = Vec::new();
    let mut last: Option<u32> = None;
    let mut close = |open: &mut Vec<u32>, to_level: usize, last: u32| {
        while open.len() > to_level {
            let level = open.len() as u8;
            let Some(from) = open.pop() else { break };
            let summary = if first {
                from.checked_sub(1)
            } else {
                Some(last + 1).filter(|s| *s <= axis.last())
            };
            out.push(Group {
                level,
                from,
                to: last,
                summary,
                collapsed: (from..=last).all(|i| lines.get(&i).is_some_and(|l| l.hidden)),
            });
        }
    };
    for (&at, line) in lines.iter().filter(|(_, l)| l.level > 0) {
        if let Some(prev) = last {
            if prev + 1 != at {
                close(&mut open, 0, prev);
            } else {
                close(&mut open, usize::from(line.level), prev);
            }
        }
        while open.len() < usize::from(line.level) {
            open.push(at);
        }
        last = Some(at);
    }
    if let Some(prev) = last {
        close(&mut open, 0, prev);
    }
    out.small_sort_by_key(|g| (g.from, g.level));
    out
}

pub fn groups(sheet: &ActiveWorksheet, axis: Axis) -> Vec<Group> {
    // Most sheets have none, and this is asked after every edit: say so without building the lines.
    let none = match axis {
        Axis::Row => sheet
            .row_info
            .values()
            .all(|i| level_of(i.outline_level) == 0),
        Axis::Col => sheet.columns.iter().all(|i| level_of(i.outline_level) == 0),
    };
    if none {
        return Vec::new();
    }
    groups_in(&lines_of(sheet, axis), axis, summary_first(sheet, axis))
}

/// The outline of a sheet for the buttons beside its headers.
pub fn outline_json(sheet: &ActiveWorksheet) -> Value {
    let side = |axis: Axis| -> Value {
        let list: Vec<Value> = groups(sheet, axis)
            .iter()
            .map(|g| {
                json!({
                    "level": g.level, "from": g.from, "to": g.to, "summary": g.summary, "collapsed": g.collapsed,
                })
            })
            .collect();
        Value::Array(list)
    };
    json!({ "rows": side(Axis::Row), "cols": side(Axis::Col) })
}

fn refuse(code: &'static str, message: &str) -> EditError {
    EditError::refused(code, message)
}

/// The innermost group that holds one of `from..=to`, or whose button line one of them is.
fn group_at(list: &[Group], from: u32, to: u32) -> Option<Group> {
    list.iter()
        .filter(|g| g.from <= to && g.to >= from)
        .max_by_key(|g| g.level)
        .or_else(|| {
            list.iter()
                .filter(|g| g.summary.is_some_and(|s| (from..=to).contains(&s)))
                .min_by_key(|g| g.level)
        })
        .copied()
}

/// Which axis Show or Hide Detail acts on for a selection: the one that has a group there, rows first.
pub fn axis_at(sheet: &ActiveWorksheet, rows: (u32, u32), cols: (u32, u32)) -> Option<Axis> {
    [(Axis::Row, rows), (Axis::Col, cols)]
        .into_iter()
        .find(|(axis, (from, to))| group_at(&groups(sheet, *axis), *from, *to).is_some())
        .map(|(axis, _)| axis)
}

struct Outline {
    lines: Lines,
    axis: Axis,
    first: bool,
}

impl Outline {
    fn line(&mut self, at: u32) -> &mut Line {
        self.lines.entry(at).or_default()
    }

    fn groups(&self) -> Vec<Group> {
        groups_in(&self.lines, self.axis, self.first)
    }

    fn mark(&mut self, g: &Group, collapsed: bool) {
        if let Some(s) = g.summary {
            self.line(s).collapsed = collapsed;
        }
    }

    fn close(&mut self, g: &Group) {
        for i in g.from..=g.to {
            self.line(i).hidden = true;
        }
        self.mark(g, true);
    }

    /// Shows the group's detail; a group inside it that was closed on its own stays closed.
    fn open(&mut self, g: &Group) {
        let kept: Vec<Group> = self
            .groups()
            .into_iter()
            .filter(|n| n.level > g.level && n.from >= g.from && n.to <= g.to)
            .filter(|n| {
                n.summary
                    .is_some_and(|s| self.lines.get(&s).is_some_and(|l| l.collapsed))
            })
            .collect();
        for i in g.from..=g.to {
            self.line(i).hidden = false;
        }
        for n in &kept {
            for i in n.from..=n.to {
                self.line(i).hidden = true;
            }
        }
        self.mark(g, false);
    }

    /// Drops `collapsed` from lines that are no group's button any more and shows lines only a group had hidden.
    fn settle(&mut self, before: &[Group]) {
        let now = self.groups();
        for old in before.iter().filter(|g| g.collapsed) {
            for i in old.from..=old.to {
                let still = now
                    .iter()
                    .any(|g| g.collapsed && (g.from..=g.to).contains(&i));
                if !still || self.lines.get(&i).is_none_or(|l| l.level == 0) {
                    self.line(i).hidden = false;
                }
            }
        }
        let now = self.groups();
        for (at, line) in &mut self.lines {
            if line.collapsed && !now.iter().any(|g| g.summary == Some(*at) && g.collapsed) {
                line.collapsed = false;
            }
        }
    }
}

fn write_lines(sheet: &mut ActiveWorksheet, axis: Axis, before: &Lines, after: &Lines) {
    let changed: Vec<(u32, Line)> = after
        .iter()
        .filter(|(at, line)| before.get(at).copied().unwrap_or_default() != **line)
        .map(|(at, line)| (*at, *line))
        .collect();
    let level = |l: u8| (l > 0).then_some(f64::from(l));
    let flag = |b: bool| b.then_some(true);
    match axis {
        Axis::Row => {
            for (row, line) in changed {
                let info = sheet.row_info.entry(row).or_default();
                info.outline_level = level(line.level);
                info.collapsed = flag(line.collapsed);
                if info.hidden != Some(line.hidden) {
                    info.hidden = flag(line.hidden);
                }
                if *info == RowInfo::default() {
                    sheet.row_info.remove(&row);
                }
            }
        }
        Axis::Col => {
            let cols: Vec<u32> = changed.iter().map(|(at, _)| *at).collect();
            edit_columns(sheet, &cols, |info| {
                let line = after.get(&info.min).copied().unwrap_or_default();
                info.outline_level = level(line.level);
                info.collapsed = flag(line.collapsed);
                info.hidden = flag(line.hidden);
            });
        }
    }
}

fn set_outline(host: &mut XlsxHost, sheet_index: u32, args: &Value) -> Result<(), EditError> {
    let action = opt_str(args, "action")?.unwrap_or_default().to_owned();
    match opt_str(args, "axis")? {
        Some("row") => set_axis(host, sheet_index, Axis::Row, &action, args),
        Some("col") => set_axis(host, sheet_index, Axis::Col, &action, args),
        Some("both") if action == "clear" => {
            set_axis(host, sheet_index, Axis::Row, &action, args)?;
            set_axis(host, sheet_index, Axis::Col, &action, args)
        }
        _ => Err(refuse("bad_argument", "`axis` must be row or col.")),
    }
}

fn set_axis(
    host: &mut XlsxHost,
    sheet_index: u32,
    axis: Axis,
    action: &str,
    args: &Value,
) -> Result<(), EditError> {
    let sheet = host.sheet_mut(sheet_index).map_err(sheet_err)?;
    let before = lines_of(sheet, axis);
    let mut outline = Outline {
        lines: before.clone(),
        axis,
        first: summary_first(sheet, axis),
    };
    let span = || -> Result<(u32, u32), EditError> {
        let (a, b) = (req_u32(args, "from")?, req_u32(args, "to")?);
        let (from, to) = (a.min(b), a.max(b));
        if to > axis.last() || (axis == Axis::Row && to - from >= MAX_LINES) {
            return Err(refuse(
                "outline_too_many",
                "That is too many rows for one group. Select fewer rows.",
            ));
        }
        Ok((from, to))
    };
    let list = outline.groups();
    match action {
        "group" => {
            let (from, to) = span()?;
            if (from..=to).any(|i| outline.lines.get(&i).is_some_and(|l| l.level >= MAX_LEVEL)) {
                return Err(refuse(
                    "outline_too_deep",
                    "These are already grouped as deep as Excel allows (8 levels).",
                ));
            }
            for i in from..=to {
                outline.line(i).level += 1;
            }
        }
        "ungroup" => {
            let (from, to) = span()?;
            if !(from..=to).any(|i| outline.lines.get(&i).is_some_and(|l| l.level > 0)) {
                return Err(refuse("outline_none", "Cannot ungroup the selection."));
            }
            for i in from..=to {
                if outline.lines.get(&i).is_some_and(|l| l.level > 0) {
                    outline.line(i).level -= 1;
                }
            }
            outline.settle(&list);
        }
        "collapse" | "expand" => {
            let (from, to) = span()?;
            // A button names its group's level; the ribbon means the innermost one at the selection.
            let g = match args.get("level").and_then(Value::as_u64) {
                Some(level) => list
                    .iter()
                    .find(|g| u64::from(g.level) == level && g.from <= to && g.to >= from)
                    .copied(),
                None => group_at(&list, from, to),
            }
            .ok_or_else(|| refuse("outline_none", "There is no group here to show or hide."))?;
            if action == "collapse" {
                outline.close(&g);
            } else {
                outline.open(&g);
            }
        }
        "level" => {
            let level = req_u32(args, "level")?;
            if list.is_empty() {
                return Err(refuse("outline_none", "There is no outline to show."));
            }
            for g in &list {
                let shut = u32::from(g.level) >= level;
                for i in g.from..=g.to {
                    if outline.lines.get(&i).map(|l| l.level) == Some(g.level) {
                        outline.line(i).hidden = shut;
                    }
                }
                outline.mark(g, shut);
            }
            // A line that is the button of an open group and of a closed one inside it stays marked.
            for g in list.iter().filter(|g| u32::from(g.level) >= level) {
                outline.mark(g, true);
            }
        }
        "clear" => {
            for line in outline.lines.values_mut() {
                line.level = 0;
            }
            outline.settle(&list);
        }
        _ => {
            return Err(refuse(
                "bad_argument",
                "`action` must be group, ungroup, collapse, expand, level or clear.",
            ))
        }
    }
    write_lines(sheet, axis, &before, &outline.lines);
    host.dirty_sheets.insert(sheet_index);
    Ok(())
}

pub fn register_outline_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setOutline", "setOutline").with_runner(|host, args| {
            let sheet = req_u32(args, "sheet")?;
            set_outline(host_mut(host)?, sheet, args)?;
            Ok(ChangeSet::new(ChangeKind::Structure, "setOutline").with_sheet(sheet))
        }),
    );
}

/// The `data.*` outline commands for a selection of `rows` and `cols`: `(arguments of setOutline, undo label)`. Whole
/// columns act on columns; anything else on rows, except that Show and Hide Detail follow the group that is there.
pub fn command_args(
    sheet: &ActiveWorksheet,
    id: &str,
    rows: (u32, u32),
    cols: (u32, u32),
) -> Option<(Value, &'static str)> {
    let whole_columns = rows.0 == 0 && rows.1 >= MAX_ROW;
    let picked = if whole_columns { Axis::Col } else { Axis::Row };
    let (action, label, axis) = match id {
        "data.group" => ("group", "Group", picked),
        "data.ungroup" => ("ungroup", "Ungroup", picked),
        "data.show-detail" => (
            "expand",
            "Show Detail",
            axis_at(sheet, rows, cols).unwrap_or(picked),
        ),
        "data.hide-detail" => (
            "collapse",
            "Hide Detail",
            axis_at(sheet, rows, cols).unwrap_or(picked),
        ),
        _ => return None,
    };
    let (from, to) = match axis {
        Axis::Row => rows,
        Axis::Col => cols,
    };
    Some((
        json!({ "axis": axis.name(), "action": action, "from": from, "to": to }),
        label,
    ))
}
