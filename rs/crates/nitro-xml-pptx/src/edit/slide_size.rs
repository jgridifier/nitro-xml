// SPDX-License-Identifier: MIT
//! Design > Slide Size (#1429): Widescreen (16:9), Standard (4:3) or a custom size, with
//! PowerPoint's two ways to fit the content: Ensure Fit scales everything down until it all fits
//! on the new slide, Maximize scales it up until the slide is filled (content may run off an
//! edge). Either way the content keeps its proportions and is centred.
//!
//! The change is one uniform scale and an offset, kept on the host as a [`PageTransform`] from the
//! size the deck opened at. The writer scales the opened package by it before overlaying the
//! edits (`write::page_size`), so slides that were never edited, layouts and masters all follow;
//! this module scales the edit model the same way, so a shape edited afterwards lands where the
//! scaled part has it.

use serde::{Deserialize, Serialize};

use super::host::{EditableElement, PptxHost};
use crate::write::page_size::{scale_len, scale_pos, scale_sz};

/// EMU in one CSS pixel (96 dpi).
const EMU_PER_PX: f64 = 9525.0;

/// A slide size change from the opened deck: positions map `x -> s * x + t`, sizes and fonts
/// `v -> s * v` (all in EMU).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageTransform {
    /// The slide size the deck opened at.
    pub from_cx: i64,
    pub from_cy: i64,
    /// The slide size now.
    pub cx: i64,
    pub cy: i64,
    pub s: f64,
    pub tx: f64,
    pub ty: f64,
}

/// How the content follows a size change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideScale {
    /// Scale until everything fits (PowerPoint's Ensure Fit).
    EnsureFit,
    /// Scale until the slide is filled (PowerPoint's Maximize).
    Maximize,
}

impl SlideScale {
    pub fn parse(s: &str) -> Option<Self> {
        match s
            .trim()
            .to_ascii_lowercase()
            .replace([' ', '_', '-'], "")
            .as_str()
        {
            "fit" | "ensurefit" => Some(Self::EnsureFit),
            "maximize" | "maximise" | "max" => Some(Self::Maximize),
            _ => None,
        }
    }
}

/// Widescreen, as PowerPoint sizes it (13.333 in x 7.5 in).
pub const WIDESCREEN: (i64, i64) = (12_192_000, 6_858_000);
/// Standard 4:3 (10 in x 7.5 in).
pub const STANDARD: (i64, i64) = (9_144_000, 6_858_000);
/// PowerPoint's bounds for a slide side: 1 in to 56 in.
pub const MIN_SIDE: i64 = 914_400;
pub const MAX_SIDE: i64 = 51_206_400;

/// One step: `x -> s * x + (tx, ty)`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Affine {
    s: f64,
    tx: f64,
    ty: f64,
}

impl Affine {
    const IDENTITY: Self = Self {
        s: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    fn of(page: Option<&PageTransform>) -> Self {
        page.map_or(Self::IDENTITY, |p| Self {
            s: p.s,
            tx: p.tx,
            ty: p.ty,
        })
    }

    /// `next` after `self`.
    fn then(self, next: Self) -> Self {
        Self {
            s: self.s * next.s,
            tx: next.s * self.tx + next.tx,
            ty: next.s * self.ty + next.ty,
        }
    }

    fn inverse(self) -> Self {
        Self {
            s: 1.0 / self.s,
            tx: -self.tx / self.s,
            ty: -self.ty / self.s,
        }
    }

    fn is_identity(self) -> bool {
        (self.s - 1.0).abs() < 1e-12 && self.tx.abs() < 0.5 && self.ty.abs() < 0.5
    }
}

impl PptxHost {
    /// The slide size in EMU, as a save writes it.
    pub fn slide_size_emu(&self) -> (i64, i64) {
        self.page.map_or(self.opened_emu, |p| (p.cx, p.cy))
    }

    /// Resize every slide to `cx` x `cy` EMU, scaling the content by `scale`. The same size is a no-op.
    pub fn set_slide_size(&mut self, cx: i64, cy: i64, scale: SlideScale) -> Result<(), String> {
        if !(MIN_SIDE..=MAX_SIDE).contains(&cx) || !(MIN_SIDE..=MAX_SIDE).contains(&cy) {
            return Err("slide width and height must be between 1 and 56 inches".to_owned());
        }
        let (from_cx, from_cy) = self.slide_size_emu();
        if (cx, cy) == (from_cx, from_cy) {
            return Ok(());
        }
        if from_cx <= 0 || from_cy <= 0 {
            return Err("the deck has no slide size to scale from".to_owned());
        }
        let (rx, ry) = (cx as f64 / from_cx as f64, cy as f64 / from_cy as f64);
        let s = match scale {
            SlideScale::EnsureFit => rx.min(ry),
            SlideScale::Maximize => rx.max(ry),
        };
        let step = Affine {
            s,
            tx: ((cx as f64 - s * from_cx as f64) / 2.0).round(),
            ty: ((cy as f64 - s * from_cy as f64) / 2.0).round(),
        };
        let total = Affine::of(self.page.as_ref()).then(step);
        let (opened_cx, opened_cy) = self.opened_emu;
        self.page = Some(PageTransform {
            from_cx: opened_cx,
            from_cy: opened_cy,
            cx,
            cy,
            s: total.s,
            tx: total.tx,
            ty: total.ty,
        });
        self.scale_model(step);
        self.scale_layouts(step);
        self.slide_px = (cx as f64 / EMU_PER_PX, cy as f64 / EMU_PER_PX);
        Ok(())
    }

    /// After an undo or redo restored `self.page` over `before`: bring the layouts (not part of a
    /// snapshot) and the canvas size to the restored size.
    pub(crate) fn follow_restored_page(&mut self, before: Option<PageTransform>) {
        if before == self.page {
            return;
        }
        let step = Affine::of(before.as_ref())
            .inverse()
            .then(Affine::of(self.page.as_ref()));
        self.scale_layouts(step);
        let (cx, cy) = self.slide_size_emu();
        self.slide_px = (cx as f64 / EMU_PER_PX, cy as f64 / EMU_PER_PX);
    }

    fn scale_model(&mut self, step: Affine) {
        for slide in &mut self.slides {
            for el in &mut slide.elements {
                scale_element(el, step);
            }
        }
        if let Some(template) = self.new_slide_template.as_mut() {
            for ph in &mut template.placeholders {
                scale_box_px(&mut ph.x, &mut ph.y, &mut ph.width, &mut ph.height, step);
            }
        }
    }

    /// The layout catalog (where Header & Footer and a layout change take placeholder boxes from).
    fn scale_layouts(&mut self, step: Affine) {
        if step.is_identity() {
            return;
        }
        let mut catalog = (*self.catalog).clone();
        for layout in &mut catalog.layouts {
            for ph in &mut layout.placeholders {
                scale_box_px(&mut ph.x, &mut ph.y, &mut ph.width, &mut ph.height, step);
            }
            for deco in &mut layout.decorations {
                scale_box_px(
                    &mut deco.x,
                    &mut deco.y,
                    &mut deco.width,
                    &mut deco.height,
                    step,
                );
                for seg in &mut deco.segments {
                    scale_font_px(&mut seg.font_size, step.s);
                }
            }
        }
        self.catalog = std::sync::Arc::new(catalog);
    }
}

fn scale_box_px(x: &mut f64, y: &mut f64, w: &mut f64, h: &mut f64, step: Affine) {
    *x = scale_pos(*x * EMU_PER_PX, step.s, step.tx) as f64 / EMU_PER_PX;
    *y = scale_pos(*y * EMU_PER_PX, step.s, step.ty) as f64 / EMU_PER_PX;
    *w = scale_len(*w * EMU_PER_PX, step.s) as f64 / EMU_PER_PX;
    *h = scale_len(*h * EMU_PER_PX, step.s) as f64 / EMU_PER_PX;
}

/// A font size in CSS px, through hundredths of a point as the part has it.
fn scale_font_px(px: &mut Option<f64>, s: f64) {
    if let Some(v) = px.as_mut() {
        *v = scale_sz((*v * 75.0).round(), s) as f64 / 75.0;
    }
}

fn scale_axis(px: &mut f64, emu: &mut Option<i64>, f: impl Fn(f64) -> i64) {
    let from = emu.map_or(*px * EMU_PER_PX, |e| e as f64);
    let to = f(from);
    if emu.is_some() {
        *emu = Some(to);
    }
    *px = to as f64 / EMU_PER_PX;
}

/// A top-level shape: its box moves and scales; text sizes scale. A group's children keep their
/// group-local boxes (the group's box carries them) but their text scales.
fn scale_element(el: &mut EditableElement, step: Affine) {
    let s = step.s;
    scale_axis(&mut el.x, &mut el.x_emu, |v| scale_pos(v, s, step.tx));
    scale_axis(&mut el.y, &mut el.y_emu, |v| scale_pos(v, s, step.ty));
    scale_axis(&mut el.width, &mut el.width_emu, |v| scale_len(v, s));
    scale_axis(&mut el.height, &mut el.height_emu, |v| scale_len(v, s));
    scale_text(el, s);
    if let Some(table) = el.table.as_mut() {
        for w in &mut table.column_widths {
            *w = scale_len(*w * EMU_PER_PX, s) as f64 / EMU_PER_PX;
        }
        scale_font_px(&mut table.default_font_px, s);
        for row in &mut table.rows {
            if let Some(h) = row.height.as_mut() {
                *h = scale_len(*h * EMU_PER_PX, s) as f64 / EMU_PER_PX;
            }
            for cell in &mut row.cells {
                for format in &mut cell.formats {
                    if let Some(v) = format.style.get_mut("fontSize") {
                        if let Some(px) = v.as_f64() {
                            let mut size = Some(px);
                            scale_font_px(&mut size, s);
                            *v = serde_json::json!(size.unwrap_or(px));
                        }
                    }
                }
            }
        }
    }
    // A group made in this session is written from the model with `chExt` equal to its box, so
    // its children scale with it; an opened group keeps its authored child space.
    let written_from_model = el.source_sp_index.is_none() && !el.clone_xml;
    for child in &mut el.children {
        scale_child(child, s, written_from_model);
    }
}

fn scale_text(el: &mut EditableElement, s: f64) {
    if let Some(style) = el.text_style.as_mut() {
        scale_font_px(&mut style.font_size, s);
    }
    if let Some(style) = el.orig_text_style.as_mut() {
        scale_font_px(&mut style.font_size, s);
    }
    for seg in &mut el.text_segments {
        scale_font_px(&mut seg.font_size, s);
    }
}

fn scale_child(el: &mut EditableElement, s: f64, boxes: bool) {
    if boxes {
        scale_axis(&mut el.x, &mut el.x_emu, |v| scale_len(v, s));
        scale_axis(&mut el.y, &mut el.y_emu, |v| scale_len(v, s));
        scale_axis(&mut el.width, &mut el.width_emu, |v| scale_len(v, s));
        scale_axis(&mut el.height, &mut el.height_emu, |v| scale_len(v, s));
    }
    scale_text(el, s);
    let boxes = boxes && el.source_sp_index.is_none() && !el.clone_xml;
    for child in &mut el.children {
        scale_child(child, s, boxes);
    }
}
