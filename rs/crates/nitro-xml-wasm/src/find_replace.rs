// SPDX-License-Identifier: MIT
//! Find & Replace for Excel, PowerPoint and Word (shell ops `fr-xlsx-find`, `fr-xlsx-replace`, `fr-pptx-find`,
//! `fr-pptx-replace`, `fr-docx-find`, `fr-docx-replace`). The scan runs here, in the engine, so the loader never walks the DOM. Every argument
//! is required and typed: a missing, extra or wrong-typed field is refused with `bad_argument`, never
//! defaulted. Replace is one undo step.

use nitro_xml_docx::edit::find as docx_find;
use nitro_xml_pptx::edit::find::{find_text, MatchAt, TextQuery, NOTES_TARGET};
use nitro_xml_xlsx::editor::SelectionTarget;
use nitro_xml_xlsx::find::{find_cells, step_from, FindHit, FindScope, FindSpec, LookIn};
use nitro_xml_xlsx::format_address;
use nitro_xml_xlsx::model::CellAddress;
use nitro_xml_xlsx::view::sheets_ref::AllSheetsRef;
use serde_json::{json, Map, Value};
use wasm_bindgen::JsValue;

use crate::handle::{Handle, OoxmlError};
use crate::pptx::process_frame as pptx_frame;
use crate::shell::FindMatch;

/// `(code, message)`, turned into an `OoxmlError` at the shell-op boundary.
type FrErr = (&'static str, String);

/// Rows listed by Find All. The count (`total`) is always the full number.
const LIST_CAP: usize = 5_000;
/// Replaced cells up to this many are synced to the viewer one by one; more resync the whole model.
const SYNC_CELLS: usize = 4_096;

fn bad(msg: impl Into<String>) -> FrErr {
    ("bad_argument", msg.into())
}

/// A JSON object whose keys are exactly `keys` (each required).
struct Args(Map<String, Value>);

impl Args {
    fn parse(arg: &str, op: &str, keys: &[&str]) -> Result<Self, FrErr> {
        let v: Value =
            serde_json::from_str(arg).map_err(|e| bad(format!("{op}: not valid JSON: {e}")))?;
        let Value::Object(m) = v else {
            return Err(bad(format!("{op}: expected a JSON object")));
        };
        if let Some(k) = m.keys().find(|k| !keys.contains(&k.as_str())) {
            return Err(bad(format!("{op}: unknown field `{k}`")));
        }
        if let Some(k) = keys.iter().find(|k| !m.contains_key(**k)) {
            return Err(bad(format!("{op}: missing field `{k}`")));
        }
        Ok(Self(m))
    }
    fn string(&self, k: &str) -> Result<&str, FrErr> {
        self.0[k]
            .as_str()
            .ok_or_else(|| bad(format!("`{k}` must be a string")))
    }
    fn query(&self) -> Result<&str, FrErr> {
        let q = self.string("query")?;
        if q.is_empty() {
            return Err(bad("`query` must not be empty"));
        }
        if q.contains('\n') {
            return Err(bad("`query` must be a single line"));
        }
        Ok(q)
    }
    fn flag(&self, k: &str) -> Result<bool, FrErr> {
        self.0[k]
            .as_bool()
            .ok_or_else(|| bad(format!("`{k}` must be true or false")))
    }
    fn choice(&self, k: &str, allowed: &[&'static str]) -> Result<&'static str, FrErr> {
        let s = self.string(k)?;
        allowed
            .iter()
            .copied()
            .find(|a| *a == s)
            .ok_or_else(|| bad(format!("`{k}` must be one of {}", allowed.join(", "))))
    }
    /// A required key whose value is `null` or an object.
    fn target(&self, k: &str, fields: &[&str]) -> Result<Option<Map<String, Value>>, FrErr> {
        match &self.0[k] {
            Value::Null => Ok(None),
            Value::Object(m) => {
                if let Some(f) = fields.iter().find(|f| !m.contains_key(**f)) {
                    return Err(bad(format!("`{k}` is missing `{f}`")));
                }
                if let Some(x) = m.keys().find(|x| !fields.contains(&x.as_str())) {
                    return Err(bad(format!("`{k}` has unknown field `{x}`")));
                }
                Ok(Some(m.clone()))
            }
            _ => Err(bad(format!("`{k}` must be null or an object"))),
        }
    }
}

fn num(m: &Map<String, Value>, k: &str) -> Result<u32, FrErr> {
    m[k].as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| bad(format!("`{k}` must be a non-negative integer")))
}

const XLSX_SPEC: [&str; 6] = [
    "query",
    "scope",
    "lookIn",
    "order",
    "matchCase",
    "matchEntire",
];

fn xlsx_spec(a: &Args, active: usize) -> Result<FindSpec, FrErr> {
    Ok(FindSpec {
        query: a.query()?.to_owned(),
        scope: match a.choice("scope", &["sheet", "workbook"])? {
            "sheet" => FindScope::Sheet(active),
            _ => FindScope::Workbook,
        },
        look_in: match a.choice("lookIn", &["values", "formulas"])? {
            "values" => LookIn::Values,
            _ => LookIn::Formulas,
        },
        by_columns: a.choice("order", &["rows", "columns"])? == "columns",
        match_case: a.flag("matchCase")?,
        match_entire: a.flag("matchEntire")?,
    })
}

fn hit_json(h: &FindHit, names: &[String]) -> Value {
    json!({
        "sheet": h.sheet,
        "sheetName": names.get(h.sheet as usize),
        "row": h.row,
        "col": h.col,
        "ref": format_address(&CellAddress { row: h.row, col: h.col }),
        "text": h.text,
        "formula": h.formula,
    })
}

impl crate::xlsx::XlsxState {
    /// The hits of `spec` over the live edit session, the sheet names, and where the selection is.
    fn fr_hits(
        &mut self,
        bytes: &[u8],
        spec: &FindSpec,
    ) -> Result<(Vec<FindHit>, Vec<String>, SelectionTarget), FrErr> {
        self.ensure_edit(bytes).map_err(|e| ("open_failed", e))?;
        let from = self.selection_target();
        let edit = self
            .edit
            .as_ref()
            .ok_or(("no_document", "no edit session".to_owned()))?;
        let host = edit.host();
        let hits = find_cells(&host.workbook, AllSheetsRef::Dense(&host.sheets), spec);
        let names = host
            .workbook
            .sheets
            .iter()
            .map(|s| s.name.clone())
            .collect();
        Ok((hits, names, from))
    }

    /// `fr-xlsx-find`: `all` lists the hits (at most [`LIST_CAP`]); `next` / `prev` name the one after /
    /// before the selection, wrapping.
    fn fr_find(&mut self, bytes: &[u8], arg: &str) -> Result<Value, FrErr> {
        let mut keys = XLSX_SPEC.to_vec();
        keys.push("action");
        let a = Args::parse(arg, "fr-xlsx-find", &keys)?;
        let action = a.choice("action", &["all", "next", "prev"])?;
        let spec = xlsx_spec(&a, self.active)?;
        let (hits, names, from) = self.fr_hits(bytes, &spec)?;
        Ok(if action == "all" {
            json!({
                "total": hits.len(),
                "hits": hits.iter().take(LIST_CAP).map(|h| hit_json(h, &names)).collect::<Vec<_>>(),
            })
        } else {
            let at = (from.sheet, from.row, from.col);
            let hit = step_from(&hits, at, spec.by_columns, action == "next");
            json!({ "total": hits.len(), "hit": hit.map(|h| hit_json(h, &names)) })
        })
    }

    /// `fr-xlsx-step`'s choice of cell: after / before the selection, or exactly `target`.
    fn fr_pick(&mut self, bytes: &[u8], arg: &str) -> Result<Value, FrErr> {
        let mut keys = XLSX_SPEC.to_vec();
        keys.extend(["action", "target"]);
        let a = Args::parse(arg, "fr-xlsx-step", &keys)?;
        let action = a.choice("action", &["next", "prev", "at"])?;
        let spec = xlsx_spec(&a, self.active)?;
        let target = a.target("target", &["sheet", "row", "col"])?;
        let (hits, names, from) = self.fr_hits(bytes, &spec)?;
        let hit = match (action, target) {
            ("at", Some(t)) => {
                let at = (num(&t, "sheet")?, num(&t, "row")?, num(&t, "col")?);
                hits.iter().find(|h| (h.sheet, h.row, h.col) == at)
            }
            ("at", None) => return Err(bad("`target` is required for action `at`")),
            (_, Some(_)) => return Err(bad("`target` is only for action `at`")),
            (_, None) => step_from(
                &hits,
                (from.sheet, from.row, from.col),
                spec.by_columns,
                action == "next",
            ),
        };
        Ok(json!({ "total": hits.len(), "hit": hit.map(|h| hit_json(h, &names)) }))
    }

    fn fr_replace(&mut self, bytes: &[u8], arg: &str) -> Result<Value, FrErr> {
        let mut keys = XLSX_SPEC.to_vec();
        keys.extend(["replacement", "target"]);
        let a = Args::parse(arg, "fr-xlsx-replace", &keys)?;
        let spec = xlsx_spec(&a, self.active)?;
        let with = a.string("replacement")?.to_owned();
        let only = match a.target("target", &["sheet", "row", "col"])? {
            Some(t) => Some((num(&t, "sheet")?, num(&t, "row")?, num(&t, "col")?)),
            None => None,
        };
        self.ensure_edit(bytes).map_err(|e| ("open_failed", e))?;
        let edit = self
            .edit
            .as_mut()
            .ok_or(("no_document", "no edit session".to_owned()))?;
        let report = edit
            .replace_matches(&spec, &with, only)
            .map_err(|e| ("edit_failed", e.to_string()))?;
        if report.changed.len() <= SYNC_CELLS {
            let mut by_sheet: std::collections::BTreeMap<u32, Vec<(u32, u32)>> = Default::default();
            for (s, r, c) in &report.changed {
                by_sheet.entry(*s).or_default().push((*r, *c));
            }
            for (sheet, coords) in by_sheet {
                self.sync_cells_from_edit(sheet, &coords);
            }
        } else {
            self.sync_model_from_edit();
        }
        Ok(json!({
            "replacements": report.replacements,
            "cells": report.changed.len(),
            "skippedFormulas": report.skipped_formulas,
        }))
    }
}

/// Word and PowerPoint ask the same things of a text search.
const TEXT_QUERY: [&str; 3] = ["query", "matchCase", "wholeWord"];

fn pptx_query(a: &Args) -> Result<TextQuery, FrErr> {
    Ok(TextQuery {
        query: a.query()?.to_owned(),
        match_case: a.flag("matchCase")?,
        whole_word: a.flag("wholeWord")?,
    })
}

impl crate::docx::DocxState {
    fn fr_query(a: &Args) -> Result<docx_find::TextQuery, FrErr> {
        Ok(docx_find::TextQuery {
            query: a.query()?.to_owned(),
            match_case: a.flag("matchCase")?,
            whole_word: a.flag("wholeWord")?,
        })
    }

    /// `fr-docx-find`: every match in reading order. `block` and `start` name it to `fr-docx-replace`; `bid` with the
    /// character range `from`..`to` of `chars` name it to the painted page. `next` is the first one after the caret,
    /// `here` the one the caret stands right after (where selecting a match leaves it), or null.
    pub(crate) fn fr_find(&mut self, arg: &str) -> Result<Value, FrErr> {
        let a = Args::parse(arg, "fr-docx-find", &TEXT_QUERY)?;
        let q = Self::fr_query(&a)?;
        let caret = self
            .caret_paragraph()
            .map_or((0, 0), |(bi, off, _)| (bi, off));
        let host = &self
            .edit
            .as_ref()
            .ok_or(("no_document", "no edit session".to_owned()))?
            .session
            .host;
        let hits = docx_find::find_text(host, &q);
        let mut list: Vec<Value> = Vec::with_capacity(hits.len());
        // The matches of one paragraph follow each other: its id and text are read once.
        let mut at = None;
        let (mut bid, mut text) = (String::new(), String::new());
        for h in &hits {
            if at != Some(h.index) {
                at = Some(h.index);
                bid = self.view_block_id(h.index);
                text = host
                    .block_at(h.index)
                    .map(crate::docx_edit::paragraph_text)
                    .unwrap_or_default();
            }
            let chars = |to: usize| text.get(..to).map_or(0, |t| t.chars().count());
            list.push(json!({
                "block": h.index, "start": h.start, "bid": bid,
                "from": chars(h.start), "to": chars(h.end), "chars": chars(text.len()),
            }));
        }
        // A cell paragraph is numbered after every block: its place is its table's, then its own.
        let place = |index: usize, at: usize| (host.top_level_block_of(index), index, at);
        let after = place(caret.0, caret.1);
        let next = hits.partition_point(|h| place(h.index, h.start) < after);
        let here = next
            .checked_sub(1)
            .filter(|i| (hits[*i].index, hits[*i].end) == caret);
        let next = if next < hits.len() { next } else { 0 };
        Ok(json!({ "total": list.len(), "hits": list, "next": next, "here": here }))
    }

    /// `fr-docx-replace`: every match (`target` null) or the one at `target`, as one undo step. The caret goes after
    /// the one replaced, or stays by the text it was beside. The caller redraws.
    pub(crate) fn fr_replace(&mut self, arg: &str) -> Result<Value, FrErr> {
        let mut keys = TEXT_QUERY.to_vec();
        keys.extend(["replacement", "target"]);
        let a = Args::parse(arg, "fr-docx-replace", &keys)?;
        let q = Self::fr_query(&a)?;
        let with = a.string("replacement")?;
        if with.contains(['\n', '\r']) {
            return Err(bad("`replacement` must be a single line"));
        }
        let only = match a.target("target", &["block", "start"])? {
            Some(t) => Some((num(&t, "block")? as usize, num(&t, "start")? as usize)),
            None => None,
        };
        self.stamp_track_date();
        self.typing = None;
        let edit = self
            .edit
            .as_ref()
            .ok_or(("no_document", "no edit session".to_owned()))?;
        let mut hits = docx_find::find_text(&edit.session.host, &q);
        if let Some(at) = only {
            hits.retain(|h| (h.index, h.start) == at);
        }
        if hits.is_empty() {
            return Ok(json!({ "replacements": 0, "refused": 0 }));
        }
        let mut caret = match (&only, hits.first()) {
            (Some(_), Some(h)) => (h.index, h.end),
            _ => self
                .caret_paragraph()
                .map_or((0, 0), |(bi, off, _)| (bi, off)),
        };
        let edit = self
            .edit
            .as_mut()
            .ok_or(("no_document", "no edit session".to_owned()))?;
        let label = if only.is_some() {
            "Replace"
        } else {
            "Replace All"
        };
        let (report, _) = edit
            .session
            .batch(label, |host| {
                Ok(docx_find::replace_hits(host, &hits, with, &mut caret))
            })
            .map_err(|e| ("edit_failed", e.to_string()))?;
        self.set_caret(caret.0, caret.1);
        Ok(json!({ "replacements": report.replaced, "refused": report.refused }))
    }
}

impl Handle {
    /// The Find & Replace shell ops. `None` when `op` is not one of them.
    pub(crate) fn find_replace_op(
        &mut self,
        op: &str,
        arg: &str,
    ) -> Option<Result<String, JsValue>> {
        let r = match op {
            "fr-xlsx-find" => self.fr_xlsx(arg, false),
            "fr-xlsx-replace" => self.fr_xlsx(arg, true),
            "fr-xlsx-step" => return Some(self.fr_xlsx_step(arg)),
            "fr-pptx-find" => self.fr_pptx(arg, false),
            "fr-pptx-replace" => self.fr_pptx(arg, true),
            "fr-docx-find" => self.fr_docx(arg, false),
            "fr-docx-replace" => self.fr_docx(arg, true),
            _ => return None,
        };
        Some(r.map_err(|(code, m)| JsValue::from(OoxmlError::with_code(code, m))))
    }

    fn fr_guard(&self) -> Result<(), FrErr> {
        if self.editor.read_only() {
            return Err((
                "read_only",
                "Find and Replace needs an editable document".into(),
            ));
        }
        Ok(())
    }

    fn fr_xlsx(&mut self, arg: &str, replace: bool) -> Result<String, FrErr> {
        let op = if replace {
            "fr-xlsx-replace"
        } else {
            "fr-xlsx-find"
        };
        if self.xlsx.is_none() {
            return Err(("unsupported_format", format!("{op} is for spreadsheets")));
        }
        self.fr_guard()?;
        let bytes = std::sync::Arc::clone(&self.bytes);
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or(("no_document", "not opened".to_owned()))?;
        if !replace {
            let v = xlsx.fr_find(&bytes, arg)?;
            return Ok(json!({ "v": v }).to_string());
        }
        let fr = xlsx.fr_replace(&bytes, arg)?;
        self.refresh_formula_bar();
        let mut payload: Value = serde_json::from_str(&self.chrome_payload(false))
            .map_err(|e| ("edit_failed", e.to_string()))?;
        payload["fr"] = fr;
        Ok(payload.to_string())
    }

    /// Find Next / Previous: the engine moves to the hit (switches sheet, scrolls it into view, selects
    /// the cell), the same way the viewer's own find does, then reports `{ total, hit }` under `fr`.
    fn fr_xlsx_step(&mut self, arg: &str) -> Result<String, JsValue> {
        let js = |(code, m): FrErr| JsValue::from(OoxmlError::with_code(code, m));
        if self.xlsx.is_none() {
            return Err(js((
                "unsupported_format",
                "fr-xlsx-step is for spreadsheets".into(),
            )));
        }
        self.fr_guard().map_err(js)?;
        let bytes = std::sync::Arc::clone(&self.bytes);
        let xlsx = self
            .xlsx
            .as_mut()
            .ok_or_else(|| js(("no_document", "not opened".into())))?;
        let found = xlsx.fr_pick(&bytes, arg).map_err(js)?;
        let Some(hit) = found["hit"].as_object() else {
            self.refresh_formula_bar();
            let mut payload: Value = serde_json::from_str(&self.chrome_payload(false))
                .map_err(|e| js(("edit_failed", e.to_string())))?;
            payload["fr"] = found;
            return Ok(payload.to_string());
        };
        let field = |k: &str| {
            hit[k]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| js(("edit_failed", format!("the hit has no `{k}`"))))
        };
        let at = (field("sheet")?, field("row")?, field("col")?);
        let cell = hit["ref"]
            .as_str()
            .ok_or_else(|| js(("edit_failed", "the hit has no `ref`".into())))?
            .to_owned();
        // The shell's own find-next navigates (sheet switch + scroll) to the current match.
        self.install_find_matches(vec![FindMatch {
            sheet: at.0,
            row: at.1,
            col: at.2,
            text: String::new(),
        }]);
        let moved = self.shell_action("find-next", "");
        self.shell.find.matches.clear();
        self.shell.find.index = None;
        moved?;
        let sel = self.shell_action("select", &cell)?;
        let mut payload: Value =
            serde_json::from_str(&sel).map_err(|e| js(("edit_failed", e.to_string())))?;
        payload["fr"] = found;
        Ok(payload.to_string())
    }

    fn fr_docx(&mut self, arg: &str, replace: bool) -> Result<String, FrErr> {
        let op = if replace {
            "fr-docx-replace"
        } else {
            "fr-docx-find"
        };
        self.fr_guard()?;
        let bytes = std::sync::Arc::clone(&self.bytes);
        let docx = self
            .docx
            .as_mut()
            .ok_or_else(|| ("unsupported_format", format!("{op} is for documents")))?;
        docx.ensure_edit(&bytes).map_err(|e| ("open_failed", e))?;
        if !replace {
            return Ok(json!({ "v": docx.fr_find(arg)? }).to_string());
        }
        let fr = docx.fr_replace(arg)?;
        self.refresh_office_view()
            .map_err(|_| ("edit_failed", "could not redraw the document".to_owned()))?;
        self.sync_office_tabs();
        crate::handle::process_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload: Value = serde_json::from_str(&self.chrome_payload(false))
            .map_err(|e| ("edit_failed", e.to_string()))?;
        payload["fr"] = fr;
        if let Some(k) = self.docx.as_mut().and_then(|d| d.caret_json()) {
            payload["k"] = k;
        }
        Ok(payload.to_string())
    }

    fn fr_pptx(&mut self, arg: &str, replace: bool) -> Result<String, FrErr> {
        let op = if replace {
            "fr-pptx-replace"
        } else {
            "fr-pptx-find"
        };
        if self.pptx.is_none() {
            return Err(("unsupported_format", format!("{op} is for presentations")));
        }
        self.fr_guard()?;
        let bytes = std::sync::Arc::clone(&self.bytes);
        let pptx = self
            .pptx
            .as_mut()
            .ok_or(("no_document", "not opened".to_owned()))?;
        pptx.ensure_edit(&bytes).map_err(|e| ("open_failed", e))?;
        let edit = pptx
            .edit
            .as_mut()
            .ok_or(("no_document", "no edit session".to_owned()))?;
        if !replace {
            let a = Args::parse(arg, op, &TEXT_QUERY)?;
            let q = pptx_query(&a)?;
            let hits = find_text(&edit.session.host, &q);
            let list: Vec<Value> = hits
                .iter()
                .map(|h| {
                    json!({
                        "slide": h.slide, "element": h.element, "shape": h.shape_id,
                        "start": h.start, "end": h.end, "text": h.context,
                        "notes": h.shape_id == NOTES_TARGET,
                    })
                })
                .collect();
            return Ok(json!({ "v": { "total": list.len(), "hits": list } }).to_string());
        }
        let mut keys = TEXT_QUERY.to_vec();
        keys.extend(["replacement", "target"]);
        let a = Args::parse(arg, op, &keys)?;
        let q = pptx_query(&a)?;
        let with = a.string("replacement")?.to_owned();
        let target = match a.target("target", &["slide", "shape", "start"])? {
            Some(t) => {
                let shape = t["shape"]
                    .as_str()
                    .ok_or_else(|| bad("`target.shape` must be a string"))?
                    .to_owned();
                Some((num(&t, "slide")?, shape, num(&t, "start")? as usize))
            }
            None => None,
        };
        let only: Option<MatchAt<'_>> = target.as_ref().map(|(s, id, st)| (*s, id.as_str(), *st));
        let n = edit
            .replace_text(&q, &with, only)
            .map_err(|e| ("edit_failed", e.to_string()))?;
        self.refresh_office_view()
            .map_err(|_| ("edit_failed", "could not redraw the slides".to_owned()))?;
        self.sync_office_tabs();
        pptx_frame(self);
        self.shell.touch_chrome_rest();
        let mut payload: Value = serde_json::from_str(&self.chrome_payload(false))
            .map_err(|e| ("edit_failed", e.to_string()))?;
        payload["fr"] = json!({ "replacements": n });
        Ok(payload.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_args_are_refused_not_defaulted() {
        // Catches: a missing or wrong-typed Find & Replace argument quietly becoming a default (match case off, empty query).
        let keys = TEXT_QUERY;
        let ok = r#"{"query":"a","matchCase":true,"wholeWord":false}"#;
        let a = Args::parse(ok, "t", &keys).unwrap();
        assert_eq!(pptx_query(&a).unwrap().query, "a");
        for bad in [
            "",
            "[]",
            r#"{"query":"a","matchCase":true}"#,
            r#"{"query":"a","matchCase":"yes","wholeWord":false}"#,
            r#"{"query":"a","matchCase":true,"wholeWord":false,"x":1}"#,
            r#"{"query":"","matchCase":true,"wholeWord":false}"#,
            r#"{"query":"a\nb","matchCase":true,"wholeWord":false}"#,
        ] {
            let refused = Args::parse(bad, "t", &keys).and_then(|a| pptx_query(&a).map(|_| ()));
            assert_eq!(refused.unwrap_err().0, "bad_argument", "{bad}");
        }
    }

    #[test]
    fn a_word_replace_is_one_undo_step_and_names_the_painted_text() {
        // Catches: Word having no Replace; Replace All taking many undos, or a hit naming the wrong characters.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../fixtures/generated/docx/pages_10.docx");
        let bytes = std::fs::read(path).unwrap();
        let mut state = crate::docx::DocxState::open(&bytes).unwrap();
        state.ensure_edit(&bytes).unwrap();
        let ask = |state: &mut crate::docx::DocxState, query: &str| {
            state
                .fr_find(
                    &json!({ "query": query, "matchCase": false, "wholeWord": true }).to_string(),
                )
                .unwrap()
        };
        let replace = |state: &mut crate::docx::DocxState, target: Value| {
            state.fr_replace(
                &json!({ "query": "page", "matchCase": false, "wholeWord": true, "replacement": "Leaf", "target": target })
                    .to_string(),
            )
        };
        let found = ask(&mut state, "page");
        let total = found["total"].as_u64().unwrap();
        assert!(total >= 10, "{total}");
        let first = &found["hits"][0];
        assert_eq!((&first["from"], &first["to"]), (&json!(0), &json!(4)));
        assert_eq!(first["bid"], json!(state.view_block_id(0)));
        // Replace takes a match only while it is the one selected: a caret further on is not on it.
        for (off, here) in [(3, Value::Null), (4, json!(0)), (5, Value::Null)] {
            state.set_caret(0, off);
            assert_eq!(ask(&mut state, "page")["here"], here, "caret at {off}");
        }
        state.set_caret(0, 0);

        // One at a time, then the rest; two undos bring everything back.
        let one = replace(
            &mut state,
            json!({ "block": first["block"], "start": first["start"] }),
        );
        assert_eq!(one.unwrap()["replacements"], json!(1));
        // The caret is after the new word, so the next match is the next one down.
        assert_eq!(state.caret_paragraph().map(|c| (c.0, c.1)), Some((0, 4)));
        let left = ask(&mut state, "page");
        assert_eq!(
            (&left["total"], &left["next"]),
            (&json!(total - 1), &json!(0))
        );
        assert_eq!(
            replace(&mut state, Value::Null).unwrap()["replacements"],
            json!(total - 1)
        );
        assert_eq!(ask(&mut state, "leaf")["total"], json!(total));
        assert!(state.refresh_view(&bytes).is_ok());
        let undo = |state: &mut crate::docx::DocxState| {
            state.edit.as_mut().unwrap().session.undo().unwrap()
        };
        assert!(undo(&mut state).is_some());
        assert_eq!(ask(&mut state, "leaf")["total"], json!(1));
        assert!(undo(&mut state).is_some());
        assert_eq!(ask(&mut state, "page")["hits"], found["hits"]);
        // A target that is no match any more is left alone.
        let stale = replace(&mut state, json!({ "block": 0, "start": 1 })).unwrap();
        assert_eq!(stale["replacements"], json!(0));
    }
}
