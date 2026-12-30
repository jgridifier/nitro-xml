// SPDX-License-Identifier: MIT
use super::*;

fn cache(head: &[&str], rows: &[&[&str]]) -> PivotCache {
    let fields = head
        .iter()
        .enumerate()
        .map(|(c, name)| {
            let mut b = FieldBuilder::new((*name).to_owned(), rows.len());
            for row in rows {
                b.push(match row[c] {
                    "" => PivotValue::Blank,
                    e if e.starts_with('#') => PivotValue::Error(e.into()),
                    t => t
                        .parse()
                        .map_or_else(|_| PivotValue::Text(t.into()), PivotValue::Number),
                });
            }
            b.finish()
        })
        .collect();
    PivotCache {
        fields,
        rows: rows.len(),
        ..PivotCache::default()
    }
}

fn sales() -> PivotCache {
    cache(
        &["Region", "Product", "Quarter", "Sales"],
        &[
            &["West", "Loans", "Q1", "1510"],
            &["East", "Loans", "Q1", "1240"],
            &["East", "Cards", "Q1", "860"],
            &["West", "Cards", "Q2", "940"],
            &["EAST", "Loans", "Q2", "1330"],
            &["West", "Loans", "Q2", "1475"],
            &["East", "Cards", "Q2", "905"],
            &["West", "Cards", "Q1", "1020"],
        ],
    )
}

fn value(field: usize, agg: Agg, name: &str) -> ValueField {
    ValueField {
        field,
        agg,
        show: ShowAs::Normal,
        base: None,
        name: name.to_owned(),
        num_fmt: "General".to_owned(),
    }
}

/// The grid as text, `|` between cells.
fn text(grid: &PivotGrid) -> Vec<String> {
    let one = |v: &PivotValue| match v {
        PivotValue::Number(n) | PivotValue::Date(n) => n.to_string(),
        PivotValue::Text(s) => s.to_string(),
        PivotValue::Blank => "(blank)".to_owned(),
        other => format!("{other:?}"),
    };
    let cell = |c: &Out| match c {
        Out::Empty => String::new(),
        Out::Item(_, v) => one(v),
        Out::ItemThen(_, v, more) => format!("{}{more}", one(v)),
        Out::Text(t) => t.clone(),
        Out::Number(n, _) => n.to_string(),
        Out::Error(e) => (*e).to_owned(),
    };
    grid.cells
        .iter()
        .map(|r| r.iter().map(cell).collect::<Vec<_>>().join("|"))
        .collect()
}

fn sum_report(rows: &[usize], cols: &[usize]) -> PivotReport {
    PivotReport {
        rows: rows.to_vec(),
        cols: cols.to_vec(),
        values: vec![value(3, Agg::Sum, "Sum of Sales")],
        ..PivotReport::default()
    }
}

#[test]
fn compact_rows_by_columns_with_subtotals_and_both_totals() {
    // Catches: a subtotal that leaves out a leaf or counts it twice, items out of order, and `EAST` as a second East.
    let grid = work_out(&sales(), &sum_report(&[0, 1], &[2])).unwrap();
    assert_eq!(
        text(&grid),
        [
            "Sum of Sales|||",
            "|Q1|Q2|Grand Total",
            "East|2100|2235|4335",
            "Cards|860|905|1765",
            "Loans|1240|1330|2570",
            "West|2530|2415|4945",
            "Cards|1020|940|1960",
            "Loans|1510|1475|2985",
            "Grand Total|4630|4650|9280",
        ]
    );
    assert_eq!((grid.first_data_row, grid.first_data_col), (2, 1));
    let depths: Vec<usize> = grid.row_lines.iter().map(|l| l.depth).collect();
    assert_eq!(depths, [0, 1, 1, 0, 1, 1, 0]);
}

#[test]
fn tabular_puts_the_first_child_beside_its_parent_and_totals_below() {
    // Catches: tabular form drawn like the compact one (names on a line of their own, totals on top).
    let mut report = sum_report(&[0, 1], &[]);
    report.layout = PivotLayout::Tabular;
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(
        text(&grid),
        [
            "||Sum of Sales",
            "East|Cards|1765",
            "|Loans|2570",
            "East Total||4335",
            "West|Cards|1960",
            "|Loans|2985",
            "West Total||4945",
            "Grand Total||9280",
        ]
    );
    report.layout = PivotLayout::Outline;
    report.subtotals = false;
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(text(&grid)[1..4], ["East||", "|Cards|1765", "|Loans|2570"]);
}

#[test]
fn two_values_stand_side_by_side_under_each_column_item() {
    // Catches: the second value repeating the first one's column label, and a grand total for one value only.
    let mut report = sum_report(&[0], &[2]);
    report.values.push(value(3, Agg::Count, "Count of Sales"));
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(
        text(&grid),
        [
            "||||||",
            "|Q1||Q2||Total Sum of Sales|Total Count of Sales",
            "|Sum of Sales|Count of Sales|Sum of Sales|Count of Sales||",
            "East|2100|2|2235|2|4335|4",
            "West|2530|2|2415|2|4945|4",
            "Grand Total|4630|4|4650|4|9280|8",
        ]
    );
    report.cols.clear();
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(text(&grid)[0], "|Sum of Sales|Count of Sales");
    assert_eq!(text(&grid)[3], "Grand Total|9280|8");
}

#[test]
fn columns_of_two_fields_get_a_subtotal_column() {
    // Catches: the outer item's name repeated over every column, or its total before its items.
    let grid = work_out(&sales(), &sum_report(&[], &[0, 1])).unwrap();
    assert_eq!(
        text(&grid),
        [
            "|||||||",
            "|East||East Total|West||West Total|Grand Total",
            "|Cards|Loans||Cards|Loans||",
            "Sum of Sales|1765|2570|4335|1960|2985|4945|9280",
        ]
    );
}

#[test]
fn filters_folds_and_orders_change_what_is_listed_and_added() {
    // Catches: a hidden item still in the totals, a folded item losing its number, and a sort that moves blanks up.
    let mut report = sum_report(&[0, 1], &[]);
    report.filters = vec![2];
    report.hidden.insert(2, vec![PivotValue::Text("q2".into())]);
    report
        .collapsed
        .insert(0, vec![PivotValue::Text("East".into())]);
    report.order.insert(1, ItemOrder::Descending);
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(
        text(&grid),
        [
            "|Sum of Sales",
            "East|2100",
            "West|2530",
            "Loans|1510",
            "Cards|1020",
            "Grand Total|4630",
        ]
    );
    let gaps = cache(&["K", "V"], &[&["", "1"], &["b", "2"], &["a", "4"]]);
    let mut report = PivotReport {
        rows: vec![0],
        values: vec![value(1, Agg::Sum, "V ")],
        ..PivotReport::default()
    };
    report.order.insert(0, ItemOrder::Descending);
    let grid = work_out(&gaps, &report).unwrap();
    assert_eq!(
        text(&grid)[1..],
        ["b|2", "a|4", "(blank)|1", "Grand Total|7"]
    );
    report
        .order
        .insert(0, ItemOrder::Listed(vec![PivotValue::Text("b".into())]));
    let grid = work_out(&gaps, &report).unwrap();
    assert_eq!(text(&grid)[1..3], ["b|2", "a|4"]);
}

#[test]
fn every_function_gives_excels_answer_and_joins_over_groups() {
    // Catches: a variance joined as if the groups had one mean, text counted as a number, and an average of nothing as 0.
    let data = cache(
        &["K", "V"],
        &[
            &["a", "2"],
            &["a", "4"],
            &["b", "4"],
            &["b", "6"],
            &["b", "x"],
            &["c", ""],
            &["d", "x"],
        ],
    );
    let total = |agg: Agg| {
        let report = PivotReport {
            rows: vec![0],
            values: vec![value(1, agg, "f")],
            ..PivotReport::default()
        };
        let grid = work_out(&data, &report).unwrap();
        let at = |row: usize| grid.cells[row][1].clone();
        (at(1), at(3), at(4), at(5))
    };
    let num = |n: f64| Out::Number(n, 0);
    assert_eq!(total(Agg::Sum), (num(6.0), Out::Empty, num(0.0), num(16.0)));
    assert_eq!(total(Agg::Count).3, num(6.0));
    assert_eq!(total(Agg::CountNums).3, num(4.0));
    assert_eq!(
        total(Agg::Average),
        (num(3.0), Out::Empty, Out::Error("#DIV/0!"), num(4.0))
    );
    assert_eq!((total(Agg::Max).3, total(Agg::Min).3), (num(6.0), num(2.0)));
    assert_eq!(total(Agg::Product).3, num(192.0));
    assert_eq!(total(Agg::VarP).3, num(2.0));
    assert_eq!(total(Agg::Var).3, num(8.0 / 3.0));
    assert_eq!(total(Agg::StdDev).0, num(2f64.sqrt()));
}

#[test]
fn an_error_in_the_source_shows_in_its_cell_and_every_total_over_it() {
    // Catches: an error added up as nothing, so a total looks right and is not.
    let data = cache(&["K", "V"], &[&["a", "1"], &["b", "#N/A"]]);
    let report = PivotReport {
        rows: vec![0],
        values: vec![value(1, Agg::Sum, "f")],
        ..PivotReport::default()
    };
    let grid = work_out(&data, &report).unwrap();
    assert_eq!(text(&grid)[1..], ["a|1", "b|#N/A", "Grand Total|#N/A"]);
}

#[test]
fn months_follow_the_calendar_and_an_empty_report_has_room() {
    // Catches: months in alphabetical order, and a report with no fields yet taking no cells.
    let data = cache(&["M"], &[&["Mar"], &["Jan"], &["Dec"], &["Feb"]]);
    let mut report = PivotReport {
        rows: vec![0],
        ..PivotReport::default()
    };
    let grid = work_out(&data, &report).unwrap();
    assert_eq!(text(&grid), ["", "Jan", "Feb", "Mar", "Dec", "Grand Total"]);
    report.rows.clear();
    let grid = work_out(&data, &report).unwrap();
    assert_eq!((grid.cells.len(), grid.cells[0].len()), EMPTY_SIZE);
}

#[test]
fn a_hundred_thousand_rows_take_a_moment() {
    // Catches: work that grows with rows times lines (a scan of the source for each cell).
    let mut a = FieldBuilder::new("A".into(), 100_000);
    let mut b = FieldBuilder::new("B".into(), 100_000);
    let mut v = FieldBuilder::new("V".into(), 100_000);
    for i in 0..100_000u32 {
        a.push(PivotValue::Number(f64::from(i % 1000)));
        b.push(PivotValue::Number(f64::from(i % 12)));
        v.push(PivotValue::Number(f64::from(i)));
    }
    let data = PivotCache {
        fields: vec![a.finish(), b.finish(), v.finish()],
        rows: 100_000,
        ..PivotCache::default()
    };
    let report = PivotReport {
        rows: vec![0],
        cols: vec![1],
        values: vec![value(2, Agg::Sum, "f")],
        ..PivotReport::default()
    };
    let t = std::time::Instant::now();
    let grid = work_out(&data, &report).unwrap();
    let took = t.elapsed();
    let last = grid.cells.last().unwrap().last().unwrap();
    assert_eq!(*last, Out::Number(4_999_950_000.0, 0));
    assert!(took.as_secs_f64() < 5.0, "took {took:?} in a debug build");
}

#[test]
fn a_value_shown_as_its_share_of_a_total() {
    // Catches: a share of the wrong total, subtotals and grand totals left as numbers, and a share of nothing as a number.
    let share = |show: ShowAs, rows: &[usize]| {
        let mut report = sum_report(rows, &[2]);
        report.values[0].show = show;
        let mut lines = text(&work_out(&sales(), &report).unwrap());
        for line in &mut lines[2..] {
            let cells = line.split('|').map(|c| match c.parse::<f64>() {
                Ok(n) => format!("{:.1}", n * 100.0),
                Err(_) => c.to_owned(),
            });
            *line = cells.collect::<Vec<_>>().join("|");
        }
        lines.split_off(2)
    };
    assert_eq!(
        share(ShowAs::OfTotal, &[0]),
        [
            "East|22.6|24.1|46.7",
            "West|27.3|26.0|53.3",
            "Grand Total|49.9|50.1|100.0"
        ]
    );
    assert_eq!(
        share(ShowAs::OfRow, &[0]),
        [
            "East|48.4|51.6|100.0",
            "West|51.2|48.8|100.0",
            "Grand Total|49.9|50.1|100.0"
        ]
    );
    assert_eq!(
        share(ShowAs::OfColumn, &[0]),
        [
            "East|45.4|48.1|46.7",
            "West|54.6|51.9|53.3",
            "Grand Total|100.0|100.0|100.0"
        ]
    );
    // A subtotal is a share of the same total as its lines.
    let deep = share(ShowAs::OfColumn, &[0, 1]);
    assert_eq!(
        deep[..3],
        [
            "East|45.4|48.1|46.7",
            "Cards|18.6|19.5|19.0",
            "Loans|26.8|28.6|27.7"
        ]
    );
}

fn along(show: ShowAs, field: usize, item: BaseItem) -> ValueField {
    ValueField {
        show,
        base: Some(ShowBase { field, item }),
        ..value(3, Agg::Sum, "Sum of Sales")
    }
}

#[test]
fn a_running_total_adds_up_along_its_base_field_and_starts_again_under_each_parent() {
    // Catches: a running total that carries on from one region into the next, that counts the total line as one more
    // item, or that runs along the columns when its base field is in rows.
    let mut report = sum_report(&[2], &[0]);
    report.values = vec![along(ShowAs::RunningTotal, 2, BaseItem::Previous)];
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(
        text(&grid)[1..],
        [
            "|East|West|Grand Total",
            "Q1|2100|2530|4630",
            "Q2|4335|4945|9280",
            "Grand Total|||",
        ]
    );
    // The base field in columns runs across.
    report.values = vec![along(ShowAs::RunningTotal, 0, BaseItem::Previous)];
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(
        text(&grid)[2..],
        ["Q1|2100|4630|", "Q2|2235|4650|", "Grand Total|4335|9280|"]
    );
    let mut report = sum_report(&[0, 1], &[]);
    report.values = vec![along(ShowAs::RunningTotal, 1, BaseItem::Previous)];
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(
        text(&grid)[1..],
        [
            "East|",
            "Cards|1765",
            "Loans|4335",
            "West|",
            "Cards|1960",
            "Loans|4945",
            "Grand Total|"
        ]
    );
    // By the outer field: the same product one region on.
    report.values = vec![along(ShowAs::RunningTotal, 0, BaseItem::Previous)];
    let grid = work_out(&sales(), &report).unwrap();
    assert_eq!(
        text(&grid)[1..],
        [
            "East|4335",
            "Cards|1765",
            "Loans|2570",
            "West|9280",
            "Cards|3725",
            "Loans|5555",
            "Grand Total|"
        ]
    );
}

#[test]
fn a_difference_is_from_the_item_before_after_or_named() {
    // Catches: the first line compared with nothing shown as a number, a share off by one hundred percent, a base item
    // that isn't in the data taken for the first, and a base field that is not in the report.
    let lines = |v: ValueField| {
        let mut report = sum_report(&[2], &[0]);
        report.values = vec![v];
        text(&work_out(&sales(), &report).unwrap())[2..].to_vec()
    };
    let item = |s: &str| BaseItem::Item(PivotValue::Text(s.into()));
    assert_eq!(
        lines(along(ShowAs::Difference, 2, BaseItem::Previous)),
        ["Q1|||", "Q2|135|-115|20", "Grand Total|||"]
    );
    assert_eq!(
        lines(along(ShowAs::Difference, 2, BaseItem::Next)),
        ["Q1|-135|115|-20", "Q2|||", "Grand Total|||"]
    );
    assert_eq!(
        lines(along(ShowAs::OfItem, 0, item("West")))[0],
        format!("Q1|{}|1|", 2100.0 / 2530.0)
    );
    assert_eq!(
        lines(along(ShowAs::DifferenceShare, 2, item("Q1")))[1],
        format!(
            "Q2|{}|{}|{}",
            135.0 / 2100.0,
            -115.0 / 2530.0,
            20.0 / 4630.0
        )
    );
    // Where there is nothing to compare, a share is Excel's #NULL!, and a difference counts nothing as none.
    let holes = cache(
        &["Region", "Product", "Quarter", "Sales"],
        &[
            &["East", "Loans", "Q1", "10"],
            &["West", "Loans", "Q2", "4"],
        ],
    );
    for (show, want) in [
        (ShowAs::DifferenceShare, "Q2|#NULL!|#NULL!|-0.6"),
        (ShowAs::Difference, "Q2|-10|4|-6"),
    ] {
        let mut report = sum_report(&[2], &[0]);
        report.values = vec![along(show, 2, BaseItem::Previous)];
        assert_eq!(text(&work_out(&holes, &report).unwrap())[3], want);
    }
    assert_eq!(
        lines(along(ShowAs::Difference, 2, item("Q9")))[0],
        "Q1|#N/A|#N/A|#N/A"
    );
    assert_eq!(
        lines(along(ShowAs::RunningTotal, 1, BaseItem::Previous))[0],
        "Q1|#N/A|#N/A|#N/A"
    );
}

#[test]
fn a_calculated_field_is_worked_out_from_the_sums_of_every_line_totals_included() {
    // Catches: a margin added up instead of worked out again on the total line, a field with a space in its name not
    // found, one calculated field not usable in another, a text column that stops the formula, and a division by
    // nothing that is a number.
    let data = cache(
        &["Region", "Profit", "Net Sales"],
        &[
            &["East", "10", "100"],
            &["East", "30", "100"],
            &["West", "5", "50"],
            &["North", "7", ""],
        ],
    );
    let calc = |name: &str, formula: &str| CalcField {
        name: name.to_owned(),
        formula: formula.to_owned(),
    };
    let data = data.with_calcs(&[
        calc("Margin", "Profit/'Net Sales'"),
        calc("Points", "IFERROR(Margin*100,0)"),
        calc("Lost", "Gone*2"),
    ]);
    assert_eq!(data.columns(), 3);
    let report = PivotReport {
        rows: vec![0],
        values: vec![
            value(3, Agg::Sum, "Sum of Margin"),
            value(4, Agg::Sum, "Sum of Points"),
            value(1, Agg::Sum, "Sum of Profit"),
            value(5, Agg::Sum, "Sum of Lost"),
        ],
        ..PivotReport::default()
    };
    assert_eq!(
        text(&work_out(&data, &report).unwrap())[1..],
        [
            "East|0.2|20|40|#NAME?",
            "North|#DIV/0!|0|7|#NAME?",
            "West|0.1|10|5|#NAME?",
            "Grand Total|0.208|20.8|52|#NAME?",
        ]
    );
}

#[test]
fn numbers_are_cut_into_equal_steps() {
    // Catches: a number on an edge put in the step before, the greatest number left out of the last step, whole numbers
    // labelled as if they had fractions (and the other way round), and what is outside the set ends dropped.
    use crate::pivot_dates::{natural_steps, DateGroup, NumberGroup};
    let ages = cache(
        &["Age", "N"],
        &[
            &["18", "1"],
            &["27", "1"],
            &["28", "1"],
            &["47", "1"],
            &["48", "1"],
            &["70", "1"],
            &["", "1"],
        ],
    );
    let lines = |data: &PivotCache, start, end, by| {
        let steps = NumberGroup { start, end, by };
        let name = data.fields[0].name.clone();
        let data = data.grouped(&[DateGroup::of_numbers(&name, steps)], false);
        let report = PivotReport {
            rows: vec![0],
            values: vec![value(1, Agg::Sum, "Sum of N")],
            grand_row: false,
            ..PivotReport::default()
        };
        text(&work_out(&data, &report).unwrap())[1..].to_vec()
    };
    assert_eq!(natural_steps(&ages.fields[0]), Some((18.0, 70.0, 10.0)));
    assert_eq!(
        lines(&ages, None, None, 10.0),
        ["<18|1", "18-27|2", "28-37|1", "38-47|1", "48-57|1", "68-77|1"]
    );
    assert_eq!(
        lines(&ages, Some(20.0), Some(60.0), 20.0),
        ["<20|2", "20-39|2", "40-60|2", ">60|1"]
    );
    let rates = cache(
        &["Rate", "N"],
        &[&["0.1", "1"], &["0.3", "1"], &["0.35", "1"], &["0.4", "1"]],
    );
    assert_eq!(
        lines(&rates, Some(0.0), None, 0.1),
        ["0.1-0.2|1", "0.3-0.4|3"]
    );
    let none = NumberGroup {
        start: None,
        end: None,
        by: 0.0,
    };
    assert!(none.steps(0.0, 1.0).is_err());
    assert!(NumberGroup { by: 1e-9, ..none }.steps(0.0, 1.0).is_err());
}
