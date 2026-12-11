// SPDX-License-Identifier: MIT
//! Print setup of one sheet as the Page Layout tab reads and writes it.
//!
//! A sheet keeps the four elements that carry its print setup as the source wrote them: `pageSetUpPr` (inside
//! `sheetPr`), `printOptions`, `pageMargins` and `pageSetup`. An edit changes only the attributes it owns, so an unknown
//! attribute (a printer settings `r:id`, `horizontalDpi`, `firstPageNumber`) is carried as it was; a sheet nobody edited
//! is copied from the source untouched. The print area and the print titles are sheet-scoped defined names
//! (`_xlnm.Print_Area`, `_xlnm.Print_Titles`) and live in the workbook's name list.
//!
//! Nothing here defaults a value the file got wrong: a malformed attribute reads as unknown (`None`), and an edit that
//! would need it refuses.

use nitro_xml_opc::edit::EditError;
use serde_json::{json, Value};

use crate::address::{column_label, parse_range, MAX_COL, MAX_ROW};
use crate::edit::sheet_refs::quote_sheet;
use crate::model::{ActiveWorksheet, CellRange, DefinedName, WorkbookSlice};
use crate::print::attr;

/// The built-in names a sheet's print area and print titles are stored under.
pub const PRINT_AREA: &str = "_xlnm.Print_Area";
pub const PRINT_TITLES: &str = "_xlnm.Print_Titles";

/// `paperSize` codes of the Size menu, with the names Excel gives them.
pub const PAPER_SIZES: &[(u32, &str)] = &[
    (1, "Letter"),
    (3, "Tabloid"),
    (5, "Legal"),
    (8, "A3"),
    (9, "A4"),
];

/// Codes of the refusals the Page Layout ops raise; the code leads the message (`code: message`).
pub const PAGE_LAYOUT_REFUSAL_CODES: &[&str] = &[
    "page_orientation_invalid",
    "page_size_invalid",
    "page_margins_invalid",
    "page_scale_invalid",
    "page_fit_invalid",
    "page_option_invalid",
    "page_layout_invalid",
    "page_layout_unreadable",
    "print_area_invalid",
    "print_titles_invalid",
];

/// Largest page count Excel takes for fit to width / height.
pub const MAX_FIT_PAGES: u32 = 32_767;

const NORMAL: [f64; 6] = [0.7, 0.7, 0.75, 0.75, 0.3, 0.3];
const WIDE: [f64; 6] = [1.0, 1.0, 1.0, 1.0, 0.5, 0.5];
const NARROW: [f64; 6] = [0.25, 0.25, 0.75, 0.75, 0.3, 0.3];
const MARGIN_ATTRS: [&str; 6] = ["left", "right", "top", "bottom", "header", "footer"];

pub fn refused(code: &'static str, message: impl Into<String>) -> EditError {
    EditError::refused(code, message)
}

/// The Margins menu's presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarginPreset {
    Normal,
    Wide,
    Narrow,
}

impl MarginPreset {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "normal" => Some(Self::Normal),
            "wide" => Some(Self::Wide),
            "narrow" => Some(Self::Narrow),
            _ => None,
        }
    }

    fn values(self) -> [f64; 6] {
        match self {
            Self::Normal => NORMAL,
            Self::Wide => WIDE,
            Self::Narrow => NARROW,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Wide => "wide",
            Self::Narrow => "narrow",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Portrait,
    Landscape,
}

/// What one `setPageLayout` changes; `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayoutPatch {
    pub orientation: Option<Orientation>,
    pub paper_size: Option<u32>,
    pub margins: Option<MarginPreset>,
    pub scale: Option<u32>,
    pub fit_width: Option<u32>,
    pub fit_height: Option<u32>,
    pub grid_lines: Option<bool>,
    pub headings: Option<bool>,
}

impl LayoutPatch {
    /// Read the arguments of a `setPageLayout`: every key is checked, an unknown one is refused.
    pub fn from_args(args: &Value) -> Result<Self, EditError> {
        let map = args.as_object().ok_or_else(|| {
            refused(
                "page_layout_invalid",
                "setPageLayout takes an object of settings",
            )
        })?;
        let mut patch = Self::default();
        for (key, value) in map {
            match key.as_str() {
                "sheet" => {}
                "orientation" => {
                    patch.orientation = Some(match value.as_str() {
                        Some("portrait") => Orientation::Portrait,
                        Some("landscape") => Orientation::Landscape,
                        _ => {
                            return Err(refused(
                                "page_orientation_invalid",
                                format!("Orientation must be portrait or landscape, not {value}."),
                            ))
                        }
                    })
                }
                "paperSize" => {
                    let code = whole(value).filter(|c| PAPER_SIZES.iter().any(|(n, _)| n == c));
                    patch.paper_size = Some(code.ok_or_else(|| {
                        refused(
                            "page_size_invalid",
                            format!(
                                "Paper size {value} is not one this editor sets (Letter, Legal, A4, A3 or Tabloid)."
                            ),
                        )
                    })?);
                }
                "margins" => {
                    patch.margins = Some(value.as_str().and_then(MarginPreset::parse).ok_or_else(
                        || {
                            refused(
                                "page_margins_invalid",
                                format!("Margins must be normal, wide or narrow, not {value}."),
                            )
                        },
                    )?)
                }
                "scale" => {
                    patch.scale = Some(whole(value).filter(|s| (10..=400).contains(s)).ok_or_else(
                        || {
                            refused(
                                "page_scale_invalid",
                                format!(
                                    "Scale must be a whole number from 10 to 400, not {value}."
                                ),
                            )
                        },
                    )?)
                }
                "fitWidth" | "fitHeight" => {
                    let pages = whole(value)
                        .filter(|p| *p <= MAX_FIT_PAGES)
                        .ok_or_else(|| {
                            refused(
                                "page_fit_invalid",
                                format!(
                                    "{key} must be a whole number of pages from 0 (automatic) to {MAX_FIT_PAGES}, not {value}."
                                ),
                            )
                        })?;
                    if key == "fitWidth" {
                        patch.fit_width = Some(pages);
                    } else {
                        patch.fit_height = Some(pages);
                    }
                }
                "gridLinesPrint" | "headingsPrint" => {
                    let on = value.as_bool().ok_or_else(|| {
                        refused(
                            "page_option_invalid",
                            format!("{key} must be true or false, not {value}."),
                        )
                    })?;
                    if key == "gridLinesPrint" {
                        patch.grid_lines = Some(on);
                    } else {
                        patch.headings = Some(on);
                    }
                }
                other => {
                    return Err(refused(
                        "page_layout_invalid",
                        format!("setPageLayout has no setting `{other}`."),
                    ))
                }
            }
        }
        if patch == Self::default() {
            return Err(refused(
                "page_layout_invalid",
                "setPageLayout names no setting to change.",
            ));
        }
        if patch.scale.is_some() && (patch.fit_width.is_some() || patch.fit_height.is_some()) {
            return Err(refused(
                "page_layout_invalid",
                "Scale and fit to pages cannot be set together: setting one clears the other.",
            ));
        }
        Ok(patch)
    }
}

fn whole(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|n| u32::try_from(n).ok())
}

/// One sheet's print setup elements, each as a normalised `<name attr="v" .../>` tag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageLayout {
    /// `sheetPr/pageSetUpPr`.
    pub page_set_up_pr: Option<String>,
    pub print_options: Option<String>,
    pub page_margins: Option<String>,
    pub page_setup: Option<String>,
    /// An edit changed it: a save writes these tags in place of the source's.
    pub authored: bool,
}

/// The opening tag of `chunk` (an element's XML) with every attribute value double-quoted and the tag self-closed.
fn normal_tag(chunk: &str) -> Option<String> {
    let rest = chunk.strip_prefix('<')?;
    let name_end = rest.find(|c: char| c.is_whitespace() || c == '/' || c == '>')?;
    let mut out = format!("<{}", &rest[..name_end]);
    let mut chars = rest[name_end..].chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        match chars.peek() {
            None => return None,
            Some('/') | Some('>') => break,
            Some(_) => {}
        }
        let mut name = String::new();
        while let Some(c) = chars.next_if(|c| *c != '=' && !c.is_whitespace()) {
            name.push(c);
        }
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        chars.next_if_eq(&'=')?;
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let quote = chars.next_if(|c| *c == '"' || *c == '\'')?;
        let mut value = String::new();
        loop {
            let c = chars.next()?;
            if c == quote {
                break;
            }
            value.push(c);
        }
        let value = if quote == '\'' {
            value.replace('"', "&quot;")
        } else {
            value
        };
        out.push_str(&format!(" {name}=\"{value}\""));
    }
    out.push_str("/>");
    Some(out)
}

/// `tag` with attribute `name` set to `value`, or removed for `None`; every other byte stays.
fn set_attr(tag: &str, name: &str, value: Option<&str>) -> String {
    let needle = format!(" {name}=\"");
    if let Some(at) = tag.find(&needle) {
        let from = at + needle.len();
        if let Some(len) = tag[from..].find('"') {
            return match value {
                Some(v) => format!("{}{v}{}", &tag[..from], &tag[from + len..]),
                None => format!("{}{}", &tag[..at], &tag[from + len + 1..]),
            };
        }
    }
    match value {
        Some(v) => {
            let head = tag.strip_suffix("/>").unwrap_or(tag).trim_end();
            format!("{head} {name}=\"{v}\"/>")
        }
        None => tag.to_owned(),
    }
}

fn has_attrs(tag: &str) -> bool {
    tag.contains("=\"")
}

/// Apply `edits` to the tag in `slot` (created from `base` when absent). An element left without attributes is dropped
/// when `drop_empty`.
fn edit_tag(
    slot: &mut Option<String>,
    base: &str,
    edits: &[(&str, Option<String>)],
    drop_empty: bool,
) {
    let mut tag = slot.take().unwrap_or_else(|| base.to_owned());
    for (name, value) in edits {
        tag = set_attr(&tag, name, value.as_deref());
    }
    *slot = (!drop_empty || has_attrs(&tag)).then_some(tag);
}

/// A boolean attribute: absent is `false`, `None` for a value that is not a boolean.
fn flag_attr(tag: Option<&str>, name: &str) -> Option<bool> {
    match tag.and_then(|t| attr(t, name)) {
        None => Some(false),
        Some("1" | "true") => Some(true),
        Some("0" | "false") => Some(false),
        Some(_) => None,
    }
}

/// A whole-number attribute: `Ok(None)` when absent, `Err` for a value that is not one.
fn count_attr(tag: Option<&str>, name: &str) -> Result<Option<u32>, String> {
    match tag.and_then(|t| attr(t, name)) {
        None => Ok(None),
        Some(v) => v
            .trim()
            .parse::<u32>()
            .map(Some)
            .map_err(|_| format!("{name}=\"{v}\" is not a whole number")),
    }
}

impl PageLayout {
    /// The print setup elements among the direct children of a worksheet's XML (the whole part, or the part without its
    /// `sheetData`).
    pub fn read(shell_xml: &str) -> Self {
        let mut out = Self::default();
        for (name, chunk) in crate::write::fragments::direct_child_xml(shell_xml) {
            let slot = match name.as_str() {
                "sheetPr" => {
                    if out.page_set_up_pr.is_none() {
                        out.page_set_up_pr = chunk
                            .find("<pageSetUpPr")
                            .and_then(|at| normal_tag(&chunk[at..]));
                    }
                    continue;
                }
                "printOptions" => &mut out.print_options,
                "pageMargins" => &mut out.page_margins,
                "pageSetup" => &mut out.page_setup,
                _ => continue,
            };
            if slot.is_none() {
                *slot = normal_tag(&chunk);
            }
        }
        out
    }

    pub fn orientation(&self) -> Result<Orientation, String> {
        match self
            .page_setup
            .as_deref()
            .and_then(|t| attr(t, "orientation"))
        {
            None | Some("default" | "portrait") => Ok(Orientation::Portrait),
            Some("landscape") => Ok(Orientation::Landscape),
            Some(v) => Err(format!("orientation=\"{v}\"")),
        }
    }

    /// `Ok(Letter)` when the file names no paper.
    pub fn paper_size(&self) -> Result<u32, String> {
        count_attr(self.page_setup.as_deref(), "paperSize").map(|c| c.unwrap_or(1))
    }

    /// The print scale in percent; 100 when the file names none.
    pub fn scale(&self) -> Result<u32, String> {
        count_attr(self.page_setup.as_deref(), "scale").map(|c| c.unwrap_or(100))
    }

    pub fn grid_lines(&self) -> Option<bool> {
        flag_attr(self.print_options.as_deref(), "gridLines")
    }

    pub fn headings(&self) -> Option<bool> {
        flag_attr(self.print_options.as_deref(), "headings")
    }

    /// Fit to page is on (`pageSetUpPr@fitToPage`).
    pub fn fit_to_page(&self) -> Option<bool> {
        flag_attr(self.page_set_up_pr.as_deref(), "fitToPage")
    }

    /// `(pages wide, pages tall)` the sheet is fitted to, 0 for automatic; `(0, 0)` while fit to page is off.
    pub fn fit_pages(&self) -> Result<(u32, u32), String> {
        if !self
            .fit_to_page()
            .ok_or_else(|| "fitToPage is not a boolean".to_owned())?
        {
            return Ok((0, 0));
        }
        let tag = self.page_setup.as_deref();
        Ok((
            count_attr(tag, "fitToWidth")?.unwrap_or(1),
            count_attr(tag, "fitToHeight")?.unwrap_or(1),
        ))
    }

    /// The six margins (left, right, top, bottom, header, footer) in inches; Excel's Normal when no element is there.
    pub fn margins(&self) -> Option<[f64; 6]> {
        let Some(tag) = self.page_margins.as_deref() else {
            return Some(NORMAL);
        };
        let mut out = [0.0; 6];
        for (slot, name) in out.iter_mut().zip(MARGIN_ATTRS) {
            *slot = attr(tag, name)?
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n >= 0.0)?;
        }
        Some(out)
    }

    fn margin_preset(&self) -> Option<MarginPreset> {
        let have = self.margins()?;
        [
            MarginPreset::Normal,
            MarginPreset::Wide,
            MarginPreset::Narrow,
        ]
        .into_iter()
        .find(|p| {
            p.values()
                .iter()
                .zip(have)
                .all(|(a, b)| (a - b).abs() < 1e-6)
        })
    }

    fn set_fit_to_page(&mut self, on: bool) {
        edit_tag(
            &mut self.page_set_up_pr,
            "<pageSetUpPr/>",
            &[("fitToPage", on.then(|| "1".to_owned()))],
            true,
        );
    }

    /// Apply one edit. Excel's rules: Width and Height turn fit to page on (both Automatic turns it off), Scale turns it
    /// off, and the other setting of the pair is kept.
    pub fn apply(&mut self, patch: &LayoutPatch) -> Result<(), EditError> {
        // Read what the fit change builds on before anything is written, so a refusal leaves the sheet as it was.
        let fit = if patch.fit_width.is_some() || patch.fit_height.is_some() {
            let (w, h) = self.fit_pages().map_err(|why| {
                refused(
                    "page_layout_unreadable",
                    format!("The sheet's fit to page settings cannot be read ({why}), so they cannot be changed."),
                )
            })?;
            Some((patch.fit_width.unwrap_or(w), patch.fit_height.unwrap_or(h)))
        } else {
            None
        };
        if let Some(o) = patch.orientation {
            let name = match o {
                Orientation::Portrait => "portrait",
                Orientation::Landscape => "landscape",
            };
            edit_tag(
                &mut self.page_setup,
                "<pageSetup/>",
                &[("orientation", Some(name.to_owned()))],
                false,
            );
        }
        if let Some(code) = patch.paper_size {
            edit_tag(
                &mut self.page_setup,
                "<pageSetup/>",
                &[("paperSize", Some(code.to_string()))],
                false,
            );
        }
        if let Some(preset) = patch.margins {
            let edits: Vec<(&str, Option<String>)> = MARGIN_ATTRS
                .iter()
                .zip(preset.values())
                .map(|(name, v)| (*name, Some(v.to_string())))
                .collect();
            edit_tag(&mut self.page_margins, "<pageMargins/>", &edits, false);
        }
        if let Some(percent) = patch.scale {
            edit_tag(
                &mut self.page_setup,
                "<pageSetup/>",
                &[("scale", (percent != 100).then(|| percent.to_string()))],
                false,
            );
            self.set_fit_to_page(false);
        }
        if let Some((w, h)) = fit {
            if w == 0 && h == 0 {
                self.set_fit_to_page(false);
            } else {
                self.set_fit_to_page(true);
                // 1 is the schema default for both, so it is left out.
                edit_tag(
                    &mut self.page_setup,
                    "<pageSetup/>",
                    &[
                        ("fitToWidth", (w != 1).then(|| w.to_string())),
                        ("fitToHeight", (h != 1).then(|| h.to_string())),
                    ],
                    false,
                );
            }
        }
        for (name, on) in [
            ("gridLines", patch.grid_lines),
            ("headings", patch.headings),
        ] {
            if let Some(on) = on {
                edit_tag(
                    &mut self.print_options,
                    "<printOptions/>",
                    &[(name, on.then(|| "1".to_owned()))],
                    true,
                );
            }
        }
        self.authored = true;
        Ok(())
    }

    /// The state the Page Layout controls show. A value the file holds that cannot be read is `null`, never a default.
    fn state(&self) -> Value {
        let (margin, custom) = match (self.margin_preset(), self.margins()) {
            (Some(p), _) => (Some(p.name()), None),
            (None, Some(m)) => (Some("custom"), Some(json!([m[0], m[1], m[2], m[3]]))),
            (None, None) => (None, None),
        };
        let fit = self.fit_pages().ok();
        json!({
            "o": self.orientation().ok().map(|o| if o == Orientation::Landscape { "l" } else { "p" }),
            "p": self.paper_size().ok(),
            "m": margin,
            "mv": custom,
            "fw": fit.map(|f| f.0),
            "fh": fit.map(|f| f.1),
            "s": self.scale().ok(),
            "gp": self.grid_lines(),
            "hp": self.headings(),
        })
    }

    /// Save: put this sheet's print setup tags in the sheet's carried children (`grouped` by element name).
    pub fn rewrite(&self, grouped: &mut std::collections::HashMap<String, Vec<String>>) {
        for (name, tag) in [
            ("printOptions", &self.print_options),
            ("pageMargins", &self.page_margins),
            ("pageSetup", &self.page_setup),
        ] {
            match tag {
                Some(tag) => {
                    grouped.insert(name.to_owned(), vec![tag.clone()]);
                }
                None => {
                    grouped.remove(name);
                }
            }
        }
        let carried = grouped.remove("sheetPr").unwrap_or_default();
        if let Some(xml) = rewrite_sheet_pr(
            carried.first().map(String::as_str),
            self.page_set_up_pr.as_deref(),
        ) {
            grouped.insert("sheetPr".to_owned(), vec![xml]);
        }
    }

    pub fn to_snap(&self) -> Value {
        json!({
            "pageSetUpPr": self.page_set_up_pr,
            "printOptions": self.print_options,
            "pageMargins": self.page_margins,
            "pageSetup": self.page_setup,
            "authored": self.authored,
        })
    }

    pub fn from_snap(v: &Value) -> Result<Self, String> {
        let tag = |key: &str| -> Result<Option<String>, String> {
            match v.get(key) {
                Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.clone())),
                _ => Err(format!("snapshot pageLayout.{key} is not a string or null")),
            }
        };
        Ok(Self {
            page_set_up_pr: tag("pageSetUpPr")?,
            print_options: tag("printOptions")?,
            page_margins: tag("pageMargins")?,
            page_setup: tag("pageSetup")?,
            authored: v
                .get("authored")
                .and_then(Value::as_bool)
                .ok_or("snapshot pageLayout.authored is not a boolean")?,
        })
    }
}

/// `sheetPr` with its `pageSetUpPr` replaced by `tag` (or dropped for `None`); the other children and the attributes
/// stay as carried. `None` back means the part needs no `sheetPr` at all.
fn rewrite_sheet_pr(carried: Option<&str>, tag: Option<&str>) -> Option<String> {
    let Some(xml) = carried else {
        return tag.map(|t| format!("<sheetPr>{t}</sheetPr>"));
    };
    let mut kept = xml.to_owned();
    if let Some(at) = kept.find("<pageSetUpPr") {
        let open_end = kept[at..].find('>').map(|i| at + i + 1);
        if let Some(open_end) = open_end {
            let end = if kept[..open_end].ends_with("/>") {
                open_end
            } else {
                kept[open_end..]
                    .find("</pageSetUpPr>")
                    .map_or(open_end, |i| open_end + i + "</pageSetUpPr>".len())
            };
            kept.replace_range(at..end, "");
        }
    }
    let Some(tag) = tag else {
        let bare =
            kept.trim_end_matches("/>").trim() == "<sheetPr" || kept == "<sheetPr></sheetPr>";
        return (!bare).then_some(kept);
    };
    if let Some(head) = kept.strip_suffix("/>") {
        return Some(format!("{head}>{tag}</sheetPr>"));
    }
    // `pageSetUpPr` is the last child of `sheetPr`.
    let close = kept.rfind("</sheetPr>")?;
    kept.insert_str(close, tag);
    Some(kept)
}

fn find_name(names: &[DefinedName], name: &str, sheet: u32) -> Option<usize> {
    names
        .iter()
        .position(|n| n.name == name && n.local_sheet == Some(sheet))
}

/// `$A$1:$C$10`, `$1:$3` for whole rows, `$A:$C` for whole columns, `$B$2` for one cell.
fn absolute_ref(range: &CellRange) -> String {
    let (a, b) = (&range.start, &range.end);
    let whole_rows = a.col == 0 && b.col == MAX_COL;
    let whole_cols = a.row == 0 && b.row == MAX_ROW;
    let cell = |c: &crate::model::CellAddress| format!("${}${}", column_label(c.col), c.row + 1);
    if whole_rows && !whole_cols {
        format!("${}:${}", a.row + 1, b.row + 1)
    } else if whole_cols && !whole_rows {
        format!("${}:${}", column_label(a.col), column_label(b.col))
    } else if a == b {
        cell(a)
    } else {
        format!("{}:{}", cell(a), cell(b))
    }
}

fn put_name(names: &mut Vec<DefinedName>, name: &str, sheet: u32, formula: Option<String>) {
    match (find_name(names, name, sheet), formula) {
        (Some(at), Some(f)) => names[at].formula = f,
        (Some(at), None) => {
            names.remove(at);
        }
        (None, Some(f)) => names.push(DefinedName {
            name: name.to_owned(),
            formula: f,
            local_sheet: Some(sheet),
            hidden: None,
            comment: None,
        }),
        (None, None) => {}
    }
}

fn sheet_name(sheets: &[String], sheet: u32) -> Result<&str, EditError> {
    sheets
        .get(sheet as usize)
        .map(String::as_str)
        .ok_or_else(|| refused("page_layout_invalid", format!("No sheet at index {sheet}.")))
}

/// Make `range` the print area of `sheet` (replacing any), or clear it for `None`.
pub fn set_print_area(
    names: &mut Vec<DefinedName>,
    sheets: &[String],
    sheet: u32,
    range: Option<&CellRange>,
) -> Result<(), EditError> {
    let qualifier = quote_sheet(sheet_name(sheets, sheet)?);
    put_name(
        names,
        PRINT_AREA,
        sheet,
        range.map(|r| format!("{qualifier}!{}", absolute_ref(r))),
    );
    Ok(())
}

/// The print area `text` (`A1:C10`) names; one range inside the sheet or a refusal.
pub fn parse_print_area(text: &str) -> Result<CellRange, EditError> {
    parse_range(text)
        .filter(|r| r.end.row <= MAX_ROW && r.end.col <= MAX_COL)
        .ok_or_else(|| {
            refused(
                "print_area_invalid",
                format!(
                    "`{text}` is not one range of cells; a print area is one range such as A1:D20."
                ),
            )
        })
}

fn is_rows_ref(range_text: &str) -> bool {
    let bare = range_text.replace('$', "");
    let parts: Vec<&str> = bare.split(':').collect();
    matches!(parts.len(), 1 | 2)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The parts of a `Print_Titles` formula (`'S'!$A:$A,'S'!$1:$2`), split at the commas outside quotes.
fn formula_parts(formula: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, c) in formula.char_indices() {
        match c {
            '\'' => quoted = !quoted,
            ',' if !quoted => {
                parts.push(&formula[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&formula[start..]);
    parts
}

fn part_range(part: &str) -> &str {
    part.rfind('!').map_or(part, |at| &part[at + 1..])
}

/// The rows the sheet repeats at the top (`$1:$2`), when it has print titles with a rows part.
pub fn title_rows(names: &[DefinedName], sheet: u32) -> Option<String> {
    let at = find_name(names, PRINT_TITLES, sheet)?;
    formula_parts(&names[at].formula)
        .into_iter()
        .map(part_range)
        .find(|r| is_rows_ref(r))
        .map(str::to_owned)
}

/// Rows `text` names (`1:2`, `$1:$2`, `3`, or qualified with this sheet), as 1-based first and last. Anything that is not
/// whole rows of this sheet is refused.
pub fn parse_title_rows(text: &str, sheet_name: &str) -> Result<(u32, u32), EditError> {
    let bad = || {
        refused(
            "print_titles_invalid",
            format!("`{text}` is not whole rows; print titles are rows such as 1:2 or $1:$2."),
        )
    };
    let trimmed = text.trim();
    let body = match crate::names::split_qualifier(trimmed) {
        Ok(Some((qualifier, rest))) => {
            if qualifier.to_lowercase() != sheet_name.to_lowercase() {
                return Err(refused(
                    "print_titles_invalid",
                    format!("Print titles must be rows of this sheet, not of {qualifier}."),
                ));
            }
            rest
        }
        Ok(None) => trimmed,
        Err(_) => return Err(bad()),
    };
    if !is_rows_ref(body) {
        return Err(bad());
    }
    let bare = body.replace('$', "");
    let mut rows = bare.split(':').map(|p| p.parse::<u32>());
    let first = rows.next().and_then(Result::ok).ok_or_else(bad)?;
    let last = match rows.next() {
        Some(r) => r.map_err(|_| bad())?,
        None => first,
    };
    let (first, last) = (first.min(last), first.max(last));
    if first == 0 || last > MAX_ROW + 1 {
        return Err(refused(
            "print_titles_invalid",
            format!(
                "`{text}` is outside the sheet's rows (1 to {}).",
                MAX_ROW + 1
            ),
        ));
    }
    Ok((first, last))
}

/// Repeat rows `rows` (1-based first and last) at the top of every page of `sheet`, or stop repeating rows for `None`.
/// Columns the sheet already repeats at the left stay.
pub fn set_title_rows(
    names: &mut Vec<DefinedName>,
    sheets: &[String],
    sheet: u32,
    rows: Option<(u32, u32)>,
) -> Result<(), EditError> {
    let qualifier = quote_sheet(sheet_name(sheets, sheet)?);
    let mut parts: Vec<String> = match find_name(names, PRINT_TITLES, sheet) {
        Some(at) => formula_parts(&names[at].formula)
            .into_iter()
            .filter(|p| !is_rows_ref(part_range(p)))
            .map(str::to_owned)
            .collect(),
        None => Vec::new(),
    };
    if let Some((first, last)) = rows {
        parts.push(format!("{qualifier}!${first}:${last}"));
    }
    put_name(
        names,
        PRINT_TITLES,
        sheet,
        (!parts.is_empty()).then(|| parts.join(",")),
    );
    Ok(())
}

/// The loader lifts each sheet's print area out of the names into its page setup. The editor keeps it among the names
/// instead, so a rebuilt workbook part still writes it and an undo restores it.
pub fn unlift_print_areas(workbook: &mut WorkbookSlice) {
    let mut areas = Vec::new();
    for (index, stub) in workbook.sheets.iter_mut().enumerate() {
        if let Some(area) = stub.page_setup.take().and_then(|p| p.print_area) {
            areas.push((index, quote_sheet(&stub.name), area));
        }
    }
    for (index, qualifier, area) in areas {
        put_name(
            &mut workbook.defined_names,
            PRINT_AREA,
            index as u32,
            Some(format!("{qualifier}!{}", absolute_ref(&area))),
        );
    }
}

/// What the Page Layout tab's controls show for sheet `index`, as the JSON the chrome carries on the active tab.
pub fn chrome_state(sheet: &ActiveWorksheet, names: &[DefinedName], index: u32) -> String {
    let mut state = sheet.page_layout.state();
    if let Some(map) = state.as_object_mut() {
        map.insert(
            "pa".into(),
            json!(find_name(names, PRINT_AREA, index).is_some()),
        );
        map.insert("pt".into(), json!(title_rows(names, index)));
    }
    state.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_edits_keep_every_other_attribute_and_prefix() {
        // Catches: an edit that rebuilds the tag from the attributes it knows and drops the printer-settings
        // relationship (`r:id`) or an attribute from a newer Excel.
        let src =
            r#"<pageSetup paperSize="9" scale="85" horizontalDpi="600" r:id="rId1" xr:uid="{A}"/>"#;
        let mut slot = Some(normal_tag(src).unwrap());
        edit_tag(
            &mut slot,
            "<pageSetup/>",
            &[("orientation", Some("landscape".into())), ("scale", None)],
            false,
        );
        let tag = slot.unwrap();
        assert!(
            tag.contains(r#"r:id="rId1""#) && tag.contains(r#"xr:uid="{A}""#),
            "{tag}"
        );
        assert!(
            tag.contains(r#"horizontalDpi="600""#) && tag.contains(r#"paperSize="9""#),
            "{tag}"
        );
        assert!(
            tag.contains(r#"orientation="landscape""#) && !tag.contains("scale"),
            "{tag}"
        );
    }

    #[test]
    fn single_quoted_and_open_close_tags_are_normalised() {
        // Catches: a single-quoted attribute or an `<x></x>` element being edited as if absent, which would write a
        // duplicate attribute or an unclosed tag.
        assert_eq!(
            normal_tag("<printOptions gridLines='1'></printOptions>").unwrap(),
            r#"<printOptions gridLines="1"/>"#
        );
        let mut layout = PageLayout {
            print_options: normal_tag("<printOptions gridLines='1'></printOptions>"),
            ..PageLayout::default()
        };
        layout
            .apply(&LayoutPatch {
                grid_lines: Some(false),
                ..LayoutPatch::default()
            })
            .unwrap();
        assert_eq!(
            layout.print_options, None,
            "an empty printOptions is dropped"
        );
    }

    #[test]
    fn title_rows_keep_columns_and_quote_the_sheet() {
        // Catches: setting print titles wiping the columns repeated at the left, or an unquoted sheet name with a space.
        let sheets = vec!["Sheet 1".to_owned()];
        let mut names = vec![DefinedName {
            name: PRINT_TITLES.into(),
            formula: "'Sheet 1'!$A:$A,'Sheet 1'!$1:$1".into(),
            local_sheet: Some(0),
            hidden: None,
            comment: None,
        }];
        set_title_rows(&mut names, &sheets, 0, Some((2, 3))).unwrap();
        assert_eq!(names[0].formula, "'Sheet 1'!$A:$A,'Sheet 1'!$2:$3");
        set_title_rows(&mut names, &sheets, 0, None).unwrap();
        assert_eq!(names[0].formula, "'Sheet 1'!$A:$A");
        assert_eq!(title_rows(&names, 0), None);
    }
}
