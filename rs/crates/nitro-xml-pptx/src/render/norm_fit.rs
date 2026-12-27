// SPDX-License-Identifier: MIT
//! "Shrink text on overflow" (`a:normAutofit`) while a deck is edited, as PowerPoint does it: when the text no longer fits
//! its shape the font size steps down, and the line spacing with it, and both step back up once there is room again.
//!
//! How high the text is only the page can say, so a step is chosen from the height measured at the one painted: the
//! first guess comes from the ratio of the two, and the next measurement confirms or corrects it. Usually the text fits
//! as it is and nothing changes; a keystroke that starts a new line takes one step.

use crate::text_layout::NormFit;

/// PowerPoint's steps: `(@fontScale, @lnSpcReduction)` in thousandths of a percent.
pub const STEPS: [(u32, u32); 13] = [
    (100_000, 0),
    (100_000, 10_000),
    (92_500, 10_000),
    (92_500, 20_000),
    (85_000, 20_000),
    (77_500, 20_000),
    (70_000, 20_000),
    (62_500, 20_000),
    (55_000, 20_000),
    (47_500, 20_000),
    (40_000, 20_000),
    (32_500, 20_000),
    (25_000, 20_000),
];

/// Text this much higher than its box still counts as fitting (fractions of a line's pixel rounding).
const SLACK_PX: f64 = 1.0;
/// Measurements one edit may ask for. Three do in practice; the bound keeps a page that measures oddly from repainting
/// for ever.
const MAX_TRIES: u8 = 10;

/// What is known about the fit of one shape. It outlives an edit, so typing on in a full box does not try the larger
/// size again at every key.
#[derive(Debug, Clone, Copy, Default)]
pub struct FitMemo {
    /// The smallest step seen to overflow, and the largest seen to fit.
    overflows: Option<usize>,
    fits: Option<usize>,
    tries: u8,
    /// The step, text height and box height the last edit ended with.
    settled: Option<(usize, f64, f64)>,
}

fn scale_of(step: usize) -> (f64, f64) {
    let (font, line) = STEPS[step];
    (f64::from(font) / 100_000.0, f64::from(line) / 100_000.0)
}

/// The step a painted scale is at or just past.
fn step_of(fit: &NormFit) -> usize {
    let at = |i: usize| {
        let (font, line) = scale_of(i);
        (font - fit.font_scale).abs() < 0.001 && (line - fit.line_reduction).abs() < 0.001
    };
    (0..STEPS.len()).find(|i| at(*i)).unwrap_or_else(|| {
        (0..STEPS.len())
            .find(|i| scale_of(*i).0 <= fit.font_scale + 0.001)
            .unwrap_or(STEPS.len() - 1)
    })
}

/// The height the text would have at `step`, from its height as painted: every line is lower, and a smaller letter also
/// puts more on a line. Only some lines wrap, so the second effect counts half, and not at all with `wraps` off.
fn height_at(step: usize, painted: &NormFit, content: f64, wraps: bool) -> f64 {
    let (font, line) = scale_of(step);
    let size = font / painted.font_scale.max(0.01);
    let pitch = (1.0 - line) / (1.0 - painted.line_reduction).max(0.01);
    content * size * pitch * if wraps { size.sqrt() } else { 1.0 }
}

impl FitMemo {
    /// The shape was edited: measure it afresh.
    pub fn restart(&mut self) {
        self.tries = 0;
        self.fits = None;
    }

    /// The step to paint next, or `None` when the painted one is right. `height` is the measured height of the text with
    /// its insets (`insets`), `room` the height of the shape.
    pub fn next(
        &mut self,
        painted: &NormFit,
        height: f64,
        room: f64,
        insets: f64,
    ) -> Option<(u32, u32)> {
        if height.is_nan() || height <= 0.0 || room <= 0.0 {
            return None;
        }
        let at = step_of(painted);
        if self.tries == 0 {
            // A size that was too large may fit now: the text got shorter, the box higher, or the scale was set by
            // something else (undo, another deck).
            let still_full = self.settled.is_some_and(|(step, text, room_was)| {
                step == at && height > text - SLACK_PX && room < room_was + SLACK_PX
            });
            if !still_full {
                self.overflows = None;
            }
        }
        self.tries += 1;
        let last = STEPS.len() - 1;
        let content = (height - insets).max(1.0);
        let space = (room - insets).max(1.0);
        let fits_at = |step: &usize| height_at(*step, painted, content, true) <= space;
        let to = if height > room + SLACK_PX {
            self.overflows = Some(self.overflows.map_or(at, |o| o.max(at)));
            if self.fits.is_some_and(|f| f <= at) {
                self.fits = None;
            }
            match self.fits {
                // Between a size that fits and one that does not: halve the distance.
                Some(fits) => Some((at + 1 + fits) / 2),
                None => (at < last).then(|| (at + 1..=last).find(fits_at).unwrap_or(last)),
            }
        } else {
            self.fits = Some(at);
            let floor = self.overflows.map_or(0, |o| o + 1);
            // Even a guess that says no is worth one look at the next size up, when it could fit with no line wrapping anew.
            let guess = (floor..at).find(fits_at).map(|g| {
                if self.tries > 2 && floor > 0 {
                    g.max((floor + at) / 2)
                } else {
                    g
                }
            });
            guess.or_else(|| {
                (floor < at && height_at(at - 1, painted, content, false) <= space + SLACK_PX)
                    .then(|| at - 1)
            })
        };
        match to {
            Some(step) if self.tries < MAX_TRIES => Some(STEPS[step]),
            _ => {
                self.settled = Some((at, height, room));
                // An estimated scale becomes the file's own, so PowerPoint opens the slide as it looked here.
                (!painted.stated && painted.font_scale < 0.999).then_some(STEPS[at])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box of `paras` paragraphs of `chars` letters at 24 px, 600 px wide, drawn at a step: the page's answer.
    fn text_height(step: (u32, u32), paras: usize, chars: usize) -> f64 {
        let font = 24.0 * f64::from(step.0) / 100_000.0;
        let line = font * 1.2 * (1.0 - f64::from(step.1) / 100_000.0);
        let per_line = (600.0 / (font * 0.5)).floor();
        let lines = (chars as f64 / per_line).ceil().max(1.0);
        10.0 + paras as f64 * lines * line
    }

    fn painted(step: (u32, u32)) -> NormFit {
        NormFit {
            font_scale: f64::from(step.0) / 100_000.0,
            line_reduction: f64::from(step.1) / 100_000.0,
            stated: true,
        }
    }

    /// Edit until nothing changes: the step reached and how many repaints it took.
    fn settle(
        memo: &mut FitMemo,
        mut step: (u32, u32),
        room: f64,
        paras: usize,
        chars: usize,
    ) -> ((u32, u32), usize) {
        memo.restart();
        for repaints in 0..20 {
            match memo.next(&painted(step), text_height(step, paras, chars), room, 10.0) {
                Some(next) => step = next,
                None => return (step, repaints),
            }
        }
        panic!("never settled");
    }

    /// The largest step whose text fits, by trying them all.
    fn best(room: f64, paras: usize, chars: usize) -> (u32, u32) {
        *STEPS
            .iter()
            .find(|s| text_height(**s, paras, chars) <= room + SLACK_PX)
            .unwrap_or(&STEPS[STEPS.len() - 1])
    }

    // Catches: text typed into a full placeholder running over the box's end, shrunk further than PowerPoint's largest
    // fitting step, or a fit that takes a long flicker of repaints to find.
    #[test]
    fn finds_the_largest_step_that_fits() {
        for paras in 1..40 {
            for chars in [10, 60, 140, 300] {
                let (step, repaints) =
                    settle(&mut FitMemo::default(), STEPS[0], 300.0, paras, chars);
                assert_eq!(step, best(300.0, paras, chars), "{paras} x {chars}");
                assert!(repaints <= 6, "{paras} x {chars}: {repaints} repaints");
            }
        }
    }

    // Catches: text that stays small after most of it was deleted.
    #[test]
    fn grows_back_when_text_is_deleted() {
        let mut memo = FitMemo::default();
        let mut step = STEPS[0];
        for paras in (1..=24).chain((1..24).rev()) {
            step = settle(&mut memo, step, 300.0, paras, 60).0;
            assert_eq!(step, best(300.0, paras, 60), "{paras}");
        }
        assert_eq!(step, STEPS[0]);
    }

    // Catches: each key in a full box trying the larger size again, so the text jumps up and down while typing.
    #[test]
    fn typing_on_in_a_full_box_repaints_nothing() {
        let mut memo = FitMemo::default();
        let (step, _) = settle(&mut memo, STEPS[0], 300.0, 14, 60);
        assert_ne!(step, STEPS[0]);
        for chars in 61..64 {
            assert_eq!(settle(&mut memo, step, 300.0, 14, chars), (step, 0));
        }
    }

    // Catches: a scale of the file's own that is none of the steps being taken for 100%, and an estimated one lost on save.
    #[test]
    fn a_scale_between_the_steps_and_an_estimated_one() {
        let odd = NormFit {
            font_scale: 0.9,
            line_reduction: 0.0,
            stated: true,
        };
        assert_eq!(step_of(&odd), 4);
        let guessed = NormFit {
            font_scale: 0.925,
            line_reduction: 0.0,
            stated: false,
        };
        let mut memo = FitMemo {
            overflows: Some(1),
            settled: Some((2, 299.0, 300.0)),
            ..FitMemo::default()
        };
        assert_eq!(
            memo.next(&guessed, 300.0, 300.0, 10.0),
            Some((92_500, 10_000))
        );
    }
}
