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

/// A shadow as it is written: a preset's numbers, or the ones typed in the Format Shape pane. The model keeps it as one
/// string: the preset's name, or [`ShadowSpec::encode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowSpec {
    pub outer: bool,
    /// EMU.
    pub blur: i64,
    pub dist: i64,
    /// 60000ths of a degree, clockwise from the right.
    pub dir: i64,
    pub algn: &'static str,
    /// 1000ths of a percent of the shape (outer only).
    pub size: i64,
    /// Opacity, 1000ths of a percent.
    pub alpha: i64,
    /// The `edit::color` encoding; `None` is the presets' black.
    pub color: Option<String>,
}

const CUSTOM_SHADOW: &str = "custom:";

impl From<&ShadowPreset> for ShadowSpec {
    fn from(p: &ShadowPreset) -> Self {
        Self {
            outer: p.outer,
            blur: p.blur,
            dist: p.dist,
            dir: p.dir,
            algn: p.algn,
            size: p.size,
            alpha: p.alpha,
            color: None,
        }
    }
}

impl ShadowSpec {
    /// The corner the shadow grows from, by its direction, as the presets have it.
    pub fn align_of(outer: bool, dist: i64, dir: i64) -> &'static str {
        if !outer || dist == 0 {
            return "ctr";
        }
        const ALIGN: [&str; 8] = ["l", "tl", "t", "tr", "r", "br", "b", "bl"];
        let eighth = (dir.rem_euclid(21_600_000) + 1_350_000) / 2_700_000;
        ALIGN[(eighth % 8) as usize]
    }

    /// The model's string for these numbers.
    pub fn encode(&self) -> String {
        format!(
            "{CUSTOM_SHADOW}{};{};{};{};{};{};{}",
            if self.outer { "outer" } else { "inner" },
            self.blur,
            self.dist,
            self.dir,
            self.size,
            self.alpha,
            self.color.as_deref().unwrap_or_default(),
        )
    }

    fn decode(text: &str) -> Option<Self> {
        // The colour is last: a theme colour's own string holds `;`.
        let mut parts = text.splitn(7, ';');
        let outer = match parts.next()? {
            "outer" => true,
            "inner" => false,
            _ => return None,
        };
        let mut number = || parts.next()?.parse::<i64>().ok();
        let (blur, dist, dir, size, alpha) =
            (number()?, number()?, number()?, number()?, number()?);
        let ok = blur >= 0
            && dist >= 0
            && (0..21_600_000).contains(&dir)
            && size >= 0
            && (0..=100_000).contains(&alpha);
        let color = parts.next()?;
        ok.then(|| Self {
            outer,
            blur,
            dist,
            dir,
            algn: Self::align_of(outer, dist, dir),
            size,
            alpha,
            color: (!color.is_empty()).then(|| color.to_owned()),
        })
    }
}

/// The shadow a model string names: a preset or typed numbers. `None` for `none` and anything unknown.
pub fn shadow_spec(name: &str) -> Option<ShadowSpec> {
    match name.strip_prefix(CUSTOM_SHADOW) {
        Some(rest) => ShadowSpec::decode(rest),
        None => shadow_preset(name).map(ShadowSpec::from),
    }
}

/// One Shape Fill > Gradient preset: a light or dark variation of the shape's fill colour, linear at `angle`
/// (60000ths of a degree) or, with `angle` `None`, from the centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GradientPreset {
    pub name: &'static str,
    pub dark: bool,
    pub angle: Option<i64>,
}

/// The directions of PowerPoint's Gradient gallery, in gallery order, with their `a:lin/@ang`.
pub const GRADIENT_DIRECTIONS: &[(&str, Option<i64>)] = &[
    ("diagonal-top-left", Some(2_700_000)),
    ("down", Some(5_400_000)),
    ("diagonal-top-right", Some(8_100_000)),
    ("right", Some(0)),
    ("center", None),
    ("left", Some(10_800_000)),
    ("diagonal-bottom-left", Some(18_900_000)),
    ("up", Some(16_200_000)),
    ("diagonal-bottom-right", Some(13_500_000)),
];

/// Every preset: `light-<direction>` and `dark-<direction>`.
pub const GRADIENT_PRESETS: &[&str] = &[
    "light-diagonal-top-left",
    "light-down",
    "light-diagonal-top-right",
    "light-right",
    "light-center",
    "light-left",
    "light-diagonal-bottom-left",
    "light-up",
    "light-diagonal-bottom-right",
    "dark-diagonal-top-left",
    "dark-down",
    "dark-diagonal-top-right",
    "dark-right",
    "dark-center",
    "dark-left",
    "dark-diagonal-bottom-left",
    "dark-up",
    "dark-diagonal-bottom-right",
];

/// The preset called `name`.
pub fn gradient_preset(name: &str) -> Option<GradientPreset> {
    let name = *GRADIENT_PRESETS.iter().find(|p| **p == name)?;
    let (variation, dir) = name.split_once('-')?;
    let angle = GRADIENT_DIRECTIONS.iter().find(|(d, _)| *d == dir)?.1;
    Some(GradientPreset {
        name,
        dark: variation == "dark",
        angle,
    })
}

/// The three stops PowerPoint writes for a variation: position (1000ths of a percent) and the colour transforms put on
/// the fill colour, `tint` for a light one and `shade` for a dark one, each with `satMod`.
pub fn gradient_stops(dark: bool) -> [(i64, &'static str, i64, i64); 3] {
    if dark {
        [
            (0, "shade", 30_000, 115_000),
            (50_000, "shade", 67_500, 115_000),
            (100_000, "shade", 100_000, 115_000),
        ]
    } else {
        [
            (0, "tint", 66_000, 160_000),
            (50_000, "tint", 44_500, 160_000),
            (100_000, "tint", 23_500, 160_000),
        ]
    }
}

/// One WordArt style (#1434): the text's fill, an optional outline (colour, width in EMU) and an optional shadow preset.
/// Colours use the `edit::color` encoding, so a theme colour is saved as `a:schemeClr`.
#[derive(Debug, Clone, Copy)]
pub struct WordArtStyle {
    pub name: &'static str,
    pub label: &'static str,
    pub fill: &'static str,
    pub outline: Option<(&'static str, u32)>,
    pub shadow: Option<&'static str>,
}

/// Insert > WordArt and Shape Format > WordArt Styles.
pub const WORDART_STYLES: &[WordArtStyle] = &[
    WordArtStyle {
        name: "text1-shadow",
        label: "Fill: Black, Text color 1; Shadow",
        fill: "scheme:tx1",
        outline: None,
        shadow: Some("outer-bottom-right"),
    },
    WordArtStyle {
        name: "accent1-shadow",
        label: "Fill: Blue, Accent color 1; Shadow",
        fill: "scheme:accent1",
        outline: None,
        shadow: Some("outer-bottom-right"),
    },
    WordArtStyle {
        name: "accent2-shadow",
        label: "Fill: Orange, Accent color 2; Shadow",
        fill: "scheme:accent2",
        outline: None,
        shadow: Some("outer-bottom-right"),
    },
    WordArtStyle {
        name: "accent4-shadow",
        label: "Fill: Gold, Accent color 4; Shadow",
        fill: "scheme:accent4",
        outline: None,
        shadow: Some("outer-bottom-right"),
    },
    WordArtStyle {
        name: "white-outline-accent1",
        label: "Fill: White; Outline: Blue, Accent color 1",
        fill: "scheme:bg1",
        outline: Some(("scheme:accent1", 12_700)),
        shadow: None,
    },
    WordArtStyle {
        name: "white-outline-accent2-shadow",
        label: "Fill: White; Outline: Orange, Accent color 2; Shadow",
        fill: "scheme:bg1",
        outline: Some(("scheme:accent2", 12_700)),
        shadow: Some("outer-bottom-right"),
    },
    WordArtStyle {
        name: "accent1-outline-white",
        label: "Fill: Blue, Accent color 1; Outline: White",
        fill: "scheme:accent1",
        outline: Some(("scheme:bg1", 12_700)),
        shadow: Some("outer-center"),
    },
    WordArtStyle {
        name: "accent6-outline-dark",
        label: "Fill: Green, Accent color 6; Outline: Dark Green",
        fill: "scheme:accent6",
        outline: Some(("scheme:accent6;lumMod=50000", 9_525)),
        shadow: None,
    },
    WordArtStyle {
        name: "gray-inner-shadow",
        label: "Fill: Gray, Background color 2; Inner Shadow",
        fill: "scheme:bg2;lumMod=75000",
        outline: None,
        shadow: Some("inner-top-left"),
    },
    WordArtStyle {
        name: "white-outline-text1",
        label: "Fill: White; Outline: Black, Text color 1",
        fill: "scheme:bg1",
        outline: Some(("scheme:tx1", 9_525)),
        shadow: None,
    },
];

/// A WordArt style by name.
pub fn wordart_style(name: &str) -> Option<&'static WordArtStyle> {
    WORDART_STYLES.iter().find(|s| s.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_typed_shadow_numbers_not_surviving_the_models_string() {
        // Catches: a shadow typed in the Format Shape pane read back with a number in another's place, or its theme
        // colour cut at the `;` inside it.
        let spec = ShadowSpec {
            outer: true,
            blur: 76_200,
            dist: 50_800,
            dir: 13_500_000,
            algn: "br",
            size: 105_000,
            alpha: 65_000,
            color: Some("scheme:accent2;lumMod=75000".to_owned()),
        };
        assert_eq!(shadow_spec(&spec.encode()), Some(spec));
        for p in SHADOW_PRESETS {
            assert_eq!(
                ShadowSpec::align_of(p.outer, p.dist, p.dir),
                p.algn,
                "{}",
                p.name
            );
        }
        for bad in [
            "custom:",
            "custom:outer;1;2",
            "custom:outer;-1;0;0;0;0;",
            "nope",
        ] {
            assert_eq!(shadow_spec(bad), None, "{bad}");
        }
    }
}
