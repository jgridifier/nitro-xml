// SPDX-License-Identifier: MIT
//! Text widths for fitting wrapped cells, in the metrics of the font Excel files use by default.
//!
//! The grid paints a cell in Calibri (Carlito, which has the same advances, where Calibri is not installed), so a
//! wrapped cell breaks where Calibri's advances say. [`super::autosize`] used the grid's coarse per-character estimate
//! (about 0.52 em for every letter and space) to count lines, which over-counts by a third or more: a text that paints on
//! 6 lines was fitted for 9 or 10. The advances below are Carlito's, in 1/2048 em, for ASCII 32 to 126.

/// Advances of Calibri regular, U+0020 to U+007E, in 1/2048 em.
const REGULAR: [u16; 95] = [
    463, 667, 821, 1020, 1038, 1464, 1397, 452, 621, 621, 1020, 1020, 511, 627, 517, 791, 1038,
    1038, 1038, 1038, 1038, 1038, 1038, 1038, 1038, 1038, 548, 548, 1020, 1020, 1020, 949, 1831,
    1185, 1114, 1092, 1260, 1000, 941, 1292, 1276, 516, 653, 1064, 861, 1751, 1322, 1356, 1058,
    1378, 1112, 941, 998, 1314, 1162, 1822, 1063, 998, 959, 628, 791, 628, 1020, 1020, 596, 981,
    1076, 866, 1076, 1019, 625, 964, 1076, 470, 490, 931, 470, 1636, 1076, 1080, 1076, 1076, 714,
    801, 686, 1076, 925, 1464, 887, 927, 809, 644, 943, 644, 1020,
];

/// Advances of Calibri bold, U+0020 to U+007E, in 1/2048 em.
const BOLD: [u16; 95] = [
    463, 667, 898, 1020, 1038, 1493, 1443, 478, 638, 638, 1020, 1020, 528, 627, 547, 880, 1038,
    1038, 1038, 1038, 1038, 1038, 1038, 1038, 1038, 1038, 565, 565, 1020, 1020, 1020, 949, 1840,
    1241, 1148, 1084, 1291, 999, 940, 1305, 1292, 546, 678, 1120, 866, 1790, 1349, 1385, 1090,
    1405, 1153, 968, 1014, 1337, 1211, 1856, 1128, 1064, 979, 665, 880, 665, 1020, 1020, 615, 1011,
    1099, 857, 1099, 1031, 648, 971, 1099, 503, 523, 983, 503, 1666, 1099, 1101, 1099, 1099, 728,
    817, 710, 1099, 969, 1526, 941, 970, 814, 704, 973, 704, 1020,
];

/// Whether a font family is measured with the Calibri advances.
pub fn is_calibri_family(family: &str) -> bool {
    let f = family.to_ascii_lowercase();
    f.contains("calibri") || f.contains("carlito")
}

/// The advances (CSS pixels, U+0020 to U+007E) the host measured in the page for one font size.
pub struct MeasuredSize {
    pub px: f64,
    pub regular: Vec<f64>,
    pub bold: Vec<f64>,
}

/// Regular advances, bold advances and the font size they were measured at.
type MeasuredTable = ([f64; 95], [f64; 95], f64);

thread_local! {
    /// What the browser lays glyphs out at, per font size, as the host measured it in the page. The browser need not
    /// paint Carlito (a machine without Calibri or Carlito falls back to a wider face) and may round each glyph's
    /// advance to whole pixels at small sizes (Firefox on Linux), neither of which the table above can predict: a cell
    /// then wraps onto more lines than it says.
    static MEASURED: std::cell::RefCell<Vec<MeasuredTable>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Install the advances measured in the page, one entry per font size. Refuses an empty list, a table of the wrong
/// length or an advance that is not a plausible width, rather than fitting rows to it.
pub fn set_measured_advances(sizes: &[MeasuredSize]) -> Result<(), String> {
    if sizes.is_empty() {
        return Err("no measured sizes".into());
    }
    let mut out = Vec::with_capacity(sizes.len());
    for s in sizes {
        if !(s.px.is_finite() && s.px > 0.0) {
            return Err(format!("font size {} is not a size", s.px));
        }
        let table = |name: &str, v: &[f64]| -> Result<[f64; 95], String> {
            let t: [f64; 95] = v.try_into().map_err(|_| {
                format!(
                    "{name} advances need 95 entries, got {} at {}px",
                    v.len(),
                    s.px
                )
            })?;
            match t
                .iter()
                .position(|&a| !(a.is_finite() && a > 0.0 && a <= s.px * 3.0))
            {
                Some(i) => Err(format!(
                    "{name} advance {} for U+{:04X} at {}px is out of range",
                    t[i],
                    0x20 + i,
                    s.px
                )),
                None => Ok(t),
            }
        };
        out.push((table("regular", &s.regular)?, table("bold", &s.bold)?, s.px));
    }
    MEASURED.with(|m| *m.borrow_mut() = out);
    Ok(())
}

/// Width in pixels of `text` set in Calibri at `size_px`. Text outside ASCII is a half em a character, a full em for
/// CJK, which the grid also treats as double width.
pub fn calibri_width(text: &str, size_px: f64, bold: bool) -> f64 {
    let other = |c: char| match c as u32 {
        0x3000..=0x9fff | 0xac00..=0xd7af | 0xff00..=0xffef => size_px,
        _ => size_px / 2.0,
    };
    MEASURED.with(|m| {
        let m = m.borrow();
        // The measured size nearest to this one, scaled by the ratio of the sizes.
        let nearest = m
            .iter()
            .min_by(|a, b| (a.2 - size_px).abs().total_cmp(&(b.2 - size_px).abs()));
        if let Some((reg, bld, px)) = nearest {
            let table = if bold { bld } else { reg };
            let scale = size_px / px;
            return text
                .chars()
                .map(|c| match c as u32 {
                    cp @ 0x20..=0x7e => table[(cp - 0x20) as usize] * scale,
                    _ => other(c),
                })
                .sum();
        }
        let table = if bold { &BOLD } else { &REGULAR };
        text.chars()
            .map(|c| match c as u32 {
                cp @ 0x20..=0x7e => f64::from(table[(cp - 0x20) as usize]) / 2048.0 * size_px,
                _ => other(c),
            })
            .sum()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_calibri_widths_drifting_from_the_font_they_stand_for() {
        // Catches: the advance tables losing their order or a bold/regular mix-up (digits are 1038/2048 em in both, so a
        // shifted table would still look plausible): 'i' is the narrowest letter and 'm' the widest of the common ones.
        let px = 2048.0;
        assert_eq!(calibri_width("0", px, false), 1038.0);
        assert_eq!(calibri_width(" ", px, false), 463.0);
        assert_eq!(calibri_width("i", px, false), 470.0);
        assert_eq!(calibri_width("m", px, false), 1636.0);
        assert_eq!(calibri_width("e", px, true), 1031.0);
        assert!(calibri_width("e", px, true) > calibri_width("e", px, false));
        assert!(is_calibri_family("Calibri Light") && is_calibri_family("Carlito"));
        assert!(!is_calibri_family("Arial"));
    }

    #[test]
    fn catches_measured_advances_of_the_painted_font_being_ignored_or_accepted_malformed() {
        // Catches: autofit sizing a wrapped row by Carlito's table when the browser paints a wider fallback face (the
        // row came out a line short on a machine without Carlito), and a short or zero table being installed silently.
        // Also catches the measured size nearest the cell's being ignored: a 10px table holds whole-pixel advances.
        let size = |px: f64, adv: f64| MeasuredSize {
            px,
            regular: vec![adv; 95],
            bold: vec![adv; 95],
        };
        assert!(set_measured_advances(&[]).is_err());
        assert!(set_measured_advances(&[MeasuredSize {
            px: 10.0,
            regular: vec![5.0; 94],
            bold: vec![5.0; 95]
        }])
        .is_err());
        assert!(set_measured_advances(&[size(10.0, 0.0)]).is_err());
        assert_eq!(calibri_width("i", 2048.0, false), 470.0);
        set_measured_advances(&[size(10.0, 6.0), size(20.0, 13.0)]).unwrap();
        assert_eq!(calibri_width("iii", 10.0, false), 18.0);
        assert_eq!(calibri_width("iii", 20.0, true), 39.0);
        assert_eq!(calibri_width("iii", 40.0, true), 78.0);
    }
}
