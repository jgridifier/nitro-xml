// SPDX-License-Identifier: MIT
//! The Table Design and Table Layout tabs, on the cells the selection covers or the one the caret is in. The commands are
//! the docx crate's (`nitro_xml_docx::edit::table_format`).

use nitro_xml_docx::edit::home::{theme_palette, Color, Pos};
use nitro_xml_docx::edit::host::DocxHost;
use nitro_xml_docx::edit::table_format::{state, Cells, Command};
use nitro_xml_docx::table_style_gallery;
use serde_json::{json, Value};

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::{esc, OfficeEffect};

pub(super) const ITEMS: &[Item] = &[
    ("tablelayout.merge", "Merge Cells"),
    ("tablelayout.split", "Split Cells"),
    ("tablelayout.split-table", "Split Table"),
    ("tablelayout.align", "Cell Alignment"),
    ("tablelayout.height", "Row Height"),
    ("tablelayout.width", "Column Width"),
    ("tablelayout.distribute-rows", "Distribute Rows"),
    ("tablelayout.distribute-columns", "Distribute Columns"),
    ("tablelayout.autofit", "AutoFit"),
    ("tablelayout.cell-margins", "Cell Margins"),
    ("tablelayout.position", "Table Alignment"),
    ("tablelayout.sort", "Sort"),
    ("tablelayout.repeat-header", "Repeat Header Rows"),
    ("tablelayout.to-text", "Convert to Text"),
    ("tabledesign.header-row", "Header Row"),
    ("tabledesign.total-row", "Total Row"),
    ("tabledesign.banded-rows", "Banded Rows"),
    ("tabledesign.first-column", "First Column"),
    ("tabledesign.last-column", "Last Column"),
    ("tabledesign.banded-columns", "Banded Columns"),
    ("tabledesign.style", "Table Styles"),
    ("tabledesign.shading", "Shading"),
    ("tabledesign.borders", "Borders"),
];

impl DocxState {
    pub(super) fn table_command(
        &mut self,
        name: &str,
        arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        self.table_on(name, arg, None)
    }

    /// A command of the two tabs on the selected cells. `None` for a command that is not theirs.
    pub(super) fn table_on(
        &mut self,
        name: &str,
        arg: Option<&str>,
        selection: Option<(Pos, Pos)>,
    ) -> Option<Result<OfficeEffect, String>> {
        if !name.starts_with("tablelayout.") && !name.starts_with("tabledesign.") {
            return None;
        }
        let theme = self.session.model.theme.as_ref();
        let command = if name == "tabledesign.shading" {
            match arg.filter(|a| *a != "none") {
                None => Ok(Command::Shading(None)),
                Some(color) => Color::parse(color, theme)
                    .map(|c| Command::Shading(Some(format!("#{}", c.hex)))),
            }
        } else {
            Command::parse(name, arg, self.column_width())?
        };
        let command = match command {
            Ok(command) => command,
            Err(e) => return Some(Err(e)),
        };
        let define = match &command {
            Command::Style(Some(id)) => match self.table_style_op(id) {
                Ok(define) => define,
                Err(e) => return Some(Err(e)),
            },
            _ => None,
        };
        let caret = self.caret_paragraph().map(|(bi, off, _)| (bi, off))?;
        let (a, b) = selection.unwrap_or((caret, caret));
        let edit = self.edit.as_mut()?;
        let Some(at) = Cells::between(&edit.session.host, a, b) else {
            return Some(Err(
                "table_cell_not_found: the caret is not in a table".to_string()
            ));
        };
        let mut target = None;
        let done = edit
            .session
            .batch(command.label(), |host: &mut DocxHost| {
                target = command.apply(host, at)?;
                host.package_ops.extend(define.iter().cloned());
                Ok(())
            })
            .map_err(crate::docx_edit::edit_err);
        if let Err(e) = done {
            return Some(Err(e));
        }
        let host = &self.edit.as_ref()?.session.host;
        if let Some(p) = target {
            self.set_caret(p, 0);
        } else if host.cell_path(caret.0).is_some() {
            self.set_caret(caret.0, caret.1);
        } else if let Some((p, off)) = self.beside_table(at.block) {
            self.set_caret(p, off);
        }
        Some(Ok(OfficeEffect::Applied))
    }

    /// The package op that defines a built-in style the document does not have yet.
    pub(super) fn table_style_op(&self, id: &str) -> Result<Option<Value>, String> {
        if self.has_table_style(id) {
            return Ok(None);
        }
        let colors = theme_palette(self.session.model.theme.as_ref()).unwrap_or_default();
        if table_style_gallery::style_xml(id, &colors).is_none() {
            return Err(format!(
                "table_style_unknown: \"{id}\" is not a table style of this document or of Word"
            ));
        }
        Ok(Some(
            json!({ "op": "tableStyle", "id": id, "colors": colors }),
        ))
    }

    fn has_table_style(&self, id: &str) -> bool {
        let styles = self.session.model.table_styles.as_ref();
        styles.and_then(|c| c.get("styles")?.get(id)).is_some()
    }

    /// The Table Styles gallery: Word's built-in styles as sample tables in the document's colours.
    pub fn table_styles_json(&self) -> Value {
        let colors = theme_palette(self.session.model.theme.as_ref()).unwrap_or_default();
        table_style_gallery::gallery_json(&colors)
    }

    /// What the tabs show for the caret's cell; nothing outside a table. `data-pthr` and the like are the Table Style
    /// Options, `data-ptch` / `data-ptcw` the row height and column width in inches, `data-ptal` the alignment,
    /// `data-ptcm` the cell margins, `data-pspan` what the cell covers (columns x rows). PowerPoint's chrome has the same names.
    pub(super) fn table_state(&self) -> String {
        let shown = self
            .edit
            .as_ref()
            .and_then(|e| state(&e.session.host, e.caret().block_index));
        let Some(s) = shown else {
            return String::new();
        };
        let on = |key: &str| u8::from(s[key] == json!(true));
        let text = |key: &str| s[key].as_str().unwrap_or("").to_owned();
        let size = |key: &str| s[key].as_f64().map_or(String::new(), |n| n.to_string());
        let margins: Vec<String> = s["cellMargins"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Value::to_string)
            .map(|n| n.trim_end_matches(".0").to_owned())
            .collect();
        let valign = match s["valign"].as_str() {
            Some("center") => "middle",
            Some("bottom") => "bottom",
            _ => "top",
        };
        format!(
            "<span hidden data-pformat data-pthr=\"{}\" data-pttr=\"{}\" data-ptbr=\"{}\" data-ptfc=\"{}\" data-ptlc=\"{}\" \
             data-ptbc=\"{}\" data-pthead=\"{}\" data-ptch=\"{}\" data-ptcw=\"{}\" data-ptal=\"{valign}-{}\" data-ptcm=\"{}\" \
             data-ptpos=\"{}\" data-pspan=\"{}x{}\" data-ptstyle=\"{}\"></span>",
            on("headerRow"),
            on("totalRow"),
            on("bandedRows"),
            on("firstColumn"),
            on("lastColumn"),
            on("bandedColumns"),
            on("header"),
            size("height"),
            size("width"),
            esc(&text("align")),
            margins.join(","),
            esc(&text("position")),
            // A cell that covers one is split into two columns unless they type another number.
            if on("merged") == 1 { s["span"].clone() } else { json!(2) },
            s["covers"],
            esc(&text("style")),
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::docx::DocxState;

    const NOTES: &[u8] = include_bytes!("../../../../../demo/samples/notes.docx");

    fn run(s: &mut DocxState, id: &str) {
        s.dispatch_chrome(id)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        s.refresh_view(NOTES).expect("refresh");
    }

    fn table(s: &DocxState) -> serde_json::Value {
        let blocks = &s.session.model.blocks;
        let t = blocks.iter().find(|b| b["type"] == "table");
        t.expect("table").clone()
    }

    #[test]
    fn table_tabs_change_the_table_on_screen_and_in_the_file() {
        // Catches: a table style whose definition never reaches the saved file (Word shows a plain table), a tab showing the wrong cell's sizes, or undo leaving the style behind.
        let mut s = DocxState::open(NOTES).expect("open");
        s.ensure_edit(NOTES).expect("edit");
        run(&mut s, "insert.table=3x3");
        run(&mut s, "tabledesign.style=GridTable4-Accent1");
        run(&mut s, "tablelayout.height=0.5");
        run(&mut s, "tablelayout.align=middle-center");
        run(&mut s, "tabledesign.total-row");
        let state = s.table_state();
        for part in [
            "data-ptch=\"0.5\"",
            "data-ptal=\"middle-center\"",
            "data-ptcm=\"0,0.08,0,0.08\"",
            "data-pttr=\"1\"",
            "data-ptstyle=\"GridTable4-Accent1\"",
        ] {
            assert!(state.contains(part), "{part} not in {state}");
        }
        assert_eq!(table(&s)["style"], "GridTable4-Accent1");
        assert!(s.has_table_style("GridTable4-Accent1"));
        assert!(s.has_table_style("TableNormal"));
        run(&mut s, "tablelayout.split=2x1");
        assert_eq!(table(&s)["rows"][0].as_array().unwrap().len(), 4);
        for _ in 0..6 {
            run(&mut s, "edit.undo");
        }
        assert!(!s.has_table_style("GridTable4-Accent1"));
        assert!(s.table_state().is_empty() || !s.table_state().contains("GridTable4"));
        let e = s
            .dispatch_chrome("tablelayout.merge")
            .expect_err("no table");
        assert!(e.starts_with("table_"), "{e}");
    }
}
