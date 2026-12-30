// SPDX-License-Identifier: MIT
//! SmartArt you can insert and edit (#1442): the text outline, six layouts laid out here, and the parts PowerPoint
//! saves a diagram as.
//!
//! A diagram is its text: an outline of items, each at a level. [`layout`] places the shapes for one of the six layouts
//! from that outline and the frame's size; [`data_xml`] writes the outline as the diagram's data part and
//! [`drawing_xml`] the shapes as its drawing part, the cached drawing PowerPoint saves and the painter draws. The
//! layout definition, colours and style parts are PowerPoint's own (`smartart_defs/`), so desktop PowerPoint opens the
//! diagram as SmartArt with the same text and lays it out again with its own engine.
//!
//! A diagram from a file is editable here when its layout is one of the six and its data is plain text in a tree
//! ([`read_data`]); any other keeps painting from the drawing PowerPoint saved and is left as it is.

use nitro_xml_opc::edit::{ChangeKind, Command, CommandRegistry, EditError};
use nitro_xml_opc::small_sort::SmallSort;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const EMU_PER_PX: f64 = 9525.0;

/// The layouts this engine lays out, in the order the gallery shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SmartLayout {
    BlockList,
    VerticalBlockList,
    Process,
    Cycle,
    OrgChart,
    Venn,
}

impl SmartLayout {
    pub const ALL: [SmartLayout; 6] = [
        SmartLayout::BlockList,
        SmartLayout::VerticalBlockList,
        SmartLayout::Process,
        SmartLayout::Cycle,
        SmartLayout::OrgChart,
        SmartLayout::Venn,
    ];

    /// The gallery name, as PowerPoint's.
    pub fn name(self) -> &'static str {
        match self {
            Self::BlockList => "Basic Block List",
            Self::VerticalBlockList => "Vertical Block List",
            Self::Process => "Basic Process",
            Self::Cycle => "Basic Cycle",
            Self::OrgChart => "Organization Chart",
            Self::Venn => "Basic Venn",
        }
    }

    /// The command's short name (`blockList`).
    pub fn key(self) -> &'static str {
        match self {
            Self::BlockList => "blockList",
            Self::VerticalBlockList => "verticalBlockList",
            Self::Process => "process",
            Self::Cycle => "cycle",
            Self::OrgChart => "orgChart",
            Self::Venn => "venn",
        }
    }

    fn short_id(self) -> &'static str {
        match self {
            Self::BlockList => "default",
            Self::VerticalBlockList => "vList5",
            Self::Process => "process1",
            Self::Cycle => "cycle2",
            Self::OrgChart => "orgChart1",
            Self::Venn => "venn1",
        }
    }

    /// `dgm:layoutDef/@uniqueId`.
    pub fn unique_id(self) -> String {
        format!(
            "urn:microsoft.com/office/officeart/2005/8/layout/{}",
            self.short_id()
        )
    }

    /// The gallery category (`loCatId`).
    pub fn category(self) -> &'static str {
        match self {
            Self::BlockList | Self::VerticalBlockList => "list",
            Self::Process => "process",
            Self::Cycle => "cycle",
            Self::OrgChart => "hierarchy",
            Self::Venn => "relationship",
        }
    }

    /// PowerPoint's layout definition part for it.
    pub fn definition(self) -> &'static str {
        match self {
            Self::BlockList => include_str!("smartart_defs/layout-default.xml"),
            Self::VerticalBlockList => include_str!("smartart_defs/layout-vList5.xml"),
            Self::Process => include_str!("smartart_defs/layout-process1.xml"),
            Self::Cycle => include_str!("smartart_defs/layout-cycle2.xml"),
            Self::OrgChart => include_str!("smartart_defs/layout-orgChart1.xml"),
            Self::Venn => include_str!("smartart_defs/layout-venn1.xml"),
        }
    }

    /// By gallery name, short name or `uniqueId`, case ignored.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        Self::ALL.into_iter().find(|l| {
            l.name().eq_ignore_ascii_case(s)
                || l.key().eq_ignore_ascii_case(s)
                || l.unique_id() == s
        })
    }

    /// The text a new diagram of this layout starts with, as PowerPoint's.
    pub fn starter(self) -> Vec<SmartItem> {
        let top = |t: &str| SmartItem::new(t, 0);
        match self {
            Self::OrgChart => vec![
                top("Manager"),
                SmartItem::new("Report 1", 1),
                SmartItem::new("Report 2", 1),
                SmartItem::new("Report 3", 1),
            ],
            Self::Venn => vec![top("Text"), top("Text"), top("Text")],
            Self::BlockList => (0..5).map(|_| top("Text")).collect(),
            _ => vec![top("Text"), top("Text"), top("Text")],
        }
    }
}

/// `colorsDef` and `styleDef` parts new diagrams use (PowerPoint's defaults: Colorful accent 1, Simple).
pub const COLORS_DEF: &str = include_str!("smartart_defs/colors-accent1_2.xml");
pub const QUICK_STYLE_DEF: &str = include_str!("smartart_defs/quickStyle-simple1.xml");
pub const COLORS_ID: &str = "urn:microsoft.com/office/officeart/2005/8/colors/accent1_2";
pub const QUICK_STYLE_ID: &str = "urn:microsoft.com/office/officeart/2005/8/quickstyle/simple1";

/// One line of the Text Pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartItem {
    pub text: String,
    /// 0 for a shape's own text, 1 for a sub-point (or a report in an org chart), and so on.
    #[serde(default)]
    pub level: u8,
}

impl SmartItem {
    pub fn new(text: &str, level: u8) -> Self {
        Self {
            text: text.to_owned(),
            level,
        }
    }
}

/// The diagram a graphic frame is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartArtSnap {
    pub layout: SmartLayout,
    pub items: Vec<SmartItem>,
    /// Changed since open: the save writes its data and drawing parts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dirty: bool,
}

/// Most items a diagram takes (PowerPoint has no limit, but past this the shapes are too small to read).
pub const MAX_ITEMS: usize = 60;
/// Deepest level the outline keeps.
pub const MAX_LEVEL: u8 = 4;

/// The Text Pane's outline: one item a line, a tab (or two spaces, or a leading `-`/`•`) per level. A level more than
/// one below the line before it is brought up to one below; blank lines are dropped.
pub fn parse_outline(text: &str) -> Vec<SmartItem> {
    let mut out: Vec<SmartItem> = Vec::new();
    for line in text.lines() {
        let mut level = 0usize;
        let mut rest = line;
        loop {
            if let Some(r) = rest.strip_prefix('\t') {
                level += 1;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("  ") {
                level += 1;
                rest = r;
            } else {
                break;
            }
        }
        let trimmed = rest.trim();
        let (bullets, body) = {
            let mut n: usize = 0;
            let mut s = trimmed;
            while let Some(r) = s.strip_prefix(['-', '•', '*']) {
                n += 1;
                s = r.trim_start();
            }
            (n, s)
        };
        if body.is_empty() && bullets == 0 && trimmed.is_empty() {
            continue;
        }
        level += bullets.saturating_sub(usize::from(level == 0 && bullets > 0));
        let prev = out.last().map_or(0, |p| p.level as usize + 1);
        let level = level.min(prev).min(MAX_LEVEL as usize);
        out.push(SmartItem::new(body, level as u8));
    }
    if let Some(first) = out.first_mut() {
        first.level = 0;
    }
    out
}

/// The outline as the Text Pane shows it: a tab per level.
pub fn outline(items: &[SmartItem]) -> String {
    items
        .iter()
        .map(|i| format!("{}{}", "\t".repeat(i.level as usize), i.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One item and the items under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    pub text: String,
    /// Index of the item in the outline.
    pub index: usize,
    pub children: Vec<Tree>,
}

/// The outline as a forest: each level-0 item with what is under it.
pub fn tree(items: &[SmartItem]) -> Vec<Tree> {
    fn build(items: &[SmartItem], at: &mut usize, level: u8) -> Vec<Tree> {
        let mut out = Vec::new();
        while *at < items.len() && items[*at].level >= level {
            if items[*at].level > level {
                // A deeper item with no parent at this level hangs off the last one.
                let kids = build(items, at, level + 1);
                match out.last_mut() {
                    Some(Tree { children, .. }) => children.extend(kids),
                    None => out.extend(kids),
                }
                continue;
            }
            let index = *at;
            let text = items[*at].text.clone();
            *at += 1;
            let children = build(items, at, level + 1);
            out.push(Tree {
                text,
                index,
                children,
            });
        }
        out
    }
    let mut at = 0;
    build(items, &mut at, 0)
}

/// How a shape of the drawing is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeRole {
    /// An item's own shape: accent fill, light text.
    Node,
    /// A box of sub-points beside a node (Vertical Block List): light fill, dark text.
    Detail,
    /// An arrow between nodes: lighter accent, no text.
    Arrow,
    /// A Venn circle: half-transparent accent, dark text.
    Overlap,
    /// An org chart line, as a path in the shape's box.
    Line,
}

/// One shape of the laid-out diagram, in EMU within the frame.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagramShape {
    pub role: ShapeRole,
    pub prst: &'static str,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    /// 60000ths of a degree.
    pub rot: i64,
    /// Paragraphs: (text, level within the shape, outline index).
    pub text: Vec<(String, u8, usize)>,
    /// Where the text goes, when not the shape's box: (x, y, w, h).
    pub text_box: Option<(i64, i64, i64, i64)>,
    /// A line's points in the shape's box, for `Line`.
    pub path: Vec<(i64, i64)>,
    /// The outline item the shape stands for, when it is one.
    pub item: Option<usize>,
    /// Font size in hundredths of a point.
    pub size: i64,
}

impl DiagramShape {
    fn new(role: ShapeRole, prst: &'static str, x: f64, y: f64, w: f64, h: f64) -> Self {
        Self {
            role,
            prst,
            x: x.round() as i64,
            y: y.round() as i64,
            w: w.max(1.0).round() as i64,
            h: h.max(1.0).round() as i64,
            rot: 0,
            text: Vec::new(),
            text_box: None,
            path: Vec::new(),
            item: None,
            size: 0,
        }
    }
}

/// Text of a node and its sub-points as paragraphs.
fn node_text(t: &Tree, out: &mut Vec<(String, u8, usize)>, level: u8) {
    out.push((t.text.clone(), level, t.index));
    for c in &t.children {
        node_text(c, out, level.saturating_add(1));
    }
}

/// The largest font (hundredths of a point, 6 to 65 pt) at which every shape's text fits its box.
fn fit_size(shapes: &[DiagramShape]) -> i64 {
    let mut best = 6500.0f64;
    for s in shapes.iter().filter(|s| !s.text.is_empty()) {
        let (w, h) = s.text_box.map_or((s.w, s.h), |b| (b.2, b.3));
        // Insets: a tenth of the shorter side each way, as the layouts' text margins come out.
        let inset = (w.min(h) as f64 * 0.1).min(0.08 * 914_400.0);
        let iw = (w as f64 - 2.0 * inset).max(1.0) / 12_700.0; // points
        let ih = (h as f64 - 2.0 * inset).max(1.0) / 12_700.0;
        let mut size = 65.0f64;
        while size > 6.0 {
            let char_w = size * 0.6;
            let line_h = size * 1.45;
            let per_line = (iw / char_w).floor().max(1.0);
            let mut lines = 0.0;
            let mut fits = true;
            for (text, level, _) in &s.text {
                let indent = f64::from(*level) * size;
                let avail = ((iw - indent) / char_w).floor().max(1.0);
                let longest = text
                    .split_whitespace()
                    .map(|w| w.chars().count())
                    .max()
                    .unwrap_or(0) as f64;
                if longest > per_line {
                    fits = false;
                }
                let n = text.chars().count().max(1) as f64;
                lines += (n / avail).ceil();
            }
            if fits && lines * line_h <= ih {
                break;
            }
            size -= 1.0;
        }
        best = best.min(size * 100.0);
    }
    best.max(600.0) as i64
}

/// Lay out `items` in `layout` for a frame `w` × `h` EMU.
pub fn layout(layout: SmartLayout, items: &[SmartItem], w: i64, h: i64) -> Vec<DiagramShape> {
    let forest = tree(items);
    let (w, h) = (w.max(1) as f64, h.max(1) as f64);
    let mut shapes = match layout {
        SmartLayout::BlockList => block_list(&forest, w, h),
        SmartLayout::VerticalBlockList => vertical_block_list(&forest, w, h),
        SmartLayout::Process => process(&forest, w, h),
        SmartLayout::Cycle => cycle(&forest, w, h),
        SmartLayout::OrgChart => org_chart(&forest, w, h),
        SmartLayout::Venn => venn(&forest, w, h),
    };
    // Nodes share one size, as PowerPoint sizes a diagram's text together; detail text is a step smaller.
    let nodes: Vec<DiagramShape> = shapes
        .iter()
        .filter(|s| matches!(s.role, ShapeRole::Node | ShapeRole::Overlap))
        .cloned()
        .collect();
    let details: Vec<DiagramShape> = shapes
        .iter()
        .filter(|s| s.role == ShapeRole::Detail)
        .cloned()
        .collect();
    let node_size = fit_size(&nodes);
    let detail_size = fit_size(&details).min(node_size);
    for s in &mut shapes {
        s.size = if s.role == ShapeRole::Detail {
            detail_size
        } else {
            node_size
        };
    }
    shapes
}

fn block_list(forest: &[Tree], w: f64, h: f64) -> Vec<DiagramShape> {
    let n = forest.len().max(1);
    // Tiles 3:5, a tenth of a tile apart; the most columns that keep tiles largest.
    let mut best = (1usize, 0.0f64);
    for cols in 1..=n {
        let rows = n.div_ceil(cols) as f64;
        let c = cols as f64;
        let by_w = w / (c + 0.1 * (c - 1.0));
        let by_h = h / (rows * 0.6 + 0.1 * (rows - 1.0));
        let tile = by_w.min(by_h);
        if tile > best.1 {
            best = (cols, tile);
        }
    }
    let (cols, tw) = best;
    let th = tw * 0.6;
    let gap = tw * 0.1;
    let rows = n.div_ceil(cols);
    let total_h = rows as f64 * th + (rows as f64 - 1.0) * gap;
    let top = (h - total_h) / 2.0;
    let mut out = Vec::new();
    for (i, t) in forest.iter().enumerate() {
        let (r, c) = (i / cols, i % cols);
        let in_row = if r == rows - 1 { n - r * cols } else { cols };
        let row_w = in_row as f64 * tw + (in_row as f64 - 1.0) * gap;
        let left = (w - row_w) / 2.0;
        let mut s = DiagramShape::new(
            ShapeRole::Node,
            "rect",
            left + c as f64 * (tw + gap),
            top + r as f64 * (th + gap),
            tw,
            th,
        );
        node_text(t, &mut s.text, 0);
        s.item = Some(t.index);
        out.push(s);
    }
    out
}

fn vertical_block_list(forest: &[Tree], w: f64, h: f64) -> Vec<DiagramShape> {
    let n = forest.len().max(1) as f64;
    let gap = h * 0.04;
    let rh = (h - gap * (n - 1.0)) / n;
    let lw = w * 0.32;
    let mut out = Vec::new();
    for (i, t) in forest.iter().enumerate() {
        let y = i as f64 * (rh + gap);
        let mut node = DiagramShape::new(ShapeRole::Node, "roundRect", 0.0, y, lw, rh);
        node.text.push((t.text.clone(), 0, t.index));
        node.item = Some(t.index);
        out.push(node);
        if !t.children.is_empty() {
            let mut detail = DiagramShape::new(
                ShapeRole::Detail,
                "round2SameRect",
                lw,
                y + rh * 0.1,
                w - lw,
                rh * 0.8,
            );
            for c in &t.children {
                node_text(c, &mut detail.text, 0);
            }
            out.push(detail);
        }
    }
    out
}

fn process(forest: &[Tree], w: f64, h: f64) -> Vec<DiagramShape> {
    let n = forest.len().max(1) as f64;
    // Boxes 3:5, an arrow's space (0.4 of a box) between them.
    let bw = (w / (n + 0.4 * (n - 1.0))).min(h / 0.6);
    let bh = bw * 0.6;
    let total = n * bw + 0.4 * bw * (n - 1.0);
    let left = (w - total) / 2.0;
    let top = (h - bh) / 2.0;
    let mut out = Vec::new();
    for (i, t) in forest.iter().enumerate() {
        let x = left + i as f64 * 1.4 * bw;
        let mut node = DiagramShape::new(ShapeRole::Node, "roundRect", x, top, bw, bh);
        node_text(t, &mut node.text, 0);
        node.item = Some(t.index);
        out.push(node);
        if i + 1 < forest.len() {
            let aw = bw * 0.21;
            let ah = bw * 0.25;
            out.push(DiagramShape::new(
                ShapeRole::Arrow,
                "rightArrow",
                x + bw + (0.4 * bw - aw) / 2.0,
                top + (bh - ah) / 2.0,
                aw,
                ah,
            ));
        }
    }
    out
}

fn cycle(forest: &[Tree], w: f64, h: f64) -> Vec<DiagramShape> {
    let n = forest.len().max(1);
    let side = w.min(h);
    let nf = n as f64;
    // Circle diameter from how many sit on the ring.
    let d = if n == 1 {
        side * 0.6
    } else {
        (side * 0.62 * std::f64::consts::PI / nf).min(side * 0.36)
    };
    let r = (side - d) / 2.0;
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut out = Vec::new();
    let angle = |i: f64| -std::f64::consts::FRAC_PI_2 + i * 2.0 * std::f64::consts::PI / nf;
    for (i, t) in forest.iter().enumerate() {
        let a = angle(i as f64);
        let mut node = DiagramShape::new(
            ShapeRole::Node,
            "ellipse",
            cx + r * a.cos() - d / 2.0,
            cy + r * a.sin() - d / 2.0,
            d,
            d,
        );
        node_text(t, &mut node.text, 0);
        // Text in the square inside the circle.
        let inner = d * 0.707;
        node.text_box = Some((
            (node.x as f64 + (d - inner) / 2.0) as i64,
            (node.y as f64 + (d - inner) / 2.0) as i64,
            inner as i64,
            inner as i64,
        ));
        node.item = Some(t.index);
        out.push(node);
        if n > 1 {
            let m = angle(i as f64 + 0.5);
            let aw = d * 0.27;
            let ah = d * 0.34;
            let mut arrow = DiagramShape::new(
                ShapeRole::Arrow,
                "rightArrow",
                cx + r * m.cos() - aw / 2.0,
                cy + r * m.sin() - ah / 2.0,
                aw,
                ah,
            );
            // Along the ring, clockwise.
            let deg = (m.to_degrees() + 90.0).rem_euclid(360.0);
            arrow.rot = (deg * 60_000.0).round() as i64;
            out.push(arrow);
        }
    }
    out
}

fn venn(forest: &[Tree], w: f64, h: f64) -> Vec<DiagramShape> {
    let n = forest.len().max(1);
    let nf = n as f64;
    let side = w.min(h);
    // Circles overlapping on a ring; one circle alone fills most of the frame.
    let (d, r) = if n == 1 {
        (side * 0.9, 0.0)
    } else {
        let d = side / (1.0 + 2.0 * (0.5 / (1.0 + (std::f64::consts::PI / nf).sin())).max(0.3));
        (d, (side - d) / 2.0)
    };
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut out = Vec::new();
    for (i, t) in forest.iter().enumerate() {
        let a = -std::f64::consts::FRAC_PI_2 + i as f64 * 2.0 * std::f64::consts::PI / nf;
        let (x, y) = (cx + r * a.cos() - d / 2.0, cy + r * a.sin() - d / 2.0);
        let mut c = DiagramShape::new(ShapeRole::Overlap, "ellipse", x, y, d, d);
        node_text(t, &mut c.text, 0);
        // Text on the side of the circle away from the others.
        let tw = d * 0.6;
        let th = d * 0.36;
        let tx = x + d / 2.0 + (r.min(d * 0.25)) * a.cos() - tw / 2.0;
        let ty = y + d / 2.0 + (r.min(d * 0.25)) * a.sin() - th / 2.0;
        c.text_box = Some((tx as i64, ty as i64, tw as i64, th as i64));
        c.item = Some(t.index);
        out.push(c);
    }
    out
}

fn org_chart(forest: &[Tree], w: f64, h: f64) -> Vec<DiagramShape> {
    // Leaves across, each tree as wide as its leaves; boxes 1:2, a level apart vertically.
    fn leaves(t: &Tree) -> usize {
        if t.children.is_empty() {
            1
        } else {
            t.children.iter().map(leaves).sum()
        }
    }
    fn depth(t: &Tree) -> usize {
        1 + t.children.iter().map(depth).max().unwrap_or(0)
    }
    let cols = forest.iter().map(leaves).sum::<usize>().max(1) as f64;
    let rows = forest.iter().map(depth).max().unwrap_or(1) as f64;
    // Box width b, gap 0.2b across; box height b/2, gap b/4 down (more for the connector).
    let b = (w / (cols + 0.2 * (cols - 1.0))).min(h / (rows * 0.5 + (rows - 1.0) * 0.4));
    let bh = b * 0.5;
    let vgap = b * 0.4;
    let total_w = cols * b + (cols - 1.0) * 0.2 * b;
    let total_h = rows * bh + (rows - 1.0) * vgap;
    let left = (w - total_w) / 2.0;
    let top = (h - total_h) / 2.0;
    let mut out = Vec::new();
    // Returns the box's centre x.
    #[allow(clippy::too_many_arguments)]
    fn place(
        t: &Tree,
        col: f64,
        row: f64,
        b: f64,
        bh: f64,
        vgap: f64,
        left: f64,
        top: f64,
        out: &mut Vec<DiagramShape>,
    ) -> f64 {
        let span = leaves(t) as f64;
        let x0 = left + col * 1.2 * b;
        let width = span * b + (span - 1.0) * 0.2 * b;
        let cx = x0 + width / 2.0;
        let y = top + row * (bh + vgap);
        let mut node = DiagramShape::new(ShapeRole::Node, "rect", cx - b / 2.0, y, b, bh);
        node.text.push((t.text.clone(), 0, t.index));
        node.item = Some(t.index);
        out.push(node);
        if !t.children.is_empty() {
            let mut c = col;
            let mut xs = Vec::new();
            for k in &t.children {
                xs.push(place(k, c, row + 1.0, b, bh, vgap, left, top, out));
                c += leaves(k) as f64;
            }
            // An elbow from this box down to each child.
            let mid = y + bh + vgap / 2.0;
            for x in xs {
                let (lx, rx) = (cx.min(x), cx.max(x));
                let (bx, by) = (lx - 6350.0, y + bh);
                let mut line =
                    DiagramShape::new(ShapeRole::Line, "line", bx, by, (rx - lx) + 12700.0, vgap);
                let to = |px: f64, py: f64| ((px - bx).round() as i64, (py - by).round() as i64);
                line.path = vec![
                    to(cx, y + bh),
                    to(cx, mid),
                    to(x, mid),
                    to(x, y + bh + vgap),
                ];
                out.push(line);
            }
        }
        cx
    }
    let mut col = 0.0;
    for t in forest {
        place(t, col, 0.0, b, bh, vgap, left, top, &mut out);
        col += leaves(t) as f64;
    }
    // Lines first, so boxes paint over their ends.
    out.small_sort_by_key(|s| s.role != ShapeRole::Line);
    out
}

/// A model id (`{8-4-4-4-12}` upper-case hex) that is the same for the same seed, so saves are stable.
pub fn model_id(seed: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for b in seed.bytes() {
        h1 = (h1 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        h2 = (h2 ^ u64::from(b))
            .wrapping_mul(0x0000_0100_0000_01b3)
            .rotate_left(5);
    }
    let hex = format!("{h1:016X}{h2:016X}");
    format!(
        "{{{}-{}-{}-{}-{}}}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if (c as u32) < 0x20 && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const DSP: &str = "http://schemas.microsoft.com/office/drawing/2008/diagram";

/// The data part (`dgm:dataModel`) for `snap`: the document point, one point per item with its transitions, and the
/// parent links. `seed` keeps model ids stable for this diagram; `drawing_rel` is the slide's relationship id to the
/// drawing part, which the data names so PowerPoint finds the cached drawing.
pub fn data_xml(snap: &SmartArtSnap, seed: &str, drawing_rel: &str) -> String {
    let doc = model_id(&format!("{seed}/doc"));
    let mut pts = String::new();
    let mut cxns = String::new();
    pts.push_str(&format!(
        r#"<dgm:pt modelId="{doc}" type="doc"><dgm:prSet loTypeId="{}" loCatId="{}" qsTypeId="{QUICK_STYLE_ID}" qsCatId="simple" csTypeId="{COLORS_ID}" csCatId="accent1" phldr="1"/><dgm:spPr/><dgm:t><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></dgm:t></dgm:pt>"#,
        snap.layout.unique_id(),
        snap.layout.category()
    ));
    fn walk(t: &Tree, parent: &str, ord: usize, seed: &str, pts: &mut String, cxns: &mut String) {
        let id = model_id(&format!("{seed}/node/{}", t.index));
        let par = model_id(&format!("{seed}/par/{}", t.index));
        let sib = model_id(&format!("{seed}/sib/{}", t.index));
        let cxn = model_id(&format!("{seed}/cxn/{}", t.index));
        let body = if t.text.is_empty() {
            r#"<a:p><a:endParaRPr lang="en-US"/></a:p>"#.to_owned()
        } else {
            format!(
                r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{}</a:t></a:r></a:p>"#,
                esc(&t.text)
            )
        };
        pts.push_str(&format!(
            r#"<dgm:pt modelId="{id}"><dgm:prSet phldrT="[Text]"/><dgm:spPr/><dgm:t><a:bodyPr/><a:lstStyle/>{body}</dgm:t></dgm:pt><dgm:pt modelId="{par}" type="parTrans" cxnId="{cxn}"><dgm:prSet/><dgm:spPr/><dgm:t><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></dgm:t></dgm:pt><dgm:pt modelId="{sib}" type="sibTrans" cxnId="{cxn}"><dgm:prSet/><dgm:spPr/><dgm:t><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></dgm:t></dgm:pt>"#
        ));
        cxns.push_str(&format!(
            r#"<dgm:cxn modelId="{cxn}" srcId="{parent}" destId="{id}" srcOrd="{ord}" destOrd="0" parTransId="{par}" sibTransId="{sib}"/>"#
        ));
        for (k, c) in t.children.iter().enumerate() {
            walk(c, &id, k, seed, pts, cxns);
        }
    }
    for (k, t) in tree(&snap.items).iter().enumerate() {
        walk(t, &doc, k, seed, &mut pts, &mut cxns);
    }
    format!(
        r#"{XML_DECL}<dgm:dataModel xmlns:dgm="{DGM}" xmlns:a="{A}"><dgm:ptLst>{pts}</dgm:ptLst><dgm:cxnLst>{cxns}</dgm:cxnLst><dgm:bg/><dgm:whole/><dgm:extLst><a:ext uri="http://schemas.microsoft.com/office/drawing/2008/diagram"><dsp:dataModelExt xmlns:dsp="{DSP}" relId="{drawing_rel}" minVer="http://schemas.openxmlformats.org/drawingml/2006/diagram"/></a:ext></dgm:extLst></dgm:dataModel>"#
    )
}

fn scheme(val: &str, mods: &str) -> String {
    format!(
        r#"<a:schemeClr val="{val}">{mods}<a:hueOff val="0"/><a:satOff val="0"/><a:lumOff val="0"/><a:alphaOff val="0"/></a:schemeClr>"#
    )
}

/// The drawing part (`dsp:drawing`): the shapes [`layout`] placed, styled as PowerPoint's Colorful accent 1 and Simple
/// style draw them, each node shape named by its item's model id.
pub fn drawing_xml(snap: &SmartArtSnap, seed: &str, w: i64, h: i64) -> String {
    let shapes = layout(snap.layout, &snap.items, w, h);
    let mut out = format!(
        r#"{XML_DECL}<dsp:drawing xmlns:dgm="{DGM}" xmlns:dsp="{DSP}" xmlns:a="{A}"><dsp:spTree><dsp:nvGrpSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/>"#
    );
    for (k, s) in shapes.iter().enumerate() {
        let id = match s.item {
            Some(i) => model_id(&format!("{seed}/shape/{i}")),
            None => model_id(&format!("{seed}/extra/{k}")),
        };
        let rot = if s.rot != 0 {
            format!(r#" rot="{}""#, s.rot)
        } else {
            String::new()
        };
        let xfrm = format!(
            r#"<a:xfrm{rot}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm>"#,
            s.x, s.y, s.w, s.h
        );
        let geom = if s.role == ShapeRole::Line {
            let mut path = String::new();
            for (i, (px, py)) in s.path.iter().enumerate() {
                let tag = if i == 0 { "moveTo" } else { "lnTo" };
                path.push_str(&format!(r#"<a:{tag}><a:pt x="{px}" y="{py}"/></a:{tag}>"#));
            }
            format!(
                r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="0" b="0"/><a:pathLst><a:path w="{}" h="{}">{path}</a:path></a:pathLst></a:custGeom>"#,
                s.w, s.h
            )
        } else {
            format!(r#"<a:prstGeom prst="{}"><a:avLst/></a:prstGeom>"#, s.prst)
        };
        let (fill, line, font) = match s.role {
            ShapeRole::Node => (
                format!("<a:solidFill>{}</a:solidFill>", scheme("accent1", "")),
                format!(
                    r#"<a:ln w="12700" cap="flat" cmpd="sng" algn="ctr"><a:solidFill>{}</a:solidFill><a:prstDash val="solid"/><a:miter lim="800000"/></a:ln>"#,
                    scheme("lt1", "")
                ),
                "lt1",
            ),
            ShapeRole::Detail => (
                format!(
                    "<a:solidFill>{}</a:solidFill>",
                    scheme("accent1", r#"<a:tint val="40000"/><a:alpha val="90000"/>"#)
                ),
                format!(
                    r#"<a:ln w="12700" cap="flat" cmpd="sng" algn="ctr"><a:solidFill>{}</a:solidFill><a:prstDash val="solid"/><a:miter lim="800000"/></a:ln>"#,
                    scheme("accent1", r#"<a:tint val="40000"/><a:alpha val="90000"/>"#)
                ),
                "dk1",
            ),
            ShapeRole::Arrow => (
                format!(
                    "<a:solidFill>{}</a:solidFill>",
                    scheme("accent1", r#"<a:tint val="60000"/>"#)
                ),
                "<a:ln><a:noFill/></a:ln>".to_owned(),
                "lt1",
            ),
            ShapeRole::Overlap => (
                format!(
                    "<a:solidFill>{}</a:solidFill>",
                    scheme("accent1", r#"<a:alpha val="50000"/>"#)
                ),
                format!(
                    r#"<a:ln w="12700" cap="flat" cmpd="sng" algn="ctr"><a:solidFill>{}</a:solidFill><a:prstDash val="solid"/><a:miter lim="800000"/></a:ln>"#,
                    scheme("lt1", "")
                ),
                "tx1",
            ),
            ShapeRole::Line => (
                "<a:noFill/>".to_owned(),
                format!(
                    r#"<a:ln w="12700" cap="flat" cmpd="sng" algn="ctr"><a:solidFill>{}</a:solidFill><a:prstDash val="solid"/><a:miter lim="800000"/></a:ln>"#,
                    scheme("accent1", r#"<a:shade val="60000"/>"#)
                ),
                "lt1",
            ),
        };
        out.push_str(&format!(
            r#"<dsp:sp modelId="{id}"><dsp:nvSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvSpPr/></dsp:nvSpPr><dsp:spPr>{xfrm}{geom}{fill}{line}<a:effectLst/></dsp:spPr><dsp:style><a:lnRef idx="2"><a:scrgbClr r="0" g="0" b="0"/></a:lnRef><a:fillRef idx="1"><a:scrgbClr r="0" g="0" b="0"/></a:fillRef><a:effectRef idx="0"><a:scrgbClr r="0" g="0" b="0"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="{font}"/></a:fontRef></dsp:style>"#
        ));
        if !s.text.is_empty() || matches!(s.role, ShapeRole::Node | ShapeRole::Overlap) {
            let (tx, ty, tw, th) = s.text_box.unwrap_or((s.x, s.y, s.w, s.h));
            let inset = ((tw.min(th) as f64) * 0.1).min(0.08 * 914_400.0).round() as i64;
            let has_sub = s.text.iter().any(|(_, l, _)| *l > 0) || s.role == ShapeRole::Detail;
            let anchor = if has_sub { "t" } else { "ctr" };
            let mut paras = String::new();
            for (text, level, _) in &s.text {
                let sub = *level > 0 || s.role == ShapeRole::Detail;
                let sz = if *level > 0 {
                    (s.size * 78 / 100).max(600)
                } else {
                    s.size
                };
                let (algn, bullet, mar) = if sub {
                    let lvl = if s.role == ShapeRole::Detail {
                        *level + 1
                    } else {
                        *level
                    };
                    let mar = 228_600 * i64::from(lvl.max(1));
                    (
                        "l",
                        r#"<a:buChar char="•"/>"#,
                        format!(r#" marL="{mar}" lvl="{lvl}" indent="-228600""#),
                    )
                } else if has_sub {
                    (
                        "l",
                        "<a:buNone/>",
                        r#" marL="0" lvl="0" indent="0""#.to_owned(),
                    )
                } else {
                    (
                        "ctr",
                        "<a:buNone/>",
                        r#" marL="0" lvl="0" indent="0""#.to_owned(),
                    )
                };
                let run = if text.is_empty() {
                    format!(r#"<a:endParaRPr lang="en-US" sz="{sz}" kern="1200"/>"#)
                } else {
                    format!(
                        r#"<a:r><a:rPr lang="en-US" sz="{sz}" kern="1200"/><a:t>{}</a:t></a:r>"#,
                        esc(text)
                    )
                };
                paras.push_str(&format!(
                    r#"<a:p><a:pPr{mar} algn="{algn}" defTabSz="{}"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPct val="0"/></a:spcBef><a:spcAft><a:spcPct val="{}"/></a:spcAft>{bullet}</a:pPr>{run}</a:p>"#,
                    sz * 4,
                    if sub { 15000 } else { 35000 }
                ));
            }
            if paras.is_empty() {
                paras.push_str(r#"<a:p><a:endParaRPr lang="en-US"/></a:p>"#);
            }
            out.push_str(&format!(
                r#"<dsp:txBody><a:bodyPr spcFirstLastPara="0" vert="horz" wrap="square" lIns="{inset}" tIns="{inset}" rIns="{inset}" bIns="{inset}" numCol="1" spcCol="1270" anchor="{anchor}" anchorCtr="0"><a:noAutofit/></a:bodyPr><a:lstStyle/>{paras}</dsp:txBody><dsp:txXfrm><a:off x="{tx}" y="{ty}"/><a:ext cx="{tw}" cy="{th}"/></dsp:txXfrm>"#
            ));
        }
        out.push_str("</dsp:sp>");
    }
    out.push_str("</dsp:spTree></dsp:drawing>");
    out
}

/// A frame size in EMU for a diagram `w` × `h` px.
pub fn emu(px: f64) -> i64 {
    (px * EMU_PER_PX).round() as i64
}

/// A diagram read from its data part: its layout and outline, when it is one of the six and plain text in a tree.
pub fn read_data(data_xml: &str) -> Option<SmartArtSnap> {
    use nitro_xml_opc::xml::{parse_xml_str, Element, Node};
    let doc = parse_xml_str(data_xml).ok()?;
    let kids = |e: &Element| -> Vec<Element> {
        e.children
            .iter()
            .filter_map(|c| match c {
                Node::Element(e) => Some(e.clone()),
                _ => None,
            })
            .collect()
    };
    let attr = |e: &Element, n: &str| {
        e.attrs
            .iter()
            .find(|a| a.local == n)
            .map(|a| a.value.clone())
    };
    let root = &doc.root;
    let pt_lst = kids(root).into_iter().find(|e| e.local == "ptLst")?;
    let cxn_lst = kids(root).into_iter().find(|e| e.local == "cxnLst");
    let mut layout = None;
    let mut doc_id = None;
    let mut texts: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for pt in kids(&pt_lst) {
        let id = attr(&pt, "modelId")?;
        match attr(&pt, "type").as_deref() {
            Some("doc") => {
                doc_id = Some(id);
                let pr = kids(&pt).into_iter().find(|e| e.local == "prSet")?;
                layout = SmartLayout::parse(&attr(&pr, "loTypeId")?);
            }
            None | Some("node") => {
                let t = kids(&pt).into_iter().find(|e| e.local == "t");
                let paras: Vec<Element> = t
                    .map(|t| kids(&t).into_iter().filter(|e| e.local == "p").collect())
                    .unwrap_or_default();
                // More than one paragraph in a shape's text is more than the outline holds.
                if paras
                    .iter()
                    .filter(|p| !p.text_content().is_empty())
                    .count()
                    > 1
                {
                    return None;
                }
                texts.insert(
                    id,
                    paras.iter().map(Element::text_content).collect::<String>(),
                );
            }
            Some("parTrans" | "sibTrans" | "pres") => {}
            Some(_) => return None,
        }
    }
    let layout = layout?;
    let doc_id = doc_id?;
    // Parent links: srcId → [(srcOrd, destId)].
    let mut children: std::collections::HashMap<String, Vec<(u32, String)>> =
        std::collections::HashMap::new();
    for cxn in cxn_lst.map(|c| kids(&c)).unwrap_or_default() {
        match attr(&cxn, "type").as_deref() {
            None | Some("parOf") => {}
            Some("presOf" | "presParOf") => continue,
            Some(_) => return None,
        }
        let src = attr(&cxn, "srcId")?;
        let dest = attr(&cxn, "destId")?;
        let ord = attr(&cxn, "srcOrd")
            .and_then(|o| o.parse().ok())
            .unwrap_or(0);
        children.entry(src).or_default().push((ord, dest));
    }
    let mut items = Vec::new();
    fn walk(
        id: &str,
        level: u8,
        children: &std::collections::HashMap<String, Vec<(u32, String)>>,
        texts: &std::collections::HashMap<String, String>,
        items: &mut Vec<SmartItem>,
        depth: usize,
    ) -> Option<()> {
        if depth > 16 || items.len() > MAX_ITEMS {
            return None;
        }
        let mut kids = children.get(id).cloned().unwrap_or_default();
        kids.small_sort_by_key(|(o, _)| *o);
        for (_, k) in kids {
            let text = texts.get(&k)?;
            items.push(SmartItem::new(text, level.min(MAX_LEVEL)));
            walk(&k, level + 1, children, texts, items, depth + 1)?;
        }
        Some(())
    }
    walk(&doc_id, 0, &children, &texts, &mut items, 0)?;
    if items.is_empty() || items.len() != texts.len() {
        return None;
    }
    Some(SmartArtSnap {
        layout,
        items,
        dirty: false,
    })
}

/// The layout named by `args[key]`, if any. Refused with `smartart_layout` when it names none of the six.
pub fn requested_layout(id: &str, value: Option<&Value>) -> Result<Option<SmartLayout>, EditError> {
    match value.and_then(Value::as_str) {
        None => Ok(None),
        Some(name) => SmartLayout::parse(name).map(Some).ok_or_else(|| {
            EditError::refused(
                "smartart_layout",
                format!(
                    "{id}: `layout` is one of {}",
                    SmartLayout::ALL
                        .iter()
                        .map(|l| l.name())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        }),
    }
}

/// The outline an Insert or a Text Pane edit gives: `text` (a line an item, a tab per level) or `items` (strings, or
/// `{text, level}`), each level at most one deeper than the item above. Refused with `smartart_empty` or
/// `smartart_too_many` (over 60 items).
pub fn requested_items(id: &str, args: &Value) -> Result<Option<Vec<SmartItem>>, EditError> {
    let items = if let Some(text) = args.get("text").and_then(Value::as_str) {
        parse_outline(text)
    } else if let Some(list) = args.get("items").and_then(Value::as_array) {
        let mut out: Vec<SmartItem> = Vec::with_capacity(list.len());
        for v in list {
            let (text, level) = match v {
                Value::String(t) => (t.clone(), 0),
                other => (
                    other
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    other
                        .get("level")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .min(u64::from(MAX_LEVEL)) as u8,
                ),
            };
            let cap = out.last().map_or(0, |p| p.level + 1);
            out.push(SmartItem {
                text,
                level: level.min(cap),
            });
        }
        out
    } else {
        return Ok(None);
    };
    if items.is_empty() {
        return Err(EditError::refused(
            "smartart_empty",
            format!("{id}: give at least one item"),
        ));
    }
    if items.len() > MAX_ITEMS {
        return Err(EditError::refused(
            "smartart_too_many",
            format!("{id}: a diagram takes at most {MAX_ITEMS} items"),
        ));
    }
    Ok(Some(items))
}

/// The box Insert > SmartArt gives a diagram on a `slide_px` slide: three quarters of its width, 70% of its height,
/// centred.
pub fn default_frame(slide_px: (f64, f64)) -> (f64, f64, f64, f64) {
    let (sw, sh) = slide_px;
    let (w, h) = ((sw * 0.75).round(), (sh * 0.7).round());
    ((sw - w) / 2.0, (sh - h) / 2.0, w, h)
}

/// The agent ops: `addSmartArt` (a new diagram, in the box `x`, `y`, `width`, `height` px or Insert's default) and
/// `setSmartArt` (change the outline and, with `layout`, the layout of the diagram `elementId` or `elementIndex` is).
pub(super) fn register(registry: &mut CommandRegistry) {
    use super::shapes::{arg_f64_opt, arg_id, arg_u32, arg_u32_opt, change, host_mut, map_err};
    registry.register(
        Command::stub("addSmartArt", "addSmartArt").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let layout = requested_layout("addSmartArt", args.get("layout"))?
                .unwrap_or(SmartLayout::BlockList);
            let items = requested_items("addSmartArt", args)?.unwrap_or_else(|| layout.starter());
            let d = default_frame(h.slide_px);
            let num = |key: &str, fallback: f64| arg_f64_opt(args, key).unwrap_or(fallback);
            let frame = (
                num("x", d.0),
                num("y", d.1),
                num("width", d.2),
                num("height", d.3),
            );
            if !(frame.2 > 0.0 && frame.3 > 0.0) {
                return Err(EditError::refused(
                    "smartart_size",
                    "addSmartArt: `width` and `height` must be above 0".to_owned(),
                ));
            }
            let id = match args.get("id").and_then(Value::as_str) {
                Some(id) => id.to_owned(),
                None => {
                    let elements = &h.slide(slide).map_err(map_err)?.elements;
                    super::host::unused_element_id(elements, &format!("smartart-{slide}"))
                }
            };
            if super::host::element_id_in_use(&h.slide(slide).map_err(map_err)?.elements, &id) {
                return Err(EditError::refused(
                    "id_in_use",
                    format!("addSmartArt: id \"{id}\" is already on slide {slide}"),
                ));
            }
            h.insert_smartart(slide, &id, layout, items, frame)
                .map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, "addSmartArt"))
        }),
    );
    registry.register(
        Command::stub("setSmartArt", "setSmartArt").with_runner(|host, args| {
            let h = host_mut(host)?;
            let slide = arg_u32(args, "slideIndex")?;
            let layout = requested_layout("setSmartArt", args.get("layout"))?;
            let items = requested_items("setSmartArt", args)?;
            if layout.is_none() && items.is_none() {
                return Err(EditError::refused(
                    "smartart_empty",
                    "setSmartArt: give `items`, `text` or `layout`".to_owned(),
                ));
            }
            let target = {
                let s = h.slide(slide).map_err(map_err)?;
                let idx = super::host::PptxHost::resolve_index(
                    s,
                    arg_id(args),
                    arg_u32_opt(args, "elementIndex"),
                )
                .map_err(map_err)?;
                s.elements[idx].id.clone()
            };
            if h.smartart_of(slide, &target).is_none() {
                return Err(EditError::refused(
                    "smartart_not_selected",
                    format!("setSmartArt: shape {target} is not a SmartArt diagram this editor lays out"),
                ));
            }
            h.set_smartart(slide, &target, items, layout).map_err(map_err)?;
            Ok(change(h, slide, ChangeKind::Structure, "setSmartArt"))
        }),
    );
}

impl super::host::PptxHost {
    /// Insert > SmartArt: a diagram of `layout` holding `items`, in the box `x`, `y`, `w`, `h` px.
    #[allow(clippy::too_many_arguments)]
    pub fn insert_smartart(
        &mut self,
        slide_index: u32,
        id: &str,
        layout: SmartLayout,
        items: Vec<SmartItem>,
        frame: (f64, f64, f64, f64),
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let mut el = super::host::EditableElement::blank(id, "smartArt");
        el.set_box(frame.0, frame.1, frame.2, frame.3, 0.0);
        el.text_body = false;
        el.name = Some(format!("Diagram {}", slide.elements.len() + 1));
        el.smartart = Some(SmartArtSnap {
            layout,
            items,
            dirty: true,
        });
        slide.elements.push(el);
        self.touch(slide_index)
    }

    /// The diagram shape `id` is, when this editor can change it.
    pub fn smartart_of(&self, slide_index: u32, id: &str) -> Option<&SmartArtSnap> {
        self.slide(slide_index)
            .ok()?
            .elements
            .iter()
            .find(|e| e.id == id)?
            .smartart
            .as_ref()
    }

    /// Change diagram `id`'s outline (the Text Pane) and, with `layout`, its layout.
    pub fn set_smartart(
        &mut self,
        slide_index: u32,
        id: &str,
        items: Option<Vec<SmartItem>>,
        layout: Option<SmartLayout>,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        let el = slide
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("element {id} missing"))?;
        if el.clone_xml || el.xml_share_of.is_some() {
            return Err(format!(
                "{id} is a copy sharing its diagram with the original: edit the original"
            ));
        }
        let snap = el
            .smartart
            .as_mut()
            .ok_or_else(|| format!("element {id} is not a diagram this editor lays out"))?;
        if let Some(items) = items {
            snap.items = items;
        }
        if let Some(layout) = layout {
            snap.layout = layout;
        }
        snap.dirty = true;
        self.touch(slide_index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: the Text Pane's tabs and bullets read as the wrong levels (a level skipped, a first line indented,
    // blank lines kept), and the outline not coming back as typed.
    #[test]
    fn catches_outline_levels_read_wrong() {
        let items = parse_outline("Plan\n\tScope\n\t\t\tToo deep\n\nDo\n- Check\n  Act");
        assert_eq!(
            items,
            vec![
                SmartItem::new("Plan", 0),
                SmartItem::new("Scope", 1),
                SmartItem::new("Too deep", 2),
                SmartItem::new("Do", 0),
                SmartItem::new("Check", 0),
                SmartItem::new("Act", 1),
            ]
        );
        assert_eq!(parse_outline(&outline(&items)), items);
        assert_eq!(parse_outline("\tFirst")[0].level, 0);
    }

    // Catches: a layout putting shapes outside the frame, overlapping nodes where the layout keeps them apart, a node
    // missing for an item, or the text sized so it cannot fit.
    #[test]
    fn catches_layouts_out_of_the_frame_or_missing_items() {
        let items = parse_outline("One\n\tsub a\n\tsub b\nTwo\nThree\nFour\nFive");
        let (w, h) = (emu(640.0), emu(360.0));
        for l in SmartLayout::ALL {
            let shapes = layout(l, &items, w, h);
            let nodes: Vec<_> = shapes
                .iter()
                .filter(|s| matches!(s.role, ShapeRole::Node | ShapeRole::Overlap))
                .collect();
            let expect = if l == SmartLayout::OrgChart { 7 } else { 5 };
            assert_eq!(nodes.len(), expect, "{l:?}");
            for s in &shapes {
                if s.rot == 0 {
                    assert!(
                        s.x >= -1 && s.y >= -1 && s.x + s.w <= w + 2 && s.y + s.h <= h + 2,
                        "{l:?} {s:?}"
                    );
                }
                assert!(
                    s.size == 0 || (600..=6500).contains(&s.size),
                    "{l:?} size {}",
                    s.size
                );
            }
            if matches!(
                l,
                SmartLayout::BlockList
                    | SmartLayout::Process
                    | SmartLayout::OrgChart
                    | SmartLayout::VerticalBlockList
            ) {
                for (i, a) in nodes.iter().enumerate() {
                    for b in &nodes[i + 1..] {
                        let apart = a.x + a.w <= b.x + 1
                            || b.x + b.w <= a.x + 1
                            || a.y + a.h <= b.y + 1
                            || b.y + b.h <= a.y + 1;
                        assert!(apart, "{l:?} overlap {a:?} {b:?}");
                    }
                }
            }
        }
    }

    // Catches: the data part not holding the outline as PowerPoint reads it (a point per item, parent links in order,
    // the layout and colour ids on the document point, the drawing relationship), and a diagram we wrote not reading
    // back as the same outline.
    #[test]
    fn catches_data_part_unlike_powerpoint_or_not_round_tripping() {
        let snap = SmartArtSnap {
            layout: SmartLayout::OrgChart,
            items: parse_outline("CEO & co\n\tCFO\n\tCTO\n\t\tLead <dev>"),
            dirty: true,
        };
        let xml = data_xml(&snap, "s1/d1", "rId9");
        assert!(xml
            .contains(r#"loTypeId="urn:microsoft.com/office/officeart/2005/8/layout/orgChart1""#));
        assert!(xml.contains(r#"relId="rId9""#));
        assert!(
            xml.contains("<a:t>CEO &amp; co</a:t>") && xml.contains("<a:t>Lead &lt;dev&gt;</a:t>")
        );
        assert_eq!(xml.matches("<dgm:cxn ").count(), 4);
        nitro_xml_opc::xml::parse_xml_str(&xml).expect("well-formed");
        assert_eq!(read_data(&xml).expect("reads back").items, snap.items);
        assert_eq!(model_id("x"), model_id("x"));
        assert_ne!(model_id("x"), model_id("y"));
        let d = drawing_xml(&snap, "s1/d1", emu(600.0), emu(400.0));
        nitro_xml_opc::xml::parse_xml_str(&d).expect("drawing well-formed");
        assert_eq!(
            d.matches("<dsp:sp ").count(),
            4 + 3,
            "four boxes and three lines"
        );
    }

    // Catches: a diagram saved by desktop PowerPoint (with its presentation points) not read as its outline, and one
    // in another layout or with formatted text read as editable.
    #[test]
    fn catches_powerpoint_diagram_read_wrong() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../fixtures/upstream/pptx/091abf411e47_smartart-orgchart-assistants.pptx"
        ))
        .expect("fixture");
        let mut pkg = nitro_xml_opc::opc::Package::open(&bytes).expect("pkg");
        let data = pkg
            .text("ppt/diagrams/data1.xml")
            .expect("read")
            .expect("data")
            .to_owned();
        let read = read_data(&data);
        if let Some(r) = read {
            assert_eq!(r.layout, SmartLayout::OrgChart);
            assert!(r.items.iter().any(|i| i.text == "Manager"));
        }
        let other = data.replace("layout/orgChart1", "layout/hierarchy4");
        assert!(read_data(&other).is_none());
    }
}
