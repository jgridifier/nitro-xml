// SPDX-License-Identifier: MIT
//! Shape Effects > Shadow (#1285): PowerPoint's shadow presets, as it writes them in `a:effectLst`.

/// One shadow preset: outer (`a:outerShdw`) or inner (`a:innerShdw`), blur and distance (EMU), direction (60000ths
/// of a degree), alignment, size (1000ths of a percent, outer only) and the black's opacity (1000ths of a percent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowPreset {
    pub name: &'static str,
    pub label: &'static str,
    pub outer: bool,
    pub blur: i64,
    pub dist: i64,
    pub dir: i64,
    pub algn: &'static str,
    pub size: i64,
    pub alpha: i64,
}

const fn outer(
    name: &'static str,
    label: &'static str,
    dir: i64,
    algn: &'static str,
) -> ShadowPreset {
    ShadowPreset {
        name,
        label,
        outer: true,
        blur: 50800,
        dist: 38100,
        dir,
        algn,
        size: 100000,
        alpha: 40000,
    }
}

const fn inner(name: &'static str, label: &'static str, dist: i64, dir: i64) -> ShadowPreset {
    ShadowPreset {
        name,
        label,
        outer: false,
        blur: 63500,
        dist,
        dir,
        algn: "ctr",
        size: 100000,
        alpha: 50000,
    }
}

/// The Outer and Inner rows of PowerPoint's Shadow gallery, in gallery order.
pub const SHADOW_PRESETS: &[ShadowPreset] = &[
    outer("outer-bottom-right", "Offset: Bottom Right", 2700000, "tl"),
    outer("outer-bottom", "Offset: Bottom", 5400000, "t"),
    outer("outer-bottom-left", "Offset: Bottom Left", 8100000, "tr"),
    outer("outer-right", "Offset: Right", 0, "l"),
    ShadowPreset {
        name: "outer-center",
        label: "Offset: Center",
        outer: true,
        blur: 63500,
        dist: 0,
        dir: 0,
        algn: "ctr",
        size: 102000,
        alpha: 40000,
    },
    outer("outer-left", "Offset: Left", 10800000, "r"),
    outer("outer-top-right", "Offset: Top Right", 18900000, "bl"),
    outer("outer-top", "Offset: Top", 16200000, "b"),
    outer("outer-top-left", "Offset: Top Left", 13500000, "br"),
    inner("inner-top-left", "Inside: Top Left", 50800, 13500000),
    inner("inner-top", "Inside: Top", 50800, 16200000),
    inner("inner-top-right", "Inside: Top Right", 50800, 18900000),
    inner("inner-left", "Inside: Left", 50800, 10800000),
    ShadowPreset {
        name: "inner-center",
        label: "Inside: Center",
        outer: false,
        blur: 114300,
        dist: 0,
        dir: 0,
        algn: "ctr",
        size: 100000,
        alpha: 50000,
    },
    inner("inner-right", "Inside: Right", 50800, 0),
    inner("inner-bottom-left", "Inside: Bottom Left", 50800, 8100000),
    inner("inner-bottom", "Inside: Bottom", 50800, 5400000),
    inner("inner-bottom-right", "Inside: Bottom Right", 50800, 2700000),
];

/// The preset called `name`.
pub fn shadow_preset(name: &str) -> Option<&'static ShadowPreset> {
    SHADOW_PRESETS.iter().find(|p| p.name == name)
}
