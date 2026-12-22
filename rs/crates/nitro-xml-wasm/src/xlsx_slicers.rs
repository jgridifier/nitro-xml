// SPDX-License-Identifier: MIT
//! Slicers in the page (#1466): when their buttons are worked out again, which one is selected, and what a press on a
//! button means. The filter itself is the `setSlicerItems` edit, or the viewer's own filter where nothing can be edited.

use nitro_xml_xlsx::edit::slicers::describe;
use nitro_xml_xlsx::model::DrawingObject;
use nitro_xml_xlsx::render::SlicerPaint;
use nitro_xml_xlsx::slicer::{table_of, Slicer};
use nitro_xml_xlsx::view::sheets_ref::AllSheetsRef;
use serde_json::{json, Value};

use crate::xlsx::XlsxState;

impl XlsxState {
    fn all_sheets(&self) -> AllSheetsRef<'_> {
        match &self.edit {
            Some(edit) => AllSheetsRef::Dense(&edit.host().sheets),
            None => AllSheetsRef::Sparse(&self.sheets),
        }
    }

    /// The slicers drawn on the sheet shown.
    fn slicers_here(&self) -> Vec<&Slicer> {
        let drawings = self
            .sheet_ref(self.active)
            .map_or(&[][..], |s| &s.drawings[..]);
        drawings
            .iter()
            .filter_map(|d| match d {
                DrawingObject::Slicer(s) => Some(&**s),
                _ => None,
            })
            .collect()
    }

    /// Before a frame: the buttons of the slicers on the sheet shown, unless they still hold.
    pub(crate) fn ensure_slicers(&mut self, bytes: &[u8]) {
        if self.slicers_for == Some(self.active) {
            return;
        }
        if self.slicers_here().is_empty() {
            if !self.slicers.buttons.is_empty() {
                self.slicers.buttons.clear();
            }
            self.slicers_for = Some(self.active);
            return;
        }
        // The buttons are every value of a column: a viewer that holds only the rows in view reads the rest.
        if self.edit.is_none() && self.lazy.is_some() && self.materialise_full(bytes).is_err() {
            return;
        }
        let paint = {
            let workbook = match &self.edit {
                Some(edit) => &edit.host().workbook,
                None => &self.workbook,
            };
            self.sheet_ref(self.active)
                .map(|sheet| SlicerPaint::of(workbook, sheet, self.all_sheets()))
        };
        self.slicers.buttons = paint.unwrap_or_default().buttons;
        self.slicers_for = Some(self.active);
    }

    /// Cells of `sheet` were edited (every formula too when none is named): the buttons hold unless they read them.
    pub(crate) fn slicers_after_cells(&mut self, sheet: u32, coords: &[(u32, u32)]) {
        if self.slicers_for.is_none() || self.slicers.buttons.is_empty() {
            return;
        }
        let all = self.all_sheets();
        let read = self.slicers_here().into_iter().any(|s| {
            let Some((index, _, table, _)) = table_of(all, s) else {
                return true;
            };
            let formulas = self.slicers.buttons.get(&s.name).is_none_or(|b| b.formulas);
            formulas
                || index as u32 == sheet
                    && (coords.is_empty() || coords.iter().any(|(r, c)| table.contains(*r, *c)))
        });
        if read {
            self.slicers_for = None;
        }
    }

    /// The selected slicer, when what is selected is one.
    pub(crate) fn selected_slicer(&self) -> Option<&Slicer> {
        self.edit
            .as_ref()?
            .host()
            .slicer_by_id(self.selected_chart?)
    }

    /// A new slicer is selected, as a new chart is.
    pub(crate) fn select_new_slicer(&mut self) {
        self.selected_chart = self.edit.as_ref().and_then(|e| {
            let host = e.host();
            host.slicer_id(&host.slicers.list.last()?.name)
        });
    }

    /// What the Slicer tab shows for the selected slicer (without its buttons: there can be thousands).
    pub(crate) fn slicer_state(&self) -> String {
        let Some(edit) = &self.edit else {
            return String::new();
        };
        let state = self
            .selected_slicer()
            .and_then(|s| edit.host().slicer_settings(s));
        state.map_or_else(String::new, |v| v.to_string())
    }

    /// `xlsx-slicer`: a press on a slicer (`do`: `press`, `clear`, `multi`), how far its list is scrolled (`scroll`), or
    /// every slicer of the workbook (`list`). A press answers with the buttons that are to be on; the page applies them.
    pub(crate) fn slicer_op(&mut self, bytes: &[u8], arg: &str) -> Result<Value, String> {
        let args: Value =
            serde_json::from_str(arg).map_err(|e| format!("bad_argument: not valid JSON: {e}"))?;
        let what = args["do"].as_str().unwrap_or("");
        if what == "list" {
            return self.slicer_list(bytes);
        }
        let name = args["name"]
            .as_str()
            .ok_or("slicer_invalid: `name` must be the slicer's name.")?
            .to_owned();
        if what == "scroll" {
            let to = args["to"].as_f64().unwrap_or(0.0).max(0.0) as i32;
            self.slicers.scroll.insert(name, to);
            return Ok(json!({}));
        }
        self.ensure_slicers(bytes);
        let Some(id) = self.slicer_number(&name) else {
            return Err(format!(
                "slicer_not_found: There is no slicer named {name} on this sheet."
            ));
        };
        if self.edit.is_some() {
            self.selected_chart = id;
        }
        if what == "select" {
            return Ok(json!({}));
        }
        if what == "multi" {
            if !self.slicers.multi.remove(&name) {
                self.slicers.multi.insert(name);
            }
            return Ok(json!({}));
        }
        let now = self.slicers.buttons.get(&name).cloned().unwrap_or_default();
        let count = now.values.len();
        let at = |k: &str| {
            args[k]
                .as_u64()
                .map(|n| n as usize)
                .filter(|n| *n < count)
                .ok_or_else(|| format!("slicer_invalid: `{k}` is not a button of {name}."))
        };
        let mut on: Vec<bool> = now.values.iter().map(|v| v.selected).collect();
        match what {
            "clear" => on.fill(true),
            "press" => {
                let to = at("at")?;
                // Shift: every button from the last one pressed; Ctrl or multi-select: that button alone changes.
                if args["from"].is_u64() {
                    let from = at("from")?;
                    on.fill(false);
                    on[from.min(to)..=from.max(to)].fill(true);
                } else if args["add"].as_bool() == Some(true) || self.slicers.multi.contains(&name)
                {
                    on[to] = !on[to];
                } else {
                    on.fill(false);
                    on[to] = true;
                }
            }
            _ => return Err("bad_argument: unknown slicer step".into()),
        }
        let all = on.iter().all(|o| *o) || !on.iter().any(|o| *o);
        let before: Vec<bool> = now.values.iter().map(|v| v.selected).collect();
        let same = if all { !now.filtered } else { on == before };
        let items: Vec<&str> = now
            .values
            .iter()
            .zip(&on)
            .filter(|(_, on)| **on)
            .map(|(v, _)| v.text.as_str())
            .collect();
        let here = self.slicers_here();
        let slicer = here.iter().find(|s| s.name == name);
        let table = slicer.and_then(|s| table_of(self.all_sheets(), s));
        Ok(json!({
            "same": same,
            "items": if all { Value::Null } else { json!(items) },
            // For the filter of a page that only shows the file.
            "table": table.map(|(sheet, _, t, col)| json!({ "sheet": sheet, "table": t.id, "colId": col })),
        }))
    }

    fn slicer_number(&self, name: &str) -> Option<Option<u32>> {
        self.slicers.buttons.get(name)?;
        Some(self.edit.as_ref().and_then(|e| e.host().slicer_id(name)))
    }

    /// Every slicer of the workbook, read without opening an edit session.
    fn slicer_list(&mut self, bytes: &[u8]) -> Result<Value, String> {
        if self.edit.is_none() {
            self.materialise_full(bytes)?;
            for i in 0..self.sheets.len() {
                self.ensure_sheet_parsed(bytes, i)?;
            }
        }
        let sheets = self.all_sheets();
        let workbook = match &self.edit {
            Some(edit) => &edit.host().workbook,
            None => &self.workbook,
        };
        let mut all = Vec::new();
        for i in 0..sheets.len() {
            for d in sheets.get(i).map_or(&[][..], |s| &s.drawings[..]) {
                if let DrawingObject::Slicer(s) = d {
                    all.extend(describe(workbook, sheets, i, s));
                }
            }
        }
        Ok(json!({ "slicers": all }))
    }
}
