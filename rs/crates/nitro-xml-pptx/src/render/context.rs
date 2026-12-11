// SPDX-License-Identifier: MIT
//! Per-frame paint context: DOM node ids, view-IR collection, intern hook.

use std::collections::BTreeMap;

use nitro_xml_render::measure::{LayoutReadBatch, LayoutReadKind, MeasureBatch, OutlineBatch};
use nitro_xml_render::CommandBuffer;

use super::field_substitution::FieldSubstitutionContext;
use super::shape_autofit_resize::{LayoutReadRecord, SpAutofitSlideState};
use super::view_ir::ViewIrCollector;
use crate::text_layout::TextAutoFitMode;

pub trait StringIntern {
    fn intern(&mut self, s: &str) -> u32;
}

pub struct PaintContext<'a, I> {
    pub buffer: &'a mut CommandBuffer,
    pub intern: &'a mut I,
    pub measure: &'a mut MeasureBatch,
    pub outlines: &'a mut OutlineBatch,
    pub layout_reads: &'a mut LayoutReadBatch,
    pub view_ir: &'a mut ViewIrCollector,
    pub scale: f64,
    pub canvas_w: f64,
    pub canvas_h: f64,
    /// Theme scheme (`accent1` → `#156082`) for SmartArt `a:schemeClr`.
    pub scheme: &'a BTreeMap<String, String>,
    pub slide_index: usize,
    pub field_ctx: FieldSubstitutionContext,
    pub sp_autofit: &'a mut SpAutofitSlideState,
    pub(crate) layout_read_records: Vec<LayoutReadRecord>,
    /// Desk margin around the slide (see `SlidePaintViewport::margin`).
    pub view_margin: f64,
    /// Slides in the deck, for the "Slide 3 of 12" label (0 when unknown).
    pub slide_count: usize,
    /// The id the text caret is in while text is edited: a shape's id, or `<table id>#<row>,<col>` for a table cell.
    pub text_caret_id: Option<String>,
    /// Set while the text body whose caret is in it is painted: a paragraph ending in a line break then shows the
    /// empty line after it (the caret can sit there). At rest the view paints none, as upstream does.
    pub paint_edit_eol: bool,
    next_id: u32,
}

impl<'a, I> PaintContext<'a, I> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        buffer: &'a mut CommandBuffer,
        intern: &'a mut I,
        measure: &'a mut MeasureBatch,
        outlines: &'a mut OutlineBatch,
        layout_reads: &'a mut LayoutReadBatch,
        view_ir: &'a mut ViewIrCollector,
        scale: f64,
        canvas_w: f64,
        canvas_h: f64,
        scheme: &'a BTreeMap<String, String>,
        slide_index: usize,
        field_ctx: FieldSubstitutionContext,
        sp_autofit: &'a mut SpAutofitSlideState,
    ) -> Self {
        Self {
            buffer,
            intern,
            measure,
            outlines,
            layout_reads,
            view_ir,
            scale,
            canvas_w,
            canvas_h,
            scheme,
            slide_index,
            field_ctx,
            sp_autofit,
            layout_read_records: Vec::new(),
            view_margin: 0.0,
            slide_count: 0,
            text_caret_id: None,
            paint_edit_eol: false,
            next_id: 2,
        }
    }

    /// Whether the text of the shape `id` is being edited (its caret is in it): empty bulleted paragraphs show their marker.
    pub fn is_text_edited(&self, id: &str) -> bool {
        self.text_caret_id.as_deref() == Some(id)
    }

    pub fn push_layout_read(
        &mut self,
        node_id: u32,
        kind: LayoutReadKind,
        prop_id: u32,
        autofit: Option<(String, f64, TextAutoFitMode)>,
    ) {
        self.layout_reads.push(node_id, kind, prop_id);
        self.layout_read_records.push(LayoutReadRecord {
            autofit,
            text_extent: None,
        });
    }

    /// Ask for the box around the text painted in element node `node_id` (shape `element_id`): where its text
    /// really is, which is past the frame when the text overflows it.
    pub fn push_text_extent_read(&mut self, node_id: u32, element_id: &str) {
        self.layout_reads
            .push(node_id, LayoutReadKind::ContentRect, 0);
        self.layout_read_records.push(LayoutReadRecord {
            autofit: None,
            text_extent: Some(element_id.to_owned()),
        });
    }

    /// The id the next [`Self::alloc_id`] returns: painters create their root element first.
    pub fn peek_next_id(&self) -> u32 {
        self.next_id
    }

    pub fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}
