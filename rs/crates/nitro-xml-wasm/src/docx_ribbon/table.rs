// SPDX-License-Identifier: MIT
//! The Table Design and Table Layout tab.

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::OfficeEffect;

pub(super) const ITEMS: &[Item] = &[];

impl DocxState {
    pub(super) fn table_command(
        &mut self,
        _name: &str,
        _arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        None
    }

    pub(super) fn table_state(&self) -> String {
        String::new()
    }
}
