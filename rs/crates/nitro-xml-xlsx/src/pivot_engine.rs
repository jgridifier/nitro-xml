// SPDX-License-Identifier: MIT
//! Works a PivotTable out (#624): from the source's rows and the fields a person chose, the lines of both axes and the
//! number in every cell. Pure: no sheet, no XML. [`crate::pivot_xml`] writes the parts, `edit::pivots` puts the cells on
//! the sheet.
//!
//! The source is kept the way Excel's pivot cache keeps it ([`PivotCache`]): each column's distinct values once, and an
//! index per row. Every row is added to its leaf cell once; subtotals and grand totals are the leaves joined together, so
//! the time goes with the rows of the source and not with the levels of the report.

use nitro_xml_opc::small_sort::SmallSort;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::fast_hash::FastMap;
use crate::pivot::{ItemKind, PivotLayout};
use crate::pivot_calc::{CalcField, Calculator};

/// One distinct value of a source column.
#[derive(Debug, Clone, PartialEq)]
pub enum PivotValue {
    Number(f64),
    /// A number whose cell has a date format.
    Date(f64),
    Text(Arc<str>),
    Bool(bool),
    Error(Arc<str>),
    Blank,
}

/// What makes two values the same item: Excel does not tell `East` from `EAST`.
#[derive(Hash, PartialEq, Eq)]
enum Key {
    Number(u64),
    Text(String),
    Bool(bool),
    Error(String),
    Blank,
}

impl PivotValue {
    fn key(&self) -> Key {
        match self {
            // `-0` is `0`.
            Self::Number(n) | Self::Date(n) => Key::Number((n + 0.0).to_bits()),
            Self::Text(s) => Key::Text(s.to_lowercase()),
            Self::Bool(b) => Key::Bool(*b),
            Self::Error(e) => Key::Error(e.to_string()),
            Self::Blank => Key::Blank,
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            Self::Number(n) | Self::Date(n) => Some(*n),
            _ => None,
        }
    }

    /// Names the value in a command or an answer: `s:East`, `n:12`, `d:45000`, `b:1`, `e:#N/A`, and `m:` for blank.
    pub fn code(&self) -> String {
        match self {
            Self::Number(n) => format!("n:{n}"),
            Self::Date(n) => format!("d:{n}"),
            Self::Text(s) => format!("s:{s}"),
            Self::Bool(b) => format!("b:{}", u8::from(*b)),
            Self::Error(e) => format!("e:{e}"),
            Self::Blank => "m:".to_owned(),
        }
    }

    pub fn same(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

/// Excel's own lists: a pivot shows months and days in calendar order.
const LISTS: [&[&str]; 4] = [
    &[
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ],
    &[
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ],
    &["sun", "mon", "tue", "wed", "thu", "fri", "sat"],
    &[
        "sunday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ],
];

/// The order of two items: numbers and dates, text, booleans, errors, blank last.
fn compare(a: &PivotValue, b: &PivotValue) -> Ordering {
    let rank = |v: &PivotValue| match v {
        PivotValue::Number(_) | PivotValue::Date(_) => 0,
        PivotValue::Text(_) => 1,
        PivotValue::Bool(_) => 2,
        PivotValue::Error(_) => 3,
        PivotValue::Blank => 4,
    };
    match (a, b) {
        (PivotValue::Text(x), PivotValue::Text(y)) => {
            let (x, y) = (x.to_lowercase(), y.to_lowercase());
            for list in LISTS {
                let at = |s: &str| list.iter().position(|m| *m == s);
                if let (Some(i), Some(j)) = (at(&x), at(&y)) {
                    return i.cmp(&j);
                }
            }
            x.cmp(&y)
        }
        (PivotValue::Bool(x), PivotValue::Bool(y)) => x.cmp(y),
        (PivotValue::Error(x), PivotValue::Error(y)) => x.cmp(y),
        _ => match (a.number(), b.number()) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            _ => rank(a).cmp(&rank(b)),
        },
    }
}

/// One column of the source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CacheField {
    pub name: String,
    /// The number format of the column's first number, for labels and values.
    pub num_fmt: String,
    /// The distinct values, in the order they first appear.
    pub items: Vec<PivotValue>,
    /// The item of each row.
    pub at: Vec<u32>,
    /// The items are listed in their order already (groups of dates).
    pub in_order: bool,
}

/// The rows a PivotTable was last worked out from.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PivotCache {
    /// The source's columns, then the fields that groups of dates add, then the calculated ones (which have no items).
    pub fields: Vec<CacheField>,
    pub rows: usize,
    pub calcs: Vec<CalcField>,
    pub groups: Vec<crate::pivot_dates::GroupedField>,
    /// The dates or numbers themselves, for each column in `fields` that shows groups of them.
    pub raw: BTreeMap<usize, CacheField>,
}

/// Builds one [`CacheField`], a row at a time.
pub struct FieldBuilder {
    field: CacheField,
    seen: HashMap<Key, u32>,
}

impl FieldBuilder {
    pub fn new(name: String, rows: usize) -> Self {
        Self {
            field: CacheField {
                name,
                num_fmt: "General".to_owned(),
                items: Vec::new(),
                at: Vec::with_capacity(rows),
                in_order: false,
            },
            seen: HashMap::new(),
        }
    }

    pub fn push(&mut self, value: PivotValue) {
        let next = self.field.items.len() as u32;
        let at = *self.seen.entry(value.key()).or_insert(next);
        if at == next {
            self.field.items.push(value);
        }
        self.field.at.push(at);
    }

    /// The first number's format is the field's.
    pub fn format(&mut self, num_fmt: &str) {
        if self.field.num_fmt == "General" {
            num_fmt.clone_into(&mut self.field.num_fmt);
        }
    }

    pub fn finish(mut self) -> CacheField {
        // A column is a date column when every number in it is one and nothing else is there but blanks.
        let dates = self
            .field
            .items
            .iter()
            .all(|v| matches!(v, PivotValue::Date(_) | PivotValue::Blank));
        if !dates {
            for v in &mut self.field.items {
                if let PivotValue::Date(n) = v {
                    *v = PivotValue::Number(*n);
                }
            }
        }
        self.field
    }
}

impl CacheField {
    /// Every value that is there is a number: the field sums. Text or gaps count instead, as in Excel.
    pub fn is_numeric(&self) -> bool {
        !self.items.is_empty()
            && self
                .items
                .iter()
                .all(|v| matches!(v, PivotValue::Number(_)))
    }

    pub fn find(&self, value: &PivotValue) -> Option<u32> {
        self.items
            .iter()
            .position(|v| v.same(value))
            .map(|i| i as u32)
    }
}

/// How the numbers of a cell are put together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agg {
    Sum,
    Count,
    Average,
    Max,
    Min,
    Product,
    CountNums,
    StdDev,
    StdDevP,
    Var,
    VarP,
}

impl Agg {
    /// The name in the file (`dataField/@subtotal`) and in a command, and Excel's words for it.
    pub const ALL: [(Self, &'static str, &'static str); 11] = [
        (Self::Sum, "sum", "Sum"),
        (Self::Count, "count", "Count"),
        (Self::Average, "average", "Average"),
        (Self::Max, "max", "Max"),
        (Self::Min, "min", "Min"),
        (Self::Product, "product", "Product"),
        (Self::CountNums, "countNums", "Count"),
        (Self::StdDev, "stdDev", "StdDev"),
        (Self::StdDevP, "stdDevp", "StdDevp"),
        (Self::Var, "var", "Var"),
        (Self::VarP, "varp", "Varp"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|a| a.0 == self)
            .map_or("sum", |a| a.1)
    }

    pub fn word(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|a| a.0 == self)
            .map_or("Sum", |a| a.2)
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|a| a.1 == name).map(|a| a.0)
    }
}

/// Show Values As: a number as it is, as its share of a total, or beside the other items of a base field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShowAs {
    #[default]
    Normal,
    OfTotal,
    OfRow,
    OfColumn,
    /// Added up along the items of the base field.
    RunningTotal,
    /// Less the base item's number.
    Difference,
    /// As a share of the base item's number.
    OfItem,
    /// The difference as a share of the base item's number.
    DifferenceShare,
}

impl ShowAs {
    /// The name in the file (`dataField/@showDataAs`), which is also the name in a command.
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Normal, "normal"),
        (Self::OfTotal, "percentOfTotal"),
        (Self::OfRow, "percentOfRow"),
        (Self::OfColumn, "percentOfCol"),
        (Self::RunningTotal, "runTotal"),
        (Self::Difference, "difference"),
        (Self::OfItem, "percent"),
        (Self::DifferenceShare, "percentDiff"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|a| a.0 == self)
            .map_or("normal", |a| a.1)
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|a| a.1 == name).map(|a| a.0)
    }

    /// Whether the number shown is a percentage.
    pub fn is_share(self) -> bool {
        !matches!(self, Self::Normal | Self::RunningTotal | Self::Difference)
    }

    /// Whether it is worked out along a base field.
    pub fn has_base(self) -> bool {
        matches!(
            self,
            Self::RunningTotal | Self::Difference | Self::OfItem | Self::DifferenceShare
        )
    }

    /// Whether it is compared with one item of the base field.
    pub fn has_item(self) -> bool {
        self.has_base() && self != Self::RunningTotal
    }
}

/// The item a number is compared with.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum BaseItem {
    #[default]
    Previous,
    Next,
    Item(PivotValue),
}

/// The base field of [`ShowAs`], and its base item.
#[derive(Debug, Clone, PartialEq)]
pub struct ShowBase {
    pub field: usize,
    pub item: BaseItem,
}

/// A field in the Values area.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueField {
    pub field: usize,
    pub agg: Agg,
    pub show: ShowAs,
    /// For the ways to show it that have one ([`ShowAs::has_base`]).
    pub base: Option<ShowBase>,
    /// The caption (`Sum of Sales`).
    pub name: String,
    pub num_fmt: String,
}

/// The order of a field's items.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ItemOrder {
    #[default]
    Ascending,
    Descending,
    /// As listed (an order a file holds); items not listed follow, ascending.
    Listed(Vec<PivotValue>),
}

/// The report a person asked for. Fields are indexes into the cache's.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotReport {
    pub rows: Vec<usize>,
    pub cols: Vec<usize>,
    pub filters: Vec<usize>,
    pub values: Vec<ValueField>,
    /// Fields a slicer filters by: their items are listed, and filter the rows, on an axis or not.
    pub sliced: BTreeSet<usize>,
    /// Items filtered out, by field.
    pub hidden: BTreeMap<usize, Vec<PivotValue>>,
    /// Row items whose children are folded away, by field.
    pub collapsed: BTreeMap<usize, Vec<PivotValue>>,
    pub order: BTreeMap<usize, ItemOrder>,
    pub layout: PivotLayout,
    pub subtotals: bool,
    /// The Grand Total column (a total for each row).
    pub grand_col: bool,
    /// The Grand Total row (a total for each column).
    pub grand_row: bool,
}

impl Default for PivotReport {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            cols: Vec::new(),
            filters: Vec::new(),
            values: Vec::new(),
            sliced: BTreeSet::new(),
            hidden: BTreeMap::new(),
            collapsed: BTreeMap::new(),
            order: BTreeMap::new(),
            layout: PivotLayout::Compact,
            subtotals: true,
            grand_col: true,
            grand_row: true,
        }
    }
}

impl PivotReport {
    /// A field on one of the three axes: its items are listed in the file.
    pub fn on_axis(&self, field: usize) -> bool {
        self.rows.contains(&field) || self.cols.contains(&field) || self.filters.contains(&field)
    }

    /// Whether the report keeps the field's items: it is on an axis, or a slicer filters by it.
    pub fn lists(&self, field: usize) -> bool {
        self.on_axis(field) || self.sliced.contains(&field)
    }

    /// The same report where the fields have the places `at` gives them. A field with none leaves it, and a number shown
    /// along one that left is shown as it is.
    pub fn moved(&self, at: &dyn Fn(usize) -> Option<usize>) -> Self {
        let list = |fields: &[usize]| fields.iter().filter_map(|f| at(*f)).collect::<Vec<_>>();
        let items = |all: &BTreeMap<usize, Vec<PivotValue>>| {
            all.iter()
                .filter_map(|(f, v)| Some((at(*f)?, v.clone())))
                .collect()
        };
        let value = |v: &ValueField| {
            let mut v = ValueField {
                field: at(v.field)?,
                ..v.clone()
            };
            if let Some(base) = &mut v.base {
                match at(base.field) {
                    Some(f) => base.field = f,
                    None => {
                        v.base = None;
                        v.show = ShowAs::Normal;
                    }
                }
            }
            Some(v)
        };
        Self {
            rows: list(&self.rows),
            cols: list(&self.cols),
            filters: list(&self.filters),
            values: self.values.iter().filter_map(value).collect(),
            hidden: items(&self.hidden),
            sliced: self.sliced.iter().filter_map(|f| at(*f)).collect(),
            collapsed: items(&self.collapsed),
            order: (self.order.iter())
                .filter_map(|(f, v)| Some((at(*f)?, v.clone())))
                .collect(),
            ..self.clone()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
            && self.cols.is_empty()
            && self.values.is_empty()
            && self.filters.is_empty()
    }
}

/// One line of an axis: a row under the header band, or a column right of the labels.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisLine {
    pub kind: ItemKind,
    /// Levels that repeat from the line before.
    pub depth: usize,
    /// The items from `depth` on, as positions in their field's list; the value field last where the axis holds them.
    pub items: Vec<usize>,
    /// Which value field.
    pub value: usize,
    node: usize,
}

/// One cell of the report.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Empty,
    /// An item of a field, as a label.
    Item(usize, PivotValue),
    /// An item's words with more after them (`East Total`).
    ItemThen(usize, PivotValue, String),
    Text(String),
    /// The number of the value field at this index.
    Number(f64, usize),
    Error(&'static str),
}

/// A worked-out report.
#[derive(Debug, Clone, PartialEq)]
pub struct PivotGrid {
    /// The body, header band included.
    pub cells: Vec<Vec<Out>>,
    pub first_data_row: usize,
    pub first_data_col: usize,
    pub row_lines: Vec<AxisLine>,
    pub col_lines: Vec<AxisLine>,
    /// The display order of each axis field's items (indexes into the cache field's `items`).
    pub items: BTreeMap<usize, Vec<u32>>,
}

/// Rows and columns of a PivotTable with nothing in it yet, as Excel draws it.
pub const EMPTY_SIZE: (usize, usize) = (18, 3);
/// More lines than this on one axis is a field with a different value on nearly every row.
pub const MAX_ROW_LINES: usize = 200_000;
pub const MAX_COL_LINES: usize = 4_000;

/// What a cell adds up: enough to finish any [`Agg`], and to be joined with another.
#[derive(Debug, Clone, Copy)]
struct Acc {
    filled: u64,
    n: u64,
    sum: f64,
    max: f64,
    min: f64,
    product: f64,
    mean: f64,
    m2: f64,
    error: Option<&'static str>,
}

const EMPTY: Acc = Acc {
    filled: 0,
    n: 0,
    sum: 0.0,
    max: f64::NEG_INFINITY,
    min: f64::INFINITY,
    product: 1.0,
    mean: 0.0,
    m2: 0.0,
    error: None,
};

const ERRORS: [&str; 8] = [
    "#DIV/0!", "#N/A", "#NAME?", "#NULL!", "#NUM!", "#REF!", "#VALUE!", "#SPILL!",
];

/// What one item adds to a cell.
#[derive(Clone, Copy)]
enum Piece {
    Nothing,
    Filled,
    Number(f64),
    Error(&'static str),
}

impl Acc {
    fn add(&mut self, piece: Piece) {
        match piece {
            Piece::Nothing => {}
            Piece::Filled => self.filled += 1,
            Piece::Error(e) => {
                self.filled += 1;
                self.error = self.error.or(Some(e));
            }
            Piece::Number(x) => {
                self.filled += 1;
                self.n += 1;
                self.sum += x;
                self.max = self.max.max(x);
                self.min = self.min.min(x);
                self.product *= x;
                let d = x - self.mean;
                self.mean += d / self.n as f64;
                self.m2 += d * (x - self.mean);
            }
        }
    }

    fn join(&mut self, o: &Self) {
        self.filled += o.filled;
        self.error = self.error.or(o.error);
        if o.n == 0 {
            return;
        }
        let (a, b) = (self.n as f64, o.n as f64);
        let d = o.mean - self.mean;
        self.m2 += o.m2 + d * d * a * b / (a + b);
        self.mean += d * b / (a + b);
        self.n += o.n;
        self.sum += o.sum;
        self.max = self.max.max(o.max);
        self.min = self.min.min(o.min);
        self.product *= o.product;
    }

    fn finish(&self, agg: Agg, value: usize) -> Out {
        let n = self.n as f64;
        let number = |x: f64| {
            if x.is_finite() {
                Out::Number(x, value)
            } else {
                Out::Error("#NUM!")
            }
        };
        match agg {
            _ if self.filled == 0 => Out::Empty,
            Agg::Count => number(self.filled as f64),
            Agg::CountNums => number(n),
            _ if self.error.is_some() => Out::Error(self.error.unwrap_or("#VALUE!")),
            Agg::Sum => number(self.sum),
            Agg::Product | Agg::Max | Agg::Min if self.n == 0 => number(0.0),
            Agg::Product => number(self.product),
            Agg::Max => number(self.max),
            Agg::Min => number(self.min),
            Agg::Average if self.n > 0 => number(self.sum / n),
            Agg::VarP if self.n > 0 => number(self.m2 / n),
            Agg::StdDevP if self.n > 0 => number((self.m2 / n).sqrt()),
            Agg::Var if self.n > 1 => number(self.m2 / (n - 1.0)),
            Agg::StdDev if self.n > 1 => number((self.m2 / (n - 1.0)).sqrt()),
            _ => Out::Error("#DIV/0!"),
        }
    }
}

/// The items of one axis that have rows, as a tree; node 0 is the total.
struct Tree {
    /// Position of the node's item in its field's list, its parent and its children.
    nodes: Vec<(usize, usize, Vec<usize>)>,
    find: FastMap<(usize, usize), usize>,
}

impl Tree {
    fn new() -> Self {
        Self {
            nodes: vec![(0, 0, Vec::new())],
            find: FastMap::default(),
        }
    }

    fn child(&mut self, parent: usize, position: usize) -> usize {
        let next = self.nodes.len();
        let at = *self.find.entry((parent, position)).or_insert(next);
        if at == next {
            self.nodes.push((position, parent, Vec::new()));
            self.nodes[parent].2.push(at);
        }
        at
    }

    fn sort(&mut self) {
        for i in 0..self.nodes.len() {
            let mut kids = std::mem::take(&mut self.nodes[i].2);
            kids.small_sort_by_key(|k| self.nodes[*k].0);
            self.nodes[i].2 = kids;
        }
    }

    /// The node and everything it is part of, up to the total.
    fn upward(&self, mut node: usize) -> Vec<usize> {
        let mut out = vec![node];
        while node != 0 {
            node = self.nodes[node].1;
            out.push(node);
        }
        out
    }
}

/// How an axis lists its lines.
struct Shape<'a> {
    levels: usize,
    /// An item with children takes a line of its own, above them (rows in compact and outline form).
    own_line: bool,
    subtotals: bool,
    grand: bool,
    /// Value fields side by side at each line (0: they are not on this axis).
    values: usize,
    folded: &'a dyn Fn(usize, usize) -> bool,
}

fn lines_of(tree: &Tree, shape: &Shape) -> Vec<AxisLine> {
    let mut out = Vec::new();
    let mut push = |kind: ItemKind, depth: usize, items: Vec<usize>, node: usize| {
        if shape.values == 0 {
            out.push(AxisLine {
                kind,
                depth,
                items,
                value: 0,
                node,
            });
            return;
        }
        for value in 0..shape.values {
            // The second value repeats every level of the line, in a data line; a total names its item again.
            let (depth, mut items) = match (value, kind) {
                (0, _) => (depth, items.clone()),
                (_, ItemKind::Data) => (depth + items.len(), Vec::new()),
                _ => (depth, items.clone()),
            };
            if kind == ItemKind::Data {
                items.push(value);
            }
            out.push(AxisLine {
                kind,
                depth,
                items,
                value,
                node,
            });
        }
    };
    if shape.levels == 0 {
        push(ItemKind::Data, 0, Vec::new(), 0);
        return out;
    }
    /// `path` holds the items above `node` not named by a line yet, the first of them at level `from`.
    fn walk(
        tree: &Tree,
        shape: &Shape,
        push: &mut dyn FnMut(ItemKind, usize, Vec<usize>, usize),
        node: usize,
        level: usize,
        mut path: Vec<usize>,
        from: usize,
    ) {
        path.push(tree.nodes[node].0);
        let leaf = level + 1 == shape.levels || (shape.folded)(level, tree.nodes[node].0);
        if leaf {
            push(ItemKind::Data, from, path, node);
            return;
        }
        if shape.own_line {
            push(ItemKind::Data, level, vec![tree.nodes[node].0], node);
            for &kid in &tree.nodes[node].2 {
                walk(tree, shape, push, kid, level + 1, Vec::new(), level + 1);
            }
            return;
        }
        for (i, &kid) in tree.nodes[node].2.iter().enumerate() {
            let (path, from) = if i == 0 {
                (path.clone(), from)
            } else {
                (Vec::new(), level + 1)
            };
            walk(tree, shape, push, kid, level + 1, path, from);
        }
        if shape.subtotals {
            push(ItemKind::Subtotal, level, vec![tree.nodes[node].0], node);
        }
    }
    for &kid in &tree.nodes[0].2 {
        walk(tree, shape, &mut push, kid, 0, Vec::new(), 0);
    }
    if shape.grand && !tree.nodes[0].2.is_empty() {
        push(ItemKind::Grand, 0, vec![0], 0);
    }
    out
}

/// The items of `field` in the order the report shows them.
pub(crate) fn ordered(field: &CacheField, order: &ItemOrder) -> Vec<u32> {
    let mut out: Vec<u32> = (0..field.items.len() as u32).collect();
    let by_value = |a: &u32, b: &u32| {
        if field.in_order {
            a.cmp(b)
        } else {
            compare(&field.items[*a as usize], &field.items[*b as usize])
        }
    };
    match order {
        ItemOrder::Ascending => out.small_sort_by(by_value),
        ItemOrder::Descending => out.small_sort_by(|a, b| {
            // Blank stays last either way.
            let blank = |i: &u32| matches!(field.items[*i as usize], PivotValue::Blank);
            blank(a).cmp(&blank(b)).then_with(|| by_value(b, a))
        }),
        ItemOrder::Listed(list) => {
            let place: HashMap<Key, usize> =
                list.iter().enumerate().map(|(i, v)| (v.key(), i)).collect();
            let at = |i: &u32| {
                let found = place.get(&field.items[*i as usize].key());
                found.copied().unwrap_or(usize::MAX)
            };
            out.small_sort_by(|a, b| at(a).cmp(&at(b)).then_with(|| by_value(a, b)));
        }
    }
    out
}

/// The item an axis line stands for at each level, from the outermost in: positions in the fields' lists.
fn path_of(lines: &[AxisLine], at: usize, levels: usize) -> Option<Vec<usize>> {
    let mut path = Vec::new();
    for line in lines.get(..=at)? {
        if line.kind != ItemKind::Data {
            continue;
        }
        path.truncate(line.depth);
        path.extend(line.items.iter().copied());
        path.truncate(levels);
    }
    let line = &lines[at];
    match line.kind {
        ItemKind::Data => {}
        ItemKind::Subtotal => path.truncate(line.depth + 1),
        _ => path.clear(),
    }
    Some(path)
}

/// The rows of the data that the number at (`row`, `col`) of the grid's data area adds up, in their order.
pub fn rows_behind(
    cache: &PivotCache,
    report: &PivotReport,
    grid: &PivotGrid,
    row: usize,
    col: usize,
) -> Option<Vec<usize>> {
    let down = path_of(&grid.row_lines, row, report.rows.len())?;
    let across = path_of(&grid.col_lines, col, report.cols.len())?;
    let wanted: Vec<(&[u32], u32)> = (report.rows.iter().zip(down))
        .chain(report.cols.iter().zip(across))
        .map(|(f, at)| Some((&cache.fields[*f].at[..], *grid.items.get(f)?.get(at)?)))
        .collect::<Option<_>>()?;
    let hidden: Vec<(&[u32], Vec<bool>)> = (report.hidden.iter())
        .filter(|(f, _)| report.lists(**f))
        .map(|(f, hidden)| {
            let field = &cache.fields[*f];
            let mut off = vec![false; field.items.len()];
            for i in hidden.iter().filter_map(|v| field.find(v)) {
                off[i as usize] = true;
            }
            (&field.at[..], off)
        })
        .collect();
    let shown = |r: &usize| {
        wanted.iter().all(|(at, item)| at[*r] == *item)
            && !hidden.iter().any(|(at, off)| off[at[*r] as usize])
    };
    Some((0..cache.rows).filter(shown).collect())
}

/// What the lines of one run have in common: the node above the base field's item, and the items below it.
type RunKey = (usize, Vec<usize>);

/// A value field shown along a base field.
enum Based {
    /// The base field is on neither axis: every number is `#N/A`, as in Excel.
    Nowhere,
    /// By the nodes of the row and the column.
    At(FastMap<(usize, usize), Out>),
}

/// The numbers of the value field `v` shown along its base field: a running total, or the difference from (or the share
/// of) one item. `place` finds an item among those of its field; `number` gives the plain number where two nodes meet.
///
/// A line is compared with the ones that differ from it only in the base field's item, so a month's running total starts
/// again in every year, and a line that says nothing of the base field (a total over it) shows nothing.
fn based_on(
    report: &PivotReport,
    v: usize,
    rows: (&Tree, &[AxisLine]),
    cols: (&Tree, &[AxisLine]),
    place: &dyn Fn(usize, &PivotValue) -> Option<usize>,
    number: &dyn Fn(usize, usize) -> Option<Out>,
) -> Based {
    let value = &report.values[v];
    let Some(base) = &value.base else {
        return Based::Nowhere;
    };
    let level_in = |axis: &[usize]| axis.iter().position(|f| *f == base.field);
    let (level, on_rows) = match (level_in(&report.rows), level_in(&report.cols)) {
        (Some(level), _) => (level, true),
        (_, Some(level)) => (level, false),
        _ => return Based::Nowhere,
    };
    let ((tree, lines), (_, others)) = if on_rows { (rows, cols) } else { (cols, rows) };
    let wanted = match &base.item {
        BaseItem::Item(item) if value.show.has_item() => match place(base.field, item) {
            Some(at) => Some(at),
            None => return Based::Nowhere,
        },
        _ => None,
    };
    let nodes = |lines: &[AxisLine]| lines.iter().map(|l| l.node).collect::<BTreeSet<usize>>();
    let (across, listed) = (nodes(others), nodes(lines));
    // The lines that differ only in the base field's item: by what is above it and what is below.
    let mut runs: BTreeMap<RunKey, Vec<(usize, usize)>> = BTreeMap::new();
    for node in 1..tree.nodes.len() {
        // From the outermost item to the node's own.
        let mut path = tree.upward(node);
        path.pop();
        path.reverse();
        let Some(&at) = path.get(level) else {
            continue;
        };
        let below = path[level + 1..].iter().map(|n| tree.nodes[*n].0).collect();
        let (position, above, _) = tree.nodes[at];
        runs.entry((above, below))
            .or_default()
            .push((position, node));
    }
    let get = |node: usize, other: usize| {
        let (row, col) = if on_rows {
            (node, other)
        } else {
            (other, node)
        };
        number(row, col).unwrap_or(Out::Empty)
    };
    let mut all: FastMap<(usize, usize), Out> = FastMap::default();
    for ((above, _), mut run) in runs {
        run.small_sort_by_key(|r| r.0);
        let kids: Vec<usize> = tree.nodes[above]
            .2
            .iter()
            .map(|k| tree.nodes[*k].0)
            .collect();
        for &other in &across {
            let mut total: Option<Out> = None;
            for &(position, node) in &run {
                let mine = get(node, other);
                let shown = if value.show == ShowAs::RunningTotal {
                    total = match (total.take(), mine) {
                        (Some(Out::Error(e)), _) | (_, Out::Error(e)) => Some(Out::Error(e)),
                        (Some(Out::Number(a, _)), Out::Number(b, _)) => Some(Out::Number(a + b, v)),
                        (None, Out::Number(b, _)) => Some(Out::Number(b, v)),
                        (was, _) => was,
                    };
                    total.clone().unwrap_or(Out::Empty)
                } else {
                    let at = kids.binary_search(&position).unwrap_or(0);
                    let with = match base.item {
                        BaseItem::Previous => at.checked_sub(1).map(|i| kids[i]),
                        BaseItem::Next => kids.get(at + 1).copied(),
                        BaseItem::Item(_) => wanted,
                    };
                    let Some(with) = with else {
                        // The first line has none before it.
                        continue;
                    };
                    let there = run
                        .binary_search_by_key(&with, |r| r.0)
                        .map_or(Out::Empty, |i| get(run[i].1, other));
                    compared(value.show, mine, there, with == position, v)
                };
                if listed.contains(&node) {
                    let key = if on_rows {
                        (node, other)
                    } else {
                        (other, node)
                    };
                    all.insert(key, shown);
                }
            }
        }
    }
    Based::At(all)
}

/// One number beside the base item's.
fn compared(show: ShowAs, mine: Out, there: Out, itself: bool, v: usize) -> Out {
    // The base item itself has no difference to show, only its share: all of it.
    let blank = matches!(mine, Out::Empty) || matches!(there, Out::Empty);
    if blank && show.is_share() && !itself {
        // Excel's word for a share of, or in, a place with no data.
        return Out::Error("#NULL!");
    }
    let (a, b) = match (&mine, &there) {
        (Out::Error(e), _) | (_, Out::Error(e)) => return Out::Error(e),
        (Out::Empty, Out::Empty) => return Out::Empty,
        (Out::Number(a, _), Out::Number(b, _)) => (*a, *b),
        (Out::Number(a, _), _) => (*a, 0.0),
        (_, Out::Number(b, _)) => (0.0, *b),
        _ => return Out::Empty,
    };
    let share = |n: f64| {
        if b == 0.0 {
            Out::Error("#DIV/0!")
        } else {
            Out::Number(n / b, v)
        }
    };
    match show {
        ShowAs::OfItem => share(a),
        // The base item has no difference from itself.
        _ if itself => Out::Empty,
        ShowAs::DifferenceShare => share(a - b),
        _ => Out::Number(a - b, v),
    }
}

/// Work the report out. An error is a message for a person.
pub fn work_out(cache: &PivotCache, report: &PivotReport) -> Result<PivotGrid, String> {
    // Each axis field's items in display order, the position of every item in it, and whether it is filtered out.
    let mut items: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    let mut position: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut out_of: Vec<(usize, Vec<bool>)> = Vec::new();
    let all = report
        .rows
        .iter()
        .chain(&report.cols)
        .chain(&report.filters)
        .chain(report.sliced.iter().filter(|f| !report.on_axis(**f)));
    for &f in all {
        let field = &cache.fields[f];
        let list = ordered(field, report.order.get(&f).unwrap_or(&ItemOrder::Ascending));
        let mut at = vec![0; list.len()];
        for (i, item) in list.iter().enumerate() {
            at[*item as usize] = i;
        }
        items.insert(f, list);
        position.insert(f, at);
        if let Some(hidden) = report.hidden.get(&f).filter(|h| !h.is_empty()) {
            let mut off = vec![false; field.items.len()];
            for v in hidden {
                if let Some(i) = field.find(v) {
                    off[i as usize] = true;
                }
            }
            out_of.push((f, off));
        }
    }
    if report.is_empty()
        || (report.rows.is_empty() && report.cols.is_empty() && report.values.is_empty())
    {
        return Ok(PivotGrid {
            cells: vec![vec![Out::Empty; EMPTY_SIZE.1]; EMPTY_SIZE.0],
            first_data_row: 0,
            first_data_col: 0,
            row_lines: Vec::new(),
            col_lines: Vec::new(),
            items,
        });
    }

    // What is added up in every cell: each value field, then the columns the calculated ones are worked out from.
    let nv = report.values.len();
    let names: Vec<String> = cache.fields.iter().map(|f| f.name.clone()).collect();
    let calculator = Calculator::new(&names, cache.first_calc(), &cache.calcs);
    let mut added: Vec<usize> = report.values.iter().map(|v| v.field).collect();
    for v in report.values.iter().filter(|v| cache.is_calc(v.field)) {
        for column in calculator.columns(v.field) {
            if !added[nv..].contains(&column) {
                added.push(column);
            }
        }
    }
    let width = added.len();
    let pieces: Vec<Vec<Piece>> = added
        .iter()
        .map(|f| {
            cache
                .data(*f)
                .items
                .iter()
                .map(|item| match item {
                    PivotValue::Number(n) | PivotValue::Date(n) => Piece::Number(*n),
                    PivotValue::Text(_) | PivotValue::Bool(_) => Piece::Filled,
                    PivotValue::Error(e) => Piece::Error(
                        ERRORS
                            .iter()
                            .find(|k| **k == &**e)
                            .copied()
                            .unwrap_or("#VALUE!"),
                    ),
                    PivotValue::Blank => Piece::Nothing,
                })
                .collect()
        })
        .collect();

    // Every row of the source to its leaf.
    let (mut down, mut across) = (Tree::new(), Tree::new());
    let mut leaf_at: FastMap<(usize, usize), usize> = FastMap::default();
    let mut leaves: Vec<Acc> = Vec::new();
    let columns = |fields: &[usize]| -> Vec<(&Vec<u32>, &Vec<usize>)> {
        fields
            .iter()
            .map(|f| (&cache.fields[*f].at, &position[f]))
            .collect()
    };
    let (row_cols, col_cols) = (columns(&report.rows), columns(&report.cols));
    // A calculated field has no rows of its own.
    let columns_of: Vec<&[u32]> = added.iter().map(|f| &cache.data(*f).at[..]).collect();
    for r in 0..cache.rows {
        if out_of
            .iter()
            .any(|(f, off)| off[cache.fields[*f].at[r] as usize])
        {
            continue;
        }
        let walk = |tree: &mut Tree, fields: &[(&Vec<u32>, &Vec<usize>)]| {
            fields
                .iter()
                .fold(0, |node, (at, pos)| tree.child(node, pos[at[r] as usize]))
        };
        let key = (walk(&mut down, &row_cols), walk(&mut across, &col_cols));
        let next = leaves.len();
        let base = *leaf_at.entry(key).or_insert(next);
        if base == next {
            leaves.resize(next + width.max(1), EMPTY);
        }
        for (i, (piece, at)) in pieces.iter().zip(&columns_of).enumerate() {
            if let Some(item) = at.get(r) {
                leaves[base + i].add(piece[*item as usize]);
            }
        }
    }
    down.sort();
    across.sort();

    // The lines of both axes.
    let folded = |level: usize, pos: usize| {
        let f = report.rows[level];
        report.collapsed.get(&f).is_some_and(|c| {
            let item = &cache.fields[f].items[items[&f][pos] as usize];
            c.iter().any(|v| v.same(item))
        })
    };
    let tabular = report.layout == PivotLayout::Tabular;
    let row_lines = lines_of(
        &down,
        &Shape {
            levels: report.rows.len(),
            own_line: !tabular,
            subtotals: report.subtotals,
            grand: report.grand_row,
            values: 0,
            folded: &folded,
        },
    );
    let col_lines = lines_of(
        &across,
        &Shape {
            levels: report.cols.len(),
            own_line: false,
            subtotals: report.subtotals,
            grand: report.grand_col,
            values: if nv > 1 { nv } else { 0 },
            folded: &|_, _| false,
        },
    );
    if row_lines.len() > MAX_ROW_LINES || col_lines.len() > MAX_COL_LINES {
        return Err(
            "The PivotTable report would be too big: a field you put in rows or columns has a different value on almost every line. Take that field out, or put it in rows."
                .to_owned(),
        );
    }

    // Subtotals and grand totals: each leaf joined into every pair of nodes it belongs to.
    let mut totals: FastMap<(usize, usize), usize> = FastMap::default();
    let mut sums: Vec<Acc> = Vec::new();
    // In a fixed order, so that a sum's last digits do not depend on the hash.
    let mut order: Vec<((usize, usize), usize)> = leaf_at.into_iter().collect();
    order.small_sort_by_key(|(_, base)| *base);
    for ((r, c), base) in order {
        let ups = across.upward(c);
        for row in down.upward(r) {
            for &col in &ups {
                let next = sums.len();
                let at = *totals.entry((row, col)).or_insert(next);
                if at == next {
                    sums.resize(next + width.max(1), EMPTY);
                }
                for i in 0..width {
                    let leaf = leaves[base + i];
                    sums[at + i].join(&leaf);
                }
            }
        }
    }

    // The number of a value field where two nodes meet; `None` where no row of the data is.
    let number = |v: usize, row: usize, col: usize| -> Option<Out> {
        let at = *totals.get(&(row, col))?;
        let value = &report.values[v];
        if !cache.is_calc(value.field) {
            return Some(sums[at + v].finish(value.agg, v));
        }
        let sum = |column: usize| {
            let i = added[nv..].iter().position(|f| *f == column);
            i.map_or(Ok(0.0), |i| {
                let acc = &sums[at + nv + i];
                acc.error.map_or(Ok(acc.sum), Err)
            })
        };
        Some(match calculator.value(value.field, &sum) {
            Ok(n) => Out::Number(n, v),
            Err(e) => Out::Error(e),
        })
    };
    let based: Vec<Option<Based>> = (0..nv)
        .map(|v| {
            report.values[v].show.has_base().then(|| {
                based_on(
                    report,
                    v,
                    (&down, &row_lines),
                    (&across, &col_lines),
                    &|field, item| {
                        let i = cache.fields[field].find(item)?;
                        position.get(&field)?.get(i as usize).copied()
                    },
                    &|row, col| number(v, row, col),
                )
            })
        })
        .collect();

    // The header band and the labels.
    let label_cols = if report.rows.is_empty() {
        usize::from(!report.cols.is_empty() && nv > 0)
    } else if report.layout == PivotLayout::Compact {
        1
    } else {
        report.rows.len()
    };
    let nc = report.cols.len();
    let levels = nc + usize::from(nv > 1);
    let header = if nc == 0 { 1 } else { 1 + levels };
    let data_cols = if nc == 0 && nv == 0 {
        0
    } else {
        col_lines.len()
    };
    let across_width = label_cols + data_cols;
    // Columns only, with nothing to add up: the labels are the whole report.
    let body = if report.rows.is_empty() && nv == 0 {
        0
    } else {
        row_lines.len()
    };
    let mut cells = vec![vec![Out::Empty; across_width]; header + body];
    let caption = |v: usize| Out::Text(report.values[v].name.clone());
    let label = |f: usize, pos: usize| {
        let item = items[&f][pos] as usize;
        Out::Item(f, cache.fields[f].items[item].clone())
    };
    let label_then = |f: usize, pos: usize, more: &str| match label(f, pos) {
        Out::Item(f, v) => Out::ItemThen(f, v, format!(" {more}")),
        other => other,
    };
    if nc == 0 {
        for (i, line) in col_lines.iter().enumerate().take(data_cols) {
            cells[0][label_cols + i] = caption(line.value);
        }
    } else {
        if nv == 1 && !report.rows.is_empty() {
            cells[0][0] = caption(0);
        }
        for (i, line) in col_lines.iter().enumerate() {
            let col = label_cols + i;
            match line.kind {
                ItemKind::Data => {
                    for (k, &pos) in line.items.iter().enumerate() {
                        let level = line.depth + k;
                        cells[1 + level][col] = if level < nc {
                            label(report.cols[level], pos)
                        } else {
                            caption(line.value)
                        };
                    }
                }
                ItemKind::Subtotal => {
                    let word = if nv > 1 {
                        &report.values[line.value].name
                    } else {
                        "Total"
                    };
                    cells[1 + line.depth][col] =
                        label_then(report.cols[line.depth], line.items[0], word);
                }
                _ => {
                    cells[1][col] = Out::Text(if nv > 1 {
                        format!("Total {}", report.values[line.value].name)
                    } else {
                        "Grand Total".to_owned()
                    });
                }
            }
        }
    }
    for (i, line) in row_lines.iter().enumerate().take(body) {
        let row = &mut cells[header + i];
        if report.rows.is_empty() {
            if label_cols == 1 && nv == 1 {
                row[0] = caption(0);
            }
        } else {
            match line.kind {
                ItemKind::Data => {
                    for (k, &pos) in line.items.iter().enumerate() {
                        let level = line.depth + k;
                        let col = if report.layout == PivotLayout::Compact {
                            0
                        } else {
                            level
                        };
                        row[col] = label(report.rows[level], pos);
                    }
                }
                ItemKind::Subtotal => {
                    row[line.depth] = label_then(report.rows[line.depth], line.items[0], "Total");
                }
                _ => row[0] = Out::Text("Grand Total".to_owned()),
            }
        }
        if nv == 0 {
            continue;
        }
        // Without subtotals, an item with lines under it shows its name only.
        let opens = line.kind == ItemKind::Data
            && !tabular
            && line.depth + 1 < report.rows.len()
            && !folded(line.depth, line.items[0]);
        if opens && !report.subtotals {
            continue;
        }
        for (j, across) in col_lines.iter().enumerate() {
            let value = &report.values[across.value];
            let at = |row: usize, col: usize| number(across.value, row, col);
            if let Some(based) = &based[across.value] {
                row[label_cols + j] = match based {
                    Based::Nowhere => Out::Error("#N/A"),
                    Based::At(all) => all
                        .get(&(line.node, across.node))
                        .cloned()
                        .unwrap_or(Out::Empty),
                };
                continue;
            }
            // Node 0 is the total of its axis.
            let whole = match value.show {
                ShowAs::Normal => {
                    if let Some(number) = at(line.node, across.node) {
                        row[label_cols + j] = number;
                    }
                    continue;
                }
                ShowAs::OfTotal => at(0, 0),
                ShowAs::RunningTotal
                | ShowAs::Difference
                | ShowAs::OfItem
                | ShowAs::DifferenceShare => continue,
                ShowAs::OfRow => at(line.node, 0),
                ShowAs::OfColumn => at(0, across.node),
            };
            row[label_cols + j] = match (at(line.node, across.node), whole) {
                (Some(Out::Error(e)), _) | (_, Some(Out::Error(e))) => Out::Error(e),
                (_, Some(Out::Number(0.0, _))) => Out::Error("#DIV/0!"),
                (Some(Out::Number(n, v)), Some(Out::Number(all, _))) => Out::Number(n / all, v),
                // Nothing there is none of it, as Excel shows it.
                (_, Some(Out::Number(..))) => Out::Number(0.0, across.value),
                _ => Out::Empty,
            };
        }
    }
    Ok(PivotGrid {
        cells,
        first_data_row: header,
        first_data_col: label_cols,
        row_lines: if body == 0 && report.rows.is_empty() {
            Vec::new()
        } else {
            row_lines
        },
        col_lines,
        items,
    })
}

#[cfg(test)]
#[path = "pivot_engine_tests.rs"]
mod tests;
