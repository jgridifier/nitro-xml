// SPDX-License-Identifier: MIT
//! Sections (#1433): PowerPoint's named groups of slides (`p14:sectionLst`), as the slide rail shows them and the
//! Home > Slides > Section menu edits them.
//!
//! The host keeps the deck's sections in order, and each slide names its section by index. A slide with no section
//! of its own (added, or moved this session) belongs to the section of the slide before it, the first section when it
//! comes first, so sections stay runs of slides as PowerPoint requires.

use nitro_xml_opc::small_sort::SmallSort;
use serde::{Deserialize, Serialize};

use super::host::PptxHost;

/// One section: its name and PowerPoint's id for it (`{GUID}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSection {
    pub name: String,
    pub id: String,
}

/// PowerPoint's name for a new section, and the one the slides before the first new section get.
pub const UNTITLED: &str = "Untitled Section";
pub const DEFAULT: &str = "Default Section";
/// PowerPoint keeps section names to this many characters.
pub const MAX_NAME_CHARS: usize = 255;

/// A section id no section of `taken` has, in PowerPoint's `{8-4-4-4-12}` form. Derived from the deck's own ids and
/// `seed`, so a save is the same for the same edits.
fn fresh_id(taken: &[DeckSection], seed: &str) -> String {
    fn mix(h: &mut u64, bytes: &[u8]) {
        for b in bytes {
            *h ^= u64::from(*b);
            *h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for s in taken {
        mix(&mut h, s.id.as_bytes());
    }
    mix(&mut h, seed.as_bytes());
    loop {
        let a = h;
        let b = a.rotate_left(29).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let id = format!(
            "{{{:08X}-{:04X}-4{:03X}-A{:03X}-{:012X}}}",
            a >> 32,
            (a >> 16) & 0xffff,
            a & 0xfff,
            (b >> 52) & 0xfff,
            b & 0xffff_ffff_ffff
        );
        if !taken.iter().any(|s| s.id.eq_ignore_ascii_case(&id)) {
            return id;
        }
        mix(&mut h, b"again");
    }
}

impl PptxHost {
    /// Each slide's section (an index into `sections`), `None` for every slide when the deck has none.
    pub fn slide_sections(&self) -> Vec<Option<usize>> {
        if self.sections.is_empty() {
            return vec![None; self.slides.len()];
        }
        let last = self.sections.len() - 1;
        let mut current = 0usize;
        self.slides
            .iter()
            .map(|s| {
                if let Some(i) = s.section {
                    current = (i as usize).min(last);
                }
                Some(current)
            })
            .collect()
    }

    /// The deck's sections with the slides each holds (first slide index, count), for the rail.
    pub fn section_runs(&self) -> Vec<(&DeckSection, usize, usize)> {
        let of = self.slide_sections();
        self.sections
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let first = of.iter().position(|x| *x == Some(i)).unwrap_or_else(|| {
                    // An empty section sits before the first slide of the next section that has one.
                    of.iter()
                        .position(|x| x.is_some_and(|x| x > i))
                        .unwrap_or(of.len())
                });
                let count = of.iter().filter(|x| **x == Some(i)).count();
                (s, first, count)
            })
            .collect()
    }

    /// Pin every slide to the section it resolves to, so moving or inserting changes nothing else.
    pub(crate) fn pin_sections(&mut self) {
        let of = self.slide_sections();
        for (s, i) in self.slides.iter_mut().zip(of) {
            s.section = i.map(|i| i as u32);
        }
    }

    fn sections_changed(&mut self) {
        self.sections_dirty = true;
        self.structure_dirty = true;
    }

    /// Add Section: a new section starting at `slide`. With no sections yet, the slides before it go into
    /// `Default Section` (all of them, when `slide` is the first: then the new section holds every slide). Returns
    /// the new section's index.
    pub fn add_section(&mut self, slide: u32, name: Option<&str>) -> Result<usize, String> {
        let slide = slide as usize;
        if slide >= self.slides.len() {
            return Err(format!("slide {slide} missing"));
        }
        let name = name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(UNTITLED);
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!(
                "a section name has at most {MAX_NAME_CHARS} characters"
            ));
        }
        if self.sections.is_empty() {
            if slide > 0 {
                let id = fresh_id(&self.sections, DEFAULT);
                self.sections.push(DeckSection {
                    name: DEFAULT.into(),
                    id,
                });
            }
            let id = fresh_id(&self.sections, name);
            self.sections.push(DeckSection {
                name: name.into(),
                id,
            });
            let at = self.sections.len() - 1;
            for (i, s) in self.slides.iter_mut().enumerate() {
                s.section = Some(if i < slide { 0 } else { at as u32 });
            }
            self.sections_changed();
            return Ok(at);
        }
        self.pin_sections();
        let current = self.slides[slide].section.unwrap_or(0) as usize;
        let at = current + 1;
        let id = fresh_id(&self.sections, &format!("{name}{at}"));
        self.sections.insert(
            at,
            DeckSection {
                name: name.into(),
                id,
            },
        );
        for (i, s) in self.slides.iter_mut().enumerate() {
            let Some(sec) = s.section.as_mut() else {
                continue;
            };
            if *sec as usize > current {
                *sec += 1;
            } else if *sec as usize == current && i >= slide {
                *sec = at as u32;
            }
        }
        self.sections_changed();
        Ok(at)
    }

    pub fn rename_section(&mut self, section: usize, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("a section needs a name".into());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!(
                "a section name has at most {MAX_NAME_CHARS} characters"
            ));
        }
        let s = self
            .sections
            .get_mut(section)
            .ok_or_else(|| format!("section {section} missing"))?;
        if s.name == name {
            return Ok(());
        }
        s.name = name.to_owned();
        self.sections_changed();
        Ok(())
    }

    /// Remove Section: its slides join the section before it (the one after it, for the first). Removing the last
    /// section leaves the deck without sections.
    pub fn remove_section(&mut self, section: usize) -> Result<(), String> {
        if section >= self.sections.len() {
            return Err(format!("section {section} missing"));
        }
        self.pin_sections();
        self.sections.remove(section);
        for s in &mut self.slides {
            if let Some(sec) = s.section.as_mut() {
                if *sec as usize > section || (*sec as usize == section && section > 0) {
                    *sec -= 1;
                }
            }
            if self.sections.is_empty() {
                s.section = None;
            }
        }
        self.sections_changed();
        Ok(())
    }

    pub fn remove_all_sections(&mut self) -> Result<(), String> {
        if self.sections.is_empty() {
            return Err("the deck has no sections".into());
        }
        self.sections.clear();
        for s in &mut self.slides {
            s.section = None;
        }
        self.sections_changed();
        Ok(())
    }

    /// Move Section Up / Down: the section and its slides swap places with the section before or after it.
    pub fn move_section(&mut self, section: usize, up: bool) -> Result<(), String> {
        let n = self.sections.len();
        if section >= n {
            return Err(format!("section {section} missing"));
        }
        let other = if up {
            section.checked_sub(1)
        } else {
            (section + 1 < n).then_some(section + 1)
        }
        .ok_or_else(|| "the section is already at that end".to_string())?;
        self.pin_sections();
        let (a, b) = (section.min(other) as u32, section.max(other) as u32);
        self.sections.swap(a as usize, b as usize);
        for s in &mut self.slides {
            if let Some(sec) = s.section.as_mut() {
                if *sec == a {
                    *sec = b;
                } else if *sec == b {
                    *sec = a;
                }
            }
        }
        // Slides follow their sections: a stable sort by section keeps each run's own order.
        self.slides.small_sort_by_key(|s| s.section.unwrap_or(0));
        self.sections_changed();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches: fresh ids that collide or are not in PowerPoint's braced GUID form.
    #[test]
    fn catches_section_id_form() {
        let mut taken = Vec::new();
        for i in 0..50 {
            let id = fresh_id(&taken, &i.to_string());
            assert_eq!(id.len(), 38, "{id}");
            assert!(id.starts_with('{') && id.ends_with('}'));
            taken.push(DeckSection {
                name: String::new(),
                id,
            });
        }
    }
}
