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

thread_local! {
    /// Advances the host measured from the font the grid really paints "Calibri" in (regular, bold), when that font
    /// is not Carlito: a machine without Calibri or Carlito falls back to a wider face, and a cell then wraps onto
    /// more lines than the table above predicts.
    static MEASURED: std::cell::RefCell<Option<([u16; 95], [u16; 95])>> = const { std::cell::RefCell::new(None) };
}

/// Install the advances of the font the host paints Calibri text in, 1/2048 em for U+0020 to U+007E, regular then
/// bold. Refuses a table of the wrong length or with a zero or absurd advance rather than fitting rows to it.
pub fn set_measured_advances(regular: &[u16], bold: &[u16]) -> Result<(), String> {
    let table = |name: &str, v: &[u16]| -> Result<[u16; 95], String> {
        let t: [u16; 95] = v
            .try_into()
            .map_err(|_| format!("{name} advances need 95 entries, got {}", v.len()))?;
        match t.iter().position(|&a| a == 0 || a > 4096) {
            Some(i) => Err(format!(
                "{name} advance {} for U+{:04X} is out of range",
                t[i],
                0x20 + i
            )),
            None => Ok(t),
        }
    };
    let pair = (table("regular", regular)?, table("bold", bold)?);
    MEASURED.with(|m| *m.borrow_mut() = Some(pair));
    Ok(())
}

/// Width in pixels of `text` set in Calibri at `size_px`. Text outside ASCII is a half em a character, a full em for
/// CJK, which the grid also treats as double width.
pub fn calibri_width(text: &str, size_px: f64, bold: bool) -> f64 {
    MEASURED.with(|m| {
        let m = m.borrow();
        let table = match (&*m, bold) {
            (Some((_, b)), true) => b,
            (Some((r, _)), false) => r,
            (None, true) => &BOLD,
            (None, false) => &REGULAR,
        };
        let units: f64 = text
            .chars()
            .map(|c| match c as u32 {
                cp @ 0x20..=0x7e => f64::from(table[(cp - 0x20) as usize]),
                0x3000..=0x9fff | 0xac00..=0xd7af | 0xff00..=0xffef => 2048.0,
                _ => 1024.0,
            })
            .sum();
        units / 2048.0 * size_px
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
        let wide: Vec<u16> = vec![1200; 95];
        assert!(set_measured_advances(&wide[..94], &wide).is_err());
        assert!(set_measured_advances(&wide, &[0; 95]).is_err());
        assert_eq!(calibri_width("i", 2048.0, false), 470.0);
        set_measured_advances(&wide, &wide).unwrap();
        assert_eq!(calibri_width("iii", 2048.0, false), 3600.0);
        assert_eq!(calibri_width("iii", 2048.0, true), 3600.0);
    }
}
