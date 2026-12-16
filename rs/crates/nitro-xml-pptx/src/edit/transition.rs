// SPDX-License-Identifier: MIT
//! Transitions tab (#1431): a slide's transition as the editor changes it. The slide show reads transitions through
//! `crate::slide_show`; this is the small form the Transitions tab edits and the writer saves.

use serde::{Deserialize, Serialize};

use super::host::PptxHost;

/// A slide's transition: the effect, its option, how long it plays and how the slide advances.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideTransition {
    /// `none`, one of [`EFFECTS`], or an effect read from the file that the tab does not offer (`vortex`, ...).
    pub effect: String,
    /// `dir` of the effect element (`l`, `r`, `u`, `d`, `lu`, ..., `horz`, `vert`, `in`, `out`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// `orient` of Split (`horz`, `vert`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orient: Option<String>,
    pub duration_ms: u32,
    /// Advance on a click (`advClick`, default true).
    pub on_click: bool,
    /// Advance by itself after this long (`advTm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_ms: Option<u32>,
}

impl Default for SlideTransition {
    fn default() -> Self {
        Self {
            effect: "none".to_owned(),
            dir: None,
            orient: None,
            duration_ms: 0,
            on_click: true,
            after_ms: None,
        }
    }
}

/// The effects the Transitions gallery offers: the `p:transition` child element and PowerPoint's name for it.
pub const EFFECTS: &[(&str, &str)] = &[
    ("none", "None"),
    ("cut", "Cut"),
    ("fade", "Fade"),
    ("push", "Push"),
    ("wipe", "Wipe"),
    ("split", "Split"),
    ("pull", "Uncover"),
    ("cover", "Cover"),
    ("randomBar", "Random Bars"),
    ("circle", "Shape"),
    ("zoom", "Zoom"),
    ("dissolve", "Dissolve"),
];

/// The `dir` values an effect takes and the one it starts with, or `None` for an effect without directions.
pub fn directions(effect: &str) -> Option<(&'static [&'static str], &'static str)> {
    const SIDES: &[&str] = &["l", "r", "u", "d"];
    const EIGHT: &[&str] = &["l", "r", "u", "d", "lu", "ru", "ld", "rd"];
    Some(match effect {
        "push" | "wipe" => (SIDES, "l"),
        "pull" | "cover" => (EIGHT, "l"),
        "randomBar" => (&["horz", "vert"], "vert"),
        "zoom" | "split" => (&["in", "out"], "out"),
        _ => return None,
    })
}

/// Default duration of a new transition (PowerPoint's 0.7 s for Fade and most others; Cut has none).
pub fn default_duration_ms(effect: &str) -> u32 {
    match effect {
        "cut" | "none" => 0,
        "push" | "wipe" | "split" | "pull" | "cover" | "zoom" => 1000,
        _ => 700,
    }
}

impl PptxHost {
    /// The slide's transition as it stands (the edited one, else the one it opened with).
    pub fn transition_state(&self, slide_index: u32) -> Result<SlideTransition, String> {
        Ok(self
            .slide(slide_index)?
            .transition
            .clone()
            .unwrap_or_default())
    }

    /// Set a slide's transition. The writer rewrites the slide's `p:transition` from it.
    pub fn set_transition(
        &mut self,
        slide_index: u32,
        transition: SlideTransition,
    ) -> Result<(), String> {
        let slide = self.slide_mut(slide_index)?;
        slide.transition = Some(transition);
        slide.transition_dirty = true;
        self.touch(slide_index)
    }
}

impl From<&crate::slide_show::Transition> for SlideTransition {
    fn from(t: &crate::slide_show::Transition) -> Self {
        Self {
            effect: t.kind.clone(),
            dir: t.dir.clone(),
            orient: t.orient.clone(),
            duration_ms: t.dur_ms,
            on_click: t.adv_click,
            after_ms: t.adv_tm_ms,
        }
    }
}
