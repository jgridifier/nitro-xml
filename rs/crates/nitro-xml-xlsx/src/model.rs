// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/xlsx/model.ts (style/theme/name types);
// changes listed in PROVENANCE.md.
//! SpreadsheetML model types used by the Stage-3 workbook read path.

use serde_json::{json, Map, Number, Value};
use std::sync::Arc;

/// Serialize a finite f64 the way `JSON.stringify` does (no trailing `.0` on integers).
pub fn js_num(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 {
        Value::Number((n as i64).into())
    } else if let Some(num) = Number::from_f64(n) {
        Value::Number(num)
    } else {
        Value::Null
    }
}

fn format_number_token(num: &Number) -> String {
    if let Some(i) = num.as_i64() {
        return i.to_string();
    }
    if let Some(u) = num.as_u64() {
        return u.to_string();
    }
    if let Some(f) = num.as_f64() {
        if f.is_finite() && f.fract() == 0.0 {
            return format!("{:.0}", f);
        }
        return serde_json::to_string(&Value::Number(num.clone()))
            .unwrap_or_else(|_| f.to_string());
    }
    num.to_string()
}

/// `JSON.stringify` for gate dumps (integral doubles beyond `i64` stay decimal, not scientific).
pub fn stringify_json(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => {
            if *b {
                "true".into()
            } else {
                "false".into()
            }
        }
        Value::Number(n) => format_number_token(n),
        Value::String(s) => {
            if let Some(raw) = s.strip_prefix("__NUM__:") {
                raw.to_string()
            } else {
                serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
            }
        }
        Value::Array(a) => {
            let parts = a.iter().map(stringify_json).collect::<Vec<_>>();
            format!("[{}]", parts.join(","))
        }
        Value::Object(o) => {
            let parts = o
                .iter()
                .map(|(k, v)| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap_or_else(|_| "\"\"".into()),
                        stringify_json(v)
                    )
                })
                .collect::<Vec<_>>();
            format!("{{{}}}", parts.join(","))
        }
    }
}

/// `AARRGGBB` or `RRGGBB`, upper case; theme slot; tint; indexed; or auto.
#[derive(Debug, Clone, PartialEq)]
pub struct Color {
    pub rgb: Option<String>,
    pub theme: Option<f64>,
    pub tint: Option<f64>,
    pub indexed: Option<f64>,
    pub auto: Option<bool>,
}

impl Color {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(v) = &self.rgb {
            m.insert("rgb".into(), Value::String(v.clone()));
        }
        if let Some(v) = self.theme {
            m.insert("theme".into(), js_num(v));
        }
        if let Some(v) = self.tint {
            m.insert("tint".into(), js_num(v));
        }
        if let Some(v) = self.indexed {
            m.insert("indexed".into(), js_num(v));
        }
        if let Some(v) = self.auto {
            m.insert("auto".into(), Value::Bool(v));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    pub name: Option<String>,
    pub size: Option<f64>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<String>,
    pub strike: Option<bool>,
    pub color: Option<Color>,
    pub vert_align: Option<String>,
    pub family: Option<f64>,
    pub scheme: Option<String>,
}

impl Font {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(v) = &self.name {
            m.insert("name".into(), Value::String(v.clone()));
        }
        if let Some(v) = self.size {
            m.insert("size".into(), js_num(v));
        }
        if let Some(v) = self.bold {
            m.insert("bold".into(), Value::Bool(v));
        }
        if let Some(v) = self.italic {
            m.insert("italic".into(), Value::Bool(v));
        }
        if let Some(v) = &self.underline {
            m.insert("underline".into(), Value::String(v.clone()));
        }
        if let Some(v) = self.strike {
            m.insert("strike".into(), Value::Bool(v));
        }
        if let Some(v) = &self.color {
            m.insert("color".into(), v.to_json());
        }
        if let Some(v) = &self.vert_align {
            m.insert("vertAlign".into(), Value::String(v.clone()));
        }
        if let Some(v) = self.family {
            m.insert("family".into(), js_num(v));
        }
        if let Some(v) = &self.scheme {
            m.insert("scheme".into(), Value::String(v.clone()));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct GradientStop {
    pub position: f64,
    pub color: Color,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    Pattern {
        pattern: String,
        fg_color: Option<Color>,
        bg_color: Option<Color>,
    },
    Gradient {
        gradient: String,
        degree: Option<f64>,
        stops: Vec<GradientStop>,
    },
}

impl Fill {
    pub fn to_json(&self) -> Value {
        match self {
            Fill::Pattern {
                pattern,
                fg_color,
                bg_color,
            } => {
                let mut m = Map::new();
                m.insert("type".into(), Value::String("pattern".into()));
                m.insert("pattern".into(), Value::String(pattern.clone()));
                if let Some(c) = fg_color {
                    m.insert("fgColor".into(), c.to_json());
                }
                if let Some(c) = bg_color {
                    m.insert("bgColor".into(), c.to_json());
                }
                Value::Object(m)
            }
            Fill::Gradient {
                gradient,
                degree,
                stops,
            } => {
                let mut m = Map::new();
                m.insert("type".into(), Value::String("gradient".into()));
                m.insert("gradient".into(), Value::String(gradient.clone()));
                if let Some(d) = degree {
                    m.insert("degree".into(), js_num(*d));
                }
                let stops_json: Vec<Value> = stops
                    .iter()
                    .map(|s| {
                        let mut sm = Map::new();
                        sm.insert("position".into(), js_num(s.position));
                        sm.insert("color".into(), s.color.to_json());
                        Value::Object(sm)
                    })
                    .collect();
                m.insert("stops".into(), Value::Array(stops_json));
                Value::Object(m)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BorderEdge {
    pub style: String,
    pub color: Option<Color>,
}

impl BorderEdge {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("style".into(), Value::String(self.style.clone()));
        if let Some(c) = &self.color {
            m.insert("color".into(), c.to_json());
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Border {
    pub left: Option<BorderEdge>,
    pub right: Option<BorderEdge>,
    pub top: Option<BorderEdge>,
    pub bottom: Option<BorderEdge>,
    pub diagonal: Option<BorderEdge>,
    pub diagonal_up: Option<bool>,
    pub diagonal_down: Option<bool>,
}

impl Border {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(e) = &self.left {
            m.insert("left".into(), e.to_json());
        }
        if let Some(e) = &self.right {
            m.insert("right".into(), e.to_json());
        }
        if let Some(e) = &self.top {
            m.insert("top".into(), e.to_json());
        }
        if let Some(e) = &self.bottom {
            m.insert("bottom".into(), e.to_json());
        }
        if let Some(e) = &self.diagonal {
            m.insert("diagonal".into(), e.to_json());
        }
        if let Some(v) = self.diagonal_up {
            m.insert("diagonalUp".into(), Value::Bool(v));
        }
        if let Some(v) = self.diagonal_down {
            m.insert("diagonalDown".into(), Value::Bool(v));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Alignment {
    pub horizontal: Option<String>,
    pub vertical: Option<String>,
    pub wrap_text: Option<bool>,
    pub shrink_to_fit: Option<bool>,
    pub indent: Option<f64>,
    pub text_rotation: Option<f64>,
    pub reading_order: Option<f64>,
}

impl Alignment {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(v) = &self.horizontal {
            m.insert("horizontal".into(), Value::String(v.clone()));
        }
        if let Some(v) = &self.vertical {
            m.insert("vertical".into(), Value::String(v.clone()));
        }
        if let Some(v) = self.wrap_text {
            m.insert("wrapText".into(), Value::Bool(v));
        }
        if let Some(v) = self.shrink_to_fit {
            m.insert("shrinkToFit".into(), Value::Bool(v));
        }
        if let Some(v) = self.indent {
            m.insert("indent".into(), js_num(v));
        }
        if let Some(v) = self.text_rotation {
            m.insert("textRotation".into(), js_num(v));
        }
        if let Some(v) = self.reading_order {
            m.insert("readingOrder".into(), js_num(v));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Protection {
    pub locked: Option<bool>,
    pub hidden: Option<bool>,
}

impl Protection {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(v) = self.locked {
            m.insert("locked".into(), Value::Bool(v));
        }
        if let Some(v) = self.hidden {
            m.insert("hidden".into(), Value::Bool(v));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CellStyle {
    pub font: Font,
    pub fill: Fill,
    pub border: Border,
    pub num_fmt: String,
    pub alignment: Option<Alignment>,
    pub protection: Option<Protection>,
    pub cell_style_name: Option<String>,
    pub quote_prefix: Option<bool>,
    pub pivot_button: Option<bool>,
}

impl CellStyle {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("font".into(), self.font.to_json());
        m.insert("fill".into(), self.fill.to_json());
        m.insert("border".into(), self.border.to_json());
        m.insert("numFmt".into(), Value::String(self.num_fmt.clone()));
        if let Some(a) = &self.alignment {
            m.insert("alignment".into(), a.to_json());
        }
        if let Some(p) = &self.protection {
            m.insert("protection".into(), p.to_json());
        }
        if let Some(v) = &self.cell_style_name {
            m.insert("cellStyleName".into(), Value::String(v.clone()));
        }
        if self.quote_prefix == Some(true) {
            m.insert("quotePrefix".into(), Value::Bool(true));
        }
        if self.pivot_button == Some(true) {
            m.insert("pivotButton".into(), Value::Bool(true));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DifferentialStyle {
    pub font: Option<Font>,
    pub fill: Option<Fill>,
    pub border: Option<Border>,
    pub num_fmt: Option<String>,
}

impl DifferentialStyle {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(f) = &self.font {
            m.insert("font".into(), f.to_json());
        }
        if let Some(f) = &self.fill {
            m.insert("fill".into(), f.to_json());
        }
        if let Some(b) = &self.border {
            m.insert("border".into(), b.to_json());
        }
        if let Some(n) = &self.num_fmt {
            m.insert("numFmt".into(), Value::String(n.clone()));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RichTextRun {
    pub text: String,
    pub font: Option<Font>,
}

impl RichTextRun {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("text".into(), Value::String(self.text.clone()));
        if let Some(f) = &self.font {
            m.insert("font".into(), f.to_json());
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModernPasswordHash {
    pub algorithm_name: String,
    pub hash_value: String,
    pub salt_value: String,
    pub spin_count: Option<f64>,
}

impl ModernPasswordHash {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert(
            "algorithmName".into(),
            Value::String(self.algorithm_name.clone()),
        );
        m.insert("hashValue".into(), Value::String(self.hash_value.clone()));
        m.insert("saltValue".into(), Value::String(self.salt_value.clone()));
        if let Some(s) = self.spin_count {
            m.insert("spinCount".into(), js_num(s));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedName {
    pub name: String,
    pub formula: String,
    pub local_sheet: Option<u32>,
    pub hidden: Option<bool>,
    pub comment: Option<String>,
}

impl DefinedName {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert("formula".into(), Value::String(self.formula.clone()));
        if let Some(i) = self.local_sheet {
            m.insert("localSheet".into(), json!(i));
        }
        if self.hidden == Some(true) {
            m.insert("hidden".into(), Value::Bool(true));
        }
        if let Some(c) = &self.comment {
            m.insert("comment".into(), Value::String(c.clone()));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemePalette {
    pub colors: Vec<String>,
    pub major_font: String,
    pub minor_font: String,
}

impl ThemePalette {
    pub fn to_json(&self) -> Value {
        json!({
            "colors": self.colors,
            "majorFont": self.major_font,
            "minorFont": self.minor_font,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetState {
    Visible,
    Hidden,
    VeryHidden,
}

impl SheetState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::VeryHidden => "veryHidden",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellAddress {
    pub row: u32,
    pub col: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRange {
    pub start: CellAddress,
    pub end: CellAddress,
}

impl CellRange {
    pub fn to_json(&self) -> Value {
        json!({
            "start": { "row": self.start.row, "col": self.start.col },
            "end": { "row": self.end.row, "col": self.end.col },
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageSetup {
    pub print_area: Option<CellRange>,
}

impl PageSetup {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(r) = &self.print_area {
            m.insert("printArea".into(), r.to_json());
        }
        Value::Object(m)
    }
}

/// Sheet stub for Stage 3 (before worksheet cell parse).
#[derive(Debug, Clone, PartialEq)]
pub struct SheetStub {
    pub name: String,
    pub sheet_id: u32,
    pub state: SheetState,
    pub part_name: Option<String>,
    pub page_setup: Option<PageSetup>,
}

impl SheetStub {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert("sheetId".into(), json!(self.sheet_id));
        m.insert("state".into(), Value::String(self.state.as_str().into()));
        if let Some(p) = &self.part_name {
            m.insert("partName".into(), Value::String(p.clone()));
        }
        if let Some(ps) = &self.page_setup {
            m.insert("pageSetup".into(), ps.to_json());
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NamedStyle {
    pub name: String,
    pub style: CellStyle,
    pub builtin_id: Option<f64>,
}

impl NamedStyle {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert("style".into(), self.style.to_json());
        if let Some(id) = self.builtin_id {
            m.insert("builtinId".into(), js_num(id));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SharedString {
    pub text: String,
    pub runs: Option<Vec<RichTextRun>>,
}

impl SharedString {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("text".into(), Value::String(self.text.clone()));
        if let Some(runs) = &self.runs {
            m.insert(
                "runs".into(),
                Value::Array(runs.iter().map(RichTextRun::to_json).collect()),
            );
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SheetFormat {
    pub zero_height: Option<bool>,
    pub base_col_width: Option<f64>,
    pub custom_height: Option<bool>,
    pub thick_top: Option<bool>,
    pub thick_bottom: Option<bool>,
}

impl SheetFormat {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(v) = self.zero_height {
            m.insert("zeroHeight".into(), Value::Bool(v));
        }
        if let Some(v) = self.base_col_width {
            m.insert("baseColWidth".into(), js_num(v));
        }
        if let Some(v) = self.custom_height {
            m.insert("customHeight".into(), Value::Bool(v));
        }
        if let Some(v) = self.thick_top {
            m.insert("thickTop".into(), Value::Bool(v));
        }
        if let Some(v) = self.thick_bottom {
            m.insert("thickBottom".into(), Value::Bool(v));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FreezePane {
    /// Rows from the sheet origin to the split, hidden rows included (`origin_row + ySplit`).
    pub rows: u32,
    /// Columns from the sheet origin to the split, hidden columns included (`origin_col + xSplit`).
    pub cols: u32,
    /// First row of the frozen band: rows above it are scrolled out of view and stay hidden behind
    /// the pane (the `sheetView` `topLeftCell` row of a pane frozen while scrolled). 0 when the
    /// pane was frozen from the top, or when no rows are frozen.
    pub origin_row: u32,
    /// First column of the frozen band (see [`Self::origin_row`]).
    pub origin_col: u32,
}

impl FreezePane {
    /// Oracle shape: `rows` / `cols` are the `ySplit` / `xSplit` counts of the frozen band.
    pub fn to_json(&self) -> Value {
        json!({ "rows": self.rows - self.origin_row, "cols": self.cols - self.origin_col })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SheetSelection {
    pub active: CellAddress,
    /// Cell that Shift+extend and drag grow from. File load sets this to `active`.
    /// Omitted from [`Self::to_json`] so sheet-view dumps stay aligned with upstream
    /// (`selection?: { active, ranges }`).
    pub anchor: CellAddress,
    pub ranges: Vec<CellRange>,
}

impl SheetSelection {
    pub fn to_json(&self) -> Value {
        json!({
            "active": { "row": self.active.row, "col": self.active.col },
            "ranges": self.ranges.iter().map(CellRange::to_json).collect::<Vec<_>>(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SheetView {
    pub show_grid_lines: bool,
    pub show_headers: bool,
    pub show_zeros: bool,
    pub right_to_left: bool,
    pub zoom: f64,
    pub freeze: Option<FreezePane>,
    pub top_left: Option<CellAddress>,
    pub selection: Option<SheetSelection>,
    pub show_formulas: Option<bool>,
    /// `colorId` (indexed palette) of a custom gridline colour; `None` is the automatic colour.
    /// Not part of the oracle JSON dump.
    pub grid_color_id: Option<u32>,
}

impl SheetView {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("showGridLines".into(), Value::Bool(self.show_grid_lines));
        m.insert("showHeaders".into(), Value::Bool(self.show_headers));
        m.insert("showZeros".into(), Value::Bool(self.show_zeros));
        m.insert("rightToLeft".into(), Value::Bool(self.right_to_left));
        m.insert("zoom".into(), js_num(self.zoom));
        if let Some(f) = &self.freeze {
            m.insert("freeze".into(), f.to_json());
        }
        if let Some(t) = &self.top_left {
            m.insert("topLeft".into(), json!({ "row": t.row, "col": t.col }));
        }
        if let Some(s) = &self.selection {
            m.insert("selection".into(), s.to_json());
        }
        if self.show_formulas == Some(true) {
            m.insert("showFormulas".into(), Value::Bool(true));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnInfo {
    pub min: u32,
    pub max: u32,
    pub width: Option<f64>,
    pub custom_width: Option<bool>,
    pub hidden: Option<bool>,
    pub style_id: Option<u32>,
    pub outline_level: Option<f64>,
    pub collapsed: Option<bool>,
    pub best_fit: Option<bool>,
}

impl ColumnInfo {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("min".into(), json!(self.min));
        m.insert("max".into(), json!(self.max));
        if let Some(v) = self.width {
            m.insert("width".into(), js_num(v));
        }
        if self.custom_width == Some(true) {
            m.insert("customWidth".into(), Value::Bool(true));
        }
        if self.hidden == Some(true) {
            m.insert("hidden".into(), Value::Bool(true));
        }
        if let Some(s) = self.style_id {
            m.insert("styleId".into(), json!(s));
        }
        if let Some(o) = self.outline_level {
            m.insert("outlineLevel".into(), js_num(o));
        }
        if self.collapsed == Some(true) {
            m.insert("collapsed".into(), Value::Bool(true));
        }
        if self.best_fit == Some(true) {
            m.insert("bestFit".into(), Value::Bool(true));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RowInfo {
    pub height: Option<f64>,
    pub custom_height: Option<bool>,
    pub hidden: Option<bool>,
    pub style_id: Option<u32>,
    pub outline_level: Option<f64>,
    pub collapsed: Option<bool>,
}

impl RowInfo {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(v) = self.height {
            m.insert("height".into(), js_num(v));
        }
        if self.custom_height == Some(true) {
            m.insert("customHeight".into(), Value::Bool(true));
        }
        if self.hidden == Some(true) {
            m.insert("hidden".into(), Value::Bool(true));
        }
        if let Some(s) = self.style_id {
            m.insert("styleId".into(), json!(s));
        }
        if let Some(o) = self.outline_level {
            m.insert("outlineLevel".into(), js_num(o));
        }
        if self.collapsed == Some(true) {
            m.insert("collapsed".into(), Value::Bool(true));
        }
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DumpCellValue {
    Null,
    /// Compact numeric payload; [`Self::to_json`] emits the gate `__NUM__:` token.
    Number(f64),
    /// Numeric `<v>` text preserved for `JSON.stringify` parity on large integers.
    NumberRaw(Arc<str>),
    /// Shared: every cell of one shared string points at one allocation.
    String(Arc<str>),
    Bool(bool),
    Error(Arc<str>),
}

impl DumpCellValue {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            // Loaded numbers stay compact `f64`; dump matches prior NumberRaw gate encoding.
            Self::Number(n) => Value::String(format!(
                "__NUM__:{}",
                crate::number_format::js_number_string(*n)
            )),
            Self::NumberRaw(s) => Value::String(format!("__NUM__:{}", s)),
            Self::String(s) => Value::String(s.to_string()),
            Self::Bool(b) => Value::Bool(*b),
            Self::Error(e) => json!({ "error": &**e }),
        }
    }
}

/// Cell `t` attribute as dumped. A byte instead of a `&'static str` (16 bytes) in every cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DumpTypeTag {
    Shared,
    Bool,
    Error,
    Str,
    InlineStr,
    Number,
}

impl DumpTypeTag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shared => "s",
            Self::Bool => "b",
            Self::Error => "e",
            Self::Str => "str",
            Self::InlineStr => "inlineStr",
            Self::Number => "n",
        }
    }

    pub fn from_attr(t: &str) -> Option<Self> {
        match t {
            "s" => Some(Self::Shared),
            "b" => Some(Self::Bool),
            "e" => Some(Self::Error),
            "str" => Some(Self::Str),
            "inlineStr" => Some(Self::InlineStr),
            "n" => Some(Self::Number),
            _ => None,
        }
    }
}

/// Rarely-set per-cell fields. Kept behind one `Option<Box<..>>` so a plain cell stays small:
/// a 100,000 x 20 sheet holds two million [`DumpCell`]s, and these seven fields were 72 of its 168 bytes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DumpCellExt {
    pub rich_text: Option<Vec<RichTextRun>>,
    pub array_range: Option<CellRange>,
    pub legacy_formula: Option<bool>,
    pub dynamic_array: Option<bool>,
    pub spill_anchor: Option<CellAddress>,
    pub cell_metadata: Option<u32>,
    pub value_metadata: Option<u32>,
}

impl DumpCellExt {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `None` when every field is unset, so plain cells carry no allocation.
    pub fn into_box(self) -> Option<Box<Self>> {
        if self.is_empty() {
            None
        } else {
            Some(Box::new(self))
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DumpCell {
    pub row: u32,
    pub col: u32,
    pub value: DumpCellValue,
    pub type_tag: Option<DumpTypeTag>,
    pub formula: Option<String>,
    pub style_id: Option<u32>,
    pub ext: Option<Box<DumpCellExt>>,
}

impl DumpCell {
    /// Cell with only the common fields set.
    pub fn plain(row: u32, col: u32, value: DumpCellValue) -> Self {
        Self {
            row,
            col,
            value,
            type_tag: None,
            formula: None,
            style_id: None,
            ext: None,
        }
    }
    pub fn rich_text(&self) -> Option<&Vec<RichTextRun>> {
        self.ext.as_ref()?.rich_text.as_ref()
    }
    pub fn array_range(&self) -> Option<&CellRange> {
        self.ext.as_ref()?.array_range.as_ref()
    }
    pub fn legacy_formula(&self) -> Option<bool> {
        self.ext.as_ref()?.legacy_formula
    }
    pub fn dynamic_array(&self) -> Option<bool> {
        self.ext.as_ref()?.dynamic_array
    }
    pub fn spill_anchor(&self) -> Option<&CellAddress> {
        self.ext.as_ref()?.spill_anchor.as_ref()
    }
    pub fn cell_metadata(&self) -> Option<u32> {
        self.ext.as_ref()?.cell_metadata
    }
    pub fn value_metadata(&self) -> Option<u32> {
        self.ext.as_ref()?.value_metadata
    }
    /// Edit the rare fields; the box is allocated on demand and dropped again when all are `None`.
    pub fn edit_ext(&mut self, f: impl FnOnce(&mut DumpCellExt)) {
        let mut ext = self.ext.take().unwrap_or_default();
        f(&mut ext);
        self.ext = if ext.is_empty() { None } else { Some(ext) };
    }
    pub fn set_rich_text(&mut self, v: Option<Vec<RichTextRun>>) {
        self.edit_ext(|e| e.rich_text = v);
    }
    pub fn set_array_range(&mut self, v: Option<CellRange>) {
        self.edit_ext(|e| e.array_range = v);
    }
    pub fn set_legacy_formula(&mut self, v: Option<bool>) {
        self.edit_ext(|e| e.legacy_formula = v);
    }
    pub fn set_dynamic_array(&mut self, v: Option<bool>) {
        self.edit_ext(|e| e.dynamic_array = v);
    }
    pub fn set_spill_anchor(&mut self, v: Option<CellAddress>) {
        self.edit_ext(|e| e.spill_anchor = v);
    }
    pub fn set_cell_metadata(&mut self, v: Option<u32>) {
        self.edit_ext(|e| e.cell_metadata = v);
    }
    pub fn set_value_metadata(&mut self, v: Option<u32>) {
        self.edit_ext(|e| e.value_metadata = v);
    }
}

impl DumpCell {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("r".into(), json!(self.row));
        m.insert("c".into(), json!(self.col));
        m.insert("v".into(), self.value.to_json());
        if let Some(t) = self.type_tag {
            m.insert("t".into(), Value::String(t.as_str().to_owned()));
        }
        if let Some(f) = &self.formula {
            m.insert("f".into(), Value::String(f.clone()));
        }
        if let Some(s) = self.style_id {
            m.insert("s".into(), json!(s));
        }
        if let Some(rt) = self.rich_text() {
            m.insert(
                "richText".into(),
                Value::Array(rt.iter().map(RichTextRun::to_json).collect()),
            );
        }
        if let Some(r) = self.array_range() {
            m.insert("arrayRange".into(), r.to_json());
        }
        if self.legacy_formula() == Some(true) {
            m.insert("legacyFormula".into(), Value::Bool(true));
        }
        if self.dynamic_array() == Some(true) {
            m.insert("dynamicArray".into(), Value::Bool(true));
        }
        if let Some(a) = self.spill_anchor() {
            m.insert("spillAnchor".into(), json!({ "row": a.row, "col": a.col }));
        }
        if let Some(cm) = self.cell_metadata() {
            m.insert("cellMetadata".into(), json!(cm));
        }
        if let Some(vm) = self.value_metadata() {
            m.insert("valueMetadata".into(), json!(vm));
        }
        Value::Object(m)
    }
}

/// Value threshold for colour scales, data bars and icon sets (`cfvo`).
#[derive(Debug, Clone, PartialEq)]
pub struct CfvoThreshold {
    pub kind: String,
    pub value: Option<String>,
    pub gte: Option<bool>,
}

/// One conditional-format rule (`cfRule`).
#[derive(Debug, Clone, PartialEq)]
pub enum ConditionalRule {
    CellIs {
        operator: String,
        formulas: Vec<String>,
        style: DifferentialStyle,
        priority: i32,
        stop_if_true: bool,
    },
    Expression {
        formula: String,
        style: DifferentialStyle,
        priority: i32,
        stop_if_true: bool,
    },
    ColorScale {
        thresholds: Vec<CfvoThreshold>,
        colors: Vec<Color>,
        priority: i32,
        stop_if_true: bool,
    },
    DataBar {
        min: CfvoThreshold,
        max: CfvoThreshold,
        color: Color,
        priority: i32,
        stop_if_true: bool,
        show_value: bool,
        /// Legacy / x14 length percents (Excel defaults 10 / 90 when unset).
        min_length: f64,
        max_length: f64,
        /// x14 `border="1"` (classic bars omit borders).
        border: bool,
        /// x14 cfvo `autoMin` / `autoMax` (forces the scale through 0).
        auto_min: bool,
        auto_max: bool,
        /// Linked x14 cfRule id when present.
        extension_id: Option<String>,
    },
    IconSet {
        icon_set: String,
        thresholds: Vec<CfvoThreshold>,
        priority: i32,
        stop_if_true: bool,
        reverse: bool,
        show_value: bool,
    },
    /// Text predicate rules (`containsText` / `notContainsText` / `beginsWith` / `endsWith`).
    Text {
        kind: String,
        text: String,
        style: DifferentialStyle,
        priority: i32,
        stop_if_true: bool,
    },
    Top10 {
        rank: f64,
        percent: bool,
        bottom: bool,
        style: DifferentialStyle,
        priority: i32,
        stop_if_true: bool,
    },
    AboveAverage {
        below: bool,
        equal_average: bool,
        style: DifferentialStyle,
        priority: i32,
        stop_if_true: bool,
    },
    /// `duplicateValues` / `uniqueValues`.
    UniqueDup {
        duplicate: bool,
        style: DifferentialStyle,
        priority: i32,
        stop_if_true: bool,
    },
    /// Unsupported / not yet painted rule types kept for future ports.
    Other {
        kind: String,
        priority: i32,
        stop_if_true: bool,
        style: DifferentialStyle,
    },
}

/// One `conditionalFormatting` block.
#[derive(Debug, Clone, PartialEq)]
pub struct ConditionalFormat {
    /// Names this block for the rule manager and its edits: the block's position among the part's
    /// `conditionalFormatting` elements as read, or a number from [`crate::cf::author::AUTHORED_UID_BASE`] up for a
    /// block authored this session. It follows the block through trims and shifts, so an edit finds
    /// the same block in the model and in the carried markup.
    pub uid: u32,
    pub ranges: Vec<CellRange>,
    pub rules: Vec<ConditionalRule>,
}

/// Cell marker inside a spreadsheet drawing anchor (EMUs for offsets).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawingMarker {
    pub row: u32,
    pub col: u32,
    pub row_offset: i64,
    pub col_offset: i64,
}

/// How a drawing follows the cells under it (`xdr:twoCellAnchor/@editAs`; `oneCellAnchor` and
/// `absoluteAnchor` elements imply `OneCell` and `Absolute`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditAs {
    /// Move and size with cells (the default).
    #[default]
    TwoCell,
    /// Move but do not size with cells.
    OneCell,
    /// Neither move nor size.
    Absolute,
    /// An `editAs` value that is present but not one of the three above: a shift that would move this anchor is refused.
    Unrecognised,
}

impl EditAs {
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "twoCell" => Self::TwoCell,
            "oneCell" => Self::OneCell,
            "absolute" => Self::Absolute,
            _ => return None,
        })
    }

    /// The attribute's value, or `None` for the default.
    pub fn attr(self) -> Option<&'static str> {
        match self {
            Self::OneCell => Some("oneCell"),
            Self::Absolute => Some("absolute"),
            Self::TwoCell | Self::Unrecognised => None,
        }
    }
}

/// Two-cell / one-cell / absolute drawing anchor (plane geometry via `anchor_to_pixel_box`).
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingAnchor {
    pub from: DrawingMarker,
    pub to: Option<DrawingMarker>,
    /// Extent in EMUs (`cx`, `cy`) for one-cell / absolute anchors.
    pub ext: Option<(i64, i64)>,
    pub edit_as: EditAs,
}

/// Sheet drawing for the live grid (`#150` soft pixel / drawings layer).
#[derive(Debug, Clone, PartialEq)]
pub enum DrawingObject {
    Unsupported {
        anchor: DrawingAnchor,
        description: String,
    },
    Chart {
        anchor: DrawingAnchor,
        part_name: String,
        name: Option<String>,
        chart_xml: String,
        /// Axis label size (pt) from the chart `style1.xml` part when present.
        axis_font_size_pt: Option<f64>,
        legend_font_size_pt: Option<f64>,
        title_font_size_pt: Option<f64>,
    },
    Image {
        anchor: DrawingAnchor,
        part_name: String,
        content_type: String,
        name: Option<String>,
        description: Option<String>,
        /// `data:` URL for the picture part (embedded at load so the painter can emit `<img>`).
        data_url: Option<String>,
    },
    /// The filter buttons of a table or a PivotTable.
    Slicer(Box<crate::slicer::Slicer>),
}

impl DrawingObject {
    pub fn anchor(&self) -> &DrawingAnchor {
        match self {
            DrawingObject::Unsupported { anchor, .. }
            | DrawingObject::Chart { anchor, .. }
            | DrawingObject::Image { anchor, .. } => anchor,
            DrawingObject::Slicer(s) => &s.anchor,
        }
    }

    /// The box of a picture or a shape, which this editor shows but has no commands for.
    pub fn picture_box_mut(&mut self) -> Option<&mut DrawingAnchor> {
        match self {
            DrawingObject::Unsupported { anchor, .. } | DrawingObject::Image { anchor, .. } => {
                Some(anchor)
            }
            DrawingObject::Chart { .. } | DrawingObject::Slicer(_) => None,
        }
    }
}

/// One `<dataValidation>` rule (view-IR only; not in Stage-16 worksheet JSON). The part itself is
/// carried verbatim on save, so these fields only drive the viewer/editor (#777).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DataValidation {
    pub ranges: Vec<CellRange>,
    pub validation_type: String,
    pub show_drop_down: Option<bool>,
    /// `between` (the OOXML default) when absent.
    pub operator: Option<String>,
    pub allow_blank: bool,
    pub show_input_message: bool,
    pub show_error_message: bool,
    /// `stop` (the OOXML default) when absent, else `warning` / `information`.
    pub error_style: Option<String>,
    pub error_title: Option<String>,
    pub error: Option<String>,
    pub prompt_title: Option<String>,
    pub prompt: Option<String>,
    pub formula1: Option<String>,
    pub formula2: Option<String>,
    /// Read from `extLst` (x14). Upstream's view model ignores these, so the view IR must too;
    /// only the validation ops use them.
    pub from_ext: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HyperlinkInfo {
    pub range: CellRange,
    pub tooltip: Option<String>,
    pub target: Option<String>,
    pub location: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sparkline {
    pub formula: Option<String>,
    pub host: CellRange,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SparklineGroup {
    pub type_: String,
    pub line_weight: f64,
    pub date_axis: bool,
    pub date_formula: Option<String>,
    pub markers: bool,
    pub high: bool,
    pub low: bool,
    pub first: bool,
    pub last: bool,
    pub negative: bool,
    pub display_empty_cells_as: String,
    pub display_x_axis: bool,
    pub display_hidden: bool,
    pub right_to_left: bool,
    pub min_axis_type: String,
    pub max_axis_type: String,
    pub manual_min: Option<f64>,
    pub manual_max: Option<f64>,
    pub color_series: Option<Color>,
    pub color_negative: Option<Color>,
    pub color_axis: Option<Color>,
    pub color_markers: Option<Color>,
    pub color_first: Option<Color>,
    pub color_last: Option<Color>,
    pub color_high: Option<Color>,
    pub color_low: Option<Color>,
    pub sparklines: Vec<Sparkline>,
}

/// Discrete value filter list inside `<filterColumn><filters .../></filterColumn>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoFilterValues {
    pub blank: bool,
    pub values: Vec<String>,
}

/// One `<customFilter operator val/>` (number and text filters: equals, greater than, begins with
/// via a `*` wildcard, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomFilter {
    /// `equal` (the default when absent), `notEqual`, `greaterThan`, `greaterThanOrEqual`,
    /// `lessThan` or `lessThanOrEqual`.
    pub operator: String,
    pub val: String,
}

/// `<customFilters and="1">` with one or two conditions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomFilters {
    pub and: bool,
    pub items: Vec<CustomFilter>,
}

/// One column entry inside `<autoFilter>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterColumn {
    /// 0-based column offset relative to `autoFilter.range.start.col`.
    pub col_id: u32,
    pub hidden_button: Option<bool>,
    pub show_button: Option<bool>,
    pub filters: Option<AutoFilterValues>,
    pub custom: Option<CustomFilters>,
    /// Criteria this model does not evaluate (top 10, dynamic, colour, date groups), kept verbatim
    /// so a save writes them back unchanged.
    pub raw_xml: Option<String>,
}

/// One `<sortCondition ref descending/>`: the key column over the sorted rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortCondition {
    pub range: CellRange,
    pub descending: bool,
}

/// `<sortState>` inside an `<autoFilter>`: the last sort, so Reapply can repeat it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortState {
    /// The sorted rows, without the header row.
    pub range: CellRange,
    pub conditions: Vec<SortCondition>,
    /// A sort by colour, icon, custom list or other criteria this model does not evaluate: the
    /// whole element, kept verbatim (`conditions` is then empty).
    pub raw_xml: Option<String>,
}

/// Worksheet `<autoFilter ref="...">` range and column criteria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoFilter {
    pub range: CellRange,
    pub filter_columns: Vec<FilterColumn>,
    pub sort_state: Option<SortState>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActiveWorksheet {
    pub name: String,
    pub sheet_id: u32,
    pub state: SheetState,
    pub part_name: Option<String>,
    pub default_row_height: f64,
    pub default_col_width: Option<f64>,
    pub format: Option<SheetFormat>,
    pub view: SheetView,
    pub columns: Vec<ColumnInfo>,
    pub merges: Vec<CellRange>,
    pub row_info: std::collections::BTreeMap<u32, RowInfo>,
    /// Living columnar store after full worksheet parse; cleared once [`ActiveWorksheet::ensure_dump_cells`]
    /// materializes [`Self::cells`].
    pub cell_store: Option<crate::cells::CellStore>,
    pub cells: Vec<DumpCell>,
    /// `(row,col) → index` into [`Self::cells`]. Cache only (`PartialEq` ignores it).
    pub cell_pos: crate::sheet_access::CellIndex,
    pub data_validations: Vec<DataValidation>,
    /// The sheet's notes (legacy comments), in file order.
    pub notes: Vec<crate::notes::Note>,
    pub hyperlinks: Vec<HyperlinkInfo>,
    /// Preserved `extLst` XML fragments (sparklines and other extensions).
    pub ext_lst: Vec<String>,
    pub sparkline_groups: Vec<SparklineGroup>,
    /// Pictures / charts / unsupported shapes from the worksheet drawing part.
    pub drawings: Vec<DrawingObject>,
    /// Conditional formatting blocks (`conditionalFormatting`).
    pub conditional_formats: Vec<ConditionalFormat>,
    /// Active AutoFilter range and column filter state (`<autoFilter>`). Omitted from [`Self::to_json`].
    pub auto_filter: Option<AutoFilter>,
    /// PivotTable layouts, read-only: the cells are shown as pivots and edits to them are refused;
    /// the pivot parts are never rewritten. Omitted from [`Self::to_json`].
    pub pivot_tables: Vec<crate::pivot::PivotTable>,
    /// Tables (`xl/tables/*`): painted with their built-in style, and created or converted to a
    /// range by the edit commands. Omitted from [`Self::to_json`].
    pub tables: Vec<crate::table::Table>,
    /// What-If Analysis data tables (`<f t="dataTable">`, #1451): calculated by the engine and written
    /// back on the top-left result cell. Omitted from [`Self::to_json`].
    pub data_tables: Vec<crate::data_table::DataTable>,
    /// Full grid extent for metrics. `None` on the full-fidelity load path (extent comes from
    /// stored cells). The lazy first view sets this from `<dimension>` or the streamed row
    /// prefix plus a stub so the grid does not collapse to the loaded window. Omitted from
    /// [`Self::to_json`] so dump parity stays on the full path.
    pub dimension: Option<CellRange>,
    /// `<ignoredErrors>`: the error checks left off for cells (Ignore Error). Omitted from [`Self::to_json`].
    pub ignored_errors: Vec<crate::error_check::IgnoredError>,
    /// The print setup elements (orientation, paper, margins, scale, fit to page, gridlines and headings printed).
    /// Omitted from [`Self::to_json`] so dump parity stays on the full path.
    pub page_layout: crate::page_layout::PageLayout,
    /// Rows AutoFit to wrapped text in this session. View state: never saved, never an edit.
    pub fitted: FittedRows,
}

/// Rows whose automatic height this session set by counting wrapped lines. A web font that loads later wraps the text
/// onto other lines: such a row is then shown at the height the font on screen needs, while the stored height, the
/// file and the undo list stay as they are (Excel does the same when it substitutes a font) (#1316).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FittedRows(pub(crate) std::collections::BTreeMap<u32, FittedRow>);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FittedRow {
    /// The stored height the row was fitted to (`None`: the sheet's default). A row that has another one now was
    /// sized since, and this record says nothing about it.
    pub stored: Option<f64>,
    /// The height to show, when it is not the stored one.
    pub shown: Option<f64>,
}

impl FittedRows {
    pub(crate) fn to_json(&self) -> Value {
        self.0
            .iter()
            .map(|(row, f)| json!([row, f.stored, f.shown]))
            .collect()
    }

    /// `None` reads as no rows: a snapshot need not carry view state.
    pub(crate) fn from_json(v: Option<&Value>) -> Self {
        let read = |e: &Value| {
            let row = u32::try_from(e.get(0)?.as_u64()?).ok()?;
            let (stored, shown) = (e.get(1)?.as_f64(), e.get(2)?.as_f64());
            Some((row, FittedRow { stored, shown }))
        };
        Self(
            v.and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(read)
                .collect(),
        )
    }
}

impl ActiveWorksheet {
    /// The height `row` is shown at in points, when that is not the stored one.
    pub(crate) fn shown_height(&self, row: u32) -> Option<f64> {
        let fit = self.fitted.0.get(&row)?;
        let info = self.row_info.get(&row);
        let own = info.is_some_and(|i| i.custom_height == Some(true) || i.hidden == Some(true));
        (!own && info.and_then(|i| i.height) == fit.stored)
            .then_some(fit.shown)
            .flatten()
    }

    /// A chart sheet (`xl/chartsheets/sheetN.xml`): one chart in `drawings`, no cell grid. Cell
    /// edits are refused on it and it paints as the chart alone.
    pub fn is_chart_sheet(&self) -> bool {
        self.part_name
            .as_deref()
            .is_some_and(|p| p.starts_with("xl/chartsheets/"))
    }

    /// JSON dump when shared strings are unavailable (materialized [`Self::cells`] only).
    pub fn to_json(&self) -> Value {
        self.to_json_with_sst(&[])
    }
}

/// Stage-3 workbook slice (pre-worksheet parse).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkbookSlice {
    pub format: String,
    pub date1904: bool,
    pub active_sheet: u32,
    pub sheets: Vec<SheetStub>,
    pub defined_names: Vec<DefinedName>,
    pub theme: ThemePalette,
    pub styles: Vec<CellStyle>,
    pub named_styles: Vec<NamedStyle>,
    pub xf_map: Vec<u32>,
    pub palette: Option<Vec<String>>,
    pub dxfs: Vec<DifferentialStyle>,
    pub shared_strings: Vec<SharedString>,
    pub warnings: Vec<String>,
    pub full_calc_on_load: Option<bool>,
    pub structure_locked: Option<bool>,
    pub calc_mode: Option<String>,
    pub iterate: Option<(f64, f64)>,
    pub workbook_password_hash: Option<String>,
    pub workbook_modern_hash: Option<ModernPasswordHash>,
    pub active_worksheet: Option<ActiveWorksheet>,
    /// Paint-time switch, set by the host from its edit state and never read from or written to a file:
    /// charts are drawn from the cells their series name rather than from their cached values (the
    /// workbook has been edited since it was opened, so a cache may be out of date).
    pub charts_follow_cells: bool,
}

impl WorkbookSlice {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("format".into(), Value::String(self.format.clone()));
        m.insert("date1904".into(), Value::Bool(self.date1904));
        m.insert("activeSheet".into(), json!(self.active_sheet));
        m.insert(
            "sheets".into(),
            Value::Array(self.sheets.iter().map(SheetStub::to_json).collect()),
        );
        m.insert(
            "definedNames".into(),
            Value::Array(
                self.defined_names
                    .iter()
                    .map(DefinedName::to_json)
                    .collect(),
            ),
        );
        m.insert("theme".into(), self.theme.to_json());
        m.insert(
            "styles".into(),
            Value::Array(self.styles.iter().map(CellStyle::to_json).collect()),
        );
        m.insert(
            "namedStyles".into(),
            Value::Array(self.named_styles.iter().map(NamedStyle::to_json).collect()),
        );
        m.insert(
            "xfMap".into(),
            Value::Array(self.xf_map.iter().map(|n| json!(n)).collect()),
        );
        if let Some(p) = &self.palette {
            m.insert(
                "palette".into(),
                Value::Array(p.iter().map(|s| Value::String(s.clone())).collect()),
            );
        }
        m.insert(
            "dxfs".into(),
            Value::Array(self.dxfs.iter().map(DifferentialStyle::to_json).collect()),
        );
        m.insert(
            "sharedStrings".into(),
            Value::Array(
                self.shared_strings
                    .iter()
                    .map(SharedString::to_json)
                    .collect(),
            ),
        );
        m.insert(
            "warnings".into(),
            Value::Array(
                self.warnings
                    .iter()
                    .map(|w| Value::String(w.clone()))
                    .collect(),
            ),
        );
        if self.full_calc_on_load == Some(true) {
            m.insert("fullCalcOnLoad".into(), Value::Bool(true));
        }
        if self.structure_locked == Some(true) {
            m.insert("structureLocked".into(), Value::Bool(true));
        }
        if let Some(mode) = &self.calc_mode {
            m.insert("calcMode".into(), Value::String(mode.clone()));
        }
        if let Some((count, delta)) = self.iterate {
            let mut it = Map::new();
            it.insert("count".into(), js_num(count));
            it.insert("delta".into(), js_num(delta));
            m.insert("iterate".into(), Value::Object(it));
        }
        if let Some(h) = &self.workbook_password_hash {
            m.insert("workbookPasswordHash".into(), Value::String(h.clone()));
        }
        if let Some(h) = &self.workbook_modern_hash {
            m.insert("workbookModernHash".into(), h.to_json());
        }
        if let Some(ws) = &self.active_worksheet {
            m.insert(
                "activeWorksheet".into(),
                ws.to_json_with_sst(&self.shared_strings),
            );
        }
        Value::Object(m)
    }
}
