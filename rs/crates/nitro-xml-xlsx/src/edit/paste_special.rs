// SPDX-License-Identifier: MIT
//! Paste Special: which parts of the copied cells a `pasteCells` brings, and what it does with the values that are
//! already there. [`super::paste_cells`] owns the copy's snapshot and the write itself.
//!
//! `mode` names one choice of Excel's Paste Special dialog or Paste menu; `operation` combines the pasted numbers with
//! the ones on the sheet (a formula on either side stays one: `=(A1+B1)*2`); `skipBlanks` leaves the target alone where
//! the copied cell is empty; `transpose` turns rows into columns, with the relative references of the formulas turned
//! the same way; `keepColumnWidths` brings the widths of the copied columns along.

use nitro_xml_opc::edit::EditError;
use serde_json::Value;

use crate::address::column_label;
use crate::model::{Border, CellStyle, DumpCell, DumpCellValue};
use crate::number_format::js_number_string;
use crate::numfmt::CellValue;

use super::paste_cells::bad;

/// What `pasteCells` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteMode {
    All,
    Formats,
    /// Everything but the borders: the target's own stay.
    NoBorders,
    Formulas,
    FormulasNumberFormats,
    Values,
    ValuesNumberFormats,
    ValuesSourceFormats,
    /// The widths of the copied columns and nothing else.
    ColumnWidths,
    Validation,
    Comments,
    /// A formula that reads each copied cell.
    Link,
}

/// What a mode writes into the cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Nothing,
    Formulas,
    Values,
    Link,
}

/// What a mode does to the format of the cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Keep,
    Full,
    NoBorders,
    NumberFormat,
}

/// Every mode by its argument.
const MODES: &[(&str, PasteMode)] = &[
    ("all", PasteMode::All),
    ("formats", PasteMode::Formats),
    ("noBorders", PasteMode::NoBorders),
    ("formulas", PasteMode::Formulas),
    ("formulasNumberFormats", PasteMode::FormulasNumberFormats),
    ("values", PasteMode::Values),
    ("valuesNumberFormats", PasteMode::ValuesNumberFormats),
    ("valuesSourceFormats", PasteMode::ValuesSourceFormats),
    ("columnWidths", PasteMode::ColumnWidths),
    ("validation", PasteMode::Validation),
    ("comments", PasteMode::Comments),
    ("link", PasteMode::Link),
];

impl PasteMode {
    pub(super) fn parse(v: &Value) -> Result<Self, EditError> {
        v.as_str()
            .and_then(|s| MODES.iter().find(|(name, _)| *name == s))
            .map(|(_, mode)| *mode)
            .ok_or_else(|| {
                let names: Vec<&str> = MODES.iter().map(|(name, _)| *name).collect();
                bad(format!("`mode` must be one of {}", names.join(", ")))
            })
    }

    pub fn content(self) -> Content {
        match self {
            Self::All | Self::NoBorders | Self::Formulas | Self::FormulasNumberFormats => {
                Content::Formulas
            }
            Self::Values | Self::ValuesNumberFormats | Self::ValuesSourceFormats => Content::Values,
            Self::Link => Content::Link,
            Self::Formats | Self::ColumnWidths | Self::Validation | Self::Comments => {
                Content::Nothing
            }
        }
    }

    pub fn look(self) -> Look {
        match self {
            Self::All | Self::Formats | Self::ValuesSourceFormats => Look::Full,
            Self::NoBorders => Look::NoBorders,
            Self::FormulasNumberFormats | Self::ValuesNumberFormats => Look::NumberFormat,
            _ => Look::Keep,
        }
    }

    /// Merged cells and conditional formats belong to the look of the copied cells.
    pub fn whole_look(self) -> bool {
        matches!(self.look(), Look::Full | Look::NoBorders)
    }

    pub fn validations(self) -> bool {
        matches!(self, Self::All | Self::NoBorders | Self::Validation)
    }

    pub fn notes(self) -> bool {
        matches!(self, Self::All | Self::NoBorders | Self::Comments)
    }

    pub fn sparklines(self) -> bool {
        matches!(self, Self::All | Self::NoBorders)
    }

    /// Whether the mode writes cells at all (a value, a formula or a format).
    pub fn writes_cells(self) -> bool {
        self.content() != Content::Nothing || self.look() != Look::Keep
    }
}

/// Whether a `pasteCells` with these arguments leaves every value on the sheet as it is.
pub(crate) fn keeps_values(args: &Value) -> bool {
    args.get("mode")
        .and_then(|m| PasteMode::parse(m).ok())
        .is_some_and(|m| m.content() == Content::Nothing && !m.whole_look())
}

/// Whether a `pasteCells` enters something, so a table beside it grows over it.
pub(crate) fn enters(args: &Value) -> bool {
    args.get("mode")
        .and_then(|m| PasteMode::parse(m).ok())
        .is_some_and(|m| m.content() != Content::Nothing)
}

/// Whether a `pasteCells` sizes columns.
pub(crate) fn sizes_columns(args: &Value) -> bool {
    args.get("mode").and_then(Value::as_str) == Some("columnWidths")
        || args.get("keepColumnWidths").and_then(Value::as_bool) == Some(true)
}

/// Paste Special's Operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl Operation {
    pub(super) fn parse(v: Option<&Value>) -> Result<Option<Self>, EditError> {
        match v {
            None | Some(Value::Null) => Ok(None),
            Some(v) => match v.as_str() {
                Some("none") => Ok(None),
                Some("add") => Ok(Some(Self::Add)),
                Some("subtract") => Ok(Some(Self::Subtract)),
                Some("multiply") => Ok(Some(Self::Multiply)),
                Some("divide") => Ok(Some(Self::Divide)),
                _ => Err(bad(
                    "`operation` must be none, add, subtract, multiply or divide",
                )),
            },
        }
    }

    fn sign(self) -> char {
        match self {
            Self::Add => '+',
            Self::Subtract => '-',
            Self::Multiply => '*',
            Self::Divide => '/',
        }
    }

    fn of(self, a: f64, b: f64) -> CellValue {
        let n = match self {
            Self::Add => a + b,
            Self::Subtract => a - b,
            Self::Multiply => a * b,
            Self::Divide if b == 0.0 => return CellValue::Error("#DIV/0!".into()),
            Self::Divide => a / b,
        };
        if n.is_finite() {
            // Never a minus zero (0 * -1).
            CellValue::Number(n + 0.0)
        } else {
            CellValue::Error("#NUM!".into())
        }
    }
}

/// One side of an operation.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Operand {
    Blank,
    Number(f64),
    /// Without its `=`.
    Formula(String),
    /// Text, a logical value or an error: the cell is left as it is.
    Other,
}

impl Operand {
    pub(super) fn of_value(v: &CellValue) -> Self {
        match v {
            CellValue::Blank => Self::Blank,
            CellValue::Number(n) => Self::Number(*n),
            CellValue::Text(s) if s.is_empty() => Self::Blank,
            _ => Self::Other,
        }
    }

    pub(super) fn of_cell(cell: Option<&DumpCell>) -> Self {
        match cell {
            None => Self::Blank,
            Some(c) => match &c.formula {
                Some(f) => Self::Formula(f.clone()),
                None => Self::of_value(&value_of(&c.value)),
            },
        }
    }
}

/// What a cell holds after an operation: `None` leaves it alone.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Combined {
    Value(CellValue),
    /// With its `=`.
    Formula(String),
}

pub(super) fn combine(op: Operation, have: &Operand, take: &Operand) -> Option<Combined> {
    let text = |o: &Operand| match o {
        Operand::Formula(f) => format!("({f})"),
        Operand::Number(n) => js_number_string(*n),
        _ => "0".to_owned(),
    };
    match (have, take) {
        (Operand::Other, _) | (_, Operand::Other) | (Operand::Blank, Operand::Blank) => None,
        (Operand::Formula(_), _) | (_, Operand::Formula(_)) => Some(Combined::Formula(format!(
            "={}{}{}",
            text(have),
            op.sign(),
            text(take)
        ))),
        _ => {
            let number = |o: &Operand| match o {
                Operand::Number(n) => *n,
                _ => 0.0,
            };
            Some(Combined::Value(op.of(number(have), number(take))))
        }
    }
}

/// A stored value as one a cell is written with.
pub(super) fn value_of(v: &DumpCellValue) -> CellValue {
    match v {
        DumpCellValue::Null => CellValue::Blank,
        DumpCellValue::Number(n) => CellValue::Number(*n),
        DumpCellValue::NumberRaw(s) => match s.trim().parse::<f64>() {
            Ok(n) if n.is_finite() => CellValue::Number(n),
            _ => CellValue::Text(s.to_string()),
        },
        DumpCellValue::String(s) => CellValue::Text(s.to_string()),
        DumpCellValue::Bool(b) => CellValue::Bool(*b),
        DumpCellValue::Error(e) => CellValue::Error(e.to_string()),
    }
}

/// A value in the copy's snapshot: one letter for its kind, then its text (a JSON number could lose its last digit on
/// the way through the page).
pub(super) fn value_to_clip(v: &CellValue) -> Value {
    match v {
        CellValue::Blank => Value::Null,
        CellValue::Number(n) => Value::String(format!("n{n:?}")),
        CellValue::Text(s) => Value::String(format!("t{s}")),
        CellValue::Bool(b) => Value::String(if *b { "b1" } else { "b0" }.to_owned()),
        CellValue::Error(e) => Value::String(format!("e{e}")),
    }
}

pub(super) fn value_from_clip(v: &Value) -> Result<CellValue, EditError> {
    if v.is_null() {
        return Ok(CellValue::Blank);
    }
    let wrong = || bad("a clip value must be null or a tagged text");
    let text = v.as_str().ok_or_else(wrong)?;
    let mut chars = text.chars();
    let tag = chars.next().ok_or_else(wrong)?;
    let rest = chars.as_str();
    Ok(match tag {
        'n' => CellValue::Number(
            rest.parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(wrong)?,
        ),
        't' => CellValue::Text(rest.to_owned()),
        'b' => CellValue::Bool(rest == "1"),
        'e' => CellValue::Error(rest.to_owned()),
        _ => return Err(wrong()),
    })
}

/// The format a cell ends up with: `own` is what it shows now, `source` the copied cell's.
pub(super) fn styled(look: Look, own: &CellStyle, source: &CellStyle) -> CellStyle {
    match look {
        Look::Keep => own.clone(),
        Look::Full => source.clone(),
        Look::NoBorders => CellStyle {
            border: own.border.clone(),
            ..source.clone()
        },
        Look::NumberFormat => CellStyle {
            num_fmt: source.num_fmt.clone(),
            ..own.clone()
        },
    }
}

/// A border with its sides turned: what was above is at the left.
pub(super) fn turned(b: &Border) -> Border {
    Border {
        left: b.top.clone(),
        right: b.bottom.clone(),
        top: b.left.clone(),
        bottom: b.right.clone(),
        ..b.clone()
    }
}

/// The formula of a linked cell: `=A1` (it moves with the cell it stands in, as typed), or `=$A$1` when one cell was
/// copied; another sheet's name goes in front.
pub(super) fn link_formula(sheet: Option<&str>, row: u32, col: u32, single: bool) -> String {
    let prefix = sheet.map_or(String::new(), |name| {
        format!("{}!", super::sheet_refs::quote_sheet(name))
    });
    let d = if single { "$" } else { "" };
    format!("={prefix}{d}{}{d}{}", column_label(col), row + 1)
}
