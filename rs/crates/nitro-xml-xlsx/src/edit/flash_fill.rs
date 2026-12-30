// SPDX-License-Identifier: MIT
//! Data > Flash Fill: `flashFill {sheet, row, col}` (#1466). One or more typed examples in a column are read against the
//! data beside them, the simplest recipe that makes every example is found, and the empty cells below get what it makes
//! of their own rows.
//!
//! A recipe is a list of pieces put one after another: fixed text, or part of a cell in the row (the whole text, one
//! word or field of it, its first letters, a run at a fixed place), as it is or in another case. All pieces that could
//! start at each letter of the first example are priced, fixed letters and odd places being dear, and the cheapest lists
//! are tried on the other examples in turn.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::HashMap;

use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError, EditScope};
use serde_json::Value;

use crate::address::format_range;
use crate::model::{CellAddress, CellRange, DumpCellValue};
use crate::numfmt::CellValue;
use crate::render::current_region;
use crate::sheet_access::{get_cell, CellIndex};

use super::cells::{host_mut, sheet_err, write_input, write_value};
use super::data_tools::{check_movable, refuse, shown};
use super::filter::req_u32;
use super::host::XlsxHost;

/// What the loader shows in a box of its own.
pub const REFUSAL_CODES: &[&str] = &[
    "flash_fill_no_example",
    "flash_fill_no_pattern",
    "flash_fill_nothing_empty",
    "data_tools_merged",
    "data_tools_array",
    "data_tools_data_table",
];

/// Columns beside the examples that are read, the nearest ones first.
const MAX_INPUTS: usize = 20;
/// Recipes kept for each place in the first example.
const KEEP: usize = 200;
/// An example longer than this is prose, not a pattern.
const MAX_EXAMPLE: usize = 160;
/// Rows on which two pieces must agree to count as the same one.
const SAMPLE_ROWS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Case {
    AsIs,
    Lower,
    Upper,
    Proper,
}

/// Which part of a cell's text. Negative places count from the end (-1 is the last).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    All,
    /// Field between separators, without spaces around it. A space separates at any run of spaces.
    Field(char, i32),
    /// Run of letters and digits (an apostrophe inside a name belongs to it).
    Word(i32),
    Digits(i32),
    /// First letters of a word.
    Start(i32, usize),
    /// Letters `from..to` counted from the start, or both from the end.
    Slice(usize, usize),
    Tail(usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Piece {
    Fixed(String),
    Of {
        input: usize,
        part: Part,
        case: Case,
    },
}

fn at<T: Clone>(list: &[T], place: i32) -> Option<T> {
    let i = if place < 0 {
        list.len().checked_sub(place.unsigned_abs() as usize)?
    } else {
        place as usize
    };
    list.get(i).cloned()
}

fn fields(text: &str, sep: char) -> Vec<&str> {
    if sep == ' ' {
        text.split_whitespace().collect()
    } else {
        text.split(sep).map(str::trim).collect()
    }
}

fn words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for (i, &c) in chars.iter().enumerate() {
        let inner = matches!(c, '\'' | '\u{2019}')
            && open
            && chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
        if c.is_alphanumeric() || inner {
            if open {
                out.last_mut().expect("open word").push(c);
            } else {
                out.push(c.to_string());
            }
            open = true;
        } else {
            open = false;
        }
    }
    out
}

fn digit_runs(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect()
}

fn recase(text: &str, case: Case) -> String {
    match case {
        Case::AsIs => text.to_owned(),
        Case::Lower => text.to_lowercase(),
        Case::Upper => text.to_uppercase(),
        Case::Proper => {
            let mut start = true;
            text.chars()
                .flat_map(|c| {
                    let up = start;
                    start = !(c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}'));
                    if up {
                        c.to_uppercase().collect::<Vec<_>>()
                    } else {
                        c.to_lowercase().collect::<Vec<_>>()
                    }
                })
                .collect()
        }
    }
}

fn part_of(text: &str, part: Part) -> Option<String> {
    let run = |from: usize, to: usize| -> Option<String> {
        let out: String = text.chars().skip(from).take(to - from).collect();
        (out.chars().count() == to - from).then_some(out)
    };
    let out = match part {
        Part::All => text.trim().to_owned(),
        Part::Field(sep, i) => {
            let list = fields(text, sep);
            // One field means the separator is not there: nothing to take.
            if list.len() < 2 && sep != ' ' {
                return None;
            }
            at(&list, i)?.to_owned()
        }
        Part::Word(i) => at(&words(text), i)?,
        Part::Digits(i) => at(&digit_runs(text), i)?.to_owned(),
        Part::Start(i, n) => at(&words(text), i)?.chars().take(n).collect(),
        Part::Slice(from, to) => run(from, to)?,
        Part::Tail(from, to) => {
            let len = text.chars().count();
            run(len.checked_sub(from)?, len.checked_sub(to)?)?
        }
    };
    (!out.is_empty()).then_some(out)
}

impl Piece {
    fn make(&self, row: &[String]) -> Option<String> {
        match self {
            Piece::Fixed(s) => Some(s.clone()),
            Piece::Of { input, part, case } => {
                part_of(row.get(*input)?, *part).map(|s| recase(&s, *case))
            }
        }
    }
}

fn make(recipe: &[Piece], row: &[String]) -> Option<String> {
    recipe.iter().map(|p| p.make(row)).collect()
}

/// Price of the place of a word or field: the first and the last are the likely ones.
fn place_cost(i: i32) -> f64 {
    if i < 0 {
        f64::from(-i - 1) * 0.4 + 0.05
    } else {
        f64::from(i) * 0.4
    }
}

/// Every part of `text` worth trying, with its price. Those that depend on the example's letters come from `runs`.
fn parts_of(text: &str) -> Vec<(Part, f64)> {
    let mut out = vec![(Part::All, 1.0)];
    let both = |n: usize| (0..n as i32).chain((1..=n as i32).map(|i| -i));
    let mut seps: Vec<char> = text
        .chars()
        .filter(|c| !c.is_alphanumeric() && !c.is_whitespace())
        .collect();
    seps.sort_unstable();
    seps.dedup();
    seps.truncate(8);
    for i in both(fields(text, ' ').len().min(12)) {
        out.push((Part::Field(' ', i), 2.0 + place_cost(i)));
    }
    for sep in seps {
        for i in both(fields(text, sep).len().min(12)) {
            out.push((Part::Field(sep, i), 2.1 + place_cost(i)));
        }
    }
    for i in both(words(text).len().min(12)) {
        out.push((Part::Word(i), 2.2 + place_cost(i)));
        out.push((Part::Start(i, 1), 1.8 + place_cost(i)));
    }
    for i in both(digit_runs(text).len().min(12)) {
        out.push((Part::Digits(i), 2.3 + place_cost(i)));
    }
    out
}

/// Parts that begin like `rest`: the first few letters of a word, and runs at a fixed place.
fn runs(text: &str, rest: &str) -> Vec<(Part, f64)> {
    let same = |a: &mut dyn Iterator<Item = char>| {
        a.zip(rest.chars())
            .take_while(|(x, y)| x.to_lowercase().eq(y.to_lowercase()))
            .count()
    };
    let mut out = Vec::new();
    let list = words(text);
    for (i, w) in list.iter().enumerate().take(12) {
        let n = same(&mut w.chars());
        if n > 1 && n < w.chars().count() {
            for i in [i as i32, i as i32 - list.len() as i32] {
                out.push((Part::Start(i, n), 3.0 + place_cost(i)));
            }
        }
    }
    let len = text.chars().count();
    for from in 0..len.min(64) {
        let n = same(&mut text.chars().skip(from));
        if n > 0 {
            // A lone letter found somewhere is more likely chance than a pattern.
            let odd = if n == 1 { 2.0 } else { 0.0 };
            out.push((Part::Slice(from, from + n), 3.6 + odd));
            out.push((Part::Tail(len - from, len - from - n), 3.7 + odd));
        }
    }
    out
}

fn fixed_cost(text: &str) -> f64 {
    let named = text.chars().filter(|c| c.is_alphanumeric()).count();
    let rest = text.chars().count() - named;
    (if named > 0 { 3.0 } else { 0.0 }) + named as f64 + 0.3 * rest as f64
}

struct Step {
    piece: Piece,
    to: usize,
    cost: f64,
}

/// The pieces that make the example from its letter `from` on.
fn steps(example: &Example, others: &[Example], sample: &[Vec<String>], from: usize) -> Vec<Step> {
    let letters: Vec<char> = example.out.chars().collect();
    let rest: String = letters[from..].iter().collect();
    let mut found: HashMap<Vec<Option<String>>, Step> = HashMap::new();
    let mut offer = |piece: Piece, text: &str, cost: f64| {
        // A piece of the pattern has to turn up in every other example too.
        if !others
            .iter()
            .all(|o| piece.make(&o.row).is_some_and(|s| o.out.contains(&s)))
        {
            return;
        }
        // Pieces that never differ on this sheet are one piece: the cheapest stands for them.
        let mut key: Vec<Option<String>> = sample.iter().map(|r| piece.make(r)).collect();
        key.push(Some(text.to_owned()));
        let step = Step {
            piece,
            to: from + text.chars().count(),
            cost,
        };
        match found.get(&key) {
            Some(had) if had.cost <= cost => {}
            _ => {
                found.insert(key, step);
            }
        }
    };
    for n in 1..=rest.chars().count().min(48) {
        let text: String = letters[from..from + n].iter().collect();
        let cost = fixed_cost(&text);
        offer(Piece::Fixed(text.clone()), &text, cost);
    }
    for (input, text) in example.row.iter().enumerate() {
        let far = input as f64 * 0.02;
        for (part, cost) in parts_of(text).into_iter().chain(runs(text, &rest)) {
            let Some(raw) = part_of(text, part) else {
                continue;
            };
            for case in [Case::AsIs, Case::Proper, Case::Lower, Case::Upper] {
                let made = recase(&raw, case);
                if rest.starts_with(&made) {
                    let changed = if case == Case::AsIs { 0.0 } else { 0.6 };
                    offer(Piece::Of { input, part, case }, &made, cost + changed + far);
                    break;
                }
            }
        }
    }
    let mut out: Vec<Step> = found.into_values().collect();
    // A fixed order, so that the same sheet always fills the same way.
    out.small_sort_by(|a, b| {
        a.cost
            .total_cmp(&b.cost)
            .then_with(|| format!("{:?}", a.piece).cmp(&format!("{:?}", b.piece)))
    });
    out
}

/// One filled cell and the texts beside it.
#[derive(Debug, Clone)]
struct Example {
    row: Vec<String>,
    out: String,
}

/// The cheapest recipe that makes every example, if one uses the data at all.
fn learn(examples: &[Example], sample: &[Vec<String>]) -> Option<Vec<Piece>> {
    let (first, others) = examples.split_first()?;
    let len = first.out.chars().count();
    if len == 0 || len > MAX_EXAMPLE {
        return None;
    }
    let steps: Vec<Vec<Step>> = (0..len)
        .map(|from| steps(first, others, sample, from))
        .collect();
    // Cheapest ways to finish from each letter, as (cost, step, rank of what follows), built from the end.
    let mut best: Vec<Vec<(f64, usize, usize)>> = vec![Vec::new(); len + 1];
    best[len].push((0.0, 0, 0));
    for from in (0..len).rev() {
        let mut list: Vec<(f64, usize, usize)> = Vec::new();
        for (s, step) in steps[from].iter().enumerate() {
            for (rank, (tail, ..)) in best[step.to].iter().enumerate() {
                list.push((step.cost + tail + 0.5, s, rank));
            }
        }
        list.small_sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
        });
        list.truncate(KEEP);
        best[from] = list;
    }
    let cheapest = (0..best[0].len()).find_map(|rank| {
        let (mut from, mut rank) = (0, rank);
        let mut recipe = Vec::new();
        while from < len {
            let (_, s, next) = best[from][rank];
            let step = &steps[from][s];
            recipe.push(step.piece.clone());
            (from, rank) = (step.to, next);
        }
        others
            .iter()
            .all(|o| make(&recipe, &o.row).as_deref() == Some(o.out.as_str()))
            .then_some(recipe)
    })?;
    // Plain fixed text explains the examples best: the data beside them does not.
    let uses = |p: &Piece| matches!(p, Piece::Of { .. });
    cheapest.iter().any(uses).then_some(cheapest)
}

struct Plan {
    area: CellRange,
    /// `(row, text)` for the empty cells the pattern has something for.
    fills: Vec<(u32, String)>,
    /// The examples are text, so numbers among the results stay text too (codes with leading zeros).
    text: bool,
}

fn no_pattern() -> EditError {
    refuse(
        "flash_fill_no_pattern",
        "No pattern was found in the data beside this column. Type one or two more examples of the result you want, stay in that column, and try again.",
    )
}

fn plan(host: &XlsxHost, sheet_index: u32, args: &Value) -> Result<Plan, EditError> {
    let sheet = host.sheet(sheet_index).map_err(sheet_err)?;
    let at = CellAddress {
        row: req_u32(args, "row")?,
        col: req_u32(args, "col")?,
    };
    let region = current_region(&host.workbook, sheet, at);
    let index = CellIndex::build(sheet);
    let mut inputs: Vec<u32> = (region.start.col..=region.end.col)
        .filter(|c| *c != at.col)
        .collect();
    inputs.small_sort_by_key(|c| (c.abs_diff(at.col), *c));
    inputs.truncate(MAX_INPUTS);
    inputs.sort_unstable();
    let text = |row: u32, col: u32| shown(&host.workbook, sheet, &index, row, col);
    let beside =
        |row: u32| -> Vec<String> { inputs.iter().map(|&c| text(row, c)).collect::<Vec<_>>() };
    let mut examples: Vec<(u32, Example)> = Vec::new();
    let mut empty: Vec<u32> = Vec::new();
    for row in region.start.row..=region.end.row {
        let out = text(row, at.col);
        if !out.is_empty() {
            let row_texts = beside(row);
            examples.push((
                row,
                Example {
                    row: row_texts,
                    out,
                },
            ));
        } else if !examples.is_empty()
            && get_cell(sheet, &index, row, at.col).is_none_or(|c| c.formula.is_none())
        {
            // Cells above the first example are more likely a heading's row than data.
            empty.push(row);
        }
    }
    if inputs.is_empty() || examples.is_empty() {
        return Err(refuse(
            "flash_fill_no_example",
            "Type an example of the result you want beside your data, then use Flash Fill from that column.",
        ));
    }
    if empty.is_empty() {
        return Err(refuse(
            "flash_fill_nothing_empty",
            "There are no empty cells to fill below your example.",
        ));
    }
    let rows: Vec<Vec<String>> = empty.iter().map(|&r| beside(r)).collect();
    let sample = &rows[..rows.len().min(SAMPLE_ROWS)];
    let all: Vec<Example> = examples.iter().map(|(_, e)| e.clone()).collect();
    let (recipe, used) = match learn(&all, sample) {
        Some(r) => (r, &examples[..]),
        // The first filled cell can be the column's heading.
        None if all.len() > 1 && examples[0].0 == region.start.row => (
            learn(&all[1..], sample).ok_or_else(no_pattern)?,
            &examples[1..],
        ),
        None => return Err(no_pattern()),
    };
    let is_text = used.iter().all(|(row, _)| {
        get_cell(sheet, &index, *row, at.col)
            .is_some_and(|c| matches!(c.value, DumpCellValue::String(_)))
    });
    let fills: Vec<(u32, String)> = empty
        .iter()
        .zip(&rows)
        .filter_map(|(&row, beside)| Some((row, make(&recipe, beside)?)))
        .collect();
    let (Some(first), Some(last)) = (fills.first(), fills.last()) else {
        return Err(no_pattern());
    };
    let cell = |row: u32| CellAddress { row, col: at.col };
    Ok(Plan {
        area: CellRange {
            start: cell(first.0),
            end: cell(last.0),
        },
        fills,
        text: is_text,
    })
}

fn flash_fill(host: &mut XlsxHost, sheet_index: u32, args: &Value) -> Result<(), EditError> {
    let plan = plan(host, sheet_index, args)?;
    check_movable(host.sheet(sheet_index).map_err(sheet_err)?, &plan.area)?;
    let col = plan.area.start.col;
    host.begin_value_batch();
    let ran = plan.fills.into_iter().try_for_each(|(row, text)| {
        if plan.text {
            write_value(host, sheet_index, row, col, &CellValue::Text(text))
        } else {
            write_input(host, sheet_index, row, col, &text)
        }
    });
    host.end_value_batch();
    ran
}

pub(crate) fn op_scope(
    host: &XlsxHost,
    args: &Value,
) -> Result<(ChangeKind, Vec<EditScope>), EditError> {
    let sheet = req_u32(args, "sheet")?;
    let ranges = vec![format_range(&plan(host, sheet, args)?.area)];
    Ok((ChangeKind::Cells, vec![EditScope::Cells { sheet, ranges }]))
}

pub fn register_flash_fill_command(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("flashFill", "flashFill").with_runner(|host, args| {
            let sheet = req_u32(args, "sheet")?;
            flash_fill(host_mut(host)?, sheet, args)?;
            Ok(ChangeSet::new(ChangeKind::Cells, "flashFill").with_sheet(sheet))
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fills `rows` from the examples; the inputs of a row are separated by `|`.
    fn fill(examples: &[(&str, &str)], rows: &[&str]) -> Option<Vec<String>> {
        let split = |s: &str| s.split('|').map(str::to_owned).collect::<Vec<_>>();
        let examples: Vec<Example> = examples
            .iter()
            .map(|(row, out)| Example {
                row: split(row),
                out: (*out).to_owned(),
            })
            .collect();
        let rows: Vec<Vec<String>> = rows.iter().map(|r| split(r)).collect();
        let recipe = learn(&examples, &rows)?;
        Some(
            rows.iter()
                .map(|r| make(&recipe, r).unwrap_or_default())
                .collect(),
        )
    }

    #[test]
    fn one_example_is_enough_for_the_everyday_ones() {
        // Catches: a pattern read as fixed text, a last name taken by its place from the start (wrong with a middle name),
        // and a hyphenated name cut at the hyphen.
        let cases: [(&str, &str, &str, &str); 14] = [
            ("Ann Lee", "Ann", "Mary-Jane Smith", "Mary-Jane"),
            ("Ann Lee", "Lee", "Bo J. Ek", "Ek"),
            ("Ann|Lee", "Ann Lee", "Bo|Ek", "Bo Ek"),
            ("Ann|Lee", "Lee, Ann", "Bo|Ek", "Ek, Bo"),
            ("Ann|Lee", "ann.lee@acme.com", "Bo|Ek", "bo.ek@acme.com"),
            ("Ann Lee", "AL", "Bo Ek", "BE"),
            ("Ann|Lee", "A. Lee", "Bo|Ek", "B. Ek"),
            ("Lee, Ann", "Ann Lee", "Smith-Jones, Bo", "Bo Smith-Jones"),
            ("ann@acme.com", "acme", "bo@initech.org", "initech"),
            ("ann.lee@acme.com", "ann.lee", "bo@initech.org", "bo"),
            (
                "5551234567",
                "(555) 123-4567",
                "2025550143",
                "(202) 555-0143",
            ),
            ("12/31/2026", "2026", "1/5/2025", "2025"),
            ("ANN LEE", "Ann Lee", "PAT O'NEIL", "Pat O'neil"),
            ("INV-2026-0042 paid", "0042", "INV-2025-0107 open", "0107"),
        ];
        for (row, out, next, want) in cases {
            assert_eq!(
                fill(&[(row, out)], &[next]).as_deref(),
                Some(&[want.to_owned()][..]),
                "{row} -> {out}"
            );
        }
    }

    #[test]
    fn a_second_example_settles_what_the_first_left_open() {
        // Catches: later examples that are ignored, so the cells below follow the first one only.
        let one = [("Ann May Lee", "May")];
        assert_eq!(fill(&one, &["Bo Ek Dahl"]).unwrap(), ["Ek"]);
        let two = [("Q1 2026|East", "East 2026"), ("Q2 2025|West", "West 2025")];
        assert_eq!(fill(&two, &["Q3 2024|North"]).unwrap(), ["North 2024"]);
        let fixed = [("Mark Reed", "Mr. Reed"), ("Tom Ford", "Mr. Ford")];
        assert_eq!(fill(&fixed, &["Al Ito"]).unwrap(), ["Mr. Ito"]);
    }

    #[test]
    fn what_the_data_does_not_say_is_not_guessed() {
        // Catches: a column filled with one constant, or with text no recipe explains.
        assert_eq!(fill(&[("Ann Lee", "red")], &["Bo Ek"]), None);
        assert_eq!(fill(&[("Ann", "Ann"), ("Bo", "Lee")], &["Cy"]), None);
    }
}
