// SPDX-License-Identifier: Apache-2.0
// Ported from ChristopherVR/ooxml@e66aaec src/core/geometry/ooxml-arc.ts; changes listed in PROVENANCE.md.

use std::f64::consts::{PI, TAU};

use super::guide_eval::angle_to_radians;

/// The angle an ellipse's own equation takes for the ray drawn at `angle`. `stAng` and `swAng` are measured on the page, so
/// on an ellipse that is not a circle they are not the angles of `(rx cos t, ry sin t)`. Whole turns are kept.
fn ellipse_angle(angle: f64, w_r: f64, h_r: f64) -> f64 {
    let t = (w_r * angle.sin()).atan2(h_r * angle.cos());
    t + TAU * ((angle - t) / TAU).round()
}

/// An `a:arcTo` as SVG draws it: its radii and where it ends, plus the point halfway round when it is a whole turn (an SVG
/// arc from a point to itself draws nothing).
#[derive(Debug, Clone, PartialEq)]
pub struct SvgArc {
    radii: (f64, f64),
    halfway: Option<(f64, f64)>,
    end: (f64, f64),
    large: bool,
    clockwise: bool,
}

impl SvgArc {
    /// `None` for an arc that draws nothing. Angles are `a:arcTo`'s, in 60000ths of a degree.
    pub fn from_ooxml(
        w_r: f64,
        h_r: f64,
        st_ang: f64,
        sw_ang: f64,
        pen: (f64, f64),
    ) -> Option<Self> {
        if !(w_r > 0.0 && h_r > 0.0) || sw_ang == 0.0 || !sw_ang.is_finite() {
            return None;
        }
        let start = angle_to_radians(st_ang);
        let swing = angle_to_radians(sw_ang).clamp(-TAU, TAU);
        let from = ellipse_angle(start, w_r, h_r);
        let to = ellipse_angle(start + swing, w_r, h_r);
        let (cx, cy) = (pen.0 - w_r * from.cos(), pen.1 - h_r * from.sin());
        let at = |t: f64| (cx + w_r * t.cos(), cy + h_r * t.sin());
        // A swing within a hundredth of a degree of a full turn is one: its ends would round to the same point.
        let whole = swing.abs() > TAU - 0.0002;
        Some(Self {
            radii: (w_r, h_r),
            halfway: whole.then(|| at((from + to) / 2.0)),
            end: if whole { pen } else { at(to) },
            large: whole || (to - from).abs() > PI,
            clockwise: swing > 0.0,
        })
    }

    pub fn end(&self) -> (f64, f64) {
        self.end
    }

    /// The path command at a scale of `sx` by `sy`, three decimals.
    pub fn to_svg(&self, sx: f64, sy: f64) -> String {
        let round = |v: f64| (v * 1000.0).round() / 1000.0 + 0.0;
        let to = |(x, y): (f64, f64)| {
            format!(
                "A {} {} 0 {} {} {} {}",
                round(self.radii.0 * sx),
                round(self.radii.1 * sy),
                u8::from(self.large),
                u8::from(self.clockwise),
                round(x * sx),
                round(y * sy)
            )
        };
        match self.halfway {
            Some(halfway) => format!("{} {}", to(halfway), to(self.end)),
            None => to(self.end),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: `stAng` 45 degrees on a flat ellipse read as the ellipse's own angle, which moves every curved arrow,
    // callout and arc drawn wider than tall off its other edges.
    #[test]
    fn angles_are_the_ones_seen_on_the_page() {
        // From 3 o'clock to 45 degrees on a 200 by 100 ellipse: the end has to be on the ray y = x.
        let arc = SvgArc::from_ooxml(100.0, 50.0, 0.0, 2_700_000.0, (100.0, 0.0)).expect("arc");
        let (x, y) = arc.end();
        assert!(
            (x - y).abs() < 1e-9 && (x - 44.721).abs() < 0.001,
            "{x} {y}"
        );
        assert_eq!(arc.to_svg(1.0, 1.0), "A 100 50 0 0 1 44.721 44.721");
        assert_eq!(arc.to_svg(0.5, 2.0), "A 50 100 0 0 1 22.361 89.443");
    }

    // Catches: a full circle that starts and ends on one point, which SVG leaves out.
    #[test]
    fn a_whole_turn_is_drawn_in_two_halves() {
        let arc = SvgArc::from_ooxml(10.0, 10.0, 10_800_000.0, -21_600_000.0, (0.0, 10.0));
        assert_eq!(
            arc.expect("arc").to_svg(1.0, 1.0),
            "A 10 10 0 1 0 20 10 A 10 10 0 1 0 0 10"
        );
    }

    #[test]
    fn an_arc_without_size_or_swing_draws_nothing() {
        assert!(SvgArc::from_ooxml(0.0, 10.0, 0.0, 5_400_000.0, (0.0, 0.0)).is_none());
        assert!(SvgArc::from_ooxml(10.0, 10.0, 0.0, 0.0, (0.0, 0.0)).is_none());
    }
}
