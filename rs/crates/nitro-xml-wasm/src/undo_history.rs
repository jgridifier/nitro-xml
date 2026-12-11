// SPDX-License-Identifier: MIT
//! The Undo and Redo lists (#1262, #1285). Two ops share this file:
//!
//! - `host-undo-history` reads the lists: `{"undo": [{"label"}], "redo": [{"label"}]}`, newest first, each label in
//!   the app's words (Excel's or PowerPoint's). It writes nothing, so it does not count toward the dirty state.
//! - the chrome commands `edit.undo-n:<N>` and `edit.redo-n:<N>` take N steps as one operation: N engine undos, then
//!   one repaint and one chrome update. A step that fails stops the run; the steps already taken stay taken, the
//!   one that failed stays where it was, and the refusal reaches the host as an error naming how far it got.

use serde_json::json;
use wasm_bindgen::JsValue;

use crate::handle::{process_frame, Handle, OoxmlError};

/// Most steps one `edit.undo-n:` or `edit.redo-n:` command takes: the engine's history limit.
const MAX_STEPS: usize = 100;

/// A run of undo or redo steps that did not finish.
pub(crate) enum StepsError {
    /// Step `done + 1` of `steps` failed with `message`; the first `done` stand.
    Stopped {
        redo: bool,
        done: usize,
        steps: usize,
        message: String,
    },
    /// The run could not start, or its repaint failed.
    Other(JsValue),
}

impl From<StepsError> for JsValue {
    fn from(e: StepsError) -> JsValue {
        match e {
            StepsError::Stopped {
                redo,
                done,
                steps,
                message,
            } => {
                let verb = if redo { "Redo" } else { "Undo" };
                JsValue::from(OoxmlError::with_code(
                    if redo { "redo_failed" } else { "undo_failed" },
                    format!(
                        "{verb} stopped after {done} of {steps} steps: {message}. The steps before it are {}; the rest of the list is unchanged.",
                        if redo { "redone" } else { "undone" }
                    ),
                ))
            }
            StepsError::Other(e) => e,
        }
    }
}

/// `edit.undo-n:3` is three undos, `edit.redo-n:2` two redos; any other id is not a history run (`None`).
/// A count that is not a whole number from 1 up to the history limit is refused.
pub(crate) fn history_run(id: &str) -> Result<Option<(bool, usize)>, JsValue> {
    let (redo, count) = if let Some(n) = id.strip_prefix("edit.undo-n:") {
        (false, n)
    } else if let Some(n) = id.strip_prefix("edit.redo-n:") {
        (true, n)
    } else {
        return Ok(None);
    };
    match count.parse::<usize>() {
        Ok(n) if (1..=MAX_STEPS).contains(&n) => Ok(Some((redo, n))),
        _ => Err(JsValue::from(OoxmlError::with_code(
            "bad_argument",
            format!("`{id}`: the number of steps must be a whole number from 1 to {MAX_STEPS}"),
        ))),
    }
}

fn open_failed(e: String) -> StepsError {
    StepsError::Other(JsValue::from(OoxmlError::with_code("open_failed", e)))
}

impl Handle {
    /// `host-undo-history`: the lists, newest first. A document with no edit session yet has done nothing to list.
    pub(crate) fn undo_history_op(&self) -> Result<String, JsValue> {
        let lists = if let Some(x) = self.xlsx.as_ref() {
            x.edit.as_ref().map(|e| e.history_labels())
        } else if let Some(p) = self.pptx.as_ref() {
            p.edit.as_ref().map(|e| e.history_labels())
        } else if self.docx.is_some() {
            return Err(JsValue::from(OoxmlError::with_code(
                "unsupported",
                "undo lists are for spreadsheets and presentations",
            )));
        } else {
            return Err(JsValue::from(OoxmlError::with_code(
                "no_document",
                "not opened",
            )));
        };
        let (undo, redo) = match lists {
            Some(read) => read.map_err(|e| {
                JsValue::from(OoxmlError::with_code("undo_history_failed", e.to_string()))
            })?,
            None => (Vec::new(), Vec::new()),
        };
        let entries = |labels: Vec<String>| -> Vec<serde_json::Value> {
            labels.into_iter().map(|l| json!({ "label": l })).collect()
        };
        Ok(json!({ "undo": entries(undo), "redo": entries(redo) }).to_string())
    }

    /// Take `steps` undos (or redos) as one operation: every step through the engine's own command, then one
    /// repaint and one chrome update. Returns the chrome payload.
    pub(crate) fn run_history_steps(
        &mut self,
        redo: bool,
        steps: usize,
    ) -> Result<String, StepsError> {
        let id = if redo { "edit.redo" } else { "edit.undo" };
        if self.editor.read_only() {
            return Err(StepsError::Other(JsValue::from(OoxmlError::with_code(
                "read_only",
                "The document is read-only; there is nothing to undo or redo.",
            ))));
        }
        let mut done = 0;
        let mut stopped = None;
        if let Some(xlsx) = self.xlsx.as_mut() {
            xlsx.ensure_edit(&self.bytes).map_err(open_failed)?;
            for _ in 0..steps {
                match xlsx.dispatch_chrome(id) {
                    Ok(_) => done += 1,
                    Err(message) => {
                        stopped = Some(message);
                        break;
                    }
                }
            }
            if done > 0 {
                self.refresh_xlsx_tabs();
            }
        } else if let Some(pptx) = self.pptx.as_mut() {
            pptx.ensure_edit(&self.bytes).map_err(open_failed)?;
            for _ in 0..steps {
                match pptx.dispatch_chrome(id) {
                    Ok(_) => done += 1,
                    Err(message) => {
                        stopped = Some(message);
                        break;
                    }
                }
            }
            if done > 0 {
                self.refresh_office_view().map_err(StepsError::Other)?;
                self.sync_office_tabs();
            }
        } else {
            return Err(StepsError::Other(JsValue::from(OoxmlError::with_code(
                "unsupported",
                "undo lists are for spreadsheets and presentations",
            ))));
        }
        // One repaint and one chrome update for the whole run, also for one that stopped part way.
        process_frame(self);
        self.shell.touch_chrome_rest();
        match stopped {
            Some(message) => Err(StepsError::Stopped {
                redo,
                done,
                steps,
                message,
            }),
            None => Ok(self.chrome_payload(false)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(rel: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join(rel);
        std::fs::read(&path).expect("fixture")
    }

    fn labels(h: &Handle) -> (Vec<String>, Vec<String>) {
        let v: serde_json::Value =
            serde_json::from_str(&h.undo_history_op().unwrap_or_else(|_| panic!("list"))).unwrap();
        let col = |k: &str| -> Vec<String> {
            v[k].as_array()
                .unwrap()
                .iter()
                .map(|e| e["label"].as_str().unwrap().to_owned())
                .collect()
        };
        (col("undo"), col("redo"))
    }

    fn xlsx_with_three_steps() -> Handle {
        let mut h = Handle::new(fixture("fixtures/generated/xlsx/cells_1k.xlsx"));
        h.open_document("cells_1k.xlsx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        for spec in [
            r#"{"command":"setCellInput","sheet":0,"row":0,"col":0,"text":"typed"}"#,
            r#"{"command":"insertRows","sheet":0,"at":5,"count":1}"#,
            r#"{"command":"setColumnWidth","sheet":0,"cols":[1],"width":22.4}"#,
        ] {
            h.apply_edit(spec).unwrap_or_else(|_| panic!("edit {spec}"));
        }
        h
    }

    #[test]
    fn catches_undo_n_taking_the_wrong_steps_or_scrambling_the_redo_list() {
        // Catches: an N-step undo that undoes the oldest steps instead of the newest N, or that leaves the redo list
        // out of order, so Redo brings back a different step than the one just undone.
        let mut h = xlsx_with_three_steps();
        let (undo, redo) = labels(&h);
        assert_eq!(
            undo,
            ["Column Width", "Insert Rows", "Typing 'typed' in A1"]
        );
        assert!(redo.is_empty());
        h.run_history_steps(false, 2)
            .unwrap_or_else(|_| panic!("undo 2"));
        let (undo, redo) = labels(&h);
        assert_eq!(undo, ["Typing 'typed' in A1"]);
        assert_eq!(redo, ["Insert Rows", "Column Width"]);
        h.run_history_steps(true, 1)
            .unwrap_or_else(|_| panic!("redo 1"));
        let (undo, redo) = labels(&h);
        assert_eq!(undo, ["Insert Rows", "Typing 'typed' in A1"]);
        assert_eq!(redo, ["Column Width"]);
    }

    #[test]
    fn catches_a_failed_step_dropping_the_steps_already_undone_or_the_failed_one() {
        // Catches: an N-step undo that, when step 2 cannot be restored, swallows the error, rolls back the step it
        // already took, or loses the failed step from the list, leaving the lists out of step with the document.
        use nitro_xml::opc::edit::{
            ChangeKind, ChangeSet, HistoryEntry, HistoryStep, HostSnapshot,
        };
        let mut h = Handle::new(fixture("demo/samples/deck.pptx"));
        h.open_document("deck.pptx").expect("open");
        h.load_editor_chrome();
        h.set_read_only(false);
        let bytes = h.bytes.clone();
        let pptx = h.pptx.as_mut().expect("pptx");
        pptx.ensure_edit(&bytes).expect("edit session");
        pptx.selected_ids = vec!["ppt/slides/slide1.xml-shape-0".to_owned()];
        pptx.dispatch_chrome("home.delete").expect("delete");
        // An unrestorable step between the newest step and an older real one.
        let session = &mut pptx.edit.as_mut().expect("edit").session;
        let real = session.history.done().len();
        assert_eq!(real, 1);
        session.history.push(HistoryStep {
            label: "Move Object".into(),
            structural: false,
            entries: vec![HistoryEntry {
                before: HostSnapshot::bytes(Vec::new()),
                after: HostSnapshot::bytes(Vec::new()),
            }],
            change: ChangeSet::new(ChangeKind::Cells, "Move Object"),
        });
        pptx.selected_ids = vec!["ppt/slides/slide1.xml-shape-1".to_owned()];
        pptx.dispatch_chrome("home.delete").expect("second delete");
        let before = labels(&h);
        assert_eq!(before.0, ["Delete", "Move Object", "Delete"]);
        match h.run_history_steps(false, 3) {
            Err(StepsError::Stopped { done, steps, .. }) => assert_eq!((done, steps), (1, 3)),
            Err(StepsError::Other(_)) => panic!("expected the run to stop part way"),
            Ok(_) => panic!("a step that cannot be restored must fail the run"),
        }
        let (undo, redo) = labels(&h);
        assert_eq!(
            undo,
            ["Move Object", "Delete"],
            "the failed step stays on the undo list"
        );
        assert_eq!(
            redo,
            ["Delete"],
            "the step taken before the failure is on the redo list"
        );
    }
}
