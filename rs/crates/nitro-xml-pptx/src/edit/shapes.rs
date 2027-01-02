// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/pptx/editor/render/element-operations.ts,
// src/core/pptx/editor/render/remap-text.ts (plain-text path),
// src/core/pptx/core/utils/group-ops.ts and
// src/core/pptx/editor/render/editor-mutations.ts; changes listed in PROVENANCE.md.

//! Shape command runners: geometry, text, z-order, group, fill and line (#84).

use nitro_xml_opc::small_sort::SmallSort;
use std::any::Any;
use std::collections::HashSet;

use nitro_xml_opc::drawingml::{resolve_xfrm_emu, EMU_PER_PIXEL};
use nitro_xml_opc::edit::{ChangeKind, ChangeSet, Command, CommandRegistry, EditError};
use nitro_xml_opc::xml::{ns, Attr, Element, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::host::{EditableElement, GeometryPatch, NewShape, PptxHost, TextStylePatch};
use super::line_end::LineEnd;

/// Duplicate nudge in CSS pixels (`DUPLICATE_OFFSET_PX` / `DEFAULT_DUPLICATE_OFFSET`).
pub const DUPLICATE_OFFSET_PX: f64 = 20.0;

/// Default solid fill from `createShapeElement` (`ElementFactory`).
pub const DEFAULT_SHAPE_FILL: &str = "#4472C4";

/// The fill of a shape inserted with Office's own style ([`EditableElement::office_style`]): the theme's accent 1, which
/// its `a:fillRef` gives it, so the writer spells out no fill of its own for it.
pub const OFFICE_SHAPE_FILL: &str = "scheme:accent1";

/// Outline of an inserted Line: Office's default line (accent 1, darkened 50%) at 1 pt (12700 EMU).
pub const DEFAULT_LINE_COLOR: &str = "#2F528F";
pub const DEFAULT_LINE_WIDTH_PX: f64 = 12_700.0 / EMU_PER_PIXEL as f64;

/// Presets that are lines, though a fill would show: PowerPoint inserts them with an outline and no fill.
pub const OUTLINE_PRESETS: [&str; 7] = [
    "arc",
    "bracketPair",
    "bracePair",
    "leftBracket",
    "rightBracket",
    "leftBrace",
    "rightBrace",
];

/// `a:prstGeom/@prst` values `addShape` (Insert > Shape) accepts. Anything else is rejected.
pub const INSERTABLE_SHAPE_PRESETS: [&str; 17] = [
    "rect",
    "roundRect",
    "ellipse",
    "triangle",
    "rtTriangle",
    "diamond",
    "pentagon",
    "hexagon",
    "rightArrow",
    "leftArrow",
    "upArrow",
    "downArrow",
    "star5",
    "line",
    "straightConnector1",
    "chevron",
    "wedgeRectCallout",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrder {
    BringForward,
    SendBackward,
    BringToFront,
    SendToBack,
}

/// Editor text style projected by `snapshotPptx` (bold/italic/fontSize/color).
/// `autoFit` / `autoFitMode` are omitted from the snapshot until an edit sets them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct TextStyleSnap {
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// Regular text is written on the run (`b="0"`), so a bold list style does not show through.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_bold: bool,
    /// The same for italic (`i="0"`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_italic: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// `Some` means the edit authored `a:rPr/@u` (`sng` or absent). `None` leaves the file's underline alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    /// `Some` means the edit authored `a:rPr/@strike="sngStrike"` (or absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    /// `Some` means the edit authored `a:rPr/@strike="dblStrike"` (or absent).
    /// Double strikethrough wins when both flags are `Some(true)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub double_strike: Option<bool>,
    /// `Some` means the edit authored `a:rPr/@cap="small"` (or absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub small_caps: Option<bool>,
    /// `Some` means the edit authored `a:rPr/@cap="all"` (or absent).
    /// All caps wins when both flags are `Some(true)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_caps: Option<bool>,
    /// `a:rPr/@baseline` in hundredths of a percent. `Some(0)` clears it; `None` leaves the file alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<i32>,
    /// `a:rPr/a:latin/@typeface`. `None` leaves the file's latin typeface alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typeface: Option<String>,
    /// `a:rPr/@spc` in hundredths of a point. `Some(0)` writes an explicit normal spacing; `None` leaves the file alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<i32>,
    /// `a:rPr/a:highlight` as `RRGGBB`. `Some("")` removes it; `None` leaves the file alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    /// `a:rPr/a:hlinkClick` to this address (Insert > Link). `Some("")` removes the link; `None` leaves the file alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// Character properties with no field above (see [`RunExt`]).
    #[serde(default, skip_serializing_if = "RunExt::is_empty")]
    pub ext: RunExt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_fit: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_fit_mode: Option<String>,
    /// `a:normAutofit/@fontScale` and `@lnSpcReduction` in thousandths of a percent: how far the text has shrunk to fit.
    /// `None` when the file states no scale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit_scale: Option<(u32, u32)>,
}

/// The text box settings of `a:bodyPr` the editor changes (#1423): Align Text, Text Direction, Wrap text in shape and the
/// internal margins. Each field is what the shape itself states; `None` inherits (the layout's placeholder, else the
/// defaults: top, horizontal, wrapped, 0.1" left and right and 0.05" top and bottom). AutoFit stays on
/// [`TextStyleSnap::auto_fit_mode`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct TextBodyProps {
    /// `@anchor`: `t`, `ctr` or `b`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// `@vert`: `horz`, `vert`, `vert270`, `wordArtVert`, `eaVert`, `mongolianVert` or `wordArtVertRtl`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vert: Option<String>,
    /// `@wrap`: `square` is true, `none` false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    /// `@lIns`, `@tIns`, `@rIns`, `@bIns` in EMU.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset_left: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset_top: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset_right: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset_bottom: Option<i64>,
    /// `@numCol`: text columns (Home > Columns); `None` is one column.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<u32>,
    /// `@spcCol` in EMU: the gap between text columns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_gap: Option<i64>,
}

impl TextBodyProps {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Bullet metadata carried on the first segment of a paragraph (`bulletInfo`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct BulletInfoSnap {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub char: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_num_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_num_start_at: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraph_index: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub none: bool,
    /// Size set in the Bullets and Numbering dialog, as a percentage of the text (`a:buSzPct`, 25 to 400). `None`
    /// leaves the file's alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_pct: Option<u32>,
    /// Colour set in the Bullets and Numbering dialog: an encoded colour (see `edit::color`) saved as `a:buClr`, or
    /// [`BULLET_COLOR_AUTO`] for "follow the text" (`a:buClrTx`). `None` leaves the file's alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// [`BulletInfoSnap::color`] for Automatic: the marker takes the text's colour.
pub const BULLET_COLOR_AUTO: &str = "auto";

/// A paragraph's own spacing and first-line indent (#1426): `a:spcBef/a:spcPts`, `a:spcAft/a:spcPts` and
/// `a:lnSpc/a:spcPts` in hundredths of a point, `a:pPr/@indent` in EMU (negative is a hanging indent). `None` is no
/// value of its own (the layout's shows), and leaves the file's alone on save.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ParaSpace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<i32>,
    /// Exactly this line spacing (PowerPoint's "Exactly"); a multiple is `line_spacing_pct`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_exact: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_line: Option<i64>,
}

impl ParaSpace {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A DrawingML element (`a:` namespace) held as data, an attribute of another namespace as `{uri}name`, so Format Painter can carry a colour
/// with its modifiers, an underline line, an effect list or a spacing without the editor model naming every child.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct XmlSnap {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attrs: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<XmlSnap>,
}

impl XmlSnap {
    /// `None` when the element or a descendant is outside the `a:` namespace, names a relationship of its slide (a
    /// picture) or holds text: the element is never half-copied.
    pub fn from_element(el: &Element) -> Option<Self> {
        Self::read(el, false)
    }

    /// The same, relationships included: it can only be written back to the slide it was read from.
    pub fn from_element_of_slide(el: &Element) -> Option<Self> {
        Self::read(el, true)
    }

    fn read(el: &Element, rels: bool) -> Option<Self> {
        let names_rel = |a: &Attr| a.ns.as_deref() == Some(ns::R);
        if el.ns.as_deref() != Some(ns::A) || (!rels && el.attrs.iter().any(names_rel)) {
            return None;
        }
        let mut children = Vec::new();
        for child in &el.children {
            match child {
                Node::Element(c) => children.push(Self::read(c, rels)?),
                Node::Text(t) if t.trim().is_empty() => {}
                Node::Text(_) => return None,
            }
        }
        Some(Self {
            name: el.local.clone(),
            attrs: el
                .attrs
                .iter()
                .map(|a| {
                    let name = match a.ns.as_deref() {
                        Some(uri) => format!("{{{uri}}}{}", a.local),
                        None => a.local.clone(),
                    };
                    (name, a.value.clone())
                })
                .collect(),
            children,
        })
    }

    pub fn to_element(&self) -> Element {
        Element {
            ns: Some(ns::A.into()),
            local: self.name.clone(),
            attrs: self
                .attrs
                .iter()
                .map(|(name, value)| {
                    let (ns, local) = split_name(name);
                    Attr {
                        ns: ns.map(Into::into),
                        local: local.to_owned(),
                        value: value.clone(),
                    }
                })
                .collect(),
            children: self
                .children
                .iter()
                .map(|c| Node::Element(c.to_element()))
                .collect(),
        }
    }

    /// Whether every element and attribute name is a plain XML name, so a host's clip cannot write markup of its own.
    pub fn has_plain_names(&self) -> bool {
        let plain = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric());
        let uri = |u: &str| {
            !u.is_empty()
                && u.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-' | '_'))
        };
        plain(&self.name)
            && self.attrs.iter().all(|(k, _)| {
                let (ns, local) = split_name(k);
                plain(local) && ns.is_none_or(uri)
            })
            && self.children.iter().all(Self::has_plain_names)
    }
}

/// The namespace and local name of an [`XmlSnap`] attribute (`{uri}name`, or a plain name).
fn split_name(name: &str) -> (Option<&str>, &str) {
    name.strip_prefix('{')
        .and_then(|rest| rest.split_once('}'))
        .map_or((None, name), |(uri, local)| (Some(uri), local))
}

/// Character properties of a run the editor model has no field of its own for, as authored in `a:rPr`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct RunExt {
    /// `a:rPr/@kern` (hundredths of a point).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kern: Option<i32>,
    /// `a:rPr/@u` of an underlined run (`sng`, `dbl`, `wavy`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline_style: Option<String>,
    /// `a:rPr/a:uLn`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline_line: Option<XmlSnap>,
    /// The colour element inside `a:rPr/a:uFill/a:solidFill`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline_color: Option<XmlSnap>,
    /// The colour element inside `a:rPr/a:solidFill` when it says more than a plain `srgbClr` (a scheme colour, or a
    /// colour with `lumMod`, `lumOff`, `tint`, `shade`... modifiers). It counts only while the run's `color` is still
    /// [`RunExt::fill_base`]: picking another colour replaces it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<XmlSnap>,
    /// The run's `color` when `fill` was read or painted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill_base: Option<String>,
    /// `a:rPr/a:effectLst` (text shadow, glow, reflection).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<XmlSnap>,
    /// `a:rPr/a:ln`, the outline drawn around the letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outline: Option<XmlSnap>,
}

impl RunExt {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The properties as they apply to a run whose colour is now `color`: a `fill` the colour replaced is gone.
    pub fn for_color(&self, color: Option<&str>) -> Self {
        let mut out = self.clone();
        let held = self.fill.is_some() && self.fill_base.as_deref() == color;
        if !held {
            out.fill = None;
        }
        out.fill_base = None;
        out
    }
}

/// Paragraph properties on the first segment of a paragraph that have no field of their own, as authored in `a:pPr`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ParaExt {
    /// Format Painter painted this paragraph: what the model has no value for is removed from its `a:pPr` on save, so it
    /// is inherited again. Not part of the file.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub painted: bool,
    /// `a:pPr/a:spcBef` (in points or percent). `para_space.before` wins when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_before: Option<XmlSnap>,
    /// `a:pPr/a:spcAft`. `para_space.after` wins when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_after: Option<XmlSnap>,
    /// `a:pPr/a:buClr` or `a:buClrTx`. `bullet_info.color` wins when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bullet_color: Option<XmlSnap>,
    /// `a:pPr/a:buSzPct`, `a:buSzPts` or `a:buSzTx`. `bullet_info.size_pct` wins when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bullet_size: Option<XmlSnap>,
    /// `a:pPr/a:buFont` or `a:buFontTx`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bullet_font: Option<XmlSnap>,
    /// `a:pPr/a:buBlip`: a picture as the bullet. Its relationship is the slide's, so it is painted on that slide only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bullet_picture: Option<XmlSnap>,
}

impl ParaExt {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A shape's own `a:spPr/a:effectLst` (shadow, glow, soft edge, reflection).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub enum EffectsSnap {
    /// It has none of its own and names none of the theme's.
    #[default]
    Absent,
    Set(XmlSnap),
    /// It has none of its own: the theme effects its `p:style/a:effectRef` names show.
    Theme(XmlSnap),
    /// It refers to a picture, which is not copied.
    Unsupported,
}

fn child_of<'a>(el: &'a Element, uri: &str, local: &str) -> Option<&'a Element> {
    el.children.iter().find_map(|n| match n {
        Node::Element(e) if e.ns.as_deref() == Some(uri) && e.local == local => Some(e),
        _ => None,
    })
}

impl EffectsSnap {
    /// The effects of a `p:sp` or `p:cxnSp`, given its `p:spPr`.
    pub fn of_shape(shape: &Element, sp_pr: Option<&Element>) -> Self {
        let list = sp_pr.and_then(|p| child_of(p, ns::A, "effectLst"));
        match list {
            None => child_of(shape, ns::P, "style")
                .and_then(|s| child_of(s, ns::A, "effectRef"))
                .filter(|r| {
                    !r.attrs
                        .iter()
                        .any(|a| a.local == "idx" && a.value.trim() == "0")
                })
                .and_then(XmlSnap::from_element)
                .map_or(Self::Absent, Self::Theme),
            Some(e) => XmlSnap::from_element(e).map_or(Self::Unsupported, Self::Set),
        }
    }
}

/// One text segment. Style flags are the snapshot fields (`seg.bold`, not `seg.style`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct TextSegmentSnap {
    pub text: String,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub italic: bool,
    /// Regular text is written on the run (`b="0"`), so a bold list style does not show through.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_bold: bool,
    /// The same for italic (`i="0"`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_italic: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub underline: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
    /// `a:rPr/@strike="dblStrike"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub double_strike: bool,
    /// `a:rPr/@cap="small"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub small_caps: bool,
    /// `a:rPr/@cap="all"`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub all_caps: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// `a:rPr/@baseline` hundredths of a percent (`30000` superscript, `-25000` subscript).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<i32>,
    /// `a:latin/@typeface` on this run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typeface: Option<String>,
    /// `a:rPr/@spc` in hundredths of a point (`300` loose, `-150` tight). `Some(0)` is an explicit normal spacing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<i32>,
    /// `a:rPr/a:highlight` as `RRGGBB`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    /// Character properties with no field above (kern, underline style and colour, scheme fill, text effects).
    #[serde(default, skip_serializing_if = "RunExt::is_empty")]
    pub ext: RunExt,
    /// Paragraph properties with no field of their own, on the first segment of a paragraph.
    #[serde(default, skip_serializing_if = "ParaExt::is_empty")]
    pub para_ext: ParaExt,
    /// The address Insert > Link put on this run (#558): `Some("")` removes the run's link, `None` keeps what the file
    /// has. A link read from the file is not here; the writer keeps it as authored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The address the opened file links this run to (`a:rPr/a:hlinkClick`, the relationship id until the package
    /// resolves it), so Insert > Link starts from it. Read only: the writer keeps the file's link and writes `link`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_link: Option<String>,
    /// Clear All Formatting ran on this run: the writer drops its direct `a:rPr` formatting (all but `lang`, `dirty`
    /// and `err`) before writing the style above. Not part of the file; omitted when unset.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub format_cleared: bool,
    /// First-paragraph `a:pPr/@marL` in EMUs. `Some(0)` clears a direct indent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indent_left_emu: Option<i64>,
    /// First-paragraph `a:lnSpc/a:spcPct/@val` (`100000` = single, `150000` = 1.5, `200000` = double).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing_pct: Option<i32>,
    /// The Paragraph dialog's spacing and first-line indent (#1426), on the first segment of a paragraph.
    #[serde(default, skip_serializing_if = "ParaSpace::is_empty")]
    pub para_space: ParaSpace,
    /// Paragraph `a:pPr/@algn` on the first segment of a paragraph (`center`, not `ctr`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bullet_info: Option<BulletInfoSnap>,
    /// Paragraph list level (`a:pPr/@lvl`, 0 to 8) on the first segment of a paragraph. `None`: the paragraph
    /// names no level of its own (level 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<u8>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_paragraph_break: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_line_break: bool,
    /// The segment is the list marker the Bullets / Numbering toggle put in front of a paragraph's text (the
    /// `bullet_info` it carries is what gets written, as `a:buChar` / `a:buAutoNum`). Its text is never saved as a run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_list_marker: bool,
    /// Where this segment's run formatting lives in the package as first opened: the slide part's
    /// `a:p` index and the index of the content run (`a:r`, `a:fld`, `a:br`) inside it. Paste
    /// sets it so a run split across paragraphs keeps its own `a:rPr`; `None` means "the run at
    /// the same position" (the save-time default). Omitted when unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src: Option<(usize, usize)>,
    /// The run is an `a:fld` with cached text; the value is the field's ordinal among the
    /// `a:fld` elements of the text body, so the writer finds its element again. The viewer paints
    /// the live value, not the cached `text`, so the flat text counts the field as one code point
    /// (`FIELD_CHAR`) and a caret never lands inside it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<u32>,
}

/// A field's one code point in a shape's flat text (the object replacement character).
pub const FIELD_CHAR: char = '\u{fffc}';
/// A soft line break (`a:br`) in a shape's flat text.
pub const LINE_BREAK_CHAR: char = '\u{b}';

/// A shape's flat text from its segments: paragraphs joined by `\n`, an `a:br` one `U+000B`, a
/// field one `FIELD_CHAR`. The loader's caret DOM counts code points the same way. A list marker takes none: it is drawn,
/// not typed, so the caret never counts it (the same widths `range.rs` uses).
pub fn flat_text_of(segments: &[TextSegmentSnap]) -> String {
    segments
        .iter()
        .filter(|s| !s.is_list_marker)
        .map(|s| {
            if s.is_line_break {
                LINE_BREAK_CHAR.to_string()
            } else if s.field.is_some() {
                FIELD_CHAR.to_string()
            } else {
                s.text.clone()
            }
        })
        .collect()
}

/// The text a shape holds as stored: like `flat_text_of`, a field showing its cached text.
pub fn stored_text_of(segments: &[TextSegmentSnap]) -> String {
    segments
        .iter()
        .filter(|s| !s.is_list_marker)
        .map(|s| {
            if s.is_line_break {
                LINE_BREAK_CHAR.to_string()
            } else {
                s.text.clone()
            }
        })
        .collect()
}

/// The list marker a paragraph resolves to: its own `a:pPr` bullet, else its list level's from the shape's list style,
/// the layout and master placeholder and the master text styles. Never written to the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LevelBullet {
    pub none: bool,
    pub char: Option<String>,
    pub auto_num_type: Option<String>,
    pub auto_num_start_at: u32,
    pub picture: bool,
}

/// What a run with no size, font, alignment, bold or italic of its own shows at one list level: the shape's list style over the layout
/// and master placeholder, the master text styles and the presentation defaults. The ribbon's boxes read it and
/// Increase / Decrease Font Size step from it. Never written to the file.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelText {
    pub font_size_px: f64,
    /// As the style names it, so a theme reference (`+mj-lt`) stays one.
    pub typeface: String,
    /// `left`, `center`, `right` or `justify`.
    pub align: &'static str,
    pub bold: bool,
    pub italic: bool,
}

/// The shape's `text` summary as the loader gives it (`text::extract_element_text`): each paragraph's list marker spelled
/// out (`"• "`, `"1. "`), a paragraph break or an `a:br` one `\n`, a field showing its cached text. An edit rebuilds
/// `text` with this, so a host or agent reads the same summary before an edit, after it and after save and reopen
/// (#1382). `inherited` is the marker each list level 0..=8 gives a paragraph with no bullet of its own.
pub fn summary_text_of(segments: &[TextSegmentSnap], inherited: &[LevelBullet]) -> String {
    use crate::auto_number::{
        break_auto_number_run, format_auto_number_bullet, next_auto_number, AutoNumberSequence,
    };
    let mut paragraphs: Vec<Vec<&TextSegmentSnap>> = vec![Vec::new()];
    for s in segments {
        if s.is_paragraph_break || (s.text == "\n" && !s.is_line_break) {
            paragraphs.push(Vec::new());
        } else {
            paragraphs.last_mut().expect("one paragraph").push(s);
        }
    }
    let mut seq = AutoNumberSequence::default();
    let mut out = String::new();
    for (pi, para) in paragraphs.iter().enumerate() {
        if pi > 0 {
            out.push('\n');
        }
        let first = para.first().copied();
        let level = first.and_then(|s| s.level).unwrap_or(0) as i32;
        // A marker the editor added is its own segment; otherwise the paragraph's `a:pPr` bullet rides on its first run.
        let explicit = para
            .iter()
            .find(|s| s.is_list_marker)
            .copied()
            .or(first.filter(|s| !s.is_line_break))
            .and_then(|s| s.bullet_info.as_ref())
            .map(|b| LevelBullet {
                none: b.none,
                char: b.char.clone(),
                auto_num_type: b.auto_num_type.clone(),
                auto_num_start_at: b.auto_num_start_at.unwrap_or(1),
                picture: false,
            });
        let bullet = explicit.or_else(|| inherited.get(level.clamp(0, 8) as usize).cloned());
        // An empty paragraph (no run, field or break) is one empty segment.
        let renderable = para.iter().any(|s| {
            !s.is_list_marker && (!s.text.is_empty() || s.is_line_break || s.field.is_some())
        });
        let scheme = bullet
            .as_ref()
            .filter(|b| !b.none && b.char.is_none() && !b.picture)
            .and_then(|b| b.auto_num_type.clone());
        let mut ordinal = None;
        match &scheme {
            Some(scheme) if renderable => {
                let start = bullet.as_ref().map_or(1, |b| b.auto_num_start_at);
                ordinal = Some(next_auto_number(&mut seq, level, scheme, start));
            }
            Some(_) => {}
            None => break_auto_number_run(&mut seq, level),
        }
        if let Some(b) = bullet
            .as_ref()
            .filter(|b| !b.none && (renderable || scheme.is_none()))
        {
            if let Some(ch) = &b.char {
                out.push_str(ch);
                out.push(' ');
            } else if let (Some(scheme), Some(n)) = (&b.auto_num_type, ordinal) {
                out.push_str(&format_auto_number_bullet(scheme, n));
            } else if !b.picture && b.auto_num_type.is_none() {
                out.push_str("\u{2022} ");
            }
        }
        for s in para.iter().filter(|s| !s.is_list_marker) {
            if s.is_line_break {
                out.push('\n');
            } else {
                out.push_str(&s.text);
            }
        }
    }
    out
}

impl TextSegmentSnap {
    pub(super) fn from_style(text: impl Into<String>, style: Option<&TextStyleSnap>) -> Self {
        let style = style.cloned().unwrap_or_default();
        Self {
            text: text.into(),
            bold: style.bold,
            italic: style.italic,
            not_bold: style.not_bold,
            not_italic: style.not_italic,
            font_size: style.font_size,
            color: style.color,
            baseline: style.baseline.filter(|n| *n != 0),
            typeface: style.typeface,
            spacing: style.spacing,
            highlight: style.highlight.filter(|h| !h.is_empty()),
            ..Self::default()
        }
    }

    pub(super) fn copy_run_style(&self) -> Self {
        Self {
            text: String::new(),
            bold: self.bold,
            italic: self.italic,
            not_bold: self.not_bold,
            not_italic: self.not_italic,
            underline: self.underline,
            strike: self.strike,
            double_strike: self.double_strike,
            small_caps: self.small_caps,
            all_caps: self.all_caps,
            font_size: self.font_size,
            color: self.color.clone(),
            baseline: self.baseline,
            typeface: self.typeface.clone(),
            spacing: self.spacing,
            highlight: self.highlight.clone(),
            link: self.link.clone(),
            ext: self.ext.clone(),
            ..Self::default()
        }
    }
}

/// Minimal `remapTextToSegments`: paragraph split on `\n`, proportional runs,
/// leftover characters stay on the last segment. Bullet/field/equation metadata
/// is out of scope for the edit-script corpus.
pub fn remap_text_to_segments(
    new_text: &str,
    original: &[TextSegmentSnap],
    element_style: Option<&TextStyleSnap>,
) -> Vec<TextSegmentSnap> {
    if original.is_empty() {
        return vec![TextSegmentSnap::from_style(new_text, element_style)];
    }

    // A paragraph separator is a `\n` segment that is not an `a:br`; a soft line break is
    // `U+000B` in the new text.
    // A list marker is drawn, not typed: `new_text` (the caret's flat text) never holds it, so it is set aside here and
    // put back in front of its paragraph, whatever the paragraph's text became.
    let mut original_paras: Vec<Vec<&TextSegmentSnap>> = vec![Vec::new()];
    let mut markers: Vec<Option<&TextSegmentSnap>> = vec![None];
    for seg in original {
        if seg.text == "\n" && !seg.is_line_break {
            original_paras.push(Vec::new());
            markers.push(None);
        } else if seg.is_list_marker {
            *markers.last_mut().expect("para") = Some(seg);
        } else {
            original_paras.last_mut().expect("para").push(seg);
        }
    }
    let new_paras: Vec<&str> = new_text.split('\n').collect();
    let mut output = Vec::new();
    for (pi, para) in new_paras.iter().enumerate() {
        if pi > 0 {
            let break_style = original_paras
                .get(pi - 1)
                .and_then(|p| p.first().copied())
                .or_else(|| {
                    original
                        .iter()
                        .find(|s| s.text != "\n" && !s.is_list_marker)
                });
            output.push(TextSegmentSnap {
                text: "\n".to_owned(),
                bold: break_style.map(|s| s.bold).unwrap_or(false),
                italic: break_style.map(|s| s.italic).unwrap_or(false),
                not_bold: break_style.is_some_and(|s| s.not_bold),
                not_italic: break_style.is_some_and(|s| s.not_italic),
                underline: break_style.map(|s| s.underline).unwrap_or(false),
                strike: break_style.map(|s| s.strike).unwrap_or(false),
                double_strike: break_style.map(|s| s.double_strike).unwrap_or(false),
                small_caps: break_style.map(|s| s.small_caps).unwrap_or(false),
                all_caps: break_style.map(|s| s.all_caps).unwrap_or(false),
                font_size: break_style.and_then(|s| s.font_size),
                color: break_style.and_then(|s| s.color.clone()),
                baseline: break_style.and_then(|s| s.baseline),
                typeface: break_style.and_then(|s| s.typeface.clone()),
                spacing: break_style.and_then(|s| s.spacing),
                highlight: break_style.and_then(|s| s.highlight.clone()),
                ext: break_style.map(|s| s.ext.clone()).unwrap_or_default(),
                is_paragraph_break: true,
                ..TextSegmentSnap::default()
            });
        }
        if let Some(marker) = markers.get(pi).copied().flatten() {
            output.push(marker.clone());
        }
        let orig = original_paras.get(pi).map(Vec::as_slice).unwrap_or(&[]);
        if orig.iter().any(|s| s.field.is_some()) {
            output.extend(remap_fields(para, orig, element_style));
        } else {
            output.extend(remap_lines(para, orig, element_style));
        }
    }
    if output.is_empty() {
        output.push(TextSegmentSnap::from_style("", element_style));
    }
    output
}

/// One paragraph holding fields. `para_new` is the paragraph's flat text after one contiguous
/// edit (a field is `FIELD_CHAR`), so the common prefix and suffix with the old flat text show
/// which fields the edit left alone: those keep their segment, and so their `a:fld`; a field
/// inside the replaced range is gone. The text between two kept fields goes through the ordinary
/// remap, so typing next to a field lands before or after it, never in its cached text.
fn remap_fields(
    para_new: &str,
    orig: &[&TextSegmentSnap],
    element_style: Option<&TextStyleSnap>,
) -> Vec<TextSegmentSnap> {
    let old: Vec<char> = flat_text_of(&orig.iter().copied().cloned().collect::<Vec<_>>())
        .chars()
        .collect();
    let new: Vec<char> = para_new.chars().collect();
    let max_common = old.len().min(new.len());
    let prefix = (0..max_common).take_while(|&i| old[i] == new[i]).count();
    let suffix = (0..max_common - prefix)
        .take_while(|&i| old[old.len() - 1 - i] == new[new.len() - 1 - i])
        .count();
    // Where each kept field sits in the new text.
    let moved = |at: usize| -> Option<usize> {
        if at < prefix {
            Some(at)
        } else if at >= old.len() - suffix {
            Some(at + new.len() - old.len())
        } else {
            None
        }
    };
    let mut chunks: Vec<Vec<&TextSegmentSnap>> = vec![Vec::new()];
    let mut kept: Vec<(usize, &TextSegmentSnap)> = Vec::new();
    let mut at = 0usize;
    for seg in orig {
        let width = if seg.is_line_break || seg.field.is_some() {
            1
        } else {
            seg.text.chars().count()
        };
        match (seg.field, moved(at)) {
            (Some(_), Some(to)) => {
                kept.push((to, seg));
                chunks.push(Vec::new());
            }
            (Some(_), None) => {}
            _ => chunks.last_mut().expect("chunk").push(seg),
        }
        at += width;
    }
    let mut out: Vec<TextSegmentSnap> = Vec::new();
    let take = |out: &mut Vec<TextSegmentSnap>,
                from: usize,
                to: usize,
                chunk: &[&TextSegmentSnap],
                near: &TextSegmentSnap| {
        let text: String = new[from..to].iter().collect();
        if text.is_empty() {
            return;
        }
        let template = [near];
        let src: &[&TextSegmentSnap] = if chunk.is_empty() { &template } else { chunk };
        let mut part = remap_lines(&text, src, element_style);
        if !out.is_empty() {
            if let Some(first) = part.first_mut() {
                first.align = None;
                first.indent_left_emu = None;
                first.level = None;
                first.line_spacing_pct = None;
                first.bullet_info = None;
                first.para_space = ParaSpace::default();
                first.para_ext = ParaExt::default();
            }
        }
        out.extend(part);
    };
    let mut from = 0usize;
    for (n, (to, field)) in kept.iter().enumerate() {
        take(&mut out, from, *to, &chunks[n], field);
        let mut kept_field = (*field).clone();
        if !out.is_empty() {
            kept_field.align = None;
            kept_field.indent_left_emu = None;
            kept_field.level = None;
            kept_field.line_spacing_pct = None;
            kept_field.bullet_info = None;
            kept_field.para_space = ParaSpace::default();
            kept_field.para_ext = ParaExt::default();
        }
        out.push(kept_field);
        from = to + 1;
    }
    let near = kept.last().map_or(orig[0], |k| k.1);
    take(&mut out, from, new.len(), &chunks[kept.len()], near);
    if out.is_empty() {
        return remap_paragraph("", orig, element_style);
    }
    let attrs = |s: &TextSegmentSnap| {
        s.align.is_some()
            || s.indent_left_emu.is_some()
            || s.level.is_some()
            || s.line_spacing_pct.is_some()
            || s.bullet_info.is_some()
    };
    if !attrs(&out[0]) && attrs(orig[0]) {
        out[0].align = orig[0].align.clone();
        out[0].indent_left_emu = orig[0].indent_left_emu;
        out[0].level = orig[0].level;
        out[0].line_spacing_pct = orig[0].line_spacing_pct;
        out[0].bullet_info = orig[0].bullet_info.clone();
        out[0].para_space = orig[0].para_space;
        out[0].para_ext = orig[0].para_ext.clone();
    }
    out
}

/// One paragraph: its lines (split at `U+000B`) map onto the original lines when the counts agree,
/// so text typed after an `a:br` stays on its own side of it; the break segments are kept.
fn remap_lines(
    para_new: &str,
    orig: &[&TextSegmentSnap],
    element_style: Option<&TextStyleSnap>,
) -> Vec<TextSegmentSnap> {
    let lines: Vec<&str> = para_new.split('\u{b}').collect();
    let mut orig_lines: Vec<Vec<&TextSegmentSnap>> = vec![Vec::new()];
    let mut breaks: Vec<&TextSegmentSnap> = Vec::new();
    for seg in orig {
        if seg.is_line_break {
            orig_lines.push(Vec::new());
            breaks.push(seg);
        } else {
            orig_lines.last_mut().expect("line").push(seg);
        }
    }
    if lines.len() == 1 && breaks.is_empty() {
        return remap_paragraph(para_new, orig, element_style);
    }
    let flat: Vec<&TextSegmentSnap> = orig.iter().copied().filter(|s| !s.is_line_break).collect();
    let same = lines.len() == orig_lines.len();
    let mut out = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        if li > 0 {
            let src = breaks.get(li - 1).copied().or(flat.first().copied());
            let mut br = src.cloned().unwrap_or_default();
            br.text = "\n".to_owned();
            br.is_line_break = true;
            br.is_paragraph_break = false;
            out.push(br);
        }
        let seg_src = if same {
            orig_lines[li].as_slice()
        } else {
            flat.as_slice()
        };
        // A line a break has just opened has no run yet: its text goes on in the break's own format, as in PowerPoint.
        let opened = (li > 0 && seg_src.is_empty())
            .then(|| breaks.get(li - 1))
            .flatten()
            .map(|br| TextSegmentSnap {
                src: br.src,
                ..br.copy_run_style()
            });
        let opened: Vec<&TextSegmentSnap> = opened.iter().collect();
        let seg_src = if opened.is_empty() {
            seg_src
        } else {
            opened.as_slice()
        };
        out.extend(remap_paragraph(line, seg_src, element_style));
    }
    out
}

fn remap_paragraph(
    para_new: &str,
    orig: &[&TextSegmentSnap],
    element_style: Option<&TextStyleSnap>,
) -> Vec<TextSegmentSnap> {
    if orig.is_empty() {
        return vec![TextSegmentSnap::from_style(para_new, element_style)];
    }
    if para_new.is_empty() {
        let first = orig[0];
        return vec![TextSegmentSnap {
            text: String::new(),
            bold: first.bold,
            italic: first.italic,
            not_bold: first.not_bold,
            not_italic: first.not_italic,
            underline: first.underline,
            strike: first.strike,
            double_strike: first.double_strike,
            small_caps: first.small_caps,
            all_caps: first.all_caps,
            font_size: first.font_size,
            color: first.color.clone(),
            baseline: first.baseline,
            typeface: first.typeface.clone(),
            spacing: first.spacing,
            highlight: first.highlight.clone(),
            link: first.link.clone(),
            format_cleared: first.format_cleared,
            align: first.align.clone(),
            bullet_info: first.bullet_info.clone(),
            indent_left_emu: first.indent_left_emu,
            level: first.level,
            line_spacing_pct: first.line_spacing_pct,
            para_space: first.para_space,
            para_ext: first.para_ext.clone(),
            ext: first.ext.clone(),
            src: first.src,
            ..TextSegmentSnap::default()
        }];
    }
    let total: usize = orig.iter().map(|s| s.text.len()).sum();
    if total == 0 {
        let first = orig[0];
        return vec![TextSegmentSnap {
            text: para_new.to_owned(),
            bold: first.bold,
            italic: first.italic,
            not_bold: first.not_bold,
            not_italic: first.not_italic,
            underline: first.underline,
            strike: first.strike,
            double_strike: first.double_strike,
            small_caps: first.small_caps,
            all_caps: first.all_caps,
            font_size: first.font_size,
            color: first.color.clone(),
            baseline: first.baseline,
            typeface: first.typeface.clone(),
            spacing: first.spacing,
            highlight: first.highlight.clone(),
            link: first.link.clone(),
            format_cleared: first.format_cleared,
            align: first.align.clone(),
            bullet_info: first.bullet_info.clone(),
            indent_left_emu: first.indent_left_emu,
            level: first.level,
            line_spacing_pct: first.line_spacing_pct,
            para_space: first.para_space,
            para_ext: first.para_ext.clone(),
            ext: first.ext.clone(),
            src: first.src,
            ..TextSegmentSnap::default()
        }];
    }
    let mut remapped = Vec::new();
    let mut new_pos = 0usize;
    let chars: Vec<char> = para_new.chars().collect();
    for (i, orig_seg) in orig.iter().enumerate() {
        if new_pos >= chars.len() {
            break;
        }
        let is_last = i + 1 == orig.len();
        let orig_len = orig_seg.text.chars().count();
        let seg_text: String = if is_last {
            chars[new_pos..].iter().collect()
        } else {
            let end = (new_pos + orig_len).min(chars.len());
            chars[new_pos..end].iter().collect()
        };
        let advance = if is_last {
            chars.len() - new_pos
        } else {
            orig_len
        };
        if !seg_text.is_empty() {
            remapped.push(TextSegmentSnap {
                text: seg_text,
                bold: orig_seg.bold,
                italic: orig_seg.italic,
                not_bold: orig_seg.not_bold,
                not_italic: orig_seg.not_italic,
                underline: orig_seg.underline,
                strike: orig_seg.strike,
                double_strike: orig_seg.double_strike,
                small_caps: orig_seg.small_caps,
                all_caps: orig_seg.all_caps,
                font_size: orig_seg.font_size,
                color: orig_seg.color.clone(),
                baseline: orig_seg.baseline,
                typeface: orig_seg.typeface.clone(),
                spacing: orig_seg.spacing,
                highlight: orig_seg.highlight.clone(),
                link: orig_seg.link.clone(),
                format_cleared: orig_seg.format_cleared,
                align: if i == 0 { orig_seg.align.clone() } else { None },
                indent_left_emu: if i == 0 {
                    orig_seg.indent_left_emu
                } else {
                    None
                },
                level: if i == 0 { orig_seg.level } else { None },
                line_spacing_pct: if i == 0 {
                    orig_seg.line_spacing_pct
                } else {
                    None
                },
                bullet_info: if i == 0 {
                    orig_seg.bullet_info.clone()
                } else {
                    None
                },
                para_space: if i == 0 {
                    orig_seg.para_space
                } else {
                    ParaSpace::default()
                },
                para_ext: if i == 0 {
                    orig_seg.para_ext.clone()
                } else {
                    ParaExt::default()
                },
                ext: orig_seg.ext.clone(),
                src: orig_seg.src,
                ..TextSegmentSnap::default()
            });
        }
        new_pos += advance;
    }
    if remapped.is_empty() {
        let first = orig[0];
        remapped.push(TextSegmentSnap {
            text: para_new.to_owned(),
            bold: first.bold,
            italic: first.italic,
            not_bold: first.not_bold,
            not_italic: first.not_italic,
            underline: first.underline,
            strike: first.strike,
            double_strike: first.double_strike,
            small_caps: first.small_caps,
            all_caps: first.all_caps,
            font_size: first.font_size,
            color: first.color.clone(),
            baseline: first.baseline,
            typeface: first.typeface.clone(),
            spacing: first.spacing,
            highlight: first.highlight.clone(),
            link: first.link.clone(),
            format_cleared: first.format_cleared,
            align: first.align.clone(),
            bullet_info: first.bullet_info.clone(),
            indent_left_emu: first.indent_left_emu,
            level: first.level,
            line_spacing_pct: first.line_spacing_pct,
            para_space: first.para_space,
            para_ext: first.para_ext.clone(),
            ext: first.ext.clone(),
            src: first.src,
            ..TextSegmentSnap::default()
        });
    }
    remapped
}

pub fn reorder(elements: &[EditableElement], id: &str, op: ZOrder) -> Vec<EditableElement> {
    let Some(idx) = elements.iter().position(|el| el.id == id) else {
        return elements.to_vec();
    };
    match op {
        ZOrder::BringToFront => {
            if idx + 1 == elements.len() {
                return elements.to_vec();
            }
            let mut rest: Vec<_> = elements
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != idx)
                .map(|(_, el)| el.clone())
                .collect();
            rest.push(elements[idx].clone());
            rest
        }
        ZOrder::SendToBack => {
            if idx == 0 {
                return elements.to_vec();
            }
            let mut out = Vec::with_capacity(elements.len());
            out.push(elements[idx].clone());
            out.extend(
                elements
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != idx)
                    .map(|(_, el)| el.clone()),
            );
            out
        }
        ZOrder::BringForward => {
            if idx + 1 == elements.len() {
                return elements.to_vec();
            }
            let mut next = elements.to_vec();
            next.swap(idx, idx + 1);
            next
        }
        ZOrder::SendBackward => {
            if idx == 0 {
                return elements.to_vec();
            }
            let mut next = elements.to_vec();
            next.swap(idx, idx - 1);
            next
        }
    }
}

/// Z-order of several selected shapes at once. They keep their order among themselves: Bring to Front and Send to
/// Back move them as a block, Bring Forward and Send Backward move each one step past the neighbour that is not
/// selected (a selected shape already blocked by another selected one, or by the end of the stack, stays).
pub fn reorder_many(
    elements: &[EditableElement],
    ids: &[String],
    op: ZOrder,
) -> Vec<EditableElement> {
    let picked = |i: usize| ids.contains(&elements[i].id);
    let n = elements.len();
    let mut order: Vec<usize> = (0..n).collect();
    match op {
        ZOrder::BringToFront => order.small_sort_by_key(|&i| picked(i)),
        ZOrder::SendToBack => order.small_sort_by_key(|&i| !picked(i)),
        ZOrder::BringForward => {
            for i in (0..n.saturating_sub(1)).rev() {
                if picked(order[i]) && !picked(order[i + 1]) {
                    order.swap(i, i + 1);
                }
            }
        }
        ZOrder::SendBackward => {
            for i in 1..n {
                if picked(order[i]) && !picked(order[i - 1]) {
                    order.swap(i, i - 1);
                }
            }
        }
    }
    order.into_iter().map(|i| elements[i].clone()).collect()
}

/// The axis-aligned box a shape paints in once its rotation (degrees, about its centre) is applied.
fn rotated_bounds(el: &EditableElement) -> (f64, f64, f64, f64) {
    if el.rotation == 0.0 {
        // Exact: the centre round trip below would add float noise to an unrotated frame.
        return (el.x, el.y, el.x + el.width, el.y + el.height);
    }
    let (sin, cos) = el.rotation.to_radians().sin_cos();
    let half_w = (el.width * cos.abs() + el.height * sin.abs()) / 2.0;
    let half_h = (el.width * sin.abs() + el.height * cos.abs()) / 2.0;
    let cx = el.x + el.width / 2.0;
    let cy = el.y + el.height / 2.0;
    (cx - half_w, cy - half_h, cx + half_w, cy + half_h)
}

/// `groupElements`: union of the members' rotated bounds, children relative to the group's
/// top-left, inserted where the front-most member was (PowerPoint; upstream uses the back-most
/// member's slot). Fewer than 2 matches is a no-op.
pub fn group_elements(
    elements: &[EditableElement],
    ids: &[String],
    group_id: &str,
) -> Vec<EditableElement> {
    let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut gathered: Vec<&EditableElement> = Vec::new();
    // PowerPoint puts the group at the front-most member's slot; upstream's first-member
    // slot sends members that sat in front of other shapes behind them.
    let mut insertion_index = None;
    for (i, el) in elements.iter().enumerate() {
        if id_set.contains(el.id.as_str()) {
            insertion_index = Some(i);
            gathered.push(el);
        }
    }
    if gathered.len() < 2 {
        return elements.to_vec();
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = rotated_bounds(gathered[0]);
    for el in gathered.iter().skip(1) {
        let (x0, y0, x1, y1) = rotated_bounds(el);
        min_x = min_x.min(x0);
        min_y = min_y.min(y0);
        max_x = max_x.max(x1);
        max_y = max_y.max(y1);
    }
    let emu = EMU_PER_PIXEL as f64;
    let children: Vec<EditableElement> = gathered
        .iter()
        .map(|el| {
            let mut child = (*el).clone();
            child.x = el.x - min_x;
            child.y = el.y - min_y;
            child.x_emu = Some(resolve_xfrm_emu(child.x, child.x_emu, emu));
            child.y_emu = Some(resolve_xfrm_emu(child.y, child.y_emu, emu));
            child
        })
        .collect();
    let mut group = EditableElement::blank(group_id, "group");
    group.x = min_x;
    group.y = min_y;
    group.width = max_x - min_x;
    group.height = max_y - min_y;
    group.x_emu = Some(resolve_xfrm_emu(group.x, None, emu));
    group.y_emu = Some(resolve_xfrm_emu(group.y, None, emu));
    group.width_emu = Some(resolve_xfrm_emu(group.width, None, emu));
    group.height_emu = Some(resolve_xfrm_emu(group.height, None, emu));
    group.children = children;

    let remaining: Vec<EditableElement> = elements
        .iter()
        .filter(|el| !id_set.contains(el.id.as_str()))
        .cloned()
        .collect();
    let insertion = insertion_index.unwrap_or(0);
    let mut adjusted = 0usize;
    for el in elements.iter().take(insertion) {
        if !id_set.contains(el.id.as_str()) {
            adjusted += 1;
        }
    }
    let mut out = remaining;
    out.insert(adjusted, group);
    out
}

/// `ungroupElements`: children return to slide space. A missing `childIds` entry keeps the child id.
pub fn ungroup_elements(
    elements: &[EditableElement],
    group_id: &str,
    child_ids: &[String],
) -> Vec<EditableElement> {
    let Some(group_index) = elements.iter().position(|el| el.id == group_id) else {
        return elements.to_vec();
    };
    let group = &elements[group_index];
    if group.type_ != "group" {
        return elements.to_vec();
    }
    let emu = EMU_PER_PIXEL as f64;
    let expanded: Vec<EditableElement> = group
        .children
        .iter()
        .enumerate()
        .map(|(index, child)| {
            let mut promoted = child.clone();
            if let Some(id) = child_ids.get(index) {
                if !id.is_empty() {
                    promoted.id = id.clone();
                }
            }
            // Whole EMUs, or a member lands up to half a pixel off where it was.
            let mut x = resolve_xfrm_emu(child.x, child.x_emu, emu)
                + resolve_xfrm_emu(group.x, group.x_emu, emu);
            let mut y = resolve_xfrm_emu(child.y, child.y_emu, emu)
                + resolve_xfrm_emu(group.y, group.y_emu, emu);
            if group.rotation != 0.0 || group.flip_horizontal || group.flip_vertical {
                // The member stays where it shows: turned and mirrored with its group about the group's middle.
                let mirror = |on: bool| if on { -1.0 } else { 1.0 };
                let dx = (child.x + child.width / 2.0 - group.width / 2.0)
                    * mirror(group.flip_horizontal);
                let dy = (child.y + child.height / 2.0 - group.height / 2.0)
                    * mirror(group.flip_vertical);
                let (sin, cos) = group.rotation.to_radians().sin_cos();
                let cx = group.x + group.width / 2.0 + dx * cos - dy * sin;
                let cy = group.y + group.height / 2.0 + dx * sin + dy * cos;
                x = ((cx - child.width / 2.0) * emu).round() as i64;
                y = ((cy - child.height / 2.0) * emu).round() as i64;
                let turned = if group.flip_horizontal != group.flip_vertical {
                    -child.rotation
                } else {
                    child.rotation
                };
                promoted.rotation = (group.rotation + turned).rem_euclid(360.0);
                promoted.flip_horizontal ^= group.flip_horizontal;
                promoted.flip_vertical ^= group.flip_vertical;
            }
            promoted.x = x as f64 / emu;
            promoted.y = y as f64 / emu;
            promoted.x_emu = Some(x);
            promoted.y_emu = Some(y);
            promoted
        })
        .collect();
    let mut out = Vec::with_capacity(elements.len() - 1 + expanded.len());
    out.extend(elements[..group_index].iter().cloned());
    out.extend(expanded);
    out.extend(elements[group_index + 1..].iter().cloned());
    out
}

pub(super) fn host_mut(host: &mut dyn Any) -> Result<&mut PptxHost, EditError> {
    host.downcast_mut::<PptxHost>()
        .ok_or_else(|| EditError::Other {
            message: "host is not PptxHost".into(),
        })
}

pub(super) fn map_err(err: String) -> EditError {
    EditError::Other { message: err }
}

pub(super) fn arg_u32_opt(args: &Value, key: &str) -> Option<u32> {
    args.get(key).and_then(|v| v.as_u64()).map(|n| n as u32)
}

pub(super) fn arg_u32(args: &Value, key: &str) -> Result<u32, EditError> {
    arg_u32_opt(args, key).ok_or_else(|| EditError::Other {
        message: format!("missing or invalid `{key}`"),
    })
}

pub(super) fn arg_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, EditError> {
    args.get(key)
        .and_then(|v| v.as_str())
        .ok_or_else(|| EditError::Other {
            message: format!("missing `{key}`"),
        })
}

pub(super) fn arg_f64_opt(args: &Value, key: &str) -> Option<f64> {
    args.get(key).and_then(|v| v.as_f64())
}

pub(super) fn arg_bool_opt(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(|v| v.as_bool())
}

/// An optional boolean argument: absent is `None`, present but not a boolean is refused rather than read as false.
fn arg_flag(args: &Value, key: &str) -> Result<Option<bool>, EditError> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Bool(flag)) => Ok(Some(*flag)),
        Some(_) => Err(EditError::Other {
            message: format!("`{key}` must be a boolean"),
        }),
    }
}

/// `attach`: which ends of a line (`start`, `end` or `both`) go to the nearest connection point of a shape and stay on it.
fn arg_attach(args: &Value) -> Result<Option<&str>, EditError> {
    match args.get("attach") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if matches!(s.as_str(), "start" | "end" | "both") => Ok(Some(s)),
        Some(_) => Err(EditError::Other {
            message: "`attach` must be \"start\", \"end\" or \"both\"".into(),
        }),
    }
}

/// `headEnd` and `tailEnd`: the arrowheads at the start and end of a line (`{ type, w, len }`, each optional).
fn arg_line_ends(args: &Value) -> Result<(Option<LineEnd>, Option<LineEnd>), EditError> {
    let end = |key: &str| match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => LineEnd::parse(key, v).map(Some),
    };
    Ok((end("headEnd")?, end("tailEnd")?))
}

pub(super) fn arg_id(args: &Value) -> Option<&str> {
    args.get("elementId").and_then(|v| v.as_str())
}

/// `None` = key absent, `Some(None)` = JSON null, `Some(Some)` = string.
fn arg_nullable_string(args: &Value, key: &str) -> Option<Option<String>> {
    match args.get(key) {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        Some(_) => Some(None),
    }
}

fn string_list(args: &Value, key: &str) -> Result<Vec<String>, EditError> {
    let arr = args
        .get(key)
        .and_then(|v| v.as_array())
        .ok_or_else(|| EditError::Other {
            message: format!("missing `{key}`"),
        })?;
    Ok(arr
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect())
}

pub(super) fn change(host: &PptxHost, slide: u32, kind: ChangeKind, label: &str) -> ChangeSet {
    let mut cs = ChangeSet::new(kind, label);
    if let Ok(slide) = host.slide(slide) {
        cs.dirty_parts.push(slide.path.clone());
    }
    cs
}

/// Register every pptx shape op from `edits/schema.json`.
pub fn register_shape_commands(registry: &mut CommandRegistry) {
    registry.register(
        Command::stub("setShapeText", "setShapeText").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let text = arg_str(args, "text")?.to_owned();
            h.set_shape_text(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                &text,
            )
            .map_err(|message| {
                if message.starts_with(super::host::TEXT_BODY_MISSING) {
                    EditError::refused(super::host::TEXT_BODY_MISSING, message)
                } else {
                    map_err(message)
                }
            })?;
            Ok(change(h, slide, ChangeKind::Other, "setShapeText"))
        }),
    );
    registry.register(
        Command::stub("patchShapeGeometry", "patchShapeGeometry").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let flip_horizontal = arg_flag(args, "flipH")?;
            let flip_vertical = arg_flag(args, "flipV")?;
            h.patch_geometry(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                GeometryPatch {
                    x: arg_f64_opt(args, "x"),
                    y: arg_f64_opt(args, "y"),
                    width: arg_f64_opt(args, "width"),
                    height: arg_f64_opt(args, "height"),
                    rotation: arg_f64_opt(args, "rotation"),
                    flip_horizontal,
                    flip_vertical,
                    lock_aspect: None,
                },
            )
            .map_err(map_err)?;
            if let Some(which) = arg_attach(args)? {
                h.attach_line(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    which,
                )
                .map_err(map_err)?;
            }
            Ok(change(
                h,
                slide,
                ChangeKind::Structure,
                "patchShapeGeometry",
            ))
        }),
    );
    registry.register(
        Command::stub("setShapeTextStyle", "setShapeTextStyle").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let color = args
                .get("color")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            h.set_text_style(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                TextStylePatch {
                    bold: arg_bool_opt(args, "bold"),
                    italic: arg_bool_opt(args, "italic"),
                    font_size: arg_f64_opt(args, "fontSize"),
                    color: color.as_deref(),
                    underline: arg_bool_opt(args, "underline"),
                    strike: arg_bool_opt(args, "strike"),
                    double_strike: arg_bool_opt(args, "doubleStrike"),
                    small_caps: arg_bool_opt(args, "smallCaps"),
                    all_caps: arg_bool_opt(args, "allCaps"),
                    baseline: args
                        .get("baseline")
                        .and_then(|v| v.as_i64())
                        .map(|n| n as i32),
                    typeface: args.get("typeface").and_then(|v| v.as_str()),
                    spacing: args
                        .get("spacing")
                        .and_then(|v| v.as_i64())
                        .map(|n| n as i32),
                    highlight: args.get("highlight").and_then(|v| v.as_str()),
                    link: args.get("link").and_then(|v| v.as_str()),
                    clear: false,
                },
            )
            .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Format, "setShapeTextStyle"))
        }),
    );
    registry.register(
        Command::stub("addShape", "addShape").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let requested = arg_str(args, "shapeType")?;
            // Write the table spelling so "HEART" is saved as a:prstGeom/@prst="heart".
            let shape_type = crate::render::canonical_preset(requested).ok_or_else(|| {
                EditError::InvalidScript {
                    message: format!("addShape unknown shapeType \"{requested}\""),
                }
            })?;
            let x = arg_f64_opt(args, "x").ok_or_else(|| EditError::Other {
                message: "addShape missing x".into(),
            })?;
            let y = arg_f64_opt(args, "y").ok_or_else(|| EditError::Other {
                message: "addShape missing y".into(),
            })?;
            let width = arg_f64_opt(args, "width").ok_or_else(|| EditError::Other {
                message: "addShape missing width".into(),
            })?;
            let height = arg_f64_opt(args, "height").ok_or_else(|| EditError::Other {
                message: "addShape missing height".into(),
            })?;
            let id = args.get("id").and_then(|v| v.as_str());
            let flip_horizontal = arg_flag(args, "flipH")?.unwrap_or(false);
            let flip_vertical = arg_flag(args, "flipV")?.unwrap_or(false);
            let (head_end, tail_end) = arg_line_ends(args)?;
            let office_style = arg_flag(args, "officeStyle")?.unwrap_or(false);
            h.add_shape(
                slide,
                NewShape {
                    shape_type,
                    x,
                    y,
                    width,
                    height,
                    id,
                    flip_horizontal,
                    flip_vertical,
                    head_end,
                    tail_end,
                    office_style,
                },
            )
            .map_err(map_err)?;
            if let Some(which) = arg_attach(args)? {
                h.attach_line(slide, None, None, which).map_err(map_err)?;
            }
            Ok(change(h, slide, ChangeKind::Structure, "addShape"))
        }),
    );
    registry.register(
        Command::stub("deleteShape", "deleteShape").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            h.delete_shape(slide, arg_id(args), arg_u32_opt(args, "elementIndex"))
                .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, "deleteShape"))
        }),
    );
    registry.register(
        Command::stub("duplicateShape", "duplicateShape").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let new_id = args.get("newId").and_then(|v| v.as_str());
            h.duplicate_shape(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                new_id,
            )
            .map_err(|message| {
                if message.starts_with(super::host::DUPLICATE_ID_IN_USE) {
                    EditError::refused(super::host::DUPLICATE_ID_IN_USE, message)
                } else {
                    map_err(message)
                }
            })?;
            Ok(change(h, slide, ChangeKind::Structure, "duplicateShape"))
        }),
    );
    for (id, op) in [
        ("bringForward", ZOrder::BringForward),
        ("sendBackward", ZOrder::SendBackward),
        ("bringToFront", ZOrder::BringToFront),
        ("sendToBack", ZOrder::SendToBack),
    ] {
        registry.register(Command::stub(id, id).with_runner(move |host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            h.reorder(slide, arg_id(args), arg_u32_opt(args, "elementIndex"), op)
                .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, id))
        }));
    }
    registry.register(
        Command::stub("groupShapes", "groupShapes").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let ids = string_list(args, "elementIds")?;
            let group_id = arg_str(args, "groupId")?.to_owned();
            h.group_shapes(slide, &ids, &group_id).map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, "groupShapes"))
        }),
    );
    registry.register(
        Command::stub("ungroupShapes", "ungroupShapes").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let group_id = args
                .get("groupId")
                .and_then(|v| v.as_str())
                .or_else(|| arg_id(args))
                .ok_or_else(|| EditError::Other {
                    message: "ungroupShapes missing groupId".into(),
                })?
                .to_owned();
            let child_ids = args
                .get("childIds")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            h.ungroup_shapes(slide, &group_id, &child_ids)
                .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, "ungroupShapes"))
        }),
    );
    registry.register(
        Command::stub("setShapeFill", "setShapeFill").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let mode = args.get("fillMode").and_then(|v| v.as_str());
            h.set_fill(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                arg_nullable_string(args, "fillColor"),
                mode,
            )
            .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Format, "setShapeFill"))
        }),
    );
    registry.register(
        Command::stub("setShapeEffects", "setShapeEffects").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let shadow = args.get("shadow").and_then(|v| v.as_str());
            let transparency = args
                .get("fillTransparency")
                .and_then(|v| v.as_u64())
                .map(|t| t.min(255) as u8);
            h.set_shape_effects(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                shadow,
                transparency,
                args.get("fillGradient").and_then(|v| v.as_str()),
            )
            .map_err(map_err)?;
            if let Some(t) = args.get("lineTransparency").and_then(|v| v.as_u64()) {
                h.set_line_transparency(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    t.min(255) as u8,
                )
                .map_err(map_err)?;
            }
            Ok(change(h, slide, ChangeKind::Format, "setShapeEffects"))
        }),
    );
    registry.register(
        Command::stub("setTextEffects", "setTextEffects").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let id = arg_id(args)
                .ok_or_else(|| map_err("setTextEffects needs an elementId".to_owned()))?;
            let text = |k: &str| args.get(k).and_then(|v| v.as_str()).map(str::to_owned);
            h.set_text_effects(slide, id, text("textOutline"), text("textShadow"))
                .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Format, "setTextEffects"))
        }),
    );
    registry.register(
        Command::stub("setShapeLine", "setShapeLine").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let (head_end, tail_end) = arg_line_ends(args)?;
            h.set_line(
                slide,
                arg_id(args),
                arg_u32_opt(args, "elementIndex"),
                arg_nullable_string(args, "strokeColor"),
                arg_f64_opt(args, "strokeWidth"),
                arg_nullable_string(args, "strokeDash"),
            )
            .map_err(map_err)?;
            if head_end.is_some() || tail_end.is_some() {
                h.set_line_ends(
                    slide,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                    head_end.as_ref(),
                    tail_end.as_ref(),
                )
                .map_err(map_err)?;
            }
            Ok(change(h, slide, ChangeKind::Format, "setShapeLine"))
        }),
    );
    super::equation::register(registry);
    super::smartart::register(registry);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(id: &str, x: f64, y: f64, w: f64, h: f64, rotation: f64) -> EditableElement {
        let mut el = EditableElement::blank(id, "shape");
        el.set_box(x, y, w, h, rotation);
        el
    }

    fn ids(elements: &[EditableElement]) -> Vec<&str> {
        elements.iter().map(|el| el.id.as_str()).collect()
    }

    fn strings(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn catches_multi_select_z_order_reordering_the_selected_shapes_among_themselves() {
        // Catches: Bring Forward / Send Backward over several selected shapes moving them one after another (a
        // selected shape swapping with the selected shape in front of it, or each stepping past the others), so their
        // order among themselves changes; and Bring to Front / Send to Back not keeping their relative order.
        let deck: Vec<_> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|id| shape(id, 0.0, 0.0, 10.0, 10.0, 0.0))
            .collect();
        let pick = |s: &[&str]| strings(s);
        let order = |ids_: &[&str], op| ids(&reorder_many(&deck, &pick(ids_), op)).join("");
        assert_eq!(order(&["b", "d"], ZOrder::BringToFront), "acebd");
        assert_eq!(order(&["b", "d"], ZOrder::SendToBack), "bdace");
        assert_eq!(order(&["b", "c"], ZOrder::BringForward), "adbce");
        assert_eq!(order(&["b", "d"], ZOrder::BringForward), "acbed");
        assert_eq!(order(&["b", "c"], ZOrder::SendBackward), "bcade");
        // Already at the top: the block cannot move and must not swap internally.
        assert_eq!(order(&["d", "e"], ZOrder::BringForward), "abcde");
        assert_eq!(order(&["a", "b"], ZOrder::SendBackward), "abcde");
    }

    #[test]
    fn catches_group_placed_behind_shapes_that_were_in_front_of_its_members() {
        // Catches: the group taking the back-most member's z slot (upstream), so a member that was
        // in front of a card paints behind it once grouped. PowerPoint uses the front-most slot.
        let deck = vec![
            shape("circle-a", 0.0, 0.0, 10.0, 10.0, 0.0),
            shape("card", 0.0, 0.0, 50.0, 50.0, 0.0),
            shape("circle-b", 20.0, 0.0, 10.0, 10.0, 0.0),
            shape("top", 0.0, 0.0, 5.0, 5.0, 0.0),
        ];
        let out = group_elements(&deck, &strings(&["circle-a", "circle-b"]), "g");
        assert_eq!(ids(&out), ["card", "g", "top"]);
        let kids: Vec<&str> = ids(&out[1].children);
        assert_eq!(kids, ["circle-a", "circle-b"], "members keep their order");
    }

    #[test]
    fn catches_group_frame_ignoring_a_rotated_members_rotated_bounds() {
        // Catches: the group frame using a rotated member's unrotated box, so the painted member
        // sticks out of the group (PowerPoint's frame encloses the rotated bounds).
        let deck = vec![
            shape("flat", 0.0, 0.0, 10.0, 10.0, 0.0),
            // 100x20 turned 90 degrees about its centre (150, 60): paints as x 140..160, y 10..110.
            shape("turned", 100.0, 50.0, 100.0, 20.0, 90.0),
        ];
        let out = group_elements(&deck, &strings(&["flat", "turned"]), "g");
        let g = &out[0];
        assert!((g.x - 0.0).abs() < 1e-9 && (g.y - 0.0).abs() < 1e-9);
        assert!((g.width - 160.0).abs() < 1e-9, "width {}", g.width);
        assert!((g.height - 110.0).abs() < 1e-9, "height {}", g.height);
        let turned = &g.children[1];
        assert!((turned.x - 100.0).abs() < 1e-9 && (turned.y - 50.0).abs() < 1e-9);
    }

    #[test]
    fn catches_ungroup_not_returning_members_at_the_groups_slot_in_order() {
        // Catches: Ungroup scattering members or reversing them instead of putting them back at
        // the group's z position in their relative order.
        let deck = vec![
            shape("a", 0.0, 0.0, 10.0, 10.0, 0.0),
            shape("card", 0.0, 0.0, 50.0, 50.0, 0.0),
            shape("b", 20.0, 5.0, 10.0, 10.0, 0.0),
            shape("c", 40.0, 9.0, 10.0, 10.0, 0.0),
            shape("top", 0.0, 0.0, 5.0, 5.0, 0.0),
        ];
        let grouped = group_elements(&deck, &strings(&["a", "b", "c"]), "g");
        assert_eq!(ids(&grouped), ["card", "g", "top"]);
        let flat = ungroup_elements(&grouped, "g", &[]);
        assert_eq!(ids(&flat), ["card", "a", "b", "c", "top"]);
        let b = &flat[2];
        assert!((b.x - 20.0).abs() < 1e-9 && (b.y - 5.0).abs() < 1e-9);
    }
}
