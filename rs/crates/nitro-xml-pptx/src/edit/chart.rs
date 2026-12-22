// SPDX-License-Identifier: MIT
//! Insert > Chart (#1434): a chart made in the editor, with its data. Saved the way PowerPoint saves one: a
//! `p:graphicFrame` pointing at `ppt/charts/chartN.xml`, whose `c:externalData` is an embedded workbook
//! (`ppt/embeddings/Microsoft_Excel_Worksheet*.xlsx`) holding the same numbers, so PowerPoint's Edit Data opens
//! them. The view draws the chart from the saved part, with the renderer every chart in a file goes through.

use nitro_xml_opc::chart::{change_chart, ChartChange, ChartData, CHART_TYPES};
use serde::{Deserialize, Serialize};

/// The chart types Insert > Chart offers.
pub const KINDS: &[&str] = CHART_TYPES;

/// One series: its name (the header cell) and one value per category.
pub use nitro_xml_opc::chart::ChartDataSeries as ChartSeries;

/// What was changed of a chart that came with the file (#1449): its part is rewritten in place on save.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FileChart {
    /// The chart part (`ppt/charts/chart1.xml`).
    pub part: String,
    #[serde(default, skip_serializing_if = "ChartChange::is_empty")]
    pub change: ChartChange,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ChartData>,
}

impl FileChart {
    pub fn is_changed(&self) -> bool {
        !self.change.is_empty() || self.data.is_some()
    }

    /// The part with the changes made. `laid_out`: the sheet of the workbook beside it written for the data.
    pub fn apply(&self, xml: &str, laid_out: Option<&str>) -> Result<String, String> {
        let with_data = match &self.data {
            Some(data) => nitro_xml_opc::chart::set_chart_data(xml, data, laid_out)?,
            None => xml.to_owned(),
        };
        change_chart(&with_data, &self.change)
    }
}

/// Data typed in Edit Data: at least one category and one series, each series one value per category.
pub fn check_data(categories: &[String], series: &[ChartSeries]) -> Result<(), String> {
    if categories.is_empty() || series.is_empty() {
        return Err("a chart needs at least one category and one series".into());
    }
    if categories.len() > 1000 || series.len() > 255 {
        return Err("a chart holds at most 1,000 categories and 255 series".into());
    }
    if let Some(s) = series.iter().find(|s| s.values.len() != categories.len()) {
        return Err(format!(
            "series `{}` has {} values for {} categories",
            s.name,
            s.values.len(),
            categories.len()
        ));
    }
    Ok(())
}

/// A chart inserted this session: its type, title and data (the embedded sheet's A1 block).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewChart {
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<ChartSeries>,
    /// Chart Design: legend, data labels, gridlines and axis titles (its type and title are above).
    #[serde(default, skip_serializing_if = "ChartChange::is_empty")]
    pub look: ChartChange,
}

impl NewChart {
    /// PowerPoint's starting data: four categories of three series, or one series of four quarters for a pie.
    pub fn sample(kind: &str) -> Result<Self, String> {
        if !KINDS.contains(&kind) {
            return Err(format!(
                "unknown chart type `{kind}`; one of {}",
                KINDS.join(", ")
            ));
        }
        let round = matches!(kind, "pie" | "doughnut");
        let (categories, series) = if round {
            (
                ["1st Qtr", "2nd Qtr", "3rd Qtr", "4th Qtr"]
                    .map(str::to_owned)
                    .to_vec(),
                vec![ChartSeries {
                    name: "Sales".into(),
                    values: vec![Some(8.2), Some(3.2), Some(1.4), Some(1.2)],
                }],
            )
        } else {
            let cols = [
                [4.3, 2.5, 3.5, 4.5],
                [2.4, 4.4, 1.8, 2.8],
                [2.0, 2.0, 3.0, 5.0],
            ];
            (
                (1..=4).map(|i| format!("Category {i}")).collect(),
                cols.iter()
                    .enumerate()
                    .map(|(i, v)| ChartSeries {
                        name: format!("Series {}", i + 1),
                        values: v.iter().map(|&x| Some(x)).collect(),
                    })
                    .collect(),
            )
        };
        Ok(Self {
            kind: kind.to_owned(),
            title: Some(if round {
                "Sales".into()
            } else {
                "Chart Title".into()
            }),
            categories,
            series,
            look: ChartChange::default(),
        })
    }

    /// Chart Design's changes on top of what the chart has.
    pub fn restyle(&mut self, change: &ChartChange) {
        if let Some(kind) = &change.kind {
            self.kind = kind.clone();
        }
        if let Some(title) = &change.title {
            self.title = Some(title.clone()).filter(|t| !t.is_empty());
        }
        self.look = self.look.then(&ChartChange {
            kind: None,
            title: None,
            ..change.clone()
        });
    }

    /// The type this module writes; every other one is made from it (`change_chart`).
    fn base(&self) -> &'static str {
        match self.kind.as_str() {
            k if k.starts_with("bar") => "bar",
            "line" => "line",
            "area" => "area",
            "pie" => "pie",
            "doughnut" => "doughnut",
            _ => "column",
        }
    }

    /// Check data from Edit Data: at least one category and one series, each series one value per category.
    pub fn validate(&self) -> Result<(), String> {
        if !KINDS.contains(&self.kind.as_str()) {
            return Err(format!("unknown chart type `{}`", self.kind));
        }
        check_data(&self.categories, &self.series)
    }

    fn round(&self) -> bool {
        matches!(self.base(), "pie" | "doughnut")
    }

    /// The `c:chartSpace` part. `workbook_rel` is the chart part's relationship to its embedded workbook.
    pub fn chart_xml(&self, workbook_rel: &str) -> String {
        let plain = self.base_xml(workbook_rel);
        let change = ChartChange {
            kind: Some(self.kind.clone()).filter(|k| k != self.base()),
            ..self.look.clone()
        };
        if change.is_empty() {
            return plain;
        }
        change_chart(&plain, &change).unwrap_or(plain)
    }

    fn base_xml(&self, workbook_rel: &str) -> String {
        let n = self.categories.len();
        let last = n + 1;
        // A pie or doughnut shows one series: the first.
        let shown = if self.round() {
            &self.series[..1]
        } else {
            &self.series[..]
        };
        let cat_cache: String = self
            .categories
            .iter()
            .enumerate()
            .map(|(i, c)| format!("<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>", esc(c)))
            .collect();
        let cat = format!(
            "<c:cat><c:strRef><c:f>Sheet1!$A$2:$A${last}</c:f><c:strCache><c:ptCount val=\"{n}\"/>{cat_cache}</c:strCache></c:strRef></c:cat>"
        );
        let mut sers = String::new();
        for (k, s) in shown.iter().enumerate() {
            let col = column(k + 1);
            let pts: String = s
                .values
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    v.map(|v| format!("<c:pt idx=\"{i}\"><c:v>{}</c:v></c:pt>", num(v)))
                })
                .collect();
            let tx = format!(
                "<c:tx><c:strRef><c:f>Sheet1!${col}$1</c:f><c:strCache><c:ptCount val=\"1\"/><c:pt idx=\"0\"><c:v>{}</c:v></c:pt></c:strCache></c:strRef></c:tx>",
                esc(&s.name)
            );
            let val = format!(
                "<c:val><c:numRef><c:f>Sheet1!${col}$2:${col}${last}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val=\"{n}\"/>{pts}</c:numCache></c:numRef></c:val>"
            );
            let look = match self.base() {
                "column" | "bar" => format!("<c:spPr>{}</c:spPr><c:invertIfNegative val=\"0\"/>", accent(k)),
                "area" => format!("<c:spPr>{}</c:spPr>", accent(k)),
                "line" => format!(
                    "<c:spPr><a:ln w=\"28575\" cap=\"rnd\">{}<a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"none\"/></c:marker>",
                    accent(k)
                ),
                _ => {
                    let mut d = String::from(
                        "<c:spPr><a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"lt1\"/></a:solidFill></a:ln></c:spPr>",
                    );
                    for i in 0..n {
                        d.push_str(&format!(
                            "<c:dPt><c:idx val=\"{i}\"/><c:bubble3D val=\"0\"/><c:spPr>{}<a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"lt1\"/></a:solidFill></a:ln></c:spPr></c:dPt>",
                            accent(i)
                        ));
                    }
                    d
                }
            };
            let tail = if self.base() == "line" {
                "<c:smooth val=\"0\"/>"
            } else {
                ""
            };
            sers.push_str(&format!(
                "<c:ser><c:idx val=\"{k}\"/><c:order val=\"{k}\"/>{tx}{look}{cat}{val}{tail}</c:ser>"
            ));
        }
        let axes = format!("<c:axId val=\"{AX_CAT}\"/><c:axId val=\"{AX_VAL}\"/>");
        let plot = match self.base() {
            "column" | "bar" => format!(
                "<c:barChart><c:barDir val=\"{}\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{sers}<c:gapWidth val=\"219\"/><c:overlap val=\"-27\"/>{axes}</c:barChart>",
                if self.base() == "bar" { "bar" } else { "col" }
            ),
            "line" => format!(
                "<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{sers}<c:marker val=\"1\"/>{axes}</c:lineChart>"
            ),
            "area" => format!(
                "<c:areaChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{sers}{axes}</c:areaChart>"
            ),
            "pie" => format!("<c:pieChart><c:varyColors val=\"1\"/>{sers}<c:firstSliceAng val=\"0\"/></c:pieChart>"),
            _ => format!(
                "<c:doughnutChart><c:varyColors val=\"1\"/>{sers}<c:firstSliceAng val=\"0\"/><c:holeSize val=\"75\"/></c:doughnutChart>"
            ),
        };
        let axis_xml = if self.round() {
            String::new()
        } else {
            let (cat_pos, val_pos) = if self.base() == "bar" {
                ("l", "b")
            } else {
                ("b", "l")
            };
            format!(
                "<c:catAx><c:axId val=\"{AX_CAT}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{cat_pos}\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{AX_VAL}\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx><c:valAx><c:axId val=\"{AX_VAL}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{val_pos}\"/><c:majorGridlines><c:spPr><a:ln w=\"9525\"><a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"15000\"/><a:lumOff val=\"85000\"/></a:schemeClr></a:solidFill></a:ln></c:spPr></c:majorGridlines><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:spPr><a:ln><a:noFill/></a:ln></c:spPr><c:crossAx val=\"{AX_CAT}\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"between\"/></c:valAx>"
            )
        };
        let (title_xml, deleted) = match self.title.as_deref().filter(|t| !t.is_empty()) {
            Some(t) => (
                format!(
                    "<c:title><c:tx><c:rich><a:bodyPr rot=\"0\" spcFirstLastPara=\"1\" vertOverflow=\"ellipsis\" wrap=\"square\" anchor=\"ctr\" anchorCtr=\"1\"/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"1862\" b=\"0\"><a:solidFill><a:schemeClr val=\"tx1\"><a:lumMod val=\"65000\"/><a:lumOff val=\"35000\"/></a:schemeClr></a:solidFill></a:defRPr></a:pPr><a:r><a:rPr lang=\"en-US\"/><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title>",
                    esc(t)
                ),
                0,
            ),
            None => (String::new(), 1),
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<c:chartSpace {NS}><c:date1904 val=\"0\"/><c:lang val=\"en-US\"/><c:roundedCorners val=\"0\"/><c:chart>{title_xml}<c:autoTitleDeleted val=\"{deleted}\"/><c:plotArea><c:layout/>{plot}{axis_xml}<c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr></c:plotArea><c:legend><c:legendPos val=\"b\"/><c:overlay val=\"0\"/></c:legend><c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart><c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr><c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr/></a:pPr><a:endParaRPr lang=\"en-US\"/></a:p></c:txPr><c:externalData r:id=\"{workbook_rel}\"><c:autoUpdate val=\"0\"/></c:externalData></c:chartSpace>"
        )
    }

    /// The embedded workbook: Sheet1 with the series names across row 1 and the categories down column A.
    pub fn workbook(&self) -> Result<Vec<u8>, String> {
        let mut rows = String::new();
        let head: String = self
            .series
            .iter()
            .enumerate()
            .map(|(k, s)| text_cell(&format!("{}1", column(k + 1)), &s.name))
            .collect();
        rows.push_str(&format!("<row r=\"1\">{head}</row>"));
        for (i, c) in self.categories.iter().enumerate() {
            let r = i + 2;
            let mut cells = text_cell(&format!("A{r}"), c);
            for (k, s) in self.series.iter().enumerate() {
                if let Some(v) = s.values.get(i).copied().flatten() {
                    cells.push_str(&format!(
                        "<c r=\"{}{r}\"><v>{}</v></c>",
                        column(k + 1),
                        num(v)
                    ));
                }
            }
            rows.push_str(&format!("<row r=\"{r}\">{cells}</row>"));
        }
        let dim = format!(
            "A1:{}{}",
            column(self.series.len()),
            self.categories.len() + 1
        );
        let sheet = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"{SML}\" xmlns:r=\"{REL_NS}\"><dimension ref=\"{dim}\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData>{rows}</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/></worksheet>"
        );
        let parts: Vec<(&str, Vec<u8>)> = vec![
            ("[Content_Types].xml", WB_CONTENT_TYPES.as_bytes().to_vec()),
            ("_rels/.rels", WB_ROOT_RELS.as_bytes().to_vec()),
            ("xl/workbook.xml", WB_WORKBOOK.as_bytes().to_vec()),
            ("xl/_rels/workbook.xml.rels", WB_RELS.as_bytes().to_vec()),
            ("xl/styles.xml", WB_STYLES.as_bytes().to_vec()),
            ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
        ];
        nitro_xml_opc::write::new_package(&parts).map_err(|e| e.to_string())
    }
}

/// `A`, `B`, ... `Z`, `AA`, ... for a zero-based column.
fn column(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

fn num(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn text_cell(r: &str, text: &str) -> String {
    format!(
        "<c r=\"{r}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
        esc(text)
    )
}

fn accent(i: usize) -> String {
    format!(
        "<a:solidFill><a:schemeClr val=\"accent{}\"/></a:solidFill>",
        i % 6 + 1
    )
}

const NS: &str = "xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
const AX_CAT: u32 = 500_000_001;
const AX_VAL: u32 = 500_000_002;
const SML: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Content type of a chart part, and the relationship types a slide and a chart use.
pub const CHART_CT: &str = "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
pub const CHART_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart";
pub const PACKAGE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/package";
pub const XLSX_CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
pub const CHART_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";

const WB_CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/></Types>";
const WB_ROOT_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";
const WB_WORKBOOK: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><bookViews><workbookView/></bookViews><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>";
const WB_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>";
const WB_STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_column_letters_past_z() {
        // Catches: series past the 26th written to a wrong column (the chart's formulas then miss the data).
        assert_eq!(column(0), "A");
        assert_eq!(column(25), "Z");
        assert_eq!(column(26), "AA");
        assert_eq!(column(701), "ZZ");
        assert_eq!(column(702), "AAA");
    }
}
