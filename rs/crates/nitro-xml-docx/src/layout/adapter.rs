// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/docx/layout/adapter.ts; changes listed in PROVENANCE.md.

use nitro_xml_opc::small_sort::SmallSort;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use crate::block_ids::BlockIdShift;
use crate::body::DocumentModel;
use crate::chart_paint::docx_chart_paint;
use crate::fields::{date_field_result, field_name, is_field_locked};
use crate::numbering::{compute_list_labels, display_list_label};
use crate::run_formatting::{resolve_run_formatting, RunFormattingContext};
use crate::styles::{effective_tab_stops, resolve_paragraph_formatting};
use crate::theme_color::resolve_theme_color_reference;

use super::adapt_drop_cap::drop_cap_of;
use super::adapt_floats::floats_of;
use super::adapt_notes::{endnote_paragraphs, note_labels, paragraph_footnotes};
use super::adapt_paragraph_box::{group_paragraph_borders, paragraph_box};
use super::adapt_table::adapt_table;
use super::input::{
    block_to_layout_json, LayoutBlock, LayoutDocumentInput, LayoutParagraph, LayoutRun,
    LayoutSectionSerde, LayoutTabStop, SpacingRule,
};
use super::review_display::{review_source_length, LayoutReviewOptions};
use super::units::twips_to_px;
use crate::review_formatting_display::{is_run_hidden_for_review, ReviewDisplayMode};

/// The clock the adapter reads for date fields (fixed, so a layout is reproducible).
pub(super) const ADAPT_NOW: (i32, u32, u32, u32, u32) = (2026, 9, 7, 14, 5);

const TABLE_ROW_NOTE: &str =
    "Table rows with an exact height clip content that does not fit; text in them is not shrunk.";
const VERTICAL_MERGE_NOTE: &str =
    "Vertically merged table cells are drawn as one cell, but their text stays in the first row of the merge.";
const TEXT_BOX_NOTE: &str =
    "Text boxes are shown on the editing surface but are not drawn in Print Layout.";
const EQUATION_NOTE: &str =
    "An equation the editor cannot read shows as a marker; the file keeps it as it is.";
const NEXT_COLUMN_NOTE: &str =
    "A \"next column\" section break is laid out as a continuous section break.";

fn layout_tab_stops(
    paragraph: &Value,
    resolved: &Value,
    label: Option<&Value>,
    styles: Option<&Value>,
) -> Option<Vec<LayoutTabStop>> {
    let own = resolved
        .get("tabStops")
        .and_then(|v| v.as_array())
        .or_else(|| paragraph.get("tabStops").and_then(|v| v.as_array()));
    let with_styles = styles.map(|catalog| {
        let style = paragraph.get("style").and_then(Value::as_str);
        effective_tab_stops(style, own.map_or(&[], Vec::as_slice), catalog)
    });
    let stops_src = with_styles.as_ref().or(own);
    let mut stops: Vec<LayoutTabStop> = Vec::new();
    if let Some(arr) = stops_src {
        for stop in arr {
            let pos_twips = stop.get("posTwips").and_then(|v| v.as_i64()).or_else(|| {
                stop.get("posTwips")
                    .and_then(|v| v.as_f64())
                    .map(|f| f as i64)
            });
            let align = stop.get("align").and_then(|v| v.as_str());
            if pos_twips.is_none() || align.is_none() {
                continue;
            }
            stops.push(LayoutTabStop {
                pos_px: twips_to_px(pos_twips.unwrap()),
                align: align.unwrap().into(),
                leader: stop
                    .get("leader")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                past_margin: styles.is_some() && align != Some("left"),
            });
        }
    }
    if let Some(label) = label {
        if let Some(twips) = label.get("tabStopTwips").and_then(|v| v.as_i64()) {
            stops.push(LayoutTabStop {
                pos_px: twips_to_px(twips),
                align: "left".into(),
                leader: None,
                past_margin: false,
            });
        }
    }
    if stops.is_empty() {
        None
    } else {
        stops.small_sort_by(|a, b| {
            a.pos_px
                .partial_cmp(&b.pos_px)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Some(stops)
    }
}

pub fn adapt_document_model(
    model: &DocumentModel,
    note: &mut dyn FnMut(String),
    options: &LayoutReviewOptions,
) -> LayoutDocumentInput {
    adapt_document_model_with_context(model, note, options).0
}

impl AdaptContext {
    /// Where model block `index` ended up: `(section, index in the section's blocks)`.
    pub fn slot(&self, index: usize) -> Option<(usize, usize)> {
        self.slots.get(index).copied().flatten()
    }

    /// Whether the paragraph with this id carries a list label.
    pub(crate) fn has_label(&self, id: &str) -> bool {
        self.labels.contains_key(id)
    }

    /// The ids of the paragraphs whose label differs between the ones kept here and `labels`, which
    /// replaces them.
    pub(crate) fn replace_labels(&mut self, labels: BTreeMap<String, Value>) -> Vec<String> {
        let changed = self
            .labels
            .keys()
            .chain(labels.keys())
            .filter(|id| self.labels.get(*id) != labels.get(*id))
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        self.labels = labels;
        changed.into_iter().collect()
    }

    /// The model blocks `at..at + removed` became `inserted` blocks: later blocks, their ids and their
    /// places in the section move. `None`, with nothing changed, when the replaced blocks do not
    /// stand side by side in one section's layout; otherwise where the first one stands.
    pub(crate) fn splice(
        &mut self,
        at: usize,
        removed: usize,
        inserted: usize,
    ) -> Option<(usize, usize)> {
        let (section, position) = self.slot(at)?;
        if !(0..removed).all(|k| self.slot(at + k) == Some((section, position + k))) {
            return None;
        }
        let moved = |n: usize| n - removed + inserted;
        self.slots.splice(
            at..at + removed,
            (0..inserted).map(|k| Some((section, position + k))),
        );
        for slot in self.slots[at + inserted..].iter_mut().flatten() {
            if slot.0 == section {
                slot.1 = moved(slot.1);
            }
        }
        let shift = BlockIdShift {
            from: at + removed,
            removed,
            inserted,
        };
        self.labels = std::mem::take(&mut self.labels)
            .into_iter()
            .map(|(id, label)| (shift.shifted(&id).unwrap_or(id), label))
            .collect();
        self.end_markers = std::mem::take(&mut self.end_markers)
            .into_iter()
            .map(|id| shift.shifted(&id).unwrap_or(id))
            .collect();
        Some((section, position))
    }
}

/// The list label of every numbered paragraph, by paragraph id. Upstream `computeListLabels` walks
/// `flattenParagraphs(model.blocks)` (tables included).
pub(crate) fn document_list_labels(model: &DocumentModel) -> BTreeMap<String, Value> {
    if model.numbering_catalog.is_none() {
        return BTreeMap::new();
    }
    let paragraph_props: Vec<crate::styles::ParagraphProps> = flatten_paragraphs(&model.blocks)
        .into_iter()
        .map(|b| crate::styles::ParagraphProps {
            id: b.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
            style: b.get("style").and_then(|v| v.as_str()).map(str::to_string),
            numbering: paragraph_numbering_from_json(b),
            direct: b.clone(),
        })
        .collect();
    compute_list_labels(
        &paragraph_props,
        model.paragraph_styles.as_ref(),
        model.numbering_catalog.as_ref(),
    )
}

/// What an edit to one paragraph needs from the whole-document adaptation (see `adapt_patch`).
#[derive(Debug, Default)]
pub struct AdaptContext {
    /// List labels by paragraph id (the label depends on the paragraphs before it).
    pub(super) labels: BTreeMap<String, Value>,
    /// Where each model block ended up: `(section, index in the section's blocks)`; `None` for a
    /// block the adaptation folded away or dropped.
    pub(super) slots: Vec<Option<(usize, usize)>>,
    /// Ids of the paragraphs that end a section followed by a continuous one (adapted specially).
    pub(super) end_markers: HashSet<String>,
}

pub fn adapt_document_model_with_context(
    model: &DocumentModel,
    note: &mut dyn FnMut(String),
    options: &LayoutReviewOptions,
) -> (LayoutDocumentInput, AdaptContext) {
    let review_mode = options
        .review_display_mode
        .unwrap_or(ReviewDisplayMode::All);
    let catalog = model.paragraph_styles.clone();
    let mut noted = HashSet::new();
    let mut report = |message: String| {
        if noted.insert(message.clone()) {
            note(message);
        }
    };
    let now = ADAPT_NOW;
    let theme = model.theme.as_ref();
    let labels = document_list_labels(model);
    let note_label = note_labels(model);
    let between_borders = HashMap::new();
    let mut blocks: Vec<LayoutBlock> = model
        .blocks
        .iter()
        .map(|block| {
            adapt_block(
                block,
                model,
                &catalog,
                theme,
                &labels,
                &note_label,
                review_mode,
                &mut report,
                now,
            )
        })
        .collect();
    let mut adapt_endnote = |p: &Value, mark: Option<&str>| {
        adapt_paragraph_only(
            p,
            mark,
            model,
            &catalog,
            theme,
            &labels,
            &note_label,
            review_mode,
            &mut report,
            now,
        )
    };
    blocks.extend(
        endnote_paragraphs(model, &note_label, &mut adapt_endnote)
            .into_iter()
            .map(LayoutBlock::Paragraph),
    );
    group_paragraph_borders(&mut blocks, &between_borders);
    let sections = model.sections.clone();
    let mut slots: Vec<Option<(usize, usize)>> = vec![None; model.blocks.len()];
    let mut end_markers: HashSet<String> = HashSet::new();
    if sections.as_ref().map(|s| s.is_empty()).unwrap_or(true) {
        let page = &model.page;
        for (i, slot) in slots.iter_mut().enumerate() {
            *slot = Some((0, i));
        }
        let input = LayoutDocumentInput {
            sections: vec![LayoutSectionSerde {
                page: super::input::LayoutPageGeometry {
                    width_px: page.get("width").and_then(|v| v.as_f64()).unwrap_or(612.0),
                    height_px: page.get("height").and_then(|v| v.as_f64()).unwrap_or(792.0),
                    margin_top_px: page
                        .get("marginTop")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(72.0),
                    margin_right_px: page
                        .get("marginRight")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(72.0),
                    margin_bottom_px: page
                        .get("marginBottom")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(72.0),
                    margin_left_px: page
                        .get("marginLeft")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(72.0),
                    chrome: None,
                },
                columns: None,
                blocks: blocks.iter().map(block_to_layout_json).collect(),
                section_break: None,
                vertical_align: None,
            }],
        };
        return (
            input,
            AdaptContext {
                labels,
                slots,
                end_markers,
            },
        );
    }
    let sections = sections.unwrap();
    let index_by_id: HashMap<String, usize> = model
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            b.get("id")
                .and_then(|v| v.as_str())
                .map(|id| (id.to_string(), i))
        })
        .collect();
    let mut start = 0usize;
    let mut result = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        let last = index == sections.len() - 1;
        let end_index = if last {
            blocks.len()
        } else {
            let ends = section
                .get("endsAtBlockId")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            (index_by_id
                .get(ends)
                .copied()
                .unwrap_or(start.saturating_sub(1)))
                + 1
        };
        let end = end_index.max(start);
        let slice_start = start;
        let slice = &blocks[start..end];
        start = end;
        let section_start = if index == 0 {
            None
        } else {
            section_break(section.get("type").and_then(|v| v.as_str()), &mut report)
        };
        let page_width = section
            .get("pageWidthTwips")
            .and_then(|v| v.as_f64())
            .unwrap_or(12240.0);
        let page_height = section
            .get("pageHeightTwips")
            .and_then(|v| v.as_f64())
            .unwrap_or(15840.0);
        let columns = section.get("columns");
        let col_count = columns
            .and_then(|c| c.get("count"))
            .and_then(|v| v.as_u64())
            .unwrap_or(1) as usize;
        let ends_at = section.get("endsAtBlockId").and_then(|v| v.as_str());
        let next_is_continuous = sections
            .get(index + 1)
            .and_then(|s| s.get("type"))
            .and_then(|v| v.as_str())
            == Some("continuous");
        if next_is_continuous {
            if let Some(id) = ends_at {
                end_markers.insert(id.to_string());
            }
        }
        let mut kept: Vec<usize> = Vec::new();
        let section_blocks: Vec<Value> = slice
            .iter()
            .enumerate()
            .filter_map(|(offset, block)| {
                let absolute = slice_start + offset;
                // Empty text break markers share the preceding line. The mandatory
                // paragraph after a table has its own line, after balancing the table.
                if next_is_continuous {
                    if let LayoutBlock::Paragraph(paragraph) = block {
                        let is_end_marker = ends_at == Some(paragraph.id.as_str());
                        let empty_marker = is_end_marker
                            && paragraph
                                .footnotes
                                .as_ref()
                                .map(|f| f.is_empty())
                                .unwrap_or(true)
                            && paragraph
                                .floats
                                .as_ref()
                                .map(|f| f.is_empty())
                                .unwrap_or(true)
                            && paragraph.runs.iter().all(|run| {
                                run.text.is_empty()
                                    && run.object.is_none()
                                    && run.break_after.is_none()
                            });
                        if empty_marker {
                            let prev_is_table = offset
                                .checked_sub(1)
                                .and_then(|i| slice.get(i))
                                .is_some_and(|b| matches!(b, LayoutBlock::Table(_)));
                            if prev_is_table {
                                let mut marked = paragraph.clone();
                                marked.after_table_section_break = Some(true);
                                kept.push(absolute);
                                return Some(block_to_layout_json(&LayoutBlock::Paragraph(marked)));
                            }
                            return None;
                        }
                    }
                }
                kept.push(absolute);
                Some(block_to_layout_json(block))
            })
            .collect();
        for (position, absolute) in kept.into_iter().enumerate() {
            // Endnote paragraphs appended after the model's blocks have no model block to patch.
            if let Some(slot) = slots.get_mut(absolute) {
                *slot = Some((index, position));
            }
        }
        result.push(LayoutSectionSerde {
            page: super::input::LayoutPageGeometry {
                width_px: twips_to_px(page_width as i64),
                height_px: twips_to_px(page_height as i64),
                margin_top_px: twips_to_px(
                    section
                        .get("marginTopTwips")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1440),
                ),
                margin_right_px: twips_to_px(
                    section
                        .get("marginRightTwips")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1440),
                ),
                margin_bottom_px: twips_to_px(
                    section
                        .get("marginBottomTwips")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1440),
                ),
                margin_left_px: twips_to_px(
                    section
                        .get("marginLeftTwips")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1440),
                ),
                chrome: None,
            },
            columns: if col_count > 1 {
                Some(super::input::LayoutColumns {
                    count: col_count,
                    gap_px: twips_to_px(
                        columns
                            .and_then(|c| c.get("spacingTwips"))
                            .and_then(|v| v.as_i64())
                            .unwrap_or(720),
                    ),
                    separator: columns
                        .and_then(|c| c.get("separator"))
                        .and_then(|v| v.as_bool()),
                    widths: None,
                })
            } else {
                None
            },
            section_break: section_start,
            vertical_align: section
                .get("verticalAlign")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            blocks: section_blocks,
        });
    }
    (
        LayoutDocumentInput { sections: result },
        AdaptContext {
            labels,
            slots,
            end_markers,
        },
    )
}

fn section_break(section_type: Option<&str>, note: &mut dyn FnMut(String)) -> Option<String> {
    match section_type {
        Some("nextColumn") => {
            note(NEXT_COLUMN_NOTE.into());
            Some("continuous".into())
        }
        Some(other) => Some(other.into()),
        None => None,
    }
}

pub(super) fn adapt_block(
    block: &Value,
    model: &DocumentModel,
    catalog: &Option<Value>,
    theme: Option<&Value>,
    labels: &BTreeMap<String, Value>,
    note_label: &dyn Fn(&str, &str) -> String,
    review_mode: ReviewDisplayMode,
    report: &mut dyn FnMut(String),
    now: (i32, u32, u32, u32, u32),
) -> LayoutBlock {
    if block.get("type").and_then(|v| v.as_str()) == Some("paragraph") {
        LayoutBlock::Paragraph(adapt_paragraph_only(
            block,
            None,
            model,
            catalog,
            theme,
            labels,
            note_label,
            review_mode,
            report,
            now,
        ))
    } else {
        report(TABLE_ROW_NOTE.into());
        report(VERTICAL_MERGE_NOTE.into());
        let mut adapt_cell = |p: &Value| {
            adapt_paragraph_only(
                p,
                None,
                model,
                catalog,
                theme,
                labels,
                note_label,
                review_mode,
                report,
                now,
            )
        };
        LayoutBlock::Table(adapt_table(block, model, &mut adapt_cell))
    }
}

fn adapt_paragraph_only(
    paragraph: &Value,
    mark_label: Option<&str>,
    model: &DocumentModel,
    catalog: &Option<Value>,
    theme: Option<&Value>,
    labels: &BTreeMap<String, Value>,
    note_label: &dyn Fn(&str, &str) -> String,
    review_mode: ReviewDisplayMode,
    report: &mut dyn FnMut(String),
    now: (i32, u32, u32, u32, u32),
) -> LayoutParagraph {
    let paragraph_style = paragraph.get("style").and_then(|v| v.as_str());
    let resolved = catalog
        .as_ref()
        .map(|c| {
            resolve_paragraph_formatting(
                &crate::styles::ParagraphProps {
                    id: paragraph
                        .get("id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .into(),
                    style: paragraph_style.map(str::to_string),
                    numbering: None,
                    direct: paragraph.clone(),
                },
                c,
            )
        })
        .unwrap_or(paragraph.clone());
    let label = paragraph
        .get("id")
        .and_then(|v| v.as_str())
        .and_then(|id| labels.get(id));
    let runs = paragraph
        .get("runs")
        .and_then(|v| v.as_array())
        .map(|runs| {
            runs.iter()
                .map(|run| {
                    adapt_run(
                        run,
                        paragraph_style,
                        mark_label,
                        model,
                        theme,
                        review_mode,
                        note_label,
                        report,
                        now,
                    )
                })
                .collect::<Vec<LayoutRun>>()
        })
        .unwrap_or_default();
    let layout_runs = if let Some(label) = label {
        let mut v = vec![label_run(paragraph, label, &runs)];
        v.extend(runs);
        v
    } else {
        runs
    };
    let mut adapt_footnote = |p: &Value, mark: Option<&str>| {
        adapt_paragraph_only(
            p,
            mark,
            model,
            catalog,
            theme,
            labels,
            note_label,
            review_mode,
            report,
            now,
        )
    };
    let footnotes = paragraph_footnotes(paragraph, model, note_label, &mut adapt_footnote);
    let box_result = paragraph_box(&resolved, theme);
    // The upstream reference reads the paragraph's own stops alone.
    let styles = catalog
        .as_ref()
        .filter(|_| model.paragraph_spacing != SpacingRule::Reference);
    let tab_stops = layout_tab_stops(paragraph, &resolved, label, styles);
    // Numbering level indents apply unless the paragraph/style sets its own first-line/hanging.
    let own_first_line =
        resolved.get("firstLineTwips").is_some() || resolved.get("hangingTwips").is_some();
    LayoutParagraph {
        after_table_section_break: None,
        kind: "paragraph".into(),
        id: paragraph
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .into(),
        runs: layout_runs,
        align: resolved
            .get("align")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| displayed_equation(paragraph).then(|| "center".to_string())),
        direction: resolved
            .get("direction")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        spacing_before_twips: resolved.get("spacingBeforeTwips").and_then(|v| v.as_i64()),
        spacing_after_twips: resolved.get("spacingAfterTwips").and_then(|v| v.as_i64()),
        line_spacing_twips: resolved.get("lineSpacingTwips").and_then(|v| v.as_i64()),
        line_spacing_rule: resolved
            .get("lineSpacingRule")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        indent_left_twips: resolved
            .get("indentLeftTwips")
            .and_then(|v| v.as_i64())
            .or_else(|| {
                label
                    .and_then(|l| l.get("indentLeftTwips"))
                    .and_then(|v| v.as_i64())
            }),
        indent_right_twips: resolved.get("indentRightTwips").and_then(|v| v.as_i64()),
        indent_start_twips: resolved.get("indentStartTwips").and_then(|v| v.as_i64()),
        indent_end_twips: resolved.get("indentEndTwips").and_then(|v| v.as_i64()),
        first_line_twips: if own_first_line {
            resolved.get("firstLineTwips").and_then(|v| v.as_i64())
        } else {
            label
                .and_then(|l| l.get("firstLineTwips"))
                .and_then(|v| v.as_i64())
        },
        hanging_twips: if own_first_line {
            resolved.get("hangingTwips").and_then(|v| v.as_i64())
        } else {
            label
                .and_then(|l| l.get("hangingTwips"))
                .and_then(|v| v.as_i64())
        },
        contextual_spacing: resolved.get("contextualSpacing").and_then(|v| v.as_bool()),
        spacing_rule: model.paragraph_spacing,
        style_id: paragraph_style.map(str::to_string),
        page_break_before: resolved.get("pageBreakBefore").and_then(|v| v.as_bool()),
        keep_next: resolved.get("keepNext").and_then(|v| v.as_bool()),
        keep_lines: resolved.get("keepLines").and_then(|v| v.as_bool()),
        widow_control: resolved.get("widowControl").and_then(|v| v.as_bool()),
        floats: floats_of(paragraph),
        tab_stops,
        footnotes: if footnotes.is_empty() {
            None
        } else {
            Some(footnotes)
        },
        borders: box_result.borders,
        shading: box_result.shading,
        drop_cap: drop_cap_of(paragraph)
            .filter(|_| model.paragraph_spacing != SpacingRule::Reference),
    }
}

fn label_run(_paragraph: &Value, label: &Value, runs: &[LayoutRun]) -> LayoutRun {
    let first = runs.first().cloned().unwrap_or(LayoutRun {
        text: String::new(),
        hidden: None,
        source_length: None,
        bold: None,
        italic: None,
        font_family: None,
        font_size_pt: None,
        text_scale_percent: None,
        ligatures: None,
        character_spacing_px: None,
        kerning_threshold_pt: None,
        position_px: None,
        break_after: None,
        object: None,
        synthetic: None,
        marker: None,
        script: None,
        color: None,
        underline: None,
        strike: None,
        highlight: None,
        comment_ids: None,
        comment_color: None,
        small_caps: None,
        vanish: None,
        double_strike: None,
    });
    let text_label = label.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let suffix = match label.get("suffix").and_then(|v| v.as_str()) {
        Some("tab") => "\t",
        Some("space") => " ",
        _ => "",
    };
    let displayed = display_list_label(text_label);
    let marker_fmt = label.get("markerFormat");
    LayoutRun {
        text: format!("{}{}", displayed, suffix),
        synthetic: Some(true),
        marker: Some(super::input::ListMarker {
            // Upstream uses JS `String.length` (UTF-16 code units).
            length: super::text_breaks::utf16_len(&displayed),
            alignment: label
                .get("alignment")
                .and_then(|v| v.as_str())
                .unwrap_or("left")
                .into(),
        }),
        bold: marker_fmt
            .and_then(|m| m.get("bold"))
            .and_then(|v| v.as_bool())
            .or(first.bold),
        italic: marker_fmt
            .and_then(|m| m.get("italic"))
            .and_then(|v| v.as_bool())
            .or(first.italic),
        font_family: marker_fmt
            .and_then(|m| m.get("fontFamily"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| first.font_family.clone()),
        font_size_pt: marker_fmt
            .and_then(|m| m.get("fontSizeHalfPoints"))
            .and_then(|v| v.as_f64())
            .map(|hp| hp / 2.0)
            .or(first.font_size_pt),
        color: marker_fmt
            .and_then(|m| m.get("color"))
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| first.color.clone()),
        hidden: None,
        source_length: None,
        text_scale_percent: None,
        ligatures: None,
        character_spacing_px: None,
        kerning_threshold_pt: None,
        position_px: None,
        break_after: None,
        object: None,
        script: None,
        underline: None,
        strike: None,
        highlight: None,
        comment_ids: None,
        comment_color: None,
        small_caps: None,
        vanish: None,
        double_strike: None,
    }
}

fn adapt_run(
    run: &Value,
    paragraph_style: Option<&str>,
    mark_label: Option<&str>,
    model: &DocumentModel,
    theme: Option<&Value>,
    review_mode: ReviewDisplayMode,
    note_label: &dyn Fn(&str, &str) -> String,
    report: &mut dyn FnMut(String),
    now: (i32, u32, u32, u32, u32),
) -> LayoutRun {
    if is_run_hidden_for_review(run, review_mode) {
        return LayoutRun {
            text: run
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .into(),
            hidden: Some(true),
            source_length: Some(review_source_length(run)),
            bold: None,
            italic: None,
            font_family: None,
            font_size_pt: None,
            text_scale_percent: None,
            ligatures: None,
            character_spacing_px: None,
            kerning_threshold_pt: None,
            position_px: None,
            break_after: None,
            object: None,
            synthetic: None,
            marker: None,
            script: None,
            color: None,
            underline: None,
            strike: None,
            highlight: None,
            comment_ids: None,
            comment_color: None,
            small_caps: None,
            vanish: None,
            double_strike: None,
        };
    }
    let formatting = resolve_run_formatting(
        run,
        RunFormattingContext {
            paragraph_style_id: paragraph_style.map(str::to_string),
            paragraph_catalog: model.paragraph_styles.clone(),
            run_catalog: model.character_styles.clone(),
        },
    );
    // An equation is laid out built up, as a picture of itself on the line (#1441).
    let equation = run.get("equation").and_then(|eq| {
        let size_pt = formatting
            .get("fontSize")
            .and_then(|v| v.as_f64())
            .unwrap_or(super::units::DEFAULT_FONT_SIZE_PT);
        equation_object(eq, super::units::pt_to_px(size_pt))
    });
    if run.get("equation").is_some() && equation.is_none() {
        report(EQUATION_NOTE.into());
    }
    let name = run
        .get("field")
        .and_then(|f| f.get("instr"))
        .and_then(|v| v.as_str())
        .map(field_name)
        .unwrap_or_default();
    let note_text = if let Some(reference) = run.get("noteReference") {
        let kind = reference.get("kind").and_then(|v| v.as_str()).unwrap_or("");
        let id = reference.get("id").and_then(|v| v.as_str()).unwrap_or("");
        Some(note_label(kind, id))
    } else if run.get("noteMark").is_some() {
        mark_label.map(str::to_string)
    } else {
        None
    };
    let has_note_text = note_text.is_some();
    let text = note_text.unwrap_or_else(|| {
        if run.get("field").is_some() && !is_field_locked(run) && (name == "DATE" || name == "TIME")
        {
            date_field_result(
                &name,
                run.get("field")
                    .and_then(|f| f.get("instr"))
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
                now.0,
                now.1,
                now.2,
                now.3,
                now.4,
            )
        } else if run.get("equation").is_some() {
            if equation.is_some() {
                String::new()
            } else {
                "[Equation]".into()
            }
        } else {
            run.get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .into()
        }
    });
    let script = if formatting.get("verticalAlign").and_then(|v| v.as_str()) == Some("superscript")
        || (has_note_text && formatting.get("verticalAlign").is_none())
    {
        Some("super".into())
    } else if formatting.get("verticalAlign").and_then(|v| v.as_str()) == Some("subscript") {
        Some("sub".into())
    } else {
        None
    };
    let image = run.get("image");
    if image
        .and_then(|i| i.get("unsupported"))
        .and_then(|v| v.as_str())
        == Some("Text box")
    {
        report(TEXT_BOX_NOTE.into());
    }
    let object = image
        .filter(|image| {
            !image
                .get("anchored")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
        })
        .map(|image| {
            let part_name = image
                .get("partName")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("");
            let mut obj = super::input::LayoutObject {
                part_name: part_name.into(),
                content_type: image
                    .get("contentType")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .into(),
                width_px: image.get("widthPx").and_then(|v| v.as_f64()).unwrap_or(0.0),
                height_px: image
                    .get("heightPx")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0),
                chart: None,
                math: None,
                alt_text: super::adapt_floats::image_alt(image),
                decorative: image
                    .get("decorative")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                look: None,
            };
            let look = crate::picture_look::PictureLook::of(image);
            if !look.is_plain() {
                let (width_px, height_px) = (obj.width_px, obj.height_px);
                (obj.width_px, obj.height_px) = look.bounds(width_px, height_px);
                obj.look = Some(super::input::LayoutLook {
                    width_px,
                    height_px,
                    look,
                });
            }
            if image.get("chart").is_some() {
                let chart_json = image.get("chart").unwrap();
                let mut chart = serde_json::from_value(docx_chart_paint(
                    chart_json,
                    obj.width_px,
                    obj.height_px,
                    theme,
                ))
                .unwrap_or(super::input::LayoutChart {
                    label: "Chart".into(),
                    svg: None,
                    part_name: None,
                });
                chart.part_name = chart_json
                    .get("partName")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                obj.chart = Some(chart);
            }
            obj
        });
    let object = object.or(equation);
    let family = formatting
        .get("fontFamily")
        .and_then(|v| v.as_str())
        .or_else(|| {
            formatting
                .get("fontTheme")
                .and_then(|ft| ft.get("ascii").or_else(|| ft.get("hAnsi")))
                .and_then(|v| v.as_str())
                .and_then(|role| {
                    theme.and_then(|t| {
                        t.get("fonts")
                            .and_then(|f| f.get(role))
                            .and_then(|r| r.get("latin"))
                    })
                })
                .and_then(|v| v.as_str())
        });
    let color = formatting
        .get("color")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| {
            formatting
                .get("colorTheme")
                .and_then(|ct| theme.and_then(|t| resolve_theme_color_reference(ct, t)))
        });
    let vanish = formatting.get("vanish").and_then(|v| v.as_bool()) == Some(true);
    let display_text = if image.is_some() || (vanish && !model.show_hidden) {
        String::new()
    } else if formatting
        .get("caps")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        text.to_uppercase()
    } else {
        text
    };
    LayoutRun {
        text: display_text,
        hidden: None,
        source_length: None,
        bold: formatting.get("bold").and_then(|v| v.as_bool()),
        italic: formatting.get("italic").and_then(|v| v.as_bool()),
        font_family: family.map(str::to_string),
        font_size_pt: formatting.get("fontSize").and_then(|v| v.as_f64()),
        text_scale_percent: formatting.get("textScalePercent").and_then(|v| v.as_f64()),
        ligatures: formatting
            .get("ligatures")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        character_spacing_px: formatting
            .get("characterSpacingTwips")
            .and_then(|v| v.as_f64())
            .map(|t| t / 15.0),
        kerning_threshold_pt: formatting
            .get("kerningHalfPoints")
            .and_then(|v| v.as_f64())
            .map(|k| k / 2.0),
        position_px: formatting
            .get("positionHalfPoints")
            .and_then(|v| v.as_f64())
            .map(|p| p * 2.0 / 3.0),
        break_after: run
            .get("break")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        object,
        synthetic: None,
        marker: None,
        script,
        color: color.filter(|c| c.len() == 7 && c.starts_with('#')),
        underline: formatting.get("underline").and_then(|v| v.as_bool()),
        strike: formatting
            .get("strike")
            .and_then(|v| v.as_bool())
            .or_else(|| formatting.get("doubleStrike").and_then(|v| v.as_bool())),
        highlight: formatting
            .get("highlight")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        comment_ids: run
            .get("commentColor")
            .and_then(|v| v.as_str())
            .and_then(|_| run.get("commentIds")?.as_array())
            .map(|ids| {
                ids.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|s| !s.is_empty()),
        comment_color: run
            .get("commentColor")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        small_caps: formatting.get("smallCaps").and_then(|v| v.as_bool()),
        vanish: (vanish && model.show_hidden).then_some(true),
        double_strike: formatting.get("doubleStrike").and_then(|v| v.as_bool()),
    }
}

fn paragraph_numbering_from_json(paragraph: &Value) -> Option<(i64, i64)> {
    let n = paragraph.get("numbering")?;
    let num_id = n
        .get("numId")
        .and_then(|v| v.as_i64())
        .or_else(|| n.get("numId").and_then(|v| v.as_u64()).map(|u| u as i64))?;
    let level = n
        .get("level")
        .and_then(|v| v.as_i64())
        .or_else(|| n.get("level").and_then(|v| v.as_u64()).map(|u| u as i64))
        .unwrap_or(0);
    Some((num_id, level))
}

/// Document order: body paragraphs, then each table cell's paragraphs (upstream `flattenParagraphs`).
fn flatten_paragraphs(blocks: &[Value]) -> Vec<&Value> {
    let mut out = Vec::new();
    for block in blocks {
        match block.get("type").and_then(|v| v.as_str()) {
            Some("paragraph") => out.push(block),
            Some("table") => {
                if let Some(rows) = block.get("rows").and_then(|v| v.as_array()) {
                    for row in rows {
                        if let Some(cells) = row.as_array() {
                            for cell in cells {
                                if let Some(paragraphs) =
                                    cell.get("paragraphs").and_then(|v| v.as_array())
                                {
                                    for p in paragraphs {
                                        out.push(p);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// An equation run (`{ omml, display }`) laid out built up at `font_px`, as an object on the line; `None` when the
/// OMML holds nothing to draw.
fn equation_object(equation: &Value, font_px: f64) -> Option<super::input::LayoutObject> {
    use nitro_xml_render::math::{from_omml, to_linear, to_svg, typeset};
    let omml = equation.get("omml").and_then(|v| v.as_str())?;
    let el = crate::equation::omml_element(omml)?;
    let read = from_omml(&el);
    if read.expr.is_empty() {
        return None;
    }
    let display = equation
        .get("display")
        .and_then(|v| v.as_bool())
        .unwrap_or(read.display);
    let laid = typeset(&read.expr, display, font_px);
    Some(super::input::LayoutObject {
        part_name: String::new(),
        content_type: "application/x-nitro-equation".into(),
        width_px: laid.width,
        height_px: laid.ascent + laid.descent,
        chart: None,
        alt_text: None,
        decorative: false,
        look: None,
        math: Some(super::input::LayoutMath {
            svg: to_svg(&laid, "currentColor"),
            descent_px: laid.descent,
            linear: to_linear(&read.expr),
        }),
    })
}

/// A paragraph that holds a displayed equation (`m:oMathPara`) and nothing else to show: Word centres it unless the
/// paragraph says otherwise.
fn displayed_equation(paragraph: &Value) -> bool {
    let Some(runs) = paragraph.get("runs").and_then(|v| v.as_array()) else {
        return false;
    };
    let mut any = false;
    for run in runs {
        if let Some(eq) = run.get("equation") {
            if !eq.get("display").and_then(|v| v.as_bool()).unwrap_or(false) {
                return false;
            }
            any = true;
        } else if run
            .get("text")
            .and_then(|v| v.as_str())
            .is_some_and(|t| !t.trim().is_empty())
            || run.get("image").is_some()
        {
            return false;
        }
    }
    any
}

#[cfg(test)]
mod chart_part_name_tests {
    use super::*;
    use crate::body::DocumentModel;
    use crate::layout::input::{parse_block, LayoutBlock};
    use crate::layout::review_display::LayoutReviewOptions;
    use serde_json::json;

    #[test]
    fn chart_image_uses_chart_part_name_when_media_part_empty() {
        // Catches: chart package part stored on LayoutChart (not object.partName) for print lookup without IR drift.
        let model = DocumentModel {
            format: "docx".into(),
            blocks: vec![json!({
                "type": "paragraph",
                "id": "p1",
                "runs": [{
                    "text": "",
                    "image": {
                        "partName": "",
                        "contentType": "application/octet-stream",
                        "widthPx": 400.0,
                        "heightPx": 300.0,
                        "chart": {
                            "partName": "word/charts/chart1.xml",
                            "drawn": true
                        }
                    }
                }]
            })],
            page: json!({
                "width": 612.0,
                "height": 792.0,
                "marginTop": 72.0,
                "marginRight": 72.0,
                "marginBottom": 72.0,
                "marginLeft": 72.0
            }),
            warnings: Vec::new(),
            paragraph_styles: None,
            character_styles: None,
            table_styles: None,
            numbering_catalog: None,
            theme: None,
            sections: None,
            footnotes: None,
            endnotes: None,
            footnote_num_fmt: None,
            endnote_num_fmt: None,
            even_and_odd_headers: false,
            auto_hyphenation: false,
            paragraph_spacing: Default::default(),
            show_hidden: false,
            page_background: None,
            comments: None,
            track_changes: None,
            track_formatting: None,
            track_moves: None,
            media_part_names: Vec::new(),
            source_document_xml: None,
        };
        let mut notes = Vec::new();
        let input = adapt_document_model(
            &model,
            &mut |n| notes.push(n),
            &LayoutReviewOptions::default(),
        );
        let block = parse_block(&input.sections[0].blocks[0]);
        let run = match block {
            LayoutBlock::Paragraph(p) => p.runs[0].clone(),
            LayoutBlock::Table(_) => panic!("expected paragraph"),
        };
        let object = run.object.as_ref().expect("chart run object");
        assert_eq!(object.part_name, "");
        let chart = object.chart.as_ref().expect("chart");
        assert_eq!(chart.part_name.as_deref(), Some("word/charts/chart1.xml"));
    }
}

#[cfg(test)]
mod equation_tests {
    use super::*;
    use crate::body::DocumentModel;
    use crate::layout::input::{parse_block, LayoutBlock};
    use crate::layout::measure::FakeMeasurer;
    use crate::layout::review_display::LayoutReviewOptions;
    use serde_json::json;

    pub(super) fn model(runs: Value) -> DocumentModel {
        DocumentModel {
            format: "docx".into(),
            blocks: vec![json!({ "type": "paragraph", "id": "p1", "runs": runs })],
            page: json!({
                "width": 612.0,
                "height": 792.0,
                "marginTop": 72.0,
                "marginRight": 72.0,
                "marginBottom": 72.0,
                "marginLeft": 72.0
            }),
            warnings: Vec::new(),
            paragraph_styles: None,
            character_styles: None,
            table_styles: None,
            numbering_catalog: None,
            theme: None,
            sections: None,
            footnotes: None,
            endnotes: None,
            footnote_num_fmt: None,
            endnote_num_fmt: None,
            even_and_odd_headers: false,
            auto_hyphenation: false,
            paragraph_spacing: Default::default(),
            show_hidden: false,
            page_background: None,
            comments: None,
            track_changes: None,
            track_formatting: None,
            track_moves: None,
            media_part_names: Vec::new(),
            source_document_xml: None,
        }
    }

    // Catches: a Word equation laid out as the text "[Equation]" (or as nothing), sized without its descent so a
    // fraction sits above the line instead of across it, a displayed equation left-aligned, and an inline equation in
    // a sentence centred.
    #[test]
    fn catches_word_equation_not_built_up() {
        let frac = r#"<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>"#;
        let shown = model(json!([{
            "text": "",
            "equation": { "omml": format!("<m:oMathPara><m:oMath>{frac}</m:oMath></m:oMathPara>"), "display": true }
        }]));
        let mut notes = Vec::new();
        let input = adapt_document_model(
            &shown,
            &mut |n| notes.push(n),
            &LayoutReviewOptions::default(),
        );
        let LayoutBlock::Paragraph(p) = parse_block(&input.sections[0].blocks[0]) else {
            panic!("paragraph");
        };
        assert_eq!(p.align.as_deref(), Some("center"));
        let run = &p.runs[0];
        assert_eq!(run.text, "");
        let object = run.object.as_ref().expect("an object");
        let math = object.math.as_ref().expect("built up");
        assert_eq!(math.linear, "a/b");
        assert!(
            math.svg.starts_with("<svg") && math.svg.contains(">a</text>"),
            "{}",
            math.svg
        );
        assert!(math.descent_px > 4.0 && object.height_px > math.descent_px * 2.0);
        assert!(notes.is_empty(), "{notes:?}");

        let measurer = FakeMeasurer::new(0.5, 1.2);
        let laid = crate::layout::layout_document(&input, &measurer);
        let json = serde_json::to_value(&laid).expect("json");
        let text = json.to_string();
        assert!(text.contains("\"math\""), "the fragment keeps its equation");

        let inline = model(json!([
            { "text": "Let " },
            { "text": "", "equation": { "omml": format!("<m:oMath>{frac}</m:oMath>"), "display": false } },
            { "text": " be small." }
        ]));
        let input = adapt_document_model(&inline, &mut |_| {}, &LayoutReviewOptions::default());
        let LayoutBlock::Paragraph(p) = parse_block(&input.sections[0].blocks[0]) else {
            panic!("paragraph");
        };
        assert_eq!(p.align, None);
        assert!(p.runs[1]
            .object
            .as_ref()
            .and_then(|o| o.math.as_ref())
            .is_some());

        let unreadable =
            model(json!([{ "text": "", "equation": { "omml": "<m:oMath/>", "display": false } }]));
        let mut notes = Vec::new();
        let input = adapt_document_model(
            &unreadable,
            &mut |n| notes.push(n),
            &LayoutReviewOptions::default(),
        );
        let LayoutBlock::Paragraph(p) = parse_block(&input.sections[0].blocks[0]) else {
            panic!("paragraph");
        };
        assert_eq!(p.runs[0].text, "[Equation]");
        assert_eq!(notes.len(), 1);
    }
}

#[cfg(test)]
mod tab_tests {
    use super::equation_tests::model;
    use super::*;
    use crate::layout::layout::layout_document;
    use crate::layout::measure::create_fake_measurer;
    use serde_json::json;

    /// Each word of the one paragraph, where it is painted and on which line.
    fn words(rule: SpacingRule, block: Value, tabs: &str) -> Vec<(String, f64, usize)> {
        let mut model = model(json!([]));
        model.blocks = vec![block];
        model.paragraph_spacing = rule;
        model.paragraph_styles = Some(crate::styles::parse_paragraph_style_catalog(&format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Base"><w:basedOn w:val="Normal"/><w:pPr><w:tabs><w:tab w:val="left" w:pos="1440"/></w:tabs></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Header"><w:basedOn w:val="Base"/><w:pPr><w:tabs>{tabs}</w:tabs></w:pPr></w:style></w:styles>"#
        )));
        let input = adapt_document_model(&model, &mut |_| {}, &LayoutReviewOptions::default());
        let laid = layout_document(&input, &create_fake_measurer());
        let laid = serde_json::to_value(&laid).unwrap();
        let lines = &laid["pages"][0]["columns"][0]["blocks"][0]["lines"];
        let mut out = Vec::new();
        for (n, line) in lines.as_array().expect("lines").iter().enumerate() {
            for f in line["fragments"].as_array().unwrap() {
                let text = f["text"].as_str().unwrap_or("");
                if !text.is_empty() {
                    let middle = f["xPx"].as_f64().unwrap() + f["widthPx"].as_f64().unwrap() / 2.0;
                    out.push((text.to_owned(), middle, n));
                }
            }
        }
        out
    }

    #[test]
    fn tabs_go_to_the_stops_of_the_style() {
        // Catches: Tab in a header going to the next half inch because only the paragraph's own stops were read, a stop
        // that is cleared still taken, and the right end of a header on a narrower page dropped to a second line.
        const HEADER: &str = r#"<w:tab w:val="clear" w:pos="1440"/><w:tab w:val="center" w:pos="4680"/><w:tab w:val="right" w:pos="9960"/>"#;
        let header = json!({ "type": "paragraph", "id": "p1", "style": "Header", "runs": [{ "text": "a\tb\tc" }] });
        let got = words(SpacingRule::Larger, header.clone(), HEADER);
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|w| w.2 == 0), "one line: {got:?}");
        assert!((got[1].1 - 312.0).abs() < 0.1, "{got:?}");
        assert!(got[2].1 > 650.0 && got[2].1 < 664.0, "{got:?}");
        // A paragraph clears a stop of its style and adds its own.
        let mut own = header.clone();
        own["tabStops"] = json!([{ "posTwips": 4680, "align": "clear" }, { "posTwips": 2880, "align": "center" }]);
        let got = words(SpacingRule::Larger, own, HEADER);
        assert!((got[1].1 - 192.0).abs() < 0.1, "{got:?}");
        // The reference the layouts are compared with reads none of it.
        let got = words(SpacingRule::Reference, header, HEADER);
        assert!(got[1].1 < 60.0, "{got:?}");
    }

    #[test]
    fn a_line_break_at_the_end_leaves_a_line_to_type_on() {
        // Catches: Shift+Enter at the end of a paragraph showing nothing until a letter follows it.
        let lines = |rule: SpacingRule| {
            let mut model = model(json!([{ "text": "one\n" }]));
            model.paragraph_spacing = rule;
            let input = adapt_document_model(&model, &mut |_| {}, &LayoutReviewOptions::default());
            let laid = layout_document(&input, &create_fake_measurer());
            let laid = serde_json::to_value(&laid).unwrap();
            let lines = &laid["pages"][0]["columns"][0]["blocks"][0]["lines"];
            lines.as_array().expect("lines").len()
        };
        assert_eq!(lines(SpacingRule::Larger), 2);
        assert_eq!(lines(SpacingRule::Reference), 1);
    }
}
