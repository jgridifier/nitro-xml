// SPDX-License-Identifier: MIT
//! Slicers on the sheet (#1466): a caption with its two buttons, and the list of filter buttons.
//!
//! The list scrolls by itself, and a column can have thousands of values, so only the buttons in view (and a page either
//! side) are elements. Colours are the workbook theme's, handed to the stylesheet as `--sl-*` properties.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use nitro_xml_render::command_buffer::CommandBuffer;

use crate::edit::slicers::{buttons, Buttons};
use crate::intern::StringIntern;
use crate::model::{ActiveWorksheet, DrawingObject, WorkbookSlice};
use crate::slicer::Slicer;
use crate::view::anchors::PixelBox;
use crate::view::sheets_ref::AllSheetsRef;
use crate::view::tint::apply_tint;

use super::drawings::{place, set_attr, set_style};

/// Element ids of slicers: `BASE + place * PLACE + drawing * EACH + n`.
const BASE: u32 = 40_000_000;
const PLACE: u32 = 10_000_000;
const EACH: u32 = 2_000;
/// Ids before the buttons of the list.
const FIRST_BUTTON: u32 = 20;
/// The longest list whose buttons are all painted.
const WHOLE: usize = 200;

/// Sizes at 100% zoom, in pixels.
const HEAD: f64 = 28.0;
const PAD: f64 = 6.0;
const GAP: f64 = 2.0;

const MULTI_ICON: &str = r#"<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.5 3.5l1.2 1.2 2-2.2M1.5 8l1.2 1.2 2-2.2M1.5 12.5l1.2 1.2 2-2.2M7 4h7.5M7 8.5h7.5M7 13h7.5" fill="none" stroke="currentColor"/></svg>"#;
const CLEAR_ICON: &str = r#"<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.5 2.5h11L8.5 7.5v5l-3-1.6V7.5zM10 10l4.5 4.5M14.5 10L10 14.5" fill="none" stroke="currentColor"/></svg>"#;

/// What the page adds to the slicers of the sheet: their buttons, how far each list is scrolled (px) and which are in
/// multi-select mode. A slicer with no buttons here has lost what it filters, and is not drawn.
#[derive(Debug, Clone, Default)]
pub struct SlicerPaint {
    pub buttons: HashMap<String, Arc<Buttons>>,
    pub scroll: HashMap<String, i32>,
    pub multi: HashSet<String>,
}

impl SlicerPaint {
    /// The slicers of `sheet`, worked out from the cells as they are.
    pub fn of(workbook: &WorkbookSlice, sheet: &ActiveWorksheet, all: AllSheetsRef<'_>) -> Self {
        let mut out = Self::default();
        for d in &sheet.drawings {
            if let DrawingObject::Slicer(s) = d {
                if let Some(b) = buttons(workbook, all, s) {
                    out.buttons.insert(s.name.clone(), Arc::new(b));
                }
            }
        }
        out
    }
}

/// How a selected slicer is named among the selected drawings.
pub fn slicer_key(name: &str) -> String {
    format!("slicer:{name}")
}

struct Look {
    dark: bool,
    accent: String,
}

fn look(workbook: &WorkbookSlice, style: Option<&str>) -> Look {
    let style = style.unwrap_or("SlicerStyleLight1");
    let n = style
        .chars()
        .last()
        .and_then(|c| c.to_digit(10))
        .filter(|n| (1..=6).contains(n))
        .unwrap_or(1) as usize;
    let accent = workbook
        .theme
        .colors
        .get(3 + n)
        .map_or("4472C4", |c| c.trim_start_matches('#'));
    Look {
        dark: style.starts_with("SlicerStyleDark"),
        accent: apply_tint(accent, None),
    }
}

/// Where the buttons of a slicer `w` by `h` px stand in its list.
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
    pub button: (i32, i32),
    pub gap: i32,
    pub list_height: i32,
}

pub fn grid(slicer: &Slicer, count: usize, (w, h): (i32, i32), zoom: f64) -> Grid {
    let px = |v: f64| (v * zoom / 100.0).round() as i32;
    let columns = (slicer.columns as usize).clamp(1, 100);
    let gap = px(GAP).max(1);
    let head = if slicer.show_caption { px(HEAD) } else { 0 };
    let inner = (w - 2 * px(PAD)).max(1);
    let list_height = (h - head - 2 * px(PAD)).max(1);
    let rows = count.div_ceil(columns);
    let height =
        px(slicer.row_height as f64 / nitro_xml_opc::drawingml::EMU_PER_PIXEL as f64).max(8);
    // Room for the scroll bar when the buttons do not fit.
    let scrolls = rows as i32 * (height + gap) - gap > list_height;
    let room = inner - if scrolls { 14 } else { 0 };
    let width = ((room - gap * (columns as i32 - 1)) / columns as i32).max(4);
    Grid {
        columns,
        rows,
        button: (width, height),
        gap,
        list_height,
    }
}

/// Paint the inside of `slicer` into the element `obj`, which already has its place. `place_no` tells the panes apart.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint<I: StringIntern>(
    buf: &mut CommandBuffer,
    intern: &mut I,
    workbook: &WorkbookSlice,
    slicer: &Slicer,
    buttons: &Buttons,
    paint: &SlicerPaint,
    (obj, index, place_no): (u32, usize, u32),
    box_: &PixelBox,
    zoom: f64,
    selected: bool,
) {
    let px = |v: f64| (v * zoom / 100.0).round() as i32;
    let div = intern.intern("div");
    let button_tag = intern.intern("button");
    let base = BASE + place_no * PLACE + (index as u32 % (PLACE / EACH)) * EACH;
    let look = look(workbook, slicer.style.as_deref());
    let vars = [
        ("--sl-accent", look.accent.clone()),
        ("--sl-tint", apply_tint(&look.accent, Some(0.6))),
        ("--sl-soft", apply_tint(&look.accent, Some(0.8))),
        ("--sl-line", apply_tint(&look.accent, Some(0.4))),
    ];
    for (k, v) in vars {
        set_style(buf, intern, obj, k, &v);
    }
    set_style(
        buf,
        intern,
        obj,
        "font",
        &format!(
            "{}px \"{}\", Calibri, Carlito, sans-serif",
            (14.67 * zoom / 100.0 * 100.0).round() / 100.0,
            workbook.theme.minor_font.replace(['"', '\\', ';'], "")
        ),
    );
    set_attr(buf, intern, obj, "data-slicer", &slicer.name);
    set_attr(buf, intern, obj, "role", "group");
    set_attr(buf, intern, obj, "aria-label", &slicer.caption);
    let pad = px(PAD);
    let mut top = pad;
    let multi = paint.multi.contains(&slicer.name);
    if slicer.show_caption {
        let (head, caption) = (base + 1, base + 2);
        buf.create_element(head, div, obj);
        set_attr(buf, intern, head, "class", "xg-sl-head");
        set_attr(buf, intern, head, "part", "slicer-header");
        set_style(buf, intern, head, "height", &format!("{}px", px(HEAD)));
        buf.create_element(caption, div, head);
        set_attr(buf, intern, caption, "class", "xg-sl-caption");
        buf.set_text(caption, intern.intern(&slicer.caption));
        let tools = [
            ("multi", "Multi-Select (Alt+S)", MULTI_ICON, multi, false),
            (
                "clear",
                "Clear Filter (Alt+C)",
                CLEAR_ICON,
                false,
                !buttons.filtered,
            ),
        ];
        for (n, (what, title, icon, on, off)) in tools.into_iter().enumerate() {
            let id = base + 3 + n as u32;
            buf.create_element(id, button_tag, head);
            set_attr(buf, intern, id, "type", "button");
            set_attr(buf, intern, id, "class", "xg-sl-tool");
            set_attr(buf, intern, id, "data-act", what);
            set_attr(buf, intern, id, "title", title);
            set_attr(buf, intern, id, "aria-label", title);
            set_attr(
                buf,
                intern,
                id,
                "aria-disabled",
                if off { "true" } else { "false" },
            );
            if what == "multi" {
                let on = if on { "true" } else { "false" };
                set_attr(buf, intern, id, "aria-pressed", on);
            }
            buf.set_inner_markup(id, intern.intern(icon));
        }
        top += px(HEAD);
    }
    let g = grid(slicer, buttons.values.len(), (box_.w, box_.h), zoom);
    let (list, spacer) = (base + 10, base + 11);
    buf.create_element(list, div, obj);
    set_attr(buf, intern, list, "class", "xg-sl-list");
    set_attr(buf, intern, list, "role", "listbox");
    set_attr(buf, intern, list, "aria-multiselectable", "true");
    set_attr(buf, intern, list, "aria-label", &slicer.caption);
    set_attr(buf, intern, list, "tabindex", "0");
    place(
        buf,
        intern,
        list,
        pad,
        top,
        (box_.w - 2 * pad).max(1),
        g.list_height,
    );
    let step = g.button.1 + g.gap;
    let total = (g.rows as i32 * step - g.gap).max(0);
    buf.create_element(spacer, div, list);
    set_attr(buf, intern, spacer, "role", "presentation");
    set_style(buf, intern, spacer, "height", &format!("{total}px"));
    let scroll = paint
        .scroll
        .get(&slicer.name)
        .copied()
        .unwrap_or(0)
        .clamp(0, (total - g.list_height).max(0));
    let page = g.list_height / step + 1;
    let most = (EACH - FIRST_BUTTON) as usize;
    // An ordinary list is there whole, so that scrolling it takes no frame; of a longer one, what is near.
    let (first, count) = if buttons.values.len() <= WHOLE {
        (0, WHOLE)
    } else {
        let first = ((scroll / step) - page).max(0) as usize * g.columns;
        (first, ((3 * page + 1) as usize * g.columns).min(most))
    };
    let shown = buttons.values.iter().enumerate().skip(first).take(count);
    for (n, (i, v)) in shown.enumerate() {
        let id = base + FIRST_BUTTON + n as u32;
        buf.create_element(id, div, spacer);
        let class = match (v.selected, v.data) {
            (true, true) => "xg-sl-item xg-on",
            (true, false) => "xg-sl-item xg-on xg-none",
            (false, true) => "xg-sl-item",
            (false, false) => "xg-sl-item xg-none",
        };
        set_attr(buf, intern, id, "class", class);
        set_attr(buf, intern, id, "part", "slicer-button");
        set_attr(buf, intern, id, "role", "option");
        let on = if v.selected { "true" } else { "false" };
        set_attr(buf, intern, id, "aria-selected", on);
        set_attr(buf, intern, id, "aria-posinset", &(i + 1).to_string());
        let all = buttons.values.len().to_string();
        set_attr(buf, intern, id, "aria-setsize", &all);
        set_attr(buf, intern, id, "data-i", &i.to_string());
        let text = if v.text.is_empty() {
            "(blank)"
        } else {
            &v.text
        };
        set_attr(buf, intern, id, "title", text);
        let (col, row) = ((i % g.columns) as i32, (i / g.columns) as i32);
        place(
            buf,
            intern,
            id,
            col * (g.button.0 + g.gap),
            row * step,
            g.button.0,
            g.button.1,
        );
        let line = format!("{}px", g.button.1);
        set_style(buf, intern, id, "line-height", &line);
        buf.set_text(id, intern.intern(text));
    }
    let mut class = String::from("xg-obj xg-slicer");
    if look.dark {
        class.push_str(" xg-sl-dark");
    }
    if selected {
        class.push_str(" xg-obj-sel");
    }
    set_attr(buf, intern, obj, "part", "slicer");
    set_attr(buf, intern, obj, "class", &class);
}
