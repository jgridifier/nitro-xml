// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/geometry/preset-shape-evaluator.ts and
// preset-text-rect-table.ts; changes listed in PROVENANCE.md.

use crate::small_sort::SmallSort;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use serde::Deserialize;

use super::dom::{attr, children, first};
use super::guide_api::{evaluate_guides, GeometryContext, GeometryGuide};
use super::guide_eval::{evaluate_formula, parse_formula, resolve_operand};
use super::ooxml_arc::SvgArc;
use crate::xml::{ns, Element, Node};

static PRESET_TABLE: LazyLock<HashMap<String, PresetShapeGeometryDefinition>> =
    LazyLock::new(|| {
        let raw = include_str!("data/preset_shape_geometry.json");
        serde_json::from_str(raw).expect("preset_shape_geometry.json")
    });

#[derive(Debug, Clone, Deserialize)]
pub struct PresetShapeGeometryDefinition {
    #[serde(default, rename = "avLst")]
    pub av_lst: HashMap<String, f64>,
    #[serde(default, rename = "gdLst")]
    gd_lst: Vec<JsonGuide>,
    #[serde(default)]
    rect: Option<RectTokens>,
    #[serde(default, rename = "pathLst")]
    path_lst: Vec<PresetPath>,
}

#[derive(Debug, Clone, Deserialize)]
struct JsonGuide {
    name: String,
    formula: String,
}

#[derive(Debug, Clone, Deserialize)]
struct RectTokens {
    l: String,
    t: String,
    r: String,
    b: String,
}

#[derive(Debug, Clone, Deserialize)]
struct PresetPath {
    #[serde(default)]
    w: Option<f64>,
    #[serde(default)]
    h: Option<f64>,
    #[serde(default)]
    fill: Option<String>,
    #[serde(default)]
    stroke: Option<bool>,
    commands: Vec<PathCommand>,
}

/// A number of a path: written out, or the name of a guide. Read once, so a map of thousands of points is not parsed again
/// each time it is painted.
#[derive(Debug, Clone, Deserialize)]
#[serde(from = "String")]
enum Value {
    Number(f64),
    Guide(String),
}

impl From<String> for Value {
    fn from(token: String) -> Self {
        match token.trim().parse::<f64>() {
            Ok(number) if number.is_finite() => Self::Number(number),
            _ => Self::Guide(token.trim().to_owned()),
        }
    }
}

impl Value {
    fn resolve(&self, vars: &HashMap<String, f64>) -> f64 {
        match self {
            Self::Number(number) => *number,
            Self::Guide(name) => vars.get(name).copied().unwrap_or(0.0),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum PathCommand {
    MoveTo {
        x: Value,
        y: Value,
    },
    LnTo {
        x: Value,
        y: Value,
    },
    ArcTo {
        #[serde(rename = "wR")]
        w_r: Value,
        #[serde(rename = "hR")]
        h_r: Value,
        #[serde(rename = "stAng")]
        st_ang: Value,
        #[serde(rename = "swAng")]
        sw_ang: Value,
    },
    QuadBezTo {
        x1: Value,
        y1: Value,
        x2: Value,
        y2: Value,
    },
    CubicBezTo {
        x1: Value,
        y1: Value,
        x2: Value,
        y2: Value,
        x3: Value,
        y3: Value,
    },
    Close,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PresetSubpathResult {
    pub d: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<bool>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PresetShapeEvaluationResult {
    #[serde(rename = "svgPath")]
    pub svg_path: String,
    #[serde(skip_serializing_if = "Option::is_none", rename = "textRect")]
    pub text_rect: Option<TextRect>,
    pub paths: Vec<PresetSubpathResult>,
    #[serde(rename = "fillNone")]
    pub fill_none: bool,
}

#[derive(Debug, Clone, Copy, serde::Serialize)]
pub struct TextRect {
    pub l: f64,
    pub t: f64,
    pub r: f64,
    pub b: f64,
}

pub fn list_preset_names() -> Vec<String> {
    let mut names: Vec<String> = PRESET_TABLE.keys().cloned().collect();
    names.small_sort();
    names
}

/// Canonical table name for a preset (exact match first, then case-insensitive).
pub fn canonical_preset_name(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        return None;
    }
    if let Some((key, _)) = PRESET_TABLE.get_key_value(name) {
        return Some(key.as_str());
    }
    let lower = name.to_lowercase();
    PRESET_TABLE
        .keys()
        .find(|key| key.to_lowercase() == lower)
        .map(|key| key.as_str())
}

pub fn lookup_preset_shape(name: &str) -> Option<PresetShapeGeometryDefinition> {
    canonical_preset_name(name).and_then(|key| PRESET_TABLE.get(key).cloned())
}

fn build_adjustment_map(
    def: &PresetShapeGeometryDefinition,
    adjustments: Option<&HashMap<String, f64>>,
) -> HashMap<String, f64> {
    let mut adj = HashMap::new();
    for (name, value) in &def.av_lst {
        adj.insert(name.clone(), *value);
    }
    if let Some(overrides) = adjustments {
        for (name, value) in overrides {
            if value.is_finite() {
                adj.insert(name.clone(), *value);
            }
        }
    }
    adj
}

fn resolve_token(token: &str, vars: &HashMap<String, f64>) -> f64 {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return 0.0;
    }
    if let Ok(num) = trimmed.parse::<f64>() {
        if num.is_finite() {
            return num;
        }
    }
    resolve_operand(trimmed, vars)
}

fn guides_from_json(guides: &[JsonGuide]) -> Vec<GeometryGuide> {
    guides
        .iter()
        .map(|g| GeometryGuide {
            name: g.name.clone(),
            formula: g.formula.clone(),
        })
        .collect()
}

/// A path command with its numbers resolved, in the shape's own drawing units.
#[derive(Debug, Clone, PartialEq)]
enum Segment {
    Move(f64, f64),
    Line(f64, f64),
    Quad([f64; 4]),
    Cubic([f64; 6]),
    Arc(SvgArc),
    Close,
}

/// Three decimals: under a thousandth of a pixel nothing shows, and the paths stay short.
struct Num(f64);

impl std::fmt::Display for Num {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `+ 0.0` turns `-0` into `0`.
        write!(f, "{}", (self.0 * 1000.0).round() / 1000.0 + 0.0)
    }
}

fn write_segments(segments: &[Segment], sx: f64, sy: f64) -> String {
    use std::fmt::Write;
    let mut d = String::new();
    for segment in segments {
        if !d.is_empty() {
            d.push(' ');
        }
        let _ = match segment {
            Segment::Move(x, y) => write!(d, "M {} {}", Num(x * sx), Num(y * sy)),
            Segment::Line(x, y) => write!(d, "L {} {}", Num(x * sx), Num(y * sy)),
            Segment::Quad([x1, y1, x2, y2]) => write!(
                d,
                "Q {} {} {} {}",
                Num(x1 * sx),
                Num(y1 * sy),
                Num(x2 * sx),
                Num(y2 * sy)
            ),
            Segment::Cubic([x1, y1, x2, y2, x3, y3]) => write!(
                d,
                "C {} {} {} {} {} {}",
                Num(x1 * sx),
                Num(y1 * sy),
                Num(x2 * sx),
                Num(y2 * sy),
                Num(x3 * sx),
                Num(y3 * sy)
            ),
            Segment::Arc(arc) => write!(d, "{}", arc.to_svg(sx, sy)),
            Segment::Close => write!(d, "Z"),
        };
    }
    d
}

impl PresetPath {
    fn segments(&self, vars: &HashMap<String, f64>) -> Vec<Segment> {
        let v = |value: &Value| value.resolve(vars);
        let (mut pen, mut start) = ((0.0, 0.0), (0.0, 0.0));
        let mut out = Vec::with_capacity(self.commands.len());
        for cmd in &self.commands {
            match cmd {
                PathCommand::MoveTo { x, y } => {
                    pen = (v(x), v(y));
                    start = pen;
                    out.push(Segment::Move(pen.0, pen.1));
                }
                PathCommand::LnTo { x, y } => {
                    pen = (v(x), v(y));
                    out.push(Segment::Line(pen.0, pen.1));
                }
                PathCommand::QuadBezTo { x1, y1, x2, y2 } => {
                    pen = (v(x2), v(y2));
                    out.push(Segment::Quad([v(x1), v(y1), pen.0, pen.1]));
                }
                PathCommand::CubicBezTo {
                    x1,
                    y1,
                    x2,
                    y2,
                    x3,
                    y3,
                } => {
                    pen = (v(x3), v(y3));
                    out.push(Segment::Cubic([v(x1), v(y1), v(x2), v(y2), pen.0, pen.1]));
                }
                PathCommand::ArcTo {
                    w_r,
                    h_r,
                    st_ang,
                    sw_ang,
                } => {
                    if let Some(arc) = SvgArc::from_ooxml(v(w_r), v(h_r), v(st_ang), v(sw_ang), pen)
                    {
                        pen = arc.end();
                        out.push(Segment::Arc(arc));
                    }
                }
                PathCommand::Close => {
                    pen = start;
                    out.push(Segment::Close);
                }
            }
        }
        out
    }
}

/// Every sub-path as SVG at `out` pixels, for a shape whose guides are evaluated at `size`.
fn evaluate_paths(
    def: &PresetShapeGeometryDefinition,
    vars: &HashMap<String, f64>,
    size: (f64, f64),
    out: (f64, f64),
) -> Vec<PresetSubpathResult> {
    // A path either has a drawing space of its own (`w`, `h`) or is drawn in the shape's.
    let scale = |space: Option<f64>, size: f64, out: f64| {
        let space = space.filter(|v| *v > 0.0).unwrap_or(size);
        if space > 0.0 {
            out / space
        } else {
            0.0
        }
    };
    def.path_lst
        .iter()
        .map(|path| PresetSubpathResult {
            d: write_segments(
                &path.segments(vars),
                scale(path.w, size.0, out.0),
                scale(path.h, size.1, out.1),
            ),
            fill: path.fill.clone(),
            stroke: path.stroke,
        })
        .collect()
}

fn text_rect_of(rect: &RectTokens, vars: &HashMap<String, f64>) -> TextRect {
    let side = |token: &str| {
        if token.trim().contains(' ') {
            evaluate_formula(&parse_formula(token), vars)
        } else {
            resolve_token(token, vars)
        }
    };
    TextRect {
        l: side(&rect.l),
        t: side(&rect.t),
        r: side(&rect.r),
        b: side(&rect.b),
    }
}

fn result_of(
    paths: Vec<PresetSubpathResult>,
    text_rect: Option<TextRect>,
) -> PresetShapeEvaluationResult {
    PresetShapeEvaluationResult {
        svg_path: join_paths(paths.iter()),
        text_rect,
        fill_none: !paths.is_empty() && paths.iter().all(|p| !p.is_filled()),
        paths,
    }
}

fn join_paths<'a>(paths: impl Iterator<Item = &'a PresetSubpathResult>) -> String {
    paths
        .map(|p| p.d.as_str())
        .filter(|d| !d.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

impl PresetSubpathResult {
    pub fn is_filled(&self) -> bool {
        self.fill.as_deref() != Some("none")
    }

    pub fn is_stroked(&self) -> bool {
        self.stroke != Some(false)
    }
}

impl PresetShapeEvaluationResult {
    /// The sub-paths the shape's fill paints, as one path; empty when it has none.
    pub fn fill_path(&self) -> String {
        join_paths(self.paths.iter().filter(|p| p.is_filled()))
    }

    /// The sub-paths the shape's line follows, as one path; empty when it has none.
    pub fn stroke_path(&self) -> String {
        join_paths(self.paths.iter().filter(|p| p.is_stroked()))
    }
}

fn finite_size(v: f64) -> f64 {
    if v.is_finite() && v > 0.0 {
        v
    } else {
        0.0
    }
}

pub fn evaluate_preset_shape(
    name: &str,
    width: f64,
    height: f64,
    adjustments: Option<&HashMap<String, f64>>,
) -> Option<PresetShapeEvaluationResult> {
    let def = canonical_preset_name(name).and_then(|key| PRESET_TABLE.get(key))?;
    let (w, h) = (finite_size(width), finite_size(height));
    let adj = build_adjustment_map(def, adjustments);
    let guides = guides_from_json(&def.gd_lst);
    let vars = evaluate_guides(&guides, GeometryContext { w, h }, Some(&adj));
    let paths = evaluate_paths(def, &vars, (w, h), (w, h));
    let text_rect = def.rect.as_ref().map(|rect| text_rect_of(rect, &vars));
    Some(result_of(paths, text_rect))
}

/// A freeform's own drawing (`a:custGeom`): guides, text box and paths, read once and drawn at any size.
#[derive(Debug)]
pub struct CustomGeometry {
    def: PresetShapeGeometryDefinition,
    /// `a:ext` in EMU, the unit of guides and of paths without a `w` and `h` of their own.
    size: (f64, f64),
    /// The last drawing and the size it was made for: a slide repaints its shapes far more often than it resizes them.
    drawn: Mutex<Option<Drawn>>,
}

type Drawn = ((f64, f64), Arc<PresetShapeEvaluationResult>);

impl CustomGeometry {
    /// `None` when `sp_pr` has no `a:custGeom`, or one that draws nothing.
    pub fn read(sp_pr: &Element, width_emu: f64, height_emu: f64) -> Option<Self> {
        let geometry = first(sp_pr, "custGeom", ns::A)?;
        let guides = |list: &str| -> Vec<JsonGuide> {
            first(geometry, list, ns::A)
                .map(|list| children(list, "gd", ns::A))
                .unwrap_or_default()
                .into_iter()
                .filter_map(|gd| {
                    Some(JsonGuide {
                        name: attr(gd, "name")?.to_owned(),
                        formula: attr(gd, "fmla")?.to_owned(),
                    })
                })
                .collect()
        };
        let mut gd_lst = guides("avLst");
        gd_lst.extend(guides("gdLst"));
        let rect = first(geometry, "rect", ns::A).and_then(|r| {
            let side = |name: &str| attr(r, name).map(str::to_owned);
            Some(RectTokens {
                l: side("l")?,
                t: side("t")?,
                r: side("r")?,
                b: side("b")?,
            })
        });
        let path_lst: Vec<PresetPath> = first(geometry, "pathLst", ns::A)
            .map(|list| children(list, "path", ns::A))
            .unwrap_or_default()
            .into_iter()
            .map(read_path)
            .filter(|path| !path.commands.is_empty())
            .collect();
        (!path_lst.is_empty()).then(|| Self {
            def: PresetShapeGeometryDefinition {
                av_lst: HashMap::new(),
                gd_lst,
                rect,
                path_lst,
            },
            size: (finite_size(width_emu), finite_size(height_emu)),
            drawn: Mutex::new(None),
        })
    }

    fn variables(&self) -> HashMap<String, f64> {
        let (w, h) = self.size;
        let guides = guides_from_json(&self.def.gd_lst);
        evaluate_guides(&guides, GeometryContext { w, h }, None)
    }

    pub fn evaluate(&self, width: f64, height: f64) -> Arc<PresetShapeEvaluationResult> {
        let out = (finite_size(width), finite_size(height));
        let mut drawn = self.drawn.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, result)) = drawn.as_ref().filter(|(size, _)| *size == out) {
            return result.clone();
        }
        let paths = evaluate_paths(&self.def, &self.variables(), self.size, out);
        let result = Arc::new(result_of(paths, self.text_rect(width, height)));
        *drawn = Some((out, result.clone()));
        result
    }

    /// Where its text goes (`a:rect`), without drawing the paths.
    pub fn text_rect(&self, width: f64, height: f64) -> Option<TextRect> {
        let (w, h) = self.size;
        let rect = self.def.rect.as_ref().filter(|_| w > 0.0 && h > 0.0)?;
        let r = text_rect_of(rect, &self.variables());
        let (sx, sy) = (finite_size(width) / w, finite_size(height) / h);
        Some(TextRect {
            l: r.l * sx,
            t: r.t * sy,
            r: r.r * sx,
            b: r.b * sy,
        })
    }
}

fn read_path(path: &Element) -> PresetPath {
    let number = |name: &str| attr(path, name).and_then(|v| v.trim().parse::<f64>().ok());
    let commands = path
        .children
        .iter()
        .filter_map(|node| match node {
            Node::Element(e) => read_command(e),
            _ => None,
        })
        .collect();
    PresetPath {
        w: number("w"),
        h: number("h"),
        fill: attr(path, "fill").map(str::to_owned),
        stroke: attr(path, "stroke")
            .filter(|v| matches!(v.trim(), "0" | "false"))
            .map(|_| false),
        commands,
    }
}

fn read_command(e: &Element) -> Option<PathCommand> {
    let value = |e: &Element, name: &str| attr(e, name).map(|v| Value::from(v.to_owned()));
    let mut points = children(e, "pt", ns::A)
        .into_iter()
        .filter_map(|pt| Some((value(pt, "x")?, value(pt, "y")?)));
    let arc = |name: &str| value(e, name);
    Some(match e.local.as_str() {
        "moveTo" => {
            let (x, y) = points.next()?;
            PathCommand::MoveTo { x, y }
        }
        "lnTo" => {
            let (x, y) = points.next()?;
            PathCommand::LnTo { x, y }
        }
        "quadBezTo" => {
            let ((x1, y1), (x2, y2)) = (points.next()?, points.next()?);
            PathCommand::QuadBezTo { x1, y1, x2, y2 }
        }
        "cubicBezTo" => {
            let ((x1, y1), (x2, y2), (x3, y3)) = (points.next()?, points.next()?, points.next()?);
            PathCommand::CubicBezTo {
                x1,
                y1,
                x2,
                y2,
                x3,
                y3,
            }
        }
        "arcTo" => PathCommand::ArcTo {
            w_r: arc("wR")?,
            h_r: arc("hR")?,
            st_ang: arc("stAng")?,
            sw_ang: arc("swAng")?,
        },
        "close" => PathCommand::Close,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: a guide or path of the shape table that names something no guide defines, which reads as 0 and folds the
    // shape onto its top left corner.
    #[test]
    fn every_name_the_shape_table_uses_is_defined() {
        for (name, def) in PRESET_TABLE.iter() {
            let ctx = GeometryContext { w: 200.0, h: 120.0 };
            let known = evaluate_guides(&guides_from_json(&def.gd_lst), ctx, Some(&def.av_lst));
            let check = |token: &str| {
                assert!(
                    token.parse::<f64>().is_ok() || known.contains_key(token),
                    "{name} uses {token}, which nothing defines"
                );
            };
            for guide in &def.gd_lst {
                guide.formula.split_whitespace().skip(1).for_each(check);
            }
            let check = |value: &Value| {
                if let Value::Guide(token) = value {
                    check(token);
                }
            };
            for path in &def.path_lst {
                for cmd in &path.commands {
                    match cmd {
                        PathCommand::MoveTo { x, y } | PathCommand::LnTo { x, y } => {
                            [x, y].into_iter().for_each(&check)
                        }
                        PathCommand::ArcTo {
                            w_r,
                            h_r,
                            st_ang,
                            sw_ang,
                        } => [w_r, h_r, st_ang, sw_ang].into_iter().for_each(&check),
                        PathCommand::QuadBezTo { x1, y1, x2, y2 } => {
                            [x1, y1, x2, y2].into_iter().for_each(&check)
                        }
                        PathCommand::CubicBezTo {
                            x1,
                            y1,
                            x2,
                            y2,
                            x3,
                            y3,
                        } => [x1, y1, x2, y2, x3, y3].into_iter().for_each(&check),
                        PathCommand::Close => {}
                    }
                }
            }
        }
    }

    // Catches: the approximate outlines this table once held (a cloud like a hand, a moon that was a half disc, a block
    // arc drawn as a line). The numbers are the standard's own formulas worked out at 100 by 100.
    #[test]
    fn shapes_have_the_outline_the_standard_gives_them() {
        let d = |name: &str| evaluate_preset_shape(name, 100.0, 100.0, None).expect(name);
        // Half circle outside, half circle of half the size back inside.
        assert_eq!(
            d("blockArc").svg_path,
            "M 0 50 A 50 50 0 0 1 100 50 L 75 50 A 25 25 0 0 0 25 50 Z"
        );
        assert_eq!(d("cloud").svg_path.matches('A').count(), 22);
        // The crescent's two arcs start and end at the right edge.
        assert!(d("moon").svg_path.starts_with("M 100 100 A 100 50 "));
        assert_eq!(d("diagStripe").svg_path, "M 0 50 L 50 0 L 100 0 L 0 100 Z");
        assert_eq!(
            d("halfFrame").svg_path,
            "M 0 0 L 100 0 L 66.667 33.333 L 33.333 33.333 L 33.333 66.667 L 0 100 Z"
        );
        // Ten corners on one circle, so none of them on a side's straight edge.
        assert_eq!(d("decagon").svg_path.matches('L').count(), 9);
    }

    // Catches: a brace or a line callout stroking the closed area behind it, and filling its open line.
    #[test]
    fn filled_and_stroked_paths_are_told_apart() {
        let brace = evaluate_preset_shape("leftBrace", 40.0, 100.0, None).expect("brace");
        assert_eq!(brace.paths.len(), 2);
        assert!(brace.fill_path().ends_with('Z'));
        assert!(!brace.stroke_path().contains('Z'));
        assert!(!brace.fill_none);
    }

    fn sp_pr(inner: &str) -> crate::xml::Document {
        let xml = format!(
            r#"<p:spPr xmlns:p="{}" xmlns:a="{}"><a:custGeom>{inner}</a:custGeom></p:spPr>"#,
            ns::P,
            ns::A
        );
        crate::xml::parse_xml_str(&xml).expect("xml")
    }

    // Catches: a freeform whose points are guides, or whose path has no size of its own (EMU), drawn off the shape.
    #[test]
    fn a_freeform_is_drawn_at_the_shapes_size() {
        let doc = sp_pr(
            r#"<a:gdLst><a:gd name="mid" fmla="*/ w 1 2"/></a:gdLst><a:rect l="mid" t="t" r="r" b="b"/><a:pathLst>
            <a:path><a:moveTo><a:pt x="mid" y="t"/></a:moveTo><a:lnTo><a:pt x="r" y="b"/></a:lnTo><a:close/></a:path>
            <a:path w="10" h="20" fill="none" stroke="0"><a:moveTo><a:pt x="5" y="5"/></a:moveTo>
            <a:arcTo wR="5" hR="10" stAng="0" swAng="21600000"/></a:path></a:pathLst>"#,
        );
        let geometry = CustomGeometry::read(&doc.root, 914_400.0, 457_200.0).expect("freeform");
        let drawn = geometry.evaluate(100.0, 40.0);
        assert_eq!(drawn.fill_path(), "M 50 0 L 100 40 Z");
        assert_eq!(drawn.stroke_path(), drawn.fill_path());
        assert_eq!(
            drawn.paths[1].d,
            "M 50 10 A 50 20 0 1 1 -50 10 A 50 20 0 1 1 50 10"
        );
        let text = drawn.text_rect.expect("text box");
        assert_eq!((text.l, text.t, text.r, text.b), (50.0, 0.0, 100.0, 40.0));
        // Drawn again at another size, not the kept drawing.
        assert_eq!(
            geometry.evaluate(200.0, 80.0).fill_path(),
            "M 100 0 L 200 80 Z"
        );
        assert!(Arc::ptr_eq(
            &geometry.evaluate(200.0, 80.0),
            &geometry.evaluate(200.0, 80.0)
        ));
        assert!(CustomGeometry::read(&sp_pr("<a:pathLst/>").root, 1.0, 1.0).is_none());
    }
}
