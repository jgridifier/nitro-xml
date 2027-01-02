// SPDX-License-Identifier: MIT
//! Mutable pptx edit host: slide-owned elements plus text/fill overlays (#84).

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};

use nitro_xml_opc::drawingml::{
    patch_shape_fill, patch_shape_line, resolve_xfrm_emu, EMU_PER_PIXEL,
};
use nitro_xml_opc::edit::{EditError, EditHost, EditScope, HostSnapshot};
use serde::{Deserialize, Serialize};
use serde_json::{json, Number, Value};

/// Serialize a finite f64 the way `JSON.stringify` does (whole numbers as integers).
fn js_num(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n >= i64::MIN as f64 && n <= i64::MAX as f64 {
        Value::Number((n as i64).into())
    } else if let Some(num) = Number::from_f64(n) {
        Value::Number(num)
    } else {
        Value::Null
    }
}

fn js_opt(n: Option<f64>) -> Value {
    match n {
        Some(v) => js_num(v),
        None => Value::Null,
    }
}

use crate::presentation::{LayoutCatalog, NewSlideTemplate, Presentation};
use crate::slide::DumpElement;

use super::shapes::{self, BulletInfoSnap, TextBodyProps, TextSegmentSnap, TextStyleSnap};
use super::table::TableModel;

/// Refusal code (and message prefix) for a host-supplied duplicate id that is already used.
pub(crate) const DUPLICATE_ID_IN_USE: &str = "duplicate_shape_id_in_use";
/// `setShapeText` on a shape that has no `p:txBody` (picture, table, group, a bare `p:sp`).
pub(crate) const TEXT_BODY_MISSING: &str = "text_body_missing";

/// Element kinds PowerPoint can type into: a `p:sp` (text box, autoshape, placeholder), whose
/// `p:txBody` is optional and created on the first edit. A picture, a `p:graphicFrame` (table,
/// chart, SmartArt, OLE), a group and a connector have no text body to create.
pub(crate) fn can_hold_text(type_: &str) -> bool {
    !matches!(
        type_,
        "picture"
            | "table"
            | "group"
            | "conn"
            | "chart"
            | "smartArt"
            | "ole"
            | "contentPart"
            | "ink"
    )
}

fn default_true() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// Whether `id` names an element on the slide or any group descendant.
pub(crate) fn element_id_in_use(elements: &[EditableElement], id: &str) -> bool {
    elements
        .iter()
        .any(|el| el.id == id || element_id_in_use(&el.children, id))
}

/// Give every group descendant of a copied element a fresh editor id, keeping its source XML
/// node reachable through `xml_share_of`, so the copy never repeats a child id of the original.
fn rekey_children(
    children: &mut [EditableElement],
    slide: &[EditableElement],
    allocated: &mut Vec<String>,
) {
    for child in children {
        let old = child.id.clone();
        if child.source_sp_index.is_some() || child.xml_share_of.is_some() {
            child.xml_share_of = child.xml_share_of.clone().or_else(|| Some(old.clone()));
            child.source_sp_index = None;
        }
        child.clone_xml |= child.clone_origin.is_some();
        let mut n = 1;
        let fresh = loop {
            let candidate = format!(
                "{old}-copy{}",
                if n > 1 {
                    format!("-{n}")
                } else {
                    String::new()
                }
            );
            if !element_id_in_use(slide, &candidate) && !allocated.contains(&candidate) {
                break candidate;
            }
            n += 1;
        };
        allocated.push(fresh.clone());
        child.id = fresh;
        child.copied_from = Some(old);
        rekey_children(&mut child.children, slide, allocated);
    }
}

/// `base`, or `base-2`, `base-3`, ... so a duplicate or paste never reuses a live element id.
pub(crate) fn unused_element_id(elements: &[EditableElement], base: &str) -> String {
    let taken = |id: &str| element_id_in_use(elements, id);
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken(id))
        .expect("unbounded range")
}

/// CSS-pixel geometry fields omitted from a patch keep the current value.
#[derive(Debug, Clone, Copy, Default)]
pub struct GeometryPatch {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub rotation: Option<f64>,
    /// `a:xfrm/@flipH` / `@flipV`. A line's end-point drag sets both with its frame.
    pub flip_horizontal: Option<bool>,
    pub flip_vertical: Option<bool>,
    /// `noChangeAspect` on the shape's locks (Format > Size > Lock aspect ratio).
    pub lock_aspect: Option<bool>,
}

/// Fields merged into `textStyle`. `None` means leave the current value.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextStylePatch<'a> {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub font_size: Option<f64>,
    pub color: Option<&'a str>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub double_strike: Option<bool>,
    pub small_caps: Option<bool>,
    pub all_caps: Option<bool>,
    pub baseline: Option<i32>,
    pub typeface: Option<&'a str>,
    /// `a:rPr/@spc` in hundredths of a point; `Some(0)` is an explicit normal spacing.
    pub spacing: Option<i32>,
    /// `RRGGBB` for `a:highlight`; `Some("")` removes it.
    pub highlight: Option<&'a str>,
    /// The address Insert > Link puts on the text; `Some("")` removes the link.
    pub link: Option<&'a str>,
    /// Clear All Formatting: drop the run's direct formatting before the other fields apply.
    pub clear: bool,
}

/// A new shape appended at the front of the slide (z-order end).
#[derive(Debug, Clone)]
pub struct NewShape<'a> {
    pub shape_type: &'a str,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub id: Option<&'a str>,
    /// A line drawn right to left or bottom to top starts at the frame's opposite corner.
    pub flip_horizontal: bool,
    pub flip_vertical: bool,
    /// Arrowheads of an inserted line (PowerPoint's Arrow and Double Arrow). Ignored for shapes that are not lines.
    pub head_end: Option<super::line_end::LineEnd>,
    pub tail_end: Option<super::line_end::LineEnd>,
    /// Give it the style of a shape Office inserts ([`EditableElement::office_style`]). Ignored for lines.
    pub office_style: bool,
}

/// One slide's editable element list (layout/master decorations are not included).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditableSlide {
    /// Stable rail id. Loaded slides use the part path (`ppt/slides/slide1.xml`).
    pub id: String,
    pub path: String,
    /// Speaker notes. `None` serialises as JSON null in the parity snapshot.
    #[serde(default)]
    pub notes: Option<String>,
    pub elements: Vec<EditableElement>,
    /// Part cloned on duplicate (`sourceSlideId`). Omitted from the parity snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_slide_id: Option<String>,
    /// Relationship target for this slide's layout (`../slideLayouts/slideLayout2.xml`).
    /// `None` keeps the target from the opened package. Omitted from the parity
    /// snapshot so undo restores `None` and the writer leaves `.rels` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_target: Option<String>,
    /// `p:sld/@show="0"`: the slide is hidden from the show. Read from the file; the writer sets or clears the
    /// attribute only when this differs from the part's own. Omitted from snapshots when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Format Background (#1429): `Some` once the slide's own background was changed. The writer then writes the
    /// slide's `p:bg` (a colour) or removes it (follow the layout and master); `None` leaves the part's background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<SlideBackground>,
    /// Hide background graphics (#1429): `Some(true)` writes `p:sld/@showMasterSp="0"`, `Some(false)` removes it,
    /// `None` leaves the part as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_master_shapes: Option<bool>,
    /// Transitions tab (#1431): the slide's transition (as opened, or as edited). `None` when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<super::transition::SlideTransition>,
    /// The transition was edited: the writer rewrites the slide's `p:transition`. Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transition_dirty: bool,
    /// Animations tab (#1431): the slide's main sequence in play order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub animations: Vec<super::animation::SlideAnimation>,
    /// The writer rewrites the slide's main sequence from `animations`.
    #[serde(default)]
    pub animations_dirty: bool,
    /// Sections (#1433): this slide's section, an index into [`PptxHost::sections`]; `None` follows the slide before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<u32>,
    /// Comments (#1432): the slide's comment threads, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<super::comments::SlideComment>,
    /// The writer rewrites the slide's comment part from `comments`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub comments_dirty: bool,
}

/// A slide background set from Format Background (#1429).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SlideBackground {
    /// A solid fill: `RRGGBB`, or an encoded theme colour (see `edit::color`).
    Solid(String),
    /// A Gradient variation (`edit::effects::GRADIENT_PRESETS`) of `color`.
    Gradient { color: String, preset: String },
    /// A picture stretched over the slide.
    Picture(crate::edit::picture::PictureData),
    /// No background of its own: the layout's or master's shows (Reset Background).
    Inherit,
}

/// One thumbnail-rail cell. `preview` stays empty until a painter fills it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideThumbnail {
    pub slide_index: u32,
    pub id: String,
    pub preview: Option<Vec<u8>>,
}

/// Package location of a shape's source XML (see [`EditableElement::clone_origin`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneOrigin {
    /// Slide part holding the node (`ppt/slides/slide1.xml`).
    pub part: String,
    /// Index among that part's top-level `p:spTree` shapes.
    pub index: usize,
    /// From that shape down through its groups, for a shape taken out of a group ([`EditableElement::group_slot`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<(usize, usize)>,
}

/// Every element of `elements`, the members of groups included, in document order.
pub(crate) fn walk_elements(elements: &[EditableElement]) -> Vec<&EditableElement> {
    fn walk<'a>(els: &'a [EditableElement], out: &mut Vec<&'a EditableElement>) {
        for el in els {
            out.push(el);
            walk(&el.children, out);
        }
    }
    let mut out = Vec::new();
    walk(elements, &mut out);
    out
}

impl EditableSlide {
    /// Package slide part this slide's source XML and relationships come from: its own path when
    /// loaded, the slide it was duplicated from otherwise.
    pub fn origin_part(&self) -> Option<&str> {
        if self.path.starts_with("ppt/") {
            Some(self.path.as_str())
        } else {
            self.source_slide_id.as_deref()
        }
    }

    /// Clone of `el` (an element of this slide) for the clipboard, stamped with where its source
    /// XML lives so a paste elsewhere can carry it over verbatim.
    pub fn clip_copy(&self, el: &EditableElement) -> EditableElement {
        // The file's shapes in a group made this session too.
        fn stamp(el: &mut EditableElement, part: &str) {
            if let (None, Some(index)) = (&el.clone_origin, el.source_sp_index) {
                el.clone_origin = Some(CloneOrigin {
                    part: part.to_owned(),
                    index,
                    path: Vec::new(),
                });
            }
            for child in &mut el.children {
                stamp(child, part);
            }
        }
        let mut copy = el.clone();
        if let Some(part) = self.origin_part() {
            stamp(&mut copy, part);
        }
        copy
    }
}

/// Whether neither end of a line is attached: the snapshot of any other element leaves the field out.
fn unattached<T>(ends: &[Option<T>; 2]) -> bool {
    ends.iter().all(Option::is_none)
}

/// Slim editor element. Snapshot fields match `parity/undo/snapshot.mjs` `snapshotPptx`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditableElement {
    pub id: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub rotation: f64,
    /// `a:xfrm/@flipH` / `@flipV`. Omitted from snapshots when unset so an unflipped host keeps its shape.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_horizontal: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip_vertical: bool,
    /// `noChangeAspect` of the shape's locks: `Some` once the file or an edit states it, `None` when it never was
    /// (a picture then counts as locked, anything else as free: see [`EditableElement::aspect_locked`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_aspect: Option<bool>,
    /// An explicit geometry edit must materialize an inherited transform on save.
    #[serde(default)]
    pub geometry_dirty: bool,
    /// Applying a layout matched this loaded placeholder to the layout's: save drops its own `a:xfrm` so the shape
    /// inherits the new layout's position and size. Cleared by a later geometry edit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inherit_geometry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_emu: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_emu: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_emu: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_emu: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<TextStyleSnap>,
    #[serde(default)]
    pub text_segments: Vec<TextSegmentSnap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_width: Option<f64>,
    /// Authored `a:ln/a:prstDash/@val` (`dash`). Omitted when the line is solid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_dash: Option<String>,
    /// Shape Fill > Transparency (#1285): percent, 0 opaque to 100 clear, saved as `a:alpha` on the solid fill's colour.
    /// `None` keeps what the file has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_transparency: Option<u8>,
    /// The same for the outline: `a:alpha` on the colour of its solid line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_transparency: Option<u8>,
    /// Shape Effects > Shadow (#1285): a [`super::effects::shadow_spec`] string (a preset's name or typed numbers), or `none` (an empty `a:effectLst`,
    /// which also turns off a shadow the shape's style gives it). `None` keeps what the file has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<String>,
    /// The `a:spPr/a:effectLst` Format Painter painted: the list, or (`Absent`) none of the shape's own. `None` keeps
    /// what the file has. A later Shape Effects choice is written over it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<shapes::EffectsSnap>,
    /// WordArt Styles > Text Outline (#1434): `none` (no outline) or `<width EMU>:<colour>` on every run of the text.
    /// `None` keeps what the file has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_outline: Option<String>,
    /// WordArt Styles > Text Effects > Shadow (#1434): a [`super::effects::SHADOW_PRESETS`] name or `none`, on every run
    /// of the text. `None` keeps what the file has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_shadow: Option<String>,
    /// Shape Fill > Gradient (#1285): a [`super::effects::GRADIENT_PRESETS`] name, made from the shape's fill colour, or
    /// `none` (No Gradient: a solid fill of the gradient's colour). `None` keeps what the file has; a new fill clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_gradient: Option<String>,
    /// Arrowhead at the start (`a:ln/a:headEnd`) and end (`a:ln/a:tailEnd`) of a line, as edited this session. Fields left
    /// `None` keep what the file has. Omitted when unset so an unedited host snapshot keeps its shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_end: Option<super::line_end::LineEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail_end: Option<super::line_end::LineEnd>,
    #[serde(default)]
    pub children: Vec<EditableElement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape_type: Option<String>,
    /// A shape inserted the way Office does it: save writes its `p:style`, so fill, outline and text follow the theme
    /// (accent 1, a darker accent 1 and the light text colour) until something else is chosen for them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub office_style: bool,
    /// Layout placeholder this element materializes (`p:ph` on save, #528).
    /// `None` for ordinary shapes and for placeholders loaded from a slide
    /// part (their source node already carries `p:ph`). Omitted from
    /// snapshots when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<PlaceholderSnap>,
    /// The `p:ph` a shape loaded from a slide part carries (type as parsed, lower-cased). `None` for other shapes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loaded_ph: Option<LoadedPh>,
    /// Applying another layout retyped this loaded placeholder: save writes these `p:ph` attributes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ph_retype: Option<PlaceholderSnap>,
    /// Index of this shape among the slide part's spTree children at open.
    /// `None` for shapes created in this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sp_index: Option<usize>,
    /// The equation this shape is (Insert > Equation, #1441): its text body is the equation, kept as linear text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equation: Option<super::equation::EquationSnap>,
    /// The diagram this graphic frame is (SmartArt, #1442), when it is one this editor lays out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smartart: Option<super::smartart::SmartArtSnap>,
    /// The marker (`none`, `bullet` or `numbered`) a paragraph with no bullet of its own gets at list level 0..=8, from
    /// the shape's list style, the layout and master placeholder and the master text styles. The Bullets and Numbering
    /// buttons look a paragraph up here by its current level, so adding or deleting paragraphs cannot misalign it.
    /// Never written to the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub level_bullets: Vec<String>,
    /// The full marker behind each of `level_bullets`, for rebuilding `text` after an edit. Never written or serialized.
    #[serde(skip)]
    pub level_bullet_info: Vec<crate::edit::shapes::LevelBullet>,
    /// The size, font and alignment list levels 0..=8 give text that names none ([`crate::edit::shapes::LevelText`]).
    /// Empty for a shape made in this session until the view has painted it. Never written or serialized.
    #[serde(skip)]
    pub level_text: Vec<crate::edit::shapes::LevelText>,
    /// When set, this element serializes through another element's source XML
    /// node (upstream `cloneElement` shares `rawXml`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xml_share_of: Option<String>,
    /// Paste clones that source node into a new shape instead of aliasing it,
    /// so the original keeps its transform. Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clone_xml: bool,
    /// Where the shape's source XML lives in the opened package: its slide part and `p:spTree`
    /// shape index. Stamped when the shape is copied, so a paste or duplicate keeps the whole
    /// `p:sp` subtree (run properties, fills, effects, hyperlinks) even on another slide or after
    /// the source was cut. Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_origin: Option<CloneOrigin>,
    /// A member of a group from the file: its place among the group's shapes there, and how many there were, so its
    /// source XML is still found after other members left or the group was taken apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_slot: Option<(usize, usize)>,
    /// Copies made by one duplicate or paste share a group number, so a copied connector can be
    /// glued to the copies of its ends (and only those) on save. `None` for shapes not copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_group: Option<u64>,
    /// The element this one was copied from, until the edit that made it is done.
    #[serde(skip)]
    pub copied_from: Option<String>,
    /// What the start and end of a line or connector are attached to ([`super::connect`]).
    #[serde(default, skip_serializing_if = "unattached")]
    pub glue: [Option<super::connect::Glue>; 2],
    /// `glue` as the file states it. Save writes `a:stCxn` / `a:endCxn` only where the two differ.
    #[serde(default, skip_serializing_if = "unattached")]
    pub file_glue: [super::connect::GlueRef; 2],
    /// The element can hold text (see `can_hold_text`). False for a picture, table, chart,
    /// group or connector.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub text_body: bool,
    /// `text` as parsed from the package. Save rewrites a run's text only when `text` differs
    /// from this; `None` (a shape authored this session) counts as changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_text: Option<String>,
    /// The typed text as parsed (`stored_text_of` the segments: a paragraph break `\n`, an `a:br` `U+000B`). `text`
    /// writes both as `\n`, so save also compares this to tell a line break from a paragraph break (#1382).
    #[serde(skip)]
    pub orig_stored_text: Option<String>,
    /// `text_style` as parsed from the package. Save touches a run's `a:rPr` only for the
    /// style fields that differ from this, so an untouched run keeps its original bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_text_style: Option<TextStyleSnap>,
    /// The shape's own `a:bodyPr` settings (Align Text, Text Direction, wrap, margins), as edited.
    #[serde(default, skip_serializing_if = "TextBodyProps::is_empty")]
    pub body: TextBodyProps,
    /// `body` as parsed from the package. Save rewrites only the `a:bodyPr` attributes that differ from it.
    #[serde(default, skip_serializing_if = "TextBodyProps::is_empty")]
    pub orig_body: TextBodyProps,
    /// A picture's crop (`p:blipFill/a:srcRect`): left, top, right and bottom as fractions of the image (0.25 is 25%).
    /// `None` is no crop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    /// `crop` as parsed from the package. Save rewrites `a:srcRect` only when `crop` differs from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_crop: Option<[f64; 4]>,
    /// `shape_type` as parsed from the package. Change Shape (#1430) rewrites `a:prstGeom` only when `shape_type`
    /// differs from it; `None` for shapes added in the session (their XML is built from `shape_type`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_shape_type: Option<String>,
    /// Alt Text (`p:cNvPr/@descr`) as edited; `Some("")` removes it. Save writes it only when it differs from
    /// `orig_alt_text`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_alt_text: Option<String>,
    /// Insert > Link with the shape selected (#558): `p:cNvPr/a:hlinkClick` to this address; `Some("")` removes it,
    /// `None` leaves the file alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape_link: Option<String>,
    /// The shape's own link as read from the file (`p:cNvPr/a:hlinkClick`, resolved), where Insert > Link starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_shape_link: Option<String>,
    /// Picture Format > Adjust: Corrections, Color and Transparency on the picture's `a:blip`. Save rewrites them only
    /// when they differ from `orig_picture_adjust`, as parsed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture_adjust: Option<crate::picture_adjust::PictureAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_picture_adjust: Option<crate::picture_adjust::PictureAdjust>,
    /// `p:cNvPr/@hidden`: hidden in the Selection Pane. Select All passes it over, as PowerPoint does; Hide / Show
    /// in the pane change it, and the writer puts it on `p:cNvPr` when it differs from `orig_hidden`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub orig_hidden: bool,
    /// `p:cNvPr/@name`, the name the Selection Pane shows. Written when it differs from `orig_name` (a rename).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_name: Option<String>,
    /// A table's Table Style Options and style (`a:tblPr`). `None` when the element is not a table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_look: Option<super::table::TableLook>,
    /// `table_look` as parsed from the package. Save rewrites `a:tblPr` only when `table_look` differs from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_table_look: Option<super::table::TableLook>,
    /// Parsed `a:tbl`. Omitted from the snapshot when the element is not a table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableModel>,
    /// The table grid was inserted or edited this session, so save rewrites `a:tbl`.
    /// Omitted when false so an unedited host snapshot stays the same shape.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub table_authored: bool,
    /// Image of a picture inserted this session. Omitted so an unedited
    /// snapshot stays the same shape. Existing package pictures keep `None`
    /// and are rewritten from their source `p:pic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<super::picture::PictureData>,
    /// A chart inserted this session (#1434): its type and data. Saved as a new chart part with its embedded
    /// workbook on every save; charts from the file keep `None` and their own `p:graphicFrame`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_chart: Option<super::chart::NewChart>,
    /// A chart that came with the file: its part, and what Chart Design changed of it (#1449).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_chart: Option<super::chart::FileChart>,
    /// For each paragraph of `text_segments`, the index of the `a:p` in the opened package whose
    /// `a:pPr` it keeps. Paste sets it so a paragraph it adds inherits the paragraph at the
    /// caret, wherever that sits in the body. Empty means "the paragraph at the same position"
    /// (also used when the count no longer matches). Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub para_src: Vec<usize>,
}

/// `p:ph` of a shape loaded from a slide part (#1172): what Layout matches against the new layout's placeholders.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoadedPh {
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub type_: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idx: Option<String>,
}

/// Layout placeholder a fresh element materializes on save (#528).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaceholderSnap {
    /// Placeholder type as written to `p:ph/@type` (`title`, `ctrTitle`, `body`).
    #[serde(rename = "type")]
    pub type_: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idx: Option<String>,
    /// `p:cNvPr/@name` from the layout shape (`Title 1`, `Content Placeholder 2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl EditableElement {
    pub fn blank(id: impl Into<String>, type_: impl Into<String>) -> Self {
        let type_ = type_.into();
        let text_body = can_hold_text(&type_);
        Self {
            id: id.into(),
            type_,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            rotation: 0.0,
            flip_horizontal: false,
            flip_vertical: false,
            lock_aspect: None,
            geometry_dirty: false,
            inherit_geometry: false,
            x_emu: None,
            y_emu: None,
            width_emu: None,
            height_emu: None,
            text: None,
            text_style: None,
            text_segments: Vec::new(),
            fill_color: None,
            fill_mode: None,
            stroke_color: None,
            stroke_width: None,
            stroke_dash: None,
            fill_transparency: None,
            line_transparency: None,
            shadow: None,
            effects: None,
            text_outline: None,
            text_shadow: None,
            fill_gradient: None,
            head_end: None,
            tail_end: None,
            children: Vec::new(),
            shape_type: None,
            office_style: false,
            placeholder: None,
            loaded_ph: None,
            ph_retype: None,
            level_bullets: Vec::new(),
            level_bullet_info: Vec::new(),
            level_text: Vec::new(),
            source_sp_index: None,
            equation: None,
            smartart: None,
            xml_share_of: None,
            clone_xml: false,
            clone_origin: None,
            group_slot: None,
            copy_group: None,
            copied_from: None,
            glue: [None, None],
            file_glue: [None, None],
            text_body,
            orig_text: None,
            orig_stored_text: None,
            orig_text_style: None,
            body: TextBodyProps::default(),
            orig_body: TextBodyProps::default(),
            crop: None,
            orig_crop: None,
            orig_shape_type: None,
            alt_text: None,
            orig_alt_text: None,
            shape_link: None,
            orig_shape_link: None,
            picture_adjust: None,
            orig_picture_adjust: None,
            hidden: false,
            orig_hidden: false,
            name: None,
            orig_name: None,
            table_look: None,
            orig_table_look: None,
            table: None,
            table_authored: false,
            image: None,
            new_chart: None,
            file_chart: None,
            para_src: Vec::new(),
        }
    }

    /// Whether resizing keeps this shape's proportions: what its locks say, and a picture with no statement is locked
    /// (PowerPoint inserts pictures with the lock on).
    pub fn aspect_locked(&self) -> bool {
        self.lock_aspect.unwrap_or(self.type_ == "picture")
    }

    /// Write pixel geometry and refresh stored EMUs (`resolve_xfrm_emu`). The members of a group scale with its box.
    pub fn set_box(&mut self, x: f64, y: f64, width: f64, height: f64, rotation: f64) {
        if self.type_ == "group" && (width != self.width || height != self.height) {
            let factor = |new: f64, old: f64| if old > 0.0 { new / old } else { 1.0 };
            let (fx, fy) = (factor(width, self.width), factor(height, self.height));
            // Members sit in the group's own space, from its top-left corner.
            for child in &mut self.children {
                let (cx, cy, cw, ch) = (child.x, child.y, child.width, child.height);
                child.set_box(cx * fx, cy * fy, cw * fx, ch * fy, child.rotation);
            }
        }
        self.geometry_dirty = true;
        self.inherit_geometry = false;
        self.x = x;
        self.y = y;
        self.width = width;
        self.height = height;
        self.rotation = rotation;
        self.sync_emus();
    }

    pub fn sync_emus(&mut self) {
        let emu = EMU_PER_PIXEL as f64;
        self.x_emu = Some(resolve_xfrm_emu(self.x, self.x_emu, emu));
        self.y_emu = Some(resolve_xfrm_emu(self.y, self.y_emu, emu));
        self.width_emu = Some(resolve_xfrm_emu(self.width, self.width_emu, emu));
        self.height_emu = Some(resolve_xfrm_emu(self.height, self.height_emu, emu));
    }

    pub fn patch_fill(&mut self, color: Option<Option<String>>, mode: Option<&str>) {
        // A solid colour or No Fill replaces a gradient or a picture fill, as in PowerPoint.
        if color.is_some() || mode.is_some() {
            self.fill_gradient = None;
            if self.type_ != "picture" && mode != Some("picture") {
                self.image = None;
            }
        }
        patch_shape_fill(&mut self.fill_color, &mut self.fill_mode, color, mode);
    }

    /// `dash`: `None` leaves the dash, `Some(None)` clears it, `Some(Some(token))` sets it.
    /// An empty token clears the model's dash. `solid` is kept (as `solid`): the save then removes the
    /// authored `a:prstDash`, so a line the user set back to solid does not keep its old dash.
    pub fn patch_line(
        &mut self,
        color: Option<Option<String>>,
        width: Option<f64>,
        dash: Option<Option<String>>,
    ) {
        patch_shape_line(&mut self.stroke_color, &mut self.stroke_width, color, width);
        if let Some(next) = dash {
            self.stroke_dash = next
                .map(|token| token.trim().to_owned())
                .filter(|token| !token.is_empty())
                .map(|token| {
                    if token.eq_ignore_ascii_case("solid") {
                        "solid".to_owned()
                    } else {
                        token
                    }
                });
        }
    }
}

/// In-memory presentation the shape command runners mutate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PptxHost {
    pub slides: Vec<EditableSlide>,
    /// Template for `add_slide` (Title and Content layout + placeholders,
    /// #528). `None` keeps the old blank slide. Omitted from snapshots when
    /// unset so unedited hosts stay the same shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_slide_template: Option<NewSlideTemplate>,
    /// OPC part names mutated since open (or since the restored snapshot).
    #[serde(default)]
    pub dirty_parts: BTreeSet<String>,
    /// Slide paths whose speaker notes were edited (#541). The writer rewrites
    /// or creates the `notesSlide` part only for these. Omitted when empty so
    /// undo snapshots of an unedited host stay the same shape.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub notes_dirty: BTreeSet<String>,
    /// Slide list changed (add, delete, duplicate, reorder). The package writer
    /// rebuilds `sldIdLst`, relationships and slide parts. Omitted when false so
    /// undo snapshots of an unedited host stay the same shape.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub structure_dirty: bool,
    /// The deck's layouts and the layout each slide opened with (#1172). Not part of an undo snapshot: layouts are
    /// not edited, so a restore keeps the catalog it has.
    #[serde(skip)]
    pub catalog: std::sync::Arc<LayoutCatalog>,
    /// Slide canvas in CSS pixels (96 dpi), for placing an inserted picture. Fixed by the opened
    /// deck, so it is not part of an undo snapshot.
    #[serde(skip)]
    pub slide_px: (f64, f64),
    /// Slide size in EMU the deck opened at (`p:sldSz`).
    #[serde(skip)]
    pub opened_emu: (i64, i64),
    /// Design > Slide Size since open (#1429): the save scales the package by it. Part of an undo
    /// snapshot; omitted when unset so unedited hosts stay the same shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<super::slide_size::PageTransform>,
    /// Design > Variants > Colors and Fonts since open (#1429): the save rewrites the master
    /// themes with it. Part of an undo snapshot; omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_variant: Option<super::theme_variant::ThemeVariant>,
    /// Header & Footer > Apply to All since open (#1428): the save sets every slide master's `p:hf` to it. Part of
    /// an undo snapshot; omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_hf: Option<super::header_footer::MasterHeaderFooter>,
    /// The deck's sections in order (#1433); empty when it has none. Part of an undo snapshot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<super::sections::DeckSection>,
    /// Sections were edited: the save writes `p14:sectionLst` from [`Self::sections`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sections_dirty: bool,
    /// Slide Show > Set Up Slide Show (#1443) as the file has it. Part of an undo snapshot (a restore replaces the
    /// whole host); omitted while it is the default.
    #[serde(
        default,
        skip_serializing_if = "super::show_setup::ShowSetup::is_default"
    )]
    pub orig_show_setup: super::show_setup::ShowSetup,
    /// The setup as edited since open; `None` leaves the file's alone. The save writes it when it differs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_setup: Option<super::show_setup::ShowSetup>,
    /// Video and sound files inserted this session (#1434), by [`super::picture::MediaRef::key`]. Not part of an undo
    /// snapshot (a restore keeps the store, which only grows), so a large video is not copied on every edit.
    #[serde(skip)]
    pub media_store: BTreeMap<String, std::sync::Arc<Vec<u8>>>,
    /// The chart parts the deck opened with, by part name: what a [`super::chart::FileChart`]'s changes apply to. Like
    /// the media store, not part of an undo snapshot.
    #[serde(skip)]
    pub chart_parts: BTreeMap<String, std::sync::Arc<str>>,
    /// Those of [`Self::chart_parts`] whose data is in another file, so it can't be changed here.
    #[serde(skip)]
    pub chart_linked: BTreeSet<String>,
}

impl PptxHost {
    /// Load slide-owned elements. Layout/master decorations stay out of the editor model
    /// so element indexes match the TS `PptxHandler` slide list.
    pub fn open(bytes: &[u8]) -> Result<Self, String> {
        let mut pres = Presentation::open(bytes).map_err(|e| e.to_string())?;
        Self::from_presentation(&mut pres)
    }

    /// Edit host from an already-open [`Presentation`] (viewer soft-share `ensure_edit`).
    /// Parses any slide parts not loaded yet; does not re-open the zip.
    pub fn from_presentation(pres: &mut Presentation) -> Result<Self, String> {
        pres.ensure_all_slides().map_err(|e| e.to_string())?;
        let count = pres.slide_count();
        // Sections (#1433): each slide's section, from the deck's own list.
        let (sections, section_of) = {
            let read = pres.sections();
            let mut of = vec![None; count];
            for (i, (_, slides)) in read.iter().enumerate() {
                for &s in slides {
                    if let Some(slot) = of.get_mut(s) {
                        slot.get_or_insert(i as u32);
                    }
                }
            }
            (read.into_iter().map(|(s, _)| s).collect::<Vec<_>>(), of)
        };
        let mut slides = Vec::with_capacity(count);
        let slide_ids = pres.slide_paths().to_vec();
        let mut chart_parts: BTreeMap<String, std::sync::Arc<str>> = BTreeMap::new();
        for i in 0..count {
            let comments = pres.slide_comments(i);
            let slide = pres.slide(i).map_err(|e| e.to_string())?;
            let path = slide.path.clone();
            let notes = slide.notes_text.clone();
            let mut by_spid: std::collections::HashMap<&str, String> =
                std::collections::HashMap::new();
            let mut elements: Vec<EditableElement> = slide
                .own_elements()
                .enumerate()
                .map(|(i, el)| {
                    if let (Some(part), Some(xml)) = (&el.chart_part_path, &el.chart_xml) {
                        chart_parts
                            .entry(part.clone())
                            .or_insert_with(|| std::sync::Arc::from(xml.as_str()));
                    }
                    let mut editable = editable_from_dump(el);
                    editable.source_sp_index = Some(i);
                    super::slide_link::name_linked_slides(&mut editable, &slide_ids);
                    if let Some(spid) = el.shape_id.as_deref() {
                        by_spid.entry(spid).or_insert_with(|| editable.id.clone());
                    }
                    editable
                })
                .collect();
            // Connectors name the shapes they are attached to by `spid` too, a group's members included.
            let attached: Vec<_> = slide
                .own_elements()
                .enumerate()
                .filter(|(_, el)| el.glue.iter().any(Option::is_some))
                .map(|(i, el)| (i, el.glue.clone()))
                .collect();
            if !attached.is_empty() {
                fn name<'a>(
                    el: &'a DumpElement,
                    ids: &mut std::collections::HashMap<&'a str, &'a str>,
                ) {
                    if let Some(spid) = el.shape_id.as_deref() {
                        ids.entry(spid).or_insert(el.id.as_str());
                    }
                    for child in el.children.iter().flatten() {
                        name(child, ids);
                    }
                }
                let mut ids = std::collections::HashMap::new();
                slide.own_elements().for_each(|el| name(el, &mut ids));
                super::connect::read_glue(&mut elements, &attached, &ids);
            }
            // Animations target shapes by `spid`; the editor names them by element.
            let animations = slide
                .show
                .authored
                .iter()
                .cloned()
                .map(|mut a| {
                    if let Some(id) = a.spid.as_deref().and_then(|s| by_spid.get(s)) {
                        a.target = id.clone();
                    }
                    a
                })
                .collect();
            slides.push(EditableSlide {
                id: path.clone(),
                path,
                notes,
                elements,
                source_slide_id: None,
                layout_target: None,
                hidden: slide.hidden,
                background: None,
                hide_master_shapes: None,
                transition: slide
                    .show
                    .transition
                    .as_ref()
                    .map(super::transition::SlideTransition::from),
                transition_dirty: false,
                animations,
                animations_dirty: false,
                section: section_of.get(i).copied().flatten(),
                comments,
                comments_dirty: false,
            });
        }
        let chart_linked = chart_parts
            .iter()
            .filter(|(part, xml)| pres.chart_data_is_linked(part, xml))
            .map(|(part, _)| part.clone())
            .collect();
        Ok(Self {
            slides,
            new_slide_template: pres.new_slide_template(),
            dirty_parts: BTreeSet::new(),
            notes_dirty: BTreeSet::new(),
            structure_dirty: false,
            catalog: std::sync::Arc::new(pres.layout_catalog().map_err(|e| e.to_string())?),
            slide_px: pres.canvas_size(),
            opened_emu: pres.slide_size_emu(),
            page: None,
            theme_variant: None,
            master_hf: None,
            sections,
            sections_dirty: false,
            orig_show_setup: pres.show_setup(),
            show_setup: None,
            media_store: BTreeMap::new(),
            chart_linked,
            chart_parts,
        })
    }

    /// True when a shape command has marked a slide part, the slide list changed,
    /// or a slide layout relationship override is set.
    pub fn is_dirty(&self) -> bool {
        self.structure_dirty
            || !self.dirty_parts.is_empty()
            || !self.notes_dirty.is_empty()
            || self.slides.iter().any(|s| s.layout_target.is_some())
            || self.page.is_some()
            || self.theme_variant.is_some()
            || self.master_hf.is_some()
            || self.slides.iter().any(|s| s.comments_dirty)
            || self.show_setup_changed()
    }

    /// The show setup the deck has now: the edited one, else the file's.
    pub fn current_show_setup(&self) -> &super::show_setup::ShowSetup {
        self.show_setup.as_ref().unwrap_or(&self.orig_show_setup)
    }

    /// Whether Set Up Slide Show changed the file's setup (the save writes `p:showPr`).
    pub fn show_setup_changed(&self) -> bool {
        self.show_setup
            .as_ref()
            .is_some_and(|s| *s != self.orig_show_setup)
    }

    pub(crate) fn touch(&mut self, slide_index: u32) -> Result<(), String> {
        let path = self
            .slides
            .get(slide_index as usize)
            .ok_or_else(|| format!("slide {slide_index} missing"))?
            .path
            .clone();
        self.dirty_parts.insert(path);
        Ok(())
    }

    pub fn slide_mut(&mut self, index: u32) -> Result<&mut EditableSlide, String> {
        self.slides
            .get_mut(index as usize)
            .ok_or_else(|| format!("slide {index} missing"))
    }

    pub fn slide(&self, index: u32) -> Result<&EditableSlide, String> {
        self.slides
            .get(index as usize)
            .ok_or_else(|| format!("slide {index} missing"))
    }

    /// `snapshotPptx` projection (also the undo-parity snapshot).
    pub fn model_snapshot(&self) -> Value {
        self.undo_parity_snapshot()
    }

    /// Thumbnail rail in slide order. Preview bytes are a stub (`None`).
    pub fn thumbnails(&self) -> Vec<SlideThumbnail> {
        self.slides
            .iter()
            .enumerate()
            .map(|(slide_index, slide)| SlideThumbnail {
                slide_index: slide_index as u32,
                id: slide.id.clone(),
                preview: None,
            })
            .collect()
    }

    pub fn undo_parity_snapshot(&self) -> Value {
        let slides: Vec<Value> = self
            .slides
            .iter()
            .enumerate()
            .map(|(slide_index, slide)| {
                json!({
                    "slideIndex": slide_index,
                    "id": slide.id,
                    "notes": slide.notes,
                    "elements": slide.elements.iter().map(project_element).collect::<Vec<_>>(),
                })
            })
            .collect();
        let thumbnails: Vec<Value> = slides
            .iter()
            .map(|slide| {
                json!({
                    "slideIndex": slide["slideIndex"],
                    "id": slide["id"],
                    "preview": Value::Null,
                })
            })
            .collect();
        json!({
            "format": "pptx",
            "slides": slides,
            "thumbnails": thumbnails,
        })
    }
}

/// A placeholder made for any content (Title and Content's, not a text-only body) that nobody has filled yet.
fn is_empty_content_placeholder(el: &EditableElement) -> bool {
    let holds_content = match (&el.placeholder, &el.loaded_ph) {
        (Some(ph), _) => {
            matches!(ph.type_.as_str(), "obj" | "tbl")
                || ph.name.as_deref().is_some_and(|n| {
                    n.starts_with("Content Placeholder") || n.starts_with("Table Placeholder")
                })
        }
        (None, Some(ph)) => matches!(ph.type_.as_deref(), None | Some("obj") | Some("tbl")),
        (None, None) => false,
    };
    holds_content && el.type_ == "text" && el.text.as_deref().unwrap_or("").trim().is_empty()
}

fn editable_from_dump(el: &DumpElement) -> EditableElement {
    // Own geometry matches the TS editor model (inherited xfrm is already folded
    // into x/y by the parser when the shape has no own transform — same as upstream).
    let editor = el.editor_text.as_ref();
    let has_text = el.text.is_some() || editor.is_some();
    let text_style = if has_text {
        Some(TextStyleSnap {
            bold: editor.map(|e| e.bold).unwrap_or(false),
            italic: editor.map(|e| e.italic).unwrap_or(false),
            not_bold: false,
            not_italic: false,
            // Authored `a:rPr` only. Paint-resolved theme sizes stay unset so
            // `gen-pptx-slides-10` (no run properties) keeps fontSize/color null.
            font_size: editor.and_then(|e| e.font_size),
            color: editor.and_then(|e| e.color.clone()),
            underline: None,
            strike: None,
            double_strike: None,
            small_caps: None,
            all_caps: None,
            baseline: None,
            typeface: None,
            spacing: None,
            highlight: None,
            link: None,
            ext: Default::default(),
            auto_fit: editor.and_then(|e| e.auto_fit),
            auto_fit_mode: editor.and_then(|e| e.auto_fit_mode.clone()),
            fit_scale: editor.and_then(|e| e.fit_scale),
        })
    } else {
        None
    };
    let text_style_orig = text_style.clone();
    let text_segments = if let Some(editor) = editor.filter(|e| !e.segments.is_empty()) {
        editor.segments.clone()
    } else {
        match &el.text {
            Some(text) => vec![TextSegmentSnap {
                text: text.clone(),
                ..TextSegmentSnap::default()
            }],
            None => Vec::new(),
        }
    };
    let orig_stored_text = el
        .text
        .as_ref()
        .map(|_| shapes::stored_text_of(&text_segments));
    let mut out = EditableElement {
        id: el.id.clone(),
        type_: el.type_.clone(),
        x: el.x,
        y: el.y,
        width: el.width,
        height: el.height,
        rotation: el.rotation.unwrap_or(0.0),
        flip_horizontal: el.flip_horizontal,
        flip_vertical: el.flip_vertical,
        lock_aspect: el.lock_aspect,
        geometry_dirty: false,
        inherit_geometry: false,
        x_emu: el.x_emu,
        y_emu: el.y_emu,
        width_emu: el.width_emu,
        height_emu: el.height_emu,
        text: el.text.clone(),
        text_style,
        text_segments,
        // Resolved theme paints stay off the editor model (gen-pptx has no authored
        // fill). An authored `a:noFill` is `fillMode: none` + `fillColor: transparent`.
        fill_color: match el.fill_mode.as_deref() {
            Some("none") => Some("transparent".to_owned()),
            _ => None,
        },
        fill_mode: match el.fill_mode.as_deref() {
            Some("none") => Some("none".to_owned()),
            _ => None,
        },
        stroke_color: None,
        stroke_width: None,
        stroke_dash: None,
        fill_transparency: None,
        line_transparency: None,
        shadow: None,
        effects: None,
        text_outline: None,
        text_shadow: None,
        fill_gradient: None,
        head_end: None,
        tail_end: None,
        children: el
            .children
            .as_ref()
            .map(|kids| {
                let place = |(k, kid): (usize, _)| {
                    let mut child = editable_from_dump(kid);
                    child.group_slot = Some((k, kids.len()));
                    child
                };
                kids.iter().enumerate().map(place).collect()
            })
            .unwrap_or_default(),
        shape_type: el.shape_type.clone(),
        office_style: false,
        placeholder: None,
        loaded_ph: (el.placeholder_type.is_some() || el.placeholder_idx.is_some()).then(|| {
            LoadedPh {
                type_: el.placeholder_type.clone(),
                idx: el.placeholder_idx.clone(),
            }
        }),
        ph_retype: None,
        level_bullets: el
            .inherited_level_bullets
            .iter()
            .map(|k| (*k).to_owned())
            .collect(),
        level_bullet_info: el.inherited_level_bullet_info.clone(),
        level_text: el.inherited_level_text.clone(),
        source_sp_index: None,
        equation: el.equation.as_ref().filter(|q| q.lossless).map(|q| {
            super::equation::EquationSnap {
                linear: q.linear.clone(),
                display: q.display,
                dirty: false,
            }
        }),
        smartart: (el.type_ == "smartArt")
            .then(|| {
                el.smartart_data_xml
                    .as_deref()
                    .and_then(super::smartart::read_data)
            })
            .flatten(),
        xml_share_of: None,
        clone_xml: false,
        clone_origin: None,
        group_slot: None,
        copy_group: None,
        copied_from: None,
        glue: [None, None],
        file_glue: [None, None],
        text_body: can_hold_text(&el.type_),
        orig_text: el.text.clone(),
        orig_stored_text,
        orig_text_style: text_style_orig,
        body: editor.map(|e| e.body.clone()).unwrap_or_default(),
        orig_body: editor.map(|e| e.body.clone()).unwrap_or_default(),
        crop: picture_crop(el),
        orig_crop: picture_crop(el),
        orig_shape_type: el.shape_type.clone(),
        alt_text: el.alt_text.clone(),
        orig_alt_text: el.alt_text.clone(),
        shape_link: None,
        orig_shape_link: el.shape_link.clone(),
        picture_adjust: el.picture_adjust,
        orig_picture_adjust: el.picture_adjust,
        hidden: el.hidden,
        orig_hidden: el.hidden,
        name: el.name.clone(),
        orig_name: el.name.clone(),
        table_look: el.table_data.as_ref().map(|t| t.look.clone()),
        orig_table_look: el.table_data.as_ref().map(|t| t.look.clone()),
        table: el.table_data.as_ref().map(TableModel::from_parsed),
        table_authored: false,
        image: None,
        new_chart: None,
        file_chart: el
            .chart_part_path
            .as_ref()
            .filter(|_| el.type_ == "chart")
            .map(|part| super::chart::FileChart {
                part: part.clone(),
                ..Default::default()
            }),
        para_src: Vec::new(),
    };
    super::equation::show_as_linear(&mut out);
    out
}

/// A loaded picture's `a:srcRect` crop as fractions, `None` when it has none.
fn picture_crop(el: &DumpElement) -> Option<[f64; 4]> {
    if el.type_ != "picture" {
        return None;
    }
    let fit = el.image_fit?;
    let crop = [fit[0], fit[1], fit[2], fit[3]];
    crop.iter().any(|v| *v != 0.0).then_some(crop)
}

fn project_element(el: &EditableElement) -> Value {
    let children = if el.type_ == "group" || !el.children.is_empty() {
        Value::Array(el.children.iter().map(project_element).collect())
    } else {
        Value::Null
    };
    let mut value = json!({
        "id": el.id,
        "x": js_num(el.x),
        "y": js_num(el.y),
        "width": js_num(el.width),
        "height": js_num(el.height),
        "rotation": js_num(el.rotation),
        "text": el.text,
        "textStyle": project_style(el.text_style.as_ref()),
        "textSegments": el.text_segments.iter().map(project_segment).collect::<Vec<_>>(),
        "fillColor": el.fill_color,
        "fillMode": el.fill_mode,
        "strokeColor": el.stroke_color,
        "strokeWidth": js_opt(el.stroke_width),
        "children": children,
    });
    if let Some(table) = &el.table {
        value["tableData"] = project_table(table);
    }
    value
}

fn project_segment(seg: &TextSegmentSnap) -> Value {
    let mut value = json!({
        "text": seg.text,
        "bold": seg.bold,
        "italic": seg.italic,
        "fontSize": js_opt(seg.font_size),
        "color": seg.color,
    });
    if seg.underline {
        value["underline"] = Value::Bool(true);
    }
    if let Some(align) = &seg.align {
        value["align"] = Value::String(align.clone());
    }
    if let Some(info) = project_bullet(seg.bullet_info.as_ref()) {
        value["bulletInfo"] = info;
    }
    value
}

fn project_bullet(info: Option<&BulletInfoSnap>) -> Option<Value> {
    let info = info?;
    let mut value = serde_json::Map::new();
    if let Some(ch) = &info.char {
        value.insert("char".to_owned(), Value::String(ch.clone()));
    }
    if let Some(kind) = &info.auto_num_type {
        value.insert("autoNumType".to_owned(), Value::String(kind.clone()));
    }
    if info.auto_num_type.is_some() {
        if let Some(start) = info.auto_num_start_at {
            value.insert("autoNumStartAt".to_owned(), json!(start));
        }
        if let Some(index) = info.paragraph_index {
            value.insert("paragraphIndex".to_owned(), json!(index));
        }
    }
    if info.none {
        value.insert("none".to_owned(), Value::Bool(true));
    }
    if value.is_empty() {
        None
    } else {
        Some(Value::Object(value))
    }
}

fn project_table(table: &TableModel) -> Value {
    json!({
        "columnWidths": table.column_widths.iter().copied().map(js_num).collect::<Vec<_>>(),
        "rows": table.rows.iter().map(|row| {
            let mut value = json!({
                "cells": row.cells.iter().map(project_cell).collect::<Vec<_>>(),
            });
            if let Some(height) = row.height {
                if height != 0.0 {
                    value["height"] = js_num(height);
                }
            }
            value
        }).collect::<Vec<_>>(),
    })
}

fn project_cell(cell: &super::table::TableCellModel) -> Value {
    let mut value = json!({ "text": cell.text });
    if cell.grid_span > 1 {
        value["gridSpan"] = json!(cell.grid_span);
    }
    if cell.row_span > 1 {
        value["rowSpan"] = json!(cell.row_span);
    }
    if cell.h_merge {
        value["hMerge"] = Value::Bool(true);
    }
    if cell.v_merge {
        value["vMerge"] = Value::Bool(true);
    }
    value
}

fn project_style(style: Option<&TextStyleSnap>) -> Value {
    match style {
        None => Value::Null,
        Some(s) => {
            let mut value = json!({
                "bold": s.bold,
                "italic": s.italic,
                "fontSize": js_opt(s.font_size),
                "color": s.color,
            });
            if let Some(auto_fit) = s.auto_fit {
                value["autoFit"] = Value::Bool(auto_fit);
            }
            if let Some(mode) = &s.auto_fit_mode {
                value["autoFitMode"] = Value::String(mode.clone());
            }
            value
        }
    }
}

impl PptxHost {
    pub fn resolve_index(
        slide: &EditableSlide,
        element_id: Option<&str>,
        element_index: Option<u32>,
    ) -> Result<usize, String> {
        if let Some(id) = element_id {
            return slide
                .elements
                .iter()
                .position(|el| el.id == id)
                .ok_or_else(|| format!("element {id} missing"));
        }
        let idx = element_index.unwrap_or(0) as usize;
        if idx >= slide.elements.len() {
            return Err(format!(
                "element index {idx} missing on slide {}",
                slide.path
            ));
        }
        Ok(idx)
    }

    pub fn set_shape_text(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        text: &str,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        let el = &mut slide.elements[idx];
        if !el.text_body {
            return Err(format!(
                "{TEXT_BODY_MISSING}: shape {} cannot hold text",
                el.id
            ));
        }
        // An equation's text is its linear form: typing in it changes the equation (#1441).
        if let Some(q) = el.equation.as_mut() {
            q.linear = text.to_owned();
            q.dirty = true;
        }
        let segments =
            shapes::remap_text_to_segments(text, &el.text_segments, el.text_style.as_ref());
        // The summary spells list markers out and a line break as `\n`, as the loader does (#1382).
        el.text = Some(shapes::summary_text_of(&segments, &el.level_bullet_info));
        el.text_segments = segments;
        // Typing that adds or removes a paragraph no longer lines up with the paste bookkeeping.
        let paragraphs = 1 + el
            .text_segments
            .iter()
            .filter(|s| s.is_paragraph_break || (s.text == "\n" && !s.is_line_break))
            .count();
        if el.para_src.len() != paragraphs {
            el.para_src.clear();
        }
        self.touch(slide_index)
    }

    pub fn patch_geometry(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        patch: GeometryPatch,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        let el = &mut slide.elements[idx];
        el.set_box(
            patch.x.unwrap_or(el.x),
            patch.y.unwrap_or(el.y),
            patch.width.unwrap_or(el.width),
            patch.height.unwrap_or(el.height),
            patch.rotation.unwrap_or(el.rotation),
        );
        el.flip_horizontal = patch.flip_horizontal.unwrap_or(el.flip_horizontal);
        el.flip_vertical = patch.flip_vertical.unwrap_or(el.flip_vertical);
        if patch.lock_aspect.is_some() {
            el.lock_aspect = patch.lock_aspect;
        }
        self.touch(slide_index)
    }

    /// Attach the line `element_id` at its `start`, its `end` or `both` to the nearest connection points
    /// ([`super::connect::attach`]); the newest shape when no element is named.
    pub fn attach_line(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        which: &str,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let index = match (element_id, element_index) {
            (None, None) => slide.elements.len().checked_sub(1).ok_or("no line")?,
            _ => Self::resolve_index(slide, element_id, element_index)?,
        };
        super::connect::attach(&mut slide.elements, index, which);
        self.touch(slide_index)
    }

    pub fn set_text_style(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        patch: TextStylePatch<'_>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        let el = &mut slide.elements[idx];
        {
            let style = el.text_style.get_or_insert_with(TextStyleSnap::default);
            if let Some(bold) = patch.bold {
                style.bold = bold;
                style.not_bold = !bold;
            }
            if let Some(italic) = patch.italic {
                style.italic = italic;
                style.not_italic = !italic;
            }
            if let Some(font_size) = patch.font_size {
                style.font_size = Some(font_size);
            }
            if let Some(color) = patch.color {
                style.color = Some(color.to_owned());
            }
            if let Some(underline) = patch.underline {
                style.underline = Some(underline);
            }
            if let Some(strike) = patch.strike {
                style.strike = Some(strike);
            }
            if let Some(double_strike) = patch.double_strike {
                style.double_strike = Some(double_strike);
            }
            if let Some(small_caps) = patch.small_caps {
                style.small_caps = Some(small_caps);
            }
            if let Some(all_caps) = patch.all_caps {
                style.all_caps = Some(all_caps);
            }
            if let Some(baseline) = patch.baseline {
                style.baseline = Some(baseline);
            }
            if let Some(typeface) = patch.typeface {
                style.typeface = Some(typeface.to_owned());
            }
            if let Some(spacing) = patch.spacing {
                style.spacing = Some(spacing);
            }
            if let Some(highlight) = patch.highlight {
                style.highlight = Some(highlight.to_owned());
            }
        }
        if let Some(spacing) = patch.spacing {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.spacing = Some(spacing);
            }
        }
        if let Some(highlight) = patch.highlight {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.highlight = (!highlight.is_empty()).then(|| highlight.to_owned());
            }
        }
        if let Some(link) = patch.link {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break || seg.is_list_marker {
                    continue;
                }
                seg.link = Some(link.to_owned());
            }
        }
        if let Some(underline) = patch.underline {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.underline = underline;
            }
        }
        if let Some(strike) = patch.strike {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.strike = strike;
            }
        }
        if let Some(double_strike) = patch.double_strike {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.double_strike = double_strike;
            }
        }
        if let Some(small_caps) = patch.small_caps {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.small_caps = small_caps;
            }
        }
        if let Some(all_caps) = patch.all_caps {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.all_caps = all_caps;
            }
        }
        if let Some(baseline) = patch.baseline {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.baseline = if baseline == 0 { None } else { Some(baseline) };
            }
        }
        if let Some(typeface) = patch.typeface {
            for seg in &mut el.text_segments {
                if seg.is_paragraph_break || seg.is_line_break {
                    continue;
                }
                seg.typeface = Some(typeface.to_owned());
            }
        }
        // The text to come in an empty paragraph takes the box's format, so the ribbon and what is typed agree with it.
        let format = TextStylePatch {
            bold: patch.bold,
            italic: patch.italic,
            font_size: patch.font_size,
            color: patch.color,
            ..TextStylePatch::default()
        };
        for seg in el
            .text_segments
            .iter_mut()
            .filter(|seg| super::range::is_text_to_come(seg))
        {
            super::range::apply_patch(seg, &format);
        }
        self.touch(slide_index)
    }

    pub fn add_shape(&mut self, slide_index: u32, shape: NewShape<'_>) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let id = shape
            .id
            .map(str::to_owned)
            .unwrap_or_else(|| format!("added-shape-{slide_index}-{}", slide.elements.len()));
        let mut el = EditableElement::blank(id, "shape");
        el.shape_type = Some(shape.shape_type.to_owned());
        el.set_box(shape.x, shape.y, shape.width, shape.height, 0.0);
        el.flip_horizontal = shape.flip_horizontal;
        el.flip_vertical = shape.flip_vertical;
        if crate::render::is_open_line_preset(Some(shape.shape_type))
            || shapes::OUTLINE_PRESETS.contains(&shape.shape_type)
        {
            // PowerPoint's Line has an outline and no fill; with no outline it would not paint at all.
            el.patch_fill(Some(Some("transparent".to_owned())), Some("none"));
            el.patch_line(
                Some(Some(shapes::DEFAULT_LINE_COLOR.to_owned())),
                Some(shapes::DEFAULT_LINE_WIDTH_PX),
                None,
            );
            el.head_end = shape.head_end;
            el.tail_end = shape.tail_end;
        } else if shape.office_style {
            el.office_style = true;
            el.patch_fill(
                Some(Some(shapes::OFFICE_SHAPE_FILL.to_owned())),
                Some("solid"),
            );
            // Its text sits in the middle of the shape.
            el.body.anchor = Some("ctr".to_owned());
            el.text = Some(String::new());
            el.text_segments.push(TextSegmentSnap {
                align: Some("center".to_owned()),
                ..TextSegmentSnap::default()
            });
        } else {
            // ElementFactory default solid fill.
            el.patch_fill(
                Some(Some(shapes::DEFAULT_SHAPE_FILL.to_owned())),
                Some("solid"),
            );
        }
        slide.elements.push(el);
        self.touch(slide_index)
    }

    /// Append a 2×2 table (`p:graphicFrame` / `a:tbl`) on the slide.
    pub fn add_table(
        &mut self,
        slide_index: u32,
        id: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> Result<(), String> {
        self.add_table_grid(slide_index, id, (x, y, width, height), (2, 2))
    }

    /// Remove the slide's first empty content placeholder and give back its box `(x, y, width, height)`: what is inserted
    /// goes there, as in PowerPoint. `None` when the slide has none.
    fn take_empty_content_box(
        &mut self,
        slide_index: u32,
    ) -> Result<Option<(f64, f64, f64, f64)>, String> {
        let slide = self.slide_mut(slide_index)?;
        let at = slide.elements.iter().position(is_empty_content_placeholder);
        Ok(at.map(|at| {
            let ph = slide.elements.remove(at);
            (ph.x, ph.y, ph.width, ph.height)
        }))
    }

    /// Insert > Table: an empty `rows` × `cols` table where PowerPoint puts one. It takes the place of the slide's first
    /// empty content placeholder; without one it is two thirds of the slide wide and centred, from the top of a box of
    /// the same shape as PowerPoint's (three by two).
    pub fn insert_table(
        &mut self,
        slide_index: u32,
        id: &str,
        (rows, cols): (usize, usize),
    ) -> Result<(), String> {
        let (sw, sh) = self.slide_px;
        let height = super::table::DEFAULT_INSERTED_ROW_HEIGHT * rows as f64;
        let bounds = match self.take_empty_content_box(slide_index)? {
            Some((x, y, width, _)) => (x, y, width, height),
            None => {
                let width = sw * 2.0 / 3.0;
                let top = ((sh - width * 2.0 / 3.0) / 2.0).max(0.0);
                ((sw - width) / 2.0, top, width, height)
            }
        };
        self.add_table_grid(slide_index, id, bounds, (rows, cols))
    }

    /// Append an empty `rows` × `cols` table on the slide, in the box `(x, y, width, height)`.
    pub fn add_table_grid(
        &mut self,
        slide_index: u32,
        id: &str,
        (x, y, width, height): (f64, f64, f64, f64),
        (rows, cols): (usize, usize),
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let mut el = EditableElement::blank(id, "table");
            el.set_box(x, y, width, height, 0.0);
            el.table = Some(super::table::TableModel::blank_grid(rows, cols));
            el.table_look = Some(super::table::TableLook::inserted());
            el.table_authored = true;
            slide.elements.push(el);
        }
        self.touch(slide_index)
    }

    /// Append a chart inserted this session (#1434) the way PowerPoint's Insert Chart places one: in the slide's first
    /// empty content placeholder, else 8 in by 4.5 in (kept to 90% of the slide) and centred. Its part and embedded
    /// workbook are written on save from `chart`.
    pub fn add_chart(
        &mut self,
        slide_index: u32,
        id: &str,
        chart: super::chart::NewChart,
    ) -> Result<(), String> {
        chart.validate()?;
        let (sw, sh) = self.slide_px;
        let width = 768.0f64.min(sw * 0.9);
        let height = 432.0f64.min(sh * 0.9);
        if element_id_in_use(&self.slide_mut(slide_index)?.elements, id) {
            return Err(format!(
                "{DUPLICATE_ID_IN_USE}: element id {id} is already on the slide"
            ));
        }
        let (x, y, width, height) = self.take_empty_content_box(slide_index)?.unwrap_or((
            (sw - width) / 2.0,
            (sh - height) / 2.0,
            width,
            height,
        ));
        {
            let slide = self.slide_mut(slide_index)?;
            let mut el = EditableElement::blank(id, "chart");
            el.set_box(x, y, width, height, 0.0);
            el.new_chart = Some(chart);
            slide.elements.push(el);
        }
        self.touch(slide_index)
    }

    /// The chart part `element_id` shows, with every change so far: written out for a chart inserted this session, the
    /// file's part with the changes made for one that came with it.
    pub fn chart_xml(&self, slide_index: u32, element_id: &str) -> Result<String, String> {
        let slide = self.slide(slide_index)?;
        let el = slide
            .elements
            .iter()
            .find(|e| e.id == element_id)
            .ok_or_else(|| format!("element {element_id} missing"))?;
        if let Some(chart) = &el.new_chart {
            return Ok(chart.chart_xml("rId1"));
        }
        let missing =
            || format!("chart_not_editable: {element_id} is not a chart this editor can change");
        let file = el.file_chart.as_ref().ok_or_else(missing)?;
        let xml = self.chart_parts.get(&file.part).ok_or_else(missing)?;
        // The formulas of data in another shape are settled on save, with the workbook.
        file.apply(xml, None)
    }

    /// Chart Design (#1434, #1449): change the look or the data of a chart, whether it was inserted this session or came
    /// with the file.
    pub fn set_chart(
        &mut self,
        slide_index: u32,
        element_id: &str,
        change: &nitro_xml_opc::chart::ChartChange,
        data: Option<nitro_xml_opc::chart::ChartData>,
    ) -> Result<(), String> {
        if let Some(d) = &data {
            super::chart::check_data(&d.categories, &d.series)?;
            let linked = self
                .slide(slide_index)?
                .elements
                .iter()
                .find(|e| e.id == element_id)
                .and_then(|e| e.file_chart.as_ref())
                .is_some_and(|f| self.chart_linked.contains(&f.part));
            if linked {
                return Err(
                    "chart_data_linked: this chart's data is in another file; change it there"
                        .into(),
                );
            }
        }
        let was = self.slide(slide_index)?.clone();
        {
            let slide = self.slide_mut(slide_index)?;
            let el = slide
                .elements
                .iter_mut()
                .find(|e| e.id == element_id)
                .ok_or_else(|| format!("element {element_id} missing"))?;
            if let Some(chart) = el.new_chart.as_mut() {
                chart.restyle(change);
                if let Some(d) = data {
                    chart.categories = d.categories;
                    chart.series = d.series;
                }
                chart.validate()?;
            } else if let Some(file) = el.file_chart.as_mut() {
                file.change = file.change.then(change);
                if data.is_some() {
                    file.data = data;
                }
            }
        }
        // A part that can't take the change says so now, not when the deck is saved.
        if let Err(e) = self.chart_xml(slide_index, element_id) {
            *self.slide_mut(slide_index)? = was;
            return Err(e);
        }
        self.touch(slide_index)
    }

    /// Append a picture (`p:pic` / `a:blip`) from image file bytes (PNG, JPEG, GIF or BMP), at the
    /// image's natural size (96 dpi) scaled down to fit the slide and centred on `centre` (the slide
    /// centre when `None`), clamped onto the slide. The bytes are written to `ppt/media` on save.
    /// Fill mode stays unset so `apply_fill` does not replace the blip. A non-image or a header cut
    /// short is refused with `picture_*: ...` and nothing is added.
    pub fn add_picture(
        &mut self,
        slide_index: u32,
        id: &str,
        bytes: &[u8],
        centre: Option<(f64, f64)>,
    ) -> Result<(), String> {
        let info = super::picture::sniff(bytes).map_err(|e| e.to_string())?;
        let (x, y, width, height) =
            super::picture::placement((info.width, info.height), self.slide_px, centre)
                .map_err(|e| e.to_string())?;
        {
            let slide = self.slide_mut(slide_index)?;
            if element_id_in_use(&slide.elements, id) {
                return Err(format!(
                    "{DUPLICATE_ID_IN_USE}: element id {id} is already on the slide"
                ));
            }
            let mut el = EditableElement::blank(id, "picture");
            el.set_box(x, y, width, height, 0.0);
            // PowerPoint inserts a picture with its aspect ratio locked.
            el.lock_aspect = Some(true);
            el.image = Some(super::picture::PictureData {
                format: info.format,
                bytes: bytes.to_vec(),
                svg: None,
                media: None,
            });
            slide.elements.push(el);
        }
        self.touch(slide_index)
    }

    /// Append an SVG picture (Insert > Icons, an SVG file): `svg` is the markup and `fallback` the PNG copy
    /// PowerPoint keeps beside it (none saves the picture SVG-only). `size` is the box in pixels (one side may be
    /// left out and follows the SVG's proportions); without it the SVG's own size, scaled down to fit the slide.
    /// Centred on `centre` (the slide centre when `None`) and kept on the slide, with its aspect ratio locked.
    pub fn add_svg_picture(
        &mut self,
        slide_index: u32,
        id: &str,
        svg: &str,
        fallback: Option<&[u8]>,
        centre: Option<(f64, f64)>,
        size: (Option<f64>, Option<f64>),
    ) -> Result<(), String> {
        let (nw, nh) = super::picture::svg_size(svg).map_err(|e| e.to_string())?;
        if let Some(png) = fallback {
            let info = super::picture::sniff(png).map_err(|e| e.to_string())?;
            if info.format != super::picture::ImageFormat::Png {
                return Err("picture_fallback_invalid: an SVG's fallback is a PNG".to_owned());
            }
        }
        let (w, h) = match size {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w * nh / nw),
            (None, Some(h)) => (h * nw / nh, h),
            (None, None) => (nw, nh),
        };
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return Err("picture_size_invalid: width and height are more than 0".to_owned());
        }
        let (sw, sh) = self.slide_px;
        let scale = (sw / w).min(sh / h).min(1.0);
        let (w, h) = (w * scale, h * scale);
        let (cx, cy) = centre.unwrap_or((sw / 2.0, sh / 2.0));
        let x = (cx - w / 2.0).clamp(0.0, (sw - w).max(0.0));
        let y = (cy - h / 2.0).clamp(0.0, (sh - h).max(0.0));
        {
            let slide = self.slide_mut(slide_index)?;
            if element_id_in_use(&slide.elements, id) {
                return Err(format!(
                    "{DUPLICATE_ID_IN_USE}: element id {id} is already on the slide"
                ));
            }
            let mut el = EditableElement::blank(id, "picture");
            el.set_box(x, y, w, h, 0.0);
            el.lock_aspect = Some(true);
            el.image = Some(super::picture::PictureData {
                format: super::picture::ImageFormat::Png,
                bytes: fallback.map(<[u8]>::to_vec).unwrap_or_default(),
                svg: Some(svg.to_owned()),
                media: None,
            });
            slide.elements.push(el);
        }
        self.touch(slide_index)
    }

    /// Insert > Video / Audio (#1434): a picture that plays `media`. `poster` (PNG or JPEG) is the still it shows, a
    /// video's first frame as a rule; without one a plain poster is drawn (a dark 16:9 frame with a play mark, or a
    /// speaker for a sound). A video takes the poster's size scaled down to fit the slide, a sound a small icon; both
    /// are centred on `centre` (the slide centre when `None`). The file is saved as `ppt/media/mediaN.<ext>`, named by
    /// `a:videoFile` / `a:audioFile` and `p14:media`, as PowerPoint saves it.
    pub fn add_media(
        &mut self,
        slide_index: u32,
        id: &str,
        media: &[u8],
        poster: Option<&[u8]>,
        centre: Option<(f64, f64)>,
    ) -> Result<(), String> {
        use super::picture::{MediaKind, MediaRef, PictureData};
        let info = super::picture::sniff_media(media).map_err(|e| e.to_string())?;
        let poster = match poster {
            Some(bytes) => {
                let p = super::picture::sniff(bytes).map_err(|e| e.to_string())?;
                Some((p, bytes))
            }
            None => None,
        };
        let (natural, svg) = match (info.kind, &poster) {
            (MediaKind::Audio, _) => ((48, 48), None),
            (MediaKind::Video, Some((p, _))) => ((p.width, p.height), None),
            (MediaKind::Video, None) => ((640, 360), Some(VIDEO_POSTER_SVG)),
        };
        let svg = match (info.kind, &poster) {
            (MediaKind::Audio, None) => Some(AUDIO_POSTER_SVG),
            _ => svg,
        };
        let (x, y, width, height) =
            super::picture::placement(natural, self.slide_px, centre).map_err(|e| e.to_string())?;
        let key = format!("media{}", self.media_store.len() + 1);
        {
            let slide = self.slide_mut(slide_index)?;
            if element_id_in_use(&slide.elements, id) {
                return Err(format!(
                    "{DUPLICATE_ID_IN_USE}: element id {id} is already on the slide"
                ));
            }
            let mut el = EditableElement::blank(id, "picture");
            el.set_box(x, y, width, height, 0.0);
            el.lock_aspect = Some(true);
            el.image = Some(PictureData {
                format: poster
                    .map(|(p, _)| p.format)
                    .unwrap_or(super::picture::ImageFormat::Png),
                bytes: poster.map(|(_, b)| b.to_vec()).unwrap_or_default(),
                svg: svg.map(str::to_owned),
                media: Some(MediaRef {
                    kind: info.kind,
                    key: key.clone(),
                    ext: info.ext.to_owned(),
                    content_type: info.content_type.to_owned(),
                }),
            });
            slide.elements.push(el);
        }
        self.media_store
            .insert(key, std::sync::Arc::new(media.to_vec()));
        self.touch(slide_index)
    }

    /// Picture Format > Adjust: replace the picture's Corrections, Color and Transparency.
    pub fn set_picture_adjust(
        &mut self,
        slide_index: u32,
        element_id: &str,
        adjust: crate::picture_adjust::PictureAdjust,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let el = slide
                .elements
                .iter_mut()
                .find(|e| e.id == element_id)
                .ok_or_else(|| format!("element {element_id} missing"))?;
            if el.type_ != "picture" {
                return Err(format!("element {element_id} is not a picture"));
            }
            el.picture_adjust =
                (adjust != crate::picture_adjust::PictureAdjust::default()).then_some(adjust);
        }
        self.touch(slide_index)
    }

    /// Crop a picture (#1424): `crop` is left, top, right and bottom as fractions of the whole image. The box follows
    /// the visible part, as PowerPoint's crop handles do: the image keeps its scale and place on the slide, so cropping
    /// the left 25% moves the box's left edge in by a quarter of the image's width. With `keep_box` the box stays and the
    /// image moves behind it, as when the image is dragged while cropping.
    pub fn set_picture_crop(
        &mut self,
        slide_index: u32,
        element_id: &str,
        crop: [f64; 4],
        keep_box: bool,
    ) -> Result<(), String> {
        let [l, t, r, b] = crop;
        if crop.iter().any(|v| !v.is_finite() || *v < 0.0) || l + r > 0.99 || t + b > 0.99 {
            return Err(
                "crop: each side is 0% or more and at least 1% of the image stays visible each way"
                    .to_owned(),
            );
        }
        {
            let slide = self.slide_mut(slide_index)?;
            let el = slide
                .elements
                .iter_mut()
                .find(|e| e.id == element_id)
                .ok_or_else(|| format!("element {element_id} missing"))?;
            if el.type_ != "picture" {
                return Err(format!("crop: {element_id} is not a picture"));
            }
            let [ol, ot, or, ob] = el.crop.unwrap_or_default();
            let full_w = el.width / (1.0 - ol - or);
            let full_h = el.height / (1.0 - ot - ob);
            let rotation = el.rotation;
            if !keep_box {
                // The box turns about its own centre, which moves with the visible part, along the picture's own axes.
                let side = |flip: bool| if flip { -1.0 } else { 1.0 };
                let dx = ((l - r) - (ol - or)) / 2.0 * full_w * side(el.flip_horizontal);
                let dy = ((t - b) - (ot - ob)) / 2.0 * full_h * side(el.flip_vertical);
                let (sin, cos) = rotation.to_radians().sin_cos();
                let (w, h) = (full_w * (1.0 - l - r), full_h * (1.0 - t - b));
                let cx = el.x + el.width / 2.0 + dx * cos - dy * sin;
                let cy = el.y + el.height / 2.0 + dx * sin + dy * cos;
                el.set_box(cx - w / 2.0, cy - h / 2.0, w, h, rotation);
            }
            el.crop = crop.iter().any(|v| *v != 0.0).then_some(crop);
        }
        self.touch(slide_index)
    }

    /// The whole image's box of a picture (its crop undone), `(x, y, width, height)` in slide pixels.
    pub fn picture_frame(
        &self,
        slide_index: u32,
        element_id: &str,
    ) -> Result<(f64, f64, f64, f64), String> {
        let el = self
            .slide(slide_index)?
            .elements
            .iter()
            .find(|e| e.id == element_id)
            .ok_or_else(|| format!("element {element_id} missing"))?;
        let [l, t, r, b] = el.crop.unwrap_or_default();
        let w = el.width / (1.0 - l - r);
        let h = el.height / (1.0 - t - b);
        Ok((el.x - l * w, el.y - t * h, w, h))
    }

    /// Change Picture (#1424): the picture shows `bytes` instead, fitted inside its current box at the new image's
    /// proportions and centred there. The crop, which was for the old image, is cleared; position, outline, effects and
    /// Alt Text stay.
    pub fn change_picture(
        &mut self,
        slide_index: u32,
        element_id: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        let info = super::picture::sniff(bytes).map_err(|e| e.to_string())?;
        {
            let slide = self.slide_mut(slide_index)?;
            let el = slide
                .elements
                .iter_mut()
                .find(|e| e.id == element_id)
                .ok_or_else(|| format!("element {element_id} missing"))?;
            if el.type_ != "picture" {
                return Err(format!("change picture: {element_id} is not a picture"));
            }
            let (nw, nh) = (f64::from(info.width.max(1)), f64::from(info.height.max(1)));
            let scale = (el.width / nw).min(el.height / nh);
            let (w, h) = (nw * scale, nh * scale);
            let (x, y) = (el.x + (el.width - w) / 2.0, el.y + (el.height - h) / 2.0);
            let rotation = el.rotation;
            el.set_box(x, y, w, h, rotation);
            el.crop = None;
            el.image = Some(super::picture::PictureData {
                format: info.format,
                bytes: bytes.to_vec(),
                svg: None,
                media: None,
            });
        }
        self.touch(slide_index)
    }

    /// Shape Fill > Picture (#1285): fill each of `ids` (shapes and text boxes) with the image `bytes`, stretched to the
    /// shape as PowerPoint does. A gradient the shape had goes.
    pub fn set_picture_fill(
        &mut self,
        slide_index: u32,
        ids: &[String],
        bytes: &[u8],
    ) -> Result<(), String> {
        let info = super::picture::sniff(bytes).map_err(|e| e.to_string())?;
        {
            let slide = self.slide_mut(slide_index)?;
            for id in ids {
                let el = slide
                    .elements
                    .iter_mut()
                    .find(|e| e.id == *id)
                    .ok_or_else(|| format!("element {id} missing"))?;
                if !matches!(el.type_.as_str(), "shape" | "text") {
                    return Err(format!("picture fill: {id} cannot take a fill"));
                }
                el.fill_mode = Some("picture".to_owned());
                el.fill_gradient = None;
                el.image = Some(super::picture::PictureData {
                    format: info.format,
                    bytes: bytes.to_vec(),
                    svg: None,
                    media: None,
                });
            }
        }
        self.touch(slide_index)
    }

    /// Alt Text (#1424) on each of `ids`: `p:cNvPr/@descr`, the text a screen reader reads. Empty text removes it.
    pub fn set_alt_text(
        &mut self,
        slide_index: u32,
        ids: &[String],
        text: &str,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            if let Some(missing) = ids
                .iter()
                .find(|id| !slide.elements.iter().any(|e| e.id == **id))
            {
                return Err(format!("element {missing} missing"));
            }
            for el in slide.elements.iter_mut().filter(|e| ids.contains(&e.id)) {
                el.alt_text = Some(text.to_owned());
            }
        }
        self.touch(slide_index)
    }

    /// Insert > Link with shapes selected (#558): each shape links to `url` as a whole (`p:cNvPr/a:hlinkClick`).
    /// `""` is Remove Link: it takes off the shape's link and the links on its text.
    pub fn set_shape_link(
        &mut self,
        slide_index: u32,
        ids: &[String],
        url: &str,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            if let Some(missing) = ids
                .iter()
                .find(|id| !slide.elements.iter().any(|e| e.id == **id))
            {
                return Err(format!("element {missing} missing"));
            }
            for el in slide.elements.iter_mut().filter(|e| ids.contains(&e.id)) {
                el.shape_link = Some(url.to_owned());
                if url.is_empty() {
                    for seg in &mut el.text_segments {
                        if !(seg.is_paragraph_break || seg.is_line_break || seg.is_list_marker) {
                            seg.link = Some(String::new());
                        }
                    }
                }
            }
        }
        self.touch(slide_index)
    }

    /// Selection Pane Hide / Show (and Hide All / Show All): `p:cNvPr/@hidden` on each of `ids`.
    pub fn set_shapes_hidden(
        &mut self,
        slide_index: u32,
        ids: &[String],
        hidden: bool,
    ) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            if let Some(missing) = ids
                .iter()
                .find(|id| !slide.elements.iter().any(|e| e.id == **id))
            {
                return Err(format!("element {missing} missing"));
            }
            for el in slide.elements.iter_mut().filter(|e| ids.contains(&e.id)) {
                el.hidden = hidden;
            }
        }
        self.touch(slide_index)
    }

    /// Selection Pane rename: `p:cNvPr/@name`.
    pub fn rename_shape(&mut self, slide_index: u32, id: &str, name: &str) -> Result<(), String> {
        {
            let slide = self.slide_mut(slide_index)?;
            let el = slide
                .elements
                .iter_mut()
                .find(|e| e.id == id)
                .ok_or_else(|| format!("element {id} missing"))?;
            el.name = Some(name.to_owned());
        }
        self.touch(slide_index)
    }

    /// Append a text box (`p:cNvSpPr/@txBox="1"`) on the slide.
    pub fn add_text_box(
        &mut self,
        slide_index: u32,
        id: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let mut el = EditableElement::blank(id, "text");
        el.shape_type = Some("rect".to_owned());
        el.set_box(x, y, width, height, 0.0);
        el.text = Some(String::new());
        el.text_segments
            .push(crate::edit::shapes::TextSegmentSnap::default());
        el.patch_fill(Some(None), Some("none"));
        slide.elements.push(el);
        self.touch(slide_index)
    }

    pub fn delete_shape(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        slide.elements.remove(idx);
        self.touch(slide_index)
    }

    /// A copy-group number no element on the slide carries yet (one per duplicate or paste).
    pub fn new_copy_group(&self, slide_index: u32) -> Result<u64, String> {
        let slide = self.slide(slide_index)?;
        Ok(slide
            .elements
            .iter()
            .filter_map(|el| el.copy_group)
            .max()
            .map_or(1, |n| n + 1))
    }

    pub fn duplicate_shape(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        new_id: Option<&str>,
    ) -> Result<(), String> {
        let group = self.new_copy_group(slide_index)?;
        self.duplicate_shape_in(slide_index, element_id, element_index, new_id, group)?;
        // The scripted op aliases the source node and the parity snapshot has no origin field.
        let slide = self.slide_mut(slide_index)?;
        if let Some(copy) = slide.elements.last_mut() {
            copy.clone_origin = None;
        }
        Ok(())
    }

    /// `duplicate_shape` with the copy group chosen by the caller: shapes duplicated together
    /// pass the same `group`, so a copied connector stays glued to the copies of its ends.
    pub fn duplicate_shape_in(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        new_id: Option<&str>,
        group: u64,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        if let Some(id) = new_id {
            if element_id_in_use(&slide.elements, id) {
                return Err(format!(
                    "{DUPLICATE_ID_IN_USE}: element id {id} is already on the slide"
                ));
            }
        }
        let mut copy = slide.clip_copy(&slide.elements[idx]);
        let source_id = copy.id.clone();
        // Upstream `cloneElement` shares `rawXml`. A shape that came from the
        // package (or already aliases one) keeps that node; an in-session
        // shape has no raw XML and is serialized on its own.
        let share = copy
            .xml_share_of
            .clone()
            .or_else(|| copy.source_sp_index.map(|_| source_id.clone()));
        copy.id = match new_id {
            Some(id) => id.to_owned(),
            None => unused_element_id(&slide.elements, &format!("dup-{source_id}")),
        };
        copy.source_sp_index = None;
        copy.xml_share_of = share;
        copy.copy_group = Some(group);
        copy.copied_from = Some(source_id);
        rekey_children(&mut copy.children, &slide.elements, &mut Vec::new());
        copy.x += shapes::DUPLICATE_OFFSET_PX;
        copy.y += shapes::DUPLICATE_OFFSET_PX;
        copy.sync_emus();
        slide.elements.push(copy);
        self.touch(slide_index)
    }

    /// Insert a clipboard snapshot as a new shape.
    /// A shape that came from the file clones its source XML so the original stays put.
    /// `nudge_px` moves the copy right and down; a clip pasted again steps further each time.
    pub fn paste_shape(
        &mut self,
        slide_index: u32,
        snapshot: &EditableElement,
        nudge_px: f64,
    ) -> Result<String, String> {
        let group = self.new_copy_group(slide_index)?;
        self.paste_shape_in(slide_index, snapshot, nudge_px, group)
    }

    /// `paste_shape` with the copy group chosen by the caller (one group per paste).
    pub fn paste_shape_in(
        &mut self,
        slide_index: u32,
        snapshot: &EditableElement,
        nudge_px: f64,
        group: u64,
    ) -> Result<String, String> {
        let slide = self.slide_mut(slide_index)?;
        let source_id = snapshot.id.clone();
        let mut copy = snapshot.clone();
        if snapshot.source_sp_index.is_some() || snapshot.xml_share_of.is_some() {
            copy.xml_share_of = snapshot.xml_share_of.clone().or(Some(source_id.clone()));
            copy.source_sp_index = None;
            copy.clone_xml = true;
        } else if copy.clone_origin.is_some() {
            copy.clone_xml = true;
        }
        copy.copy_group = Some(group);
        copy.id = unused_element_id(&slide.elements, &format!("paste-{source_id}"));
        copy.copied_from = Some(source_id);
        rekey_children(&mut copy.children, &slide.elements, &mut Vec::new());
        // Step the stored EMU box by the same exact amount: the px box is rounded.
        let nudge_emu = (nudge_px * EMU_PER_PIXEL as f64).round() as i64;
        copy.x_emu = copy.x_emu.map(|e| e + nudge_emu);
        copy.y_emu = copy.y_emu.map(|e| e + nudge_emu);
        copy.x += nudge_px;
        copy.y += nudge_px;
        if let (Some(x), Some(y)) = (copy.x_emu, copy.y_emu) {
            copy.x = x as f64 / EMU_PER_PIXEL as f64;
            copy.y = y as f64 / EMU_PER_PIXEL as f64;
        }
        copy.sync_emus();
        let id = copy.id.clone();
        slide.elements.push(copy);
        self.touch(slide_index)?;
        Ok(id)
    }

    pub fn reorder(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        op: shapes::ZOrder,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        let id = slide.elements[idx].id.clone();
        let next = shapes::reorder(&slide.elements, &id, op);
        // Already at the front or back: leave the package clean. `saturating` order
        // checks in `reorder` return the same ids; touching would rewrite the slide.
        let unchanged = next
            .iter()
            .map(|el| el.id.as_str())
            .eq(slide.elements.iter().map(|el| el.id.as_str()));
        if unchanged {
            return Ok(());
        }
        slide.elements = next;
        self.touch(slide_index)
    }

    pub fn group_shapes(
        &mut self,
        slide_index: u32,
        element_ids: &[String],
        group_id: &str,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        slide.elements = shapes::group_elements(&slide.elements, element_ids, group_id);
        self.touch(slide_index)
    }

    pub fn ungroup_shapes(
        &mut self,
        slide_index: u32,
        group_id: &str,
        child_ids: &[String],
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let found = slide.elements.iter().any(|el| el.id == group_id);
        if !found {
            return Err(format!("element {group_id} missing"));
        }
        // A member of a group from the file keeps its source XML (fill, outline, style, effects) on its own.
        let part = slide.origin_part().map(str::to_owned);
        for group in slide.elements.iter_mut().filter(|el| el.id == group_id) {
            let origin = group.clone_origin.clone().or_else(|| {
                Some(CloneOrigin {
                    part: part.clone()?,
                    index: group.source_sp_index?,
                    path: Vec::new(),
                })
            });
            let Some(origin) = origin else {
                continue;
            };
            for child in &mut group.children {
                let Some(slot) = child.group_slot.take() else {
                    continue;
                };
                let mut own = origin.clone();
                own.path.push(slot);
                child.clone_origin = Some(own);
                child.clone_xml = true;
                child.geometry_dirty = true;
            }
        }
        slide.elements = shapes::ungroup_elements(&slide.elements, group_id, child_ids);
        self.touch(slide_index)
    }

    pub fn set_fill(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        color: Option<Option<String>>,
        mode: Option<&str>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        slide.elements[idx].patch_fill(color, mode);
        self.touch(slide_index)
    }

    /// WordArt Styles (#1434): set the text outline (`Some("none")` or `Some("<emu>:<colour>")`) and the text shadow (a
    /// shadow preset or `none`) of a shape's text; `None` leaves each as it is.
    pub fn set_text_effects(
        &mut self,
        slide_index: u32,
        element_id: &str,
        outline: Option<String>,
        shadow: Option<String>,
    ) -> Result<(), String> {
        if let Some(name) = shadow.as_deref() {
            if name != "none" && super::effects::shadow_spec(name).is_none() {
                return Err(format!("text shadow: unknown preset {name}"));
            }
        }
        let slide = self.slide_mut(slide_index)?;
        let el = slide
            .elements
            .iter_mut()
            .find(|e| e.id == element_id)
            .ok_or_else(|| format!("element {element_id} missing"))?;
        if !matches!(el.type_.as_str(), "shape" | "text") {
            return Err(format!("text effects: {element_id} has no text"));
        }
        if outline.is_some() {
            el.text_outline = outline;
        }
        if shadow.is_some() {
            el.text_shadow = shadow;
        }
        self.touch(slide_index)
    }

    /// Shape Outline > Transparency of one shape, in percent (0 to 100).
    pub fn set_line_transparency(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        transparency: u8,
    ) -> Result<(), String> {
        if transparency > 100 {
            return Err("transparency_out_of_range: transparency is 0 to 100 percent".to_owned());
        }
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        slide.elements[idx].line_transparency = Some(transparency);
        self.touch(slide_index)
    }

    /// Shape Effects > Shadow and Shape Fill > Transparency (#1285) on one shape: `shadow` a [`super::effects::shadow_spec`]
    /// string or `none`, `transparency` a percent (0 to 100). A field left `None` keeps what the shape has.
    pub fn set_shape_effects(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        shadow: Option<&str>,
        transparency: Option<u8>,
        gradient: Option<&str>,
    ) -> Result<(), String> {
        if let Some(name) = gradient {
            if name != "none" && super::effects::gradient_preset(name).is_none() {
                return Err(format!("gradient_unknown: no gradient called {name}"));
            }
        }
        if let Some(name) = shadow {
            if name != "none" && super::effects::shadow_spec(name).is_none() {
                return Err(format!("shadow_unknown: no shadow called {name}"));
            }
        }
        if transparency.is_some_and(|t| t > 100) {
            return Err("transparency_out_of_range: transparency is 0 to 100 percent".to_owned());
        }
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        let el = &mut slide.elements[idx];
        if let Some(name) = shadow {
            el.shadow = Some(name.to_owned());
        }
        if let Some(t) = transparency {
            el.fill_transparency = Some(t);
        }
        if let Some(name) = gradient {
            el.fill_gradient = Some(name.to_owned());
            // A gradient replaces a picture fill; it is made from the style's colour then.
            if el.fill_mode.as_deref() == Some("picture") {
                el.fill_mode = None;
                el.image = None;
            }
        }
        self.touch(slide_index)
    }

    /// Edit a line's arrowheads. `head` is the start of the line, `tail` its end; a field of either left `None` keeps
    /// what the line has. Refused for a shape that is not a line or connector, as PowerPoint disables Arrows there.
    pub fn set_line_ends(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        head: Option<&super::line_end::LineEnd>,
        tail: Option<&super::line_end::LineEnd>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        let el = &mut slide.elements[idx];
        let is_line =
            el.type_ == "connector" || crate::render::is_open_line_preset(el.shape_type.as_deref());
        if !is_line {
            return Err(format!(
                "arrowheads apply to lines and connectors, and {} is not one",
                el.id
            ));
        }
        for (slot, patch) in [(&mut el.head_end, head), (&mut el.tail_end, tail)] {
            if let Some(patch) = patch {
                slot.get_or_insert_with(Default::default).merge(patch);
            }
        }
        self.touch(slide_index)
    }

    pub fn set_line(
        &mut self,
        slide_index: u32,
        element_id: Option<&str>,
        element_index: Option<u32>,
        color: Option<Option<String>>,
        width: Option<f64>,
        dash: Option<Option<String>>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let idx = Self::resolve_index(slide, element_id, element_index)?;
        slide.elements[idx].patch_line(color, width, dash);
        self.touch(slide_index)
    }

    /// Point the slide at another layout part. `None` clears the override.
    /// Does not mark the slide XML dirty: the writer rewrites only the `.rels` target.
    pub fn set_layout_target(
        &mut self,
        slide_index: u32,
        target: Option<String>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        if slide.layout_target == target {
            return Ok(());
        }
        slide.layout_target = target;
        Ok(())
    }

    /// Hide or show a slide in the slide show (`p:sld/@show`). Marks the slide part for a rewrite.
    pub fn set_slide_hidden(&mut self, slide_index: u32, hidden: bool) -> Result<(), String> {
        self.slide_mut(slide_index)?.hidden = hidden;
        self.touch(slide_index)
    }

    /// Format Background (#1429): set the slide's own background (`None` leaves it) and whether the master's and
    /// layout's background graphics show (`None` leaves that). Marks the slide part for a rewrite.
    pub fn set_slide_background(
        &mut self,
        slide_index: u32,
        background: Option<SlideBackground>,
        hide_master_shapes: Option<bool>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        if background.is_some() {
            slide.background = background;
        }
        if hide_master_shapes.is_some() {
            slide.hide_master_shapes = hide_master_shapes;
        }
        self.touch(slide_index)
    }

    /// Insert a slide at `at` (append when `at` is `None`). Returns the new index.
    /// Like PowerPoint's New Slide, the slide uses the deck's Title and
    /// Content layout with its title/body placeholders materialized as empty
    /// editable shapes (#528); a deck with no such layout keeps a blank slide.
    pub fn add_slide(&mut self, at: Option<u32>) -> Result<u32, String> {
        let len = self.slides.len();
        let index = at.map(|a| (a as usize).min(len)).unwrap_or(len);
        let id = format!("added-slide-{len}");
        let (elements, layout_target) = match &self.new_slide_template {
            Some(template) => (
                template
                    .placeholders
                    .iter()
                    .map(|ph| {
                        let mut el = EditableElement::blank(
                            format!("added-slide-{len}-{}", ph.type_),
                            "text",
                        );
                        el.set_box(ph.x, ph.y, ph.width, ph.height, 0.0);
                        el.placeholder = Some(PlaceholderSnap {
                            type_: ph.type_.clone(),
                            idx: ph.idx.clone(),
                            name: Some(ph.name.clone()),
                        });
                        el
                    })
                    .collect(),
                Some(template.layout_target.clone()),
            ),
            None => (Vec::new(), None),
        };
        self.slides.insert(
            index,
            EditableSlide {
                id: id.clone(),
                path: id,
                notes: None,
                elements,
                source_slide_id: None,
                layout_target,
                hidden: false,
                background: None,
                hide_master_shapes: None,
                transition: None,
                transition_dirty: false,
                animations: Vec::new(),
                animations_dirty: false,
                section: None,
                comments: Vec::new(),
                comments_dirty: false,
            },
        );
        self.structure_dirty = true;
        Ok(index as u32)
    }

    /// Remove a slide. The last remaining slide is rejected.
    pub fn delete_slide(&mut self, index: u32) -> Result<(), String> {
        if self.slides.len() <= 1 {
            return Err("cannot delete the last slide".into());
        }
        let index = index as usize;
        if index >= self.slides.len() {
            return Err(format!("slide index {index} out of range"));
        }
        // Sections (#1433): the slides after it keep their section.
        if !self.sections.is_empty() {
            self.pin_sections();
        }
        self.slides.remove(index);
        self.structure_dirty = true;
        Ok(())
    }

    /// Deep-copy the slide at `index` and insert the copy immediately after it.
    pub fn duplicate_slide(&mut self, index: u32) -> Result<u32, String> {
        let index = index as usize;
        if index >= self.slides.len() {
            return Err(format!("slide index {index} out of range"));
        }
        let len = self.slides.len();
        let source_id = self.slides[index].id.clone();
        let inherited = if source_id.starts_with("ppt/slides/") {
            source_id
        } else {
            self.slides[index]
                .source_slide_id
                .clone()
                .unwrap_or_else(|| self.slides[index].id.clone())
        };
        let mut copy = self.slides[index].clone();
        let id = format!("dup-slide-{len}");
        copy.id = id.clone();
        copy.path = id;
        copy.source_slide_id = Some(inherited);
        let prefix = format!("dup-{len}-");
        for el in &mut copy.elements {
            reassign_element_id(el, &prefix);
        }
        let insert_at = index + 1;
        self.slides.insert(insert_at, copy);
        self.structure_dirty = true;
        Ok(insert_at as u32)
    }

    /// A copy of the slide at `index` for the slide clipboard (#1422): its elements as they are now, and the package
    /// part its XML and relationships come from, so a paste writes it like a duplicate even after the source is cut.
    pub fn clip_slide(&self, index: u32) -> Result<EditableSlide, String> {
        let slide = self.slide(index)?;
        let mut copy = slide.clone();
        copy.source_slide_id = slide.origin_part().map(str::to_owned);
        Ok(copy)
    }

    /// Insert copies of `clip` (from [`Self::clip_slide`]) so the first lands at index `at` (at most the slide count),
    /// in clip order. Each copy gets a fresh slide id and element ids; returns the new slides' indexes.
    pub fn paste_slides(&mut self, clip: &[EditableSlide], at: u32) -> Result<Vec<u32>, String> {
        if clip.is_empty() {
            return Err("the slide clipboard is empty".into());
        }
        let at = at as usize;
        if at > self.slides.len() {
            return Err(format!(
                "cannot paste at slide {at} of {}",
                self.slides.len()
            ));
        }
        let mut n = self.slides.len();
        let mut placed = Vec::with_capacity(clip.len());
        for (i, source) in clip.iter().enumerate() {
            let id = loop {
                let id = format!("paste-slide-{n}");
                n += 1;
                if self.slides.iter().all(|s| s.id != id && s.path != id) {
                    break id;
                }
            };
            let mut copy = source.clone();
            // Sections (#1433): a pasted slide joins the section it lands in.
            copy.section = None;
            copy.id = id.clone();
            copy.path = id.clone();
            let prefix = format!("{id}-");
            for el in &mut copy.elements {
                reassign_element_id(el, &prefix);
            }
            self.slides.insert(at + i, copy);
            placed.push((at + i) as u32);
        }
        self.structure_dirty = true;
        Ok(placed)
    }

    /// Move the slide at `from` to index `to`. `from == to` is a no-op.
    pub fn reorder_slide(&mut self, from: u32, to: u32) -> Result<(), String> {
        let len = self.slides.len();
        let from = from as usize;
        let to = to as usize;
        if from >= len || to >= len {
            return Err("slide index out of range".into());
        }
        if from == to {
            return Ok(());
        }
        if !self.sections.is_empty() {
            self.pin_sections();
        }
        let mut slide = self.slides.remove(from);
        // Sections (#1433): the moved slide joins the section it lands in.
        slide.section = None;
        self.slides.insert(to, slide);
        self.structure_dirty = true;
        Ok(())
    }

    /// Move the slides at `slides` (strictly ascending, each in range) together, keeping their order, so that the first
    /// of them ends up at index `to` of the deck. `to` is counted in the final deck, so it can be at most
    /// `len - slides.len()`.
    pub fn move_slides(&mut self, slides: &[u32], to: u32) -> Result<(), String> {
        let len = self.slides.len();
        if slides.is_empty() {
            return Err("no slides to move".into());
        }
        if slides.windows(2).any(|w| w[0] >= w[1]) {
            return Err("slide indexes must be strictly ascending".into());
        }
        if slides.iter().any(|&i| i as usize >= len) {
            return Err("slide index out of range".into());
        }
        let to = to as usize;
        if to + slides.len() > len {
            return Err(format!(
                "cannot put {} slides at index {to} of {len}",
                slides.len()
            ));
        }
        // Sections (#1433): the slides left in place keep theirs; a moved slide joins the section it lands in.
        if !self.sections.is_empty() {
            self.pin_sections();
        }
        let mut taken: Vec<_> = slides
            .iter()
            .rev()
            .map(|&i| self.slides.remove(i as usize))
            .collect();
        taken.reverse();
        for s in &mut taken {
            s.section = None;
        }
        self.slides.splice(to..to, taken);
        self.structure_dirty = true;
        Ok(())
    }

    pub fn set_notes_text(&mut self, slide_index: u32, text: &str) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        slide.notes = Some(text.to_owned());
        let path = slide.path.clone();
        self.notes_dirty.insert(path);
        Ok(())
    }
}

fn reassign_element_id(el: &mut EditableElement, prefix: &str) {
    el.id = format!("{prefix}{}", el.id);
    for g in el.glue.iter_mut().flatten() {
        g.to = format!("{prefix}{}", g.to);
    }
    for (to, _) in el.file_glue.iter_mut().flatten() {
        *to = format!("{prefix}{to}");
    }
    for child in &mut el.children {
        reassign_element_id(child, prefix);
    }
}

/// The still an inserted video shows when no poster came with it: a dark 16:9 frame with a play mark.
const VIDEO_POSTER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360" width="640" height="360"><rect width="640" height="360" fill="#1f1f1f"/><circle cx="320" cy="180" r="56" fill="#ffffff" fill-opacity="0.85"/><path d="M302 148v64l54-32z" fill="#1f1f1f"/></svg>"##;

/// The icon an inserted sound shows when no poster came with it: a speaker.
const AUDIO_POSTER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width="48" height="48"><path d="M8 18h8l11-9v30l-11-9H8z" fill="#3a3a3a"/><path d="M32 17a9 9 0 0 1 0 14M36 12a15 15 0 0 1 0 24" fill="none" stroke="#3a3a3a" stroke-width="3" stroke-linecap="round"/></svg>"##;

impl EditHost for PptxHost {
    fn capture(&self, _scopes: &[EditScope]) -> Result<HostSnapshot, EditError> {
        serde_json::to_vec(self)
            .map(HostSnapshot::bytes)
            .map_err(|e| {
                EditError::refused(
                    "snapshot_failed",
                    format!("presentation snapshot not taken: {e}"),
                )
            })
    }

    fn restore(&mut self, snap: &HostSnapshot) -> Result<(), EditError> {
        if snap.0.is_empty() {
            return Err(EditError::refused(
                "restore_failed",
                "presentation snapshot unreadable: empty snapshot",
            ));
        }
        // Parse first: a corrupt snapshot leaves the host untouched.
        let restored = serde_json::from_slice::<PptxHost>(&snap.0).map_err(|e| {
            EditError::refused(
                "restore_failed",
                format!("presentation snapshot unreadable: {e}"),
            )
        })?;
        let catalog = std::mem::take(&mut self.catalog);
        let slide_px = self.slide_px;
        let opened_emu = self.opened_emu;
        let page = self.page;
        let media_store = std::mem::take(&mut self.media_store);
        let chart_parts = std::mem::take(&mut self.chart_parts);
        let chart_linked = std::mem::take(&mut self.chart_linked);
        *self = restored;
        self.media_store = media_store;
        self.chart_parts = chart_parts;
        self.chart_linked = chart_linked;
        self.catalog = catalog;
        self.slide_px = slide_px;
        self.opened_emu = opened_emu;
        self.follow_restored_page(page);
        Ok(())
    }

    /// Lines go with the shapes they are attached to, in the step that moved those.
    fn settle(&mut self) {
        for slide in &mut self.slides {
            if super::connect::follow(slide) {
                self.dirty_parts.insert(slide.path.clone());
            }
        }
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }

    fn as_any_ref(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn catches_from_presentation_matches_open_host() {
        // Catches: ensure_edit soft-share building a different slide list than PptxHost::open.
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_10.pptx");
        let bytes = std::fs::read(&path).expect("fixture");
        let from_open = PptxHost::open(&bytes).expect("open");
        let mut pres = Presentation::open(&bytes).expect("pres");
        let from_pres = PptxHost::from_presentation(&mut pres).expect("from_presentation");
        assert_eq!(from_pres.slides.len(), from_open.slides.len());
        for (a, b) in from_pres.slides.iter().zip(from_open.slides.iter()) {
            assert_eq!(a.path, b.path);
            assert_eq!(a.elements.len(), b.elements.len());
        }
    }

    #[test]
    fn catches_undo_of_an_unreadable_snapshot_succeeding_and_moving_history() {
        // Catches: restore ignoring a corrupt snapshot, so undo reports success and the step
        // moves to redo while the deck is unchanged.
        use nitro_xml_opc::edit::{
            ChangeKind, ChangeSet, EditHistory, EditSession, HistoryEntry, HistoryStep,
        };
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/pptx/slides_10.pptx");
        let host = PptxHost::open(&std::fs::read(&path).expect("fixture")).expect("open");
        let slides = host.slides.len();
        for corrupt in [&b"\0not json"[..], b"", b"{}"] {
            let mut session = EditSession::new(host.clone(), EditHistory::new());
            session.history.push(HistoryStep {
                label: "edit".into(),
                structural: false,
                entries: vec![HistoryEntry {
                    before: HostSnapshot::bytes(corrupt.to_vec()),
                    after: HostSnapshot::bytes(Vec::new()),
                }],
                change: ChangeSet::new(ChangeKind::Cells, "edit"),
            });
            let err = session.undo().expect_err("undo");
            assert_eq!(err.kind(), "restore_failed");
            assert!(session.can_undo() && !session.can_redo());
            assert_eq!(session.host.slides.len(), slides);
        }
    }
}
