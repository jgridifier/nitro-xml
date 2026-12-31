// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/layout/input.ts; changes listed in PROVENANCE.md.

use crate::picture_look::PictureLook;
use serde::{Deserialize, Serialize, Serializer};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutChart {
    pub label: String,
    #[serde(default)]
    pub svg: Option<String>,
    /// Package part for ChartSpace lookup; omitted from layout IR (see [`Serialize`]).
    #[serde(rename = "partName", default, skip_serializing)]
    pub part_name: Option<String>,
}

impl Serialize for LayoutChart {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::ser::SerializeStruct;
        let field_count = 1 + usize::from(self.svg.is_some());
        let mut state = serializer.serialize_struct("LayoutChart", field_count)?;
        state.serialize_field("label", &self.label)?;
        if let Some(svg) = &self.svg {
            state.serialize_field("svg", svg)?;
        }
        state.end()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutObject {
    pub part_name: String,
    pub content_type: String,
    pub width_px: f64,
    pub height_px: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chart: Option<LayoutChart>,
    /// Picture description for assistive tech (`wp:docPr@descr`, else `@title`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_text: Option<String>,
    /// Marked decorative (`a16:decorative`): hidden from assistive tech.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decorative: bool,
    /// Cropped, turned or mirrored: `width_px` and `height_px` are then the room it covers, and this is its own box.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<LayoutLook>,
    /// An equation (#1441), drawn built up from this layout rather than from a part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub math: Option<LayoutMath>,
}

/// The box of a picture in the line, before it is turned.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutLook {
    pub width_px: f64,
    pub height_px: f64,
    #[serde(flatten)]
    pub look: PictureLook,
}

/// An equation laid out for the page: `svg` is `width_px` by `height_px`, its baseline `descent_px` above its bottom.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutMath {
    pub svg: String,
    pub descent_px: f64,
    /// The equation as linear text, for assistive tech.
    pub linear: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutFloat {
    pub part_name: String,
    pub content_type: String,
    pub width_px: f64,
    pub height_px: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relative_from_h: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_h: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_x_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relative_from_v: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align_v: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_y_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind_text: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<String>,
    /// Picture description for assistive tech (`wp:docPr@descr`, else `@title`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_text: Option<String>,
    /// Marked decorative (`a16:decorative`): hidden from assistive tech.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decorative: bool,
    /// Cropped, turned or mirrored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<PictureLook>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ListMarker {
    pub length: usize,
    pub alignment: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutRun {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_length: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_scale_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ligatures: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character_spacing_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kerning_threshold_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub break_after: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub object: Option<LayoutObject>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synthetic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker: Option<ListMarker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    /// Space-joined ids of the comments anchored on this text (comment pane linking).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_ids: Option<String>,
    /// CSS colour of the comment highlight behind this text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_caps: Option<bool>,
    /// Hidden text that is shown with the formatting marks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vanish: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub double_strike: Option<bool>,
}

pub type TabLeader = String;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTabStop {
    pub pos_px: f64,
    pub align: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leader: Option<TabLeader>,
    /// Text set to this stop goes past the margin when the stop is past it, as in Word.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub past_margin: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBorder {
    pub width_px: f64,
    pub style: String,
    pub color: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutParagraphBorder {
    pub width_px: f64,
    pub style: String,
    pub color: String,
    pub space_px: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutParagraphBorders {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<LayoutParagraphBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<LayoutParagraphBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<LayoutParagraphBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<LayoutParagraphBorder>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutNote {
    pub id: String,
    pub paragraphs: Vec<LayoutParagraph>,
}

/// What stands between two paragraphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpacingRule {
    /// The larger of the space after the first and the space before the second, as Word does.
    #[default]
    Larger,
    /// Both, one after the other: a file with `w:doNotUseHTMLParagraphAutoSpacing` (Word 2003 and before).
    Added,
    /// As the upstream reference lays it out, for the comparisons with it only: both, with the space before a paragraph
    /// drawn under it, and `w:contextualSpacing` taking away only the space before.
    Reference,
}

impl SpacingRule {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutParagraph {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_table_section_break: Option<bool>,
    pub kind: String,
    pub id: String,
    pub runs: Vec<LayoutRun>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing_before_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spacing_after_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_spacing_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_spacing_rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_left_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_right_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_start_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_end_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_line_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hanging_twips: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contextual_spacing: Option<bool>,
    #[serde(default, skip_serializing_if = "SpacingRule::is_default")]
    pub spacing_rule: SpacingRule,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_break_before: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_next: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_lines: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widow_control: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub floats: Option<Vec<LayoutFloat>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_stops: Option<Vec<LayoutTabStop>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footnotes: Option<Vec<LayoutNote>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub borders: Option<LayoutParagraphBorders>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shading: Option<String>,
    /// The paragraph is a drop cap: it stands beside the first lines of the next one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_cap: Option<LayoutDropCap>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutDropCap {
    /// How many lines of the text it is tall.
    pub lines: usize,
    /// In the margin; else the text makes room for it.
    pub margin: bool,
    pub distance_px: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCellBorders {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<LayoutBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<LayoutBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<LayoutBorder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<LayoutBorder>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCellPadding {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTableCell {
    pub paragraphs: Vec<LayoutParagraph>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub padding: Option<LayoutCellPadding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub borders: Option<LayoutCellBorders>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shading: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTableRow {
    pub cells: Vec<LayoutTableCell>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cant_split: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_rule: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_header: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutTable {
    pub kind: String,
    pub id: String,
    pub rows: Vec<LayoutTableRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_px: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alignment: Option<String>,
}

#[derive(Clone, Debug)]
pub enum LayoutBlock {
    Paragraph(LayoutParagraph),
    Table(LayoutTable),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutPageGeometry {
    pub width_px: f64,
    pub height_px: f64,
    pub margin_top_px: f64,
    pub margin_right_px: f64,
    pub margin_bottom_px: f64,
    pub margin_left_px: f64,
    /// Margins that make room for a tall header or footer, where they differ from the ones above.
    #[serde(skip)]
    pub chrome: Option<super::chrome::ChromeInsets>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutColumnWidth {
    pub width_px: f64,
    pub gap_px: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutColumns {
    pub count: usize,
    pub gap_px: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub separator: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub widths: Option<Vec<LayoutColumnWidth>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSection {
    pub page: LayoutPageGeometry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<LayoutColumns>,
    pub blocks: Vec<serde_json::Value>,
    #[serde(rename = "break", skip_serializing_if = "Option::is_none")]
    pub section_break: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutDocumentInput {
    pub sections: Vec<LayoutSectionSerde>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSectionSerde {
    pub page: LayoutPageGeometry,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<LayoutColumns>,
    pub blocks: Vec<serde_json::Value>,
    #[serde(rename = "break", skip_serializing_if = "Option::is_none")]
    pub section_break: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertical_align: Option<String>,
}

pub fn block_to_value(block: &LayoutBlock) -> serde_json::Value {
    match block {
        LayoutBlock::Paragraph(p) => serde_json::to_value(p).expect("paragraph"),
        LayoutBlock::Table(t) => serde_json::to_value(t).expect("table"),
    }
}

fn inject_chart_part_names_paragraph(paragraph: &LayoutParagraph, value: &mut serde_json::Value) {
    let Some(runs_json) = value.get_mut("runs").and_then(|v| v.as_array_mut()) else {
        return;
    };
    for (run_index, run) in paragraph.runs.iter().enumerate() {
        let Some(part_name) = run
            .object
            .as_ref()
            .and_then(|obj| obj.chart.as_ref())
            .and_then(|chart| chart.part_name.as_deref())
            .filter(|name| !name.is_empty())
        else {
            continue;
        };
        let Some(run_json) = runs_json.get_mut(run_index) else {
            continue;
        };
        let Some(object_json) = run_json.get_mut("object").and_then(|v| v.as_object_mut()) else {
            continue;
        };
        let Some(chart_json) = object_json.get_mut("chart").and_then(|v| v.as_object_mut()) else {
            continue;
        };
        chart_json.insert(
            "partName".into(),
            serde_json::Value::String(part_name.to_string()),
        );
    }
}

fn inject_chart_part_names_block(block: &LayoutBlock, value: &mut serde_json::Value) {
    match block {
        LayoutBlock::Paragraph(paragraph) => inject_chart_part_names_paragraph(paragraph, value),
        LayoutBlock::Table(table) => {
            let Some(rows_json) = value.get_mut("rows").and_then(|v| v.as_array_mut()) else {
                return;
            };
            for (row_index, row) in table.rows.iter().enumerate() {
                let Some(row_json) = rows_json.get_mut(row_index).and_then(|v| v.as_array_mut())
                else {
                    continue;
                };
                for (cell_index, cell) in row.cells.iter().enumerate() {
                    let Some(cell_json) = row_json.get_mut(cell_index) else {
                        continue;
                    };
                    let Some(paragraphs_json) = cell_json
                        .get_mut("paragraphs")
                        .and_then(|v| v.as_array_mut())
                    else {
                        continue;
                    };
                    for (paragraph_index, paragraph) in cell.paragraphs.iter().enumerate() {
                        let Some(paragraph_json) = paragraphs_json.get_mut(paragraph_index) else {
                            continue;
                        };
                        inject_chart_part_names_paragraph(paragraph, paragraph_json);
                    }
                }
            }
        }
    }
}

/// Layout section blocks JSON: chart package parts are injected for parse round-trips only.
pub fn block_to_layout_json(block: &LayoutBlock) -> serde_json::Value {
    let mut value = block_to_value(block);
    inject_chart_part_names_block(block, &mut value);
    value
}

pub fn parse_block(value: &serde_json::Value) -> LayoutBlock {
    if value.get("kind").and_then(|v| v.as_str()) == Some("table") {
        LayoutBlock::Table(serde_json::from_value(value.clone()).expect("table block"))
    } else {
        LayoutBlock::Paragraph(serde_json::from_value(value.clone()).expect("paragraph block"))
    }
}
