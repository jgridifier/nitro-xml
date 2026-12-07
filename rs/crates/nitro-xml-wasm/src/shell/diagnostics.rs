// SPDX-License-Identifier: MIT
//! Diagnostics panel data (#29), including #121 font-substitution records.

use serde_json::{json, Map, Value};

#[derive(Debug, Clone, Default)]
pub struct DiagnosticItem {
    pub code: String,
    pub message: String,
    pub part: Option<String>,
    pub limit: Option<u64>,
    pub actual: Option<u64>,
}

/// One repair made while opening (`{part, what, detail}`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepairItem {
    pub part: String,
    /// `dropped`, `defaulted` or `truncated`.
    pub what: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct DiagnosticsState {
    /// Repairs for the notice bar and the `nitro-repaired` event.
    pub repairs: Vec<RepairItem>,
    /// Saving writes different bytes than were opened (the repaired package).
    pub repair_saves: bool,
    pub parse_ms: f64,
    pub paint_ms: f64,
    pub warnings: Vec<DiagnosticItem>,
    pub font_substitutions: Vec<DiagnosticItem>,
    pub unsupported: Vec<DiagnosticItem>,
}

impl DiagnosticsState {
    /// Add repair notes; returns whether any were new.
    pub fn ingest_repairs(&mut self, notes: &[nitro_xml::opc::opc::repair::RepairNote]) -> bool {
        let mut added = false;
        for n in notes {
            let item = RepairItem {
                part: n.part.clone(),
                what: n.what.as_str().to_owned(),
                detail: n.detail.clone(),
            };
            // One truncation per part: the stream check and the package scan both see a cut-off part.
            let again = item.what == "truncated"
                && self
                    .repairs
                    .iter()
                    .any(|r| r.part == item.part && r.what == item.what);
            if !again && !self.repairs.contains(&item) {
                self.repairs.push(item);
                added = true;
            }
        }
        added
    }

    pub fn clear_runtime(&mut self) {
        self.warnings.clear();
        self.font_substitutions.clear();
        self.unsupported.clear();
    }

    pub fn has_message(&self, message: &str) -> bool {
        let has = |items: &[DiagnosticItem]| items.iter().any(|i| i.message == message);
        has(&self.warnings) || has(&self.font_substitutions) || has(&self.unsupported)
    }

    /// A structural limit that truncated the open or a recalculation: `{code, part, limit, actual}`.
    pub fn ingest_limit(&mut self, note: &nitro_xml::opc::opc::limits::LimitNote) {
        if self.has_message(&note.message) {
            return;
        }
        self.warnings.push(DiagnosticItem {
            code: note.code.into(),
            message: note.message.clone(),
            part: Some(note.part.clone()),
            limit: Some(note.limit),
            actual: Some(note.actual),
        });
    }

    pub fn ingest_warning(&mut self, code: &str, message: &str, part: Option<&str>) {
        let item = DiagnosticItem {
            code: code.into(),
            message: message.into(),
            part: part.map(str::to_owned),
            limit: None,
            actual: None,
        };
        if code == "font_substitution" {
            self.font_substitutions.push(item);
        } else if code == "unsupported_content" || code == "unsupported_format" {
            self.unsupported.push(item);
        } else {
            self.warnings.push(item);
        }
    }

    pub fn to_json(&self) -> Value {
        let map_item = |i: &DiagnosticItem| {
            let mut m = Map::new();
            m.insert("code".into(), Value::String(i.code.clone()));
            m.insert("message".into(), Value::String(i.message.clone()));
            if let Some(p) = &i.part {
                m.insert("part".into(), Value::String(p.clone()));
            }
            if let Some(n) = i.limit {
                m.insert("limit".into(), Value::from(n));
            }
            if let Some(n) = i.actual {
                m.insert("actual".into(), Value::from(n));
            }
            Value::Object(m)
        };
        let mut out = json!({
            "parseMs": self.parse_ms,
            "paintMs": self.paint_ms,
            "warnings": self.warnings.iter().map(map_item).collect::<Vec<_>>(),
            "fontSubstitutions": self.font_substitutions.iter().map(map_item).collect::<Vec<_>>(),
            "unsupported": self.unsupported.iter().map(map_item).collect::<Vec<_>>(),
        });
        // Only present when something was repaired, so a healthy file's shell is the one upstream has.
        if !self.repairs.is_empty() {
            out["repairs"] = self
                .repairs
                .iter()
                .map(|r| json!({"part": r.part, "what": r.what, "detail": r.detail}))
                .collect();
        }
        out
    }
}

/// Bucket an open-time parser message. Placeholder / not-represented text is
/// unsupported content; everything else stays a warning under `fallback`.
pub fn open_diagnostic_code(message: &str, fallback: &'static str) -> &'static str {
    if unsupported_open_message(message) {
        "unsupported_content"
    } else {
        fallback
    }
}

fn unsupported_open_message(message: &str) -> bool {
    let l = message.to_ascii_lowercase();
    l.contains("placeholder")
        || l.contains("not represented")
        || l.contains("cannot be shown")
        || l.contains("never run")
        || l.contains("not refreshed")
        || l.contains("not editable")
}
