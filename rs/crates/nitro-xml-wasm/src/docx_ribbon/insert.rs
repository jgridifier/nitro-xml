// SPDX-License-Identifier: MIT
//! The Insert tab.

use super::Item;
use crate::docx::DocxState;
use crate::office_edit::OfficeEffect;

pub(super) const ITEMS: &[Item] = &[];

impl DocxState {
    pub(super) fn insert_command(
        &mut self,
        _name: &str,
        _arg: Option<&str>,
    ) -> Option<Result<OfficeEffect, String>> {
        None
    }

    pub(super) fn insert_state(&self) -> String {
        String::new()
    }
}
