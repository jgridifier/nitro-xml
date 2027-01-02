// SPDX-License-Identifier: MIT
// The icon in front of a right-click menu row, by the row's id: the ribbon's own icon for the same command, so a command
// looks the same in both places. A row that is not listed has none, as in Office, where only the rows people look for do.
// A host's row (registerContextItem) has none either.
import { ICONS } from "./ribbon/icons.js";

const BY_ID = {
  "home.cut": "cut", "home.copy": "copy", "home.paste": "paste", "text.cut": "cut", "text.copy": "copy", "text.paste": "paste",
  "home.cut-slide": "cut", "home.copy-slide": "copy", "home.paste-slides": "paste",
  "home.duplicate": "duplicate", "home.delete": "trash", "home.group": "group", "home.ungroup": "ungroup",
  "home.bring-to-front": "front", "home.send-to-back": "back", "home.layout": "layout", "format.pane": "shapeStyle",
  "insert.slide": "slide", "insert.duplicate-slide": "duplicate", "home.delete-slide": "trash", "home.hide-slide": "hideSlide",
  "home.section-add": "section",
  "cells.insert-rows": "rowAdd", "cells.insert-columns": "colAdd", "cells.delete-rows": "rowDel", "cells.delete-columns": "colDel",
  "home.clear-contents": "clear", filter: "filter", sort: "sortAsc", chart: "chart", "pick-list": "validation",
  "data.sort-asc": "sortAsc", "data.sort-desc": "sortDesc", "data.sort-custom": "sortCustom",
  "data.filter-cell-value": "filter", "filter-clear-col": "filterClear", "data.filter-reapply": "filterReapply",
  "insert.chart-column": "chart",
  "review.new-comment": "commentNew", "review.new-note": "noteAdd", "review.edit-note": "noteEdit", "review.toggle-note": "noteShow",
  "format.cells": "table", "define-name": "defineName", "link-insert": "link", "link-edit": "link",
  "chart-delete": "trash", "chart-edit-title": "text", "chart-select-data": "table",
  "slicer-menu-clear": "filterClear", "slicer-menu-asc": "sortAsc", "slicer-menu-desc": "sortDesc",
  "slicer-menu-settings": "slicerSettings", "slicer-menu-delete": "trash",
  "home.paragraph": "spacing", "table-insert": "table", "table-delete": "tableDel", "tablelayout.merge": "mergeCenter", "tablelayout.split": "splitCells",
  "tablelayout.col-left": "colAdd", "tablelayout.col-right": "colAdd", "tablelayout.row-above": "rowAdd", "tablelayout.row-below": "rowAdd",
  "tablelayout.delete-column": "colDel", "tablelayout.delete-row": "rowDel", "tablelayout.delete-table": "tableDel",
  "picture.change": "picture", "picture.crop": "crop", "picture.reset": "undo", "format.alt-text": "altText", "picture.delete": "trash",
};

/** The ribbon icon of a menu row, as an `<svg>` element, or null. */
export function menuIcon(id) {
  const body = id && ICONS[BY_ID[id]];
  if (!body) return null;
  const t = document.createElement("template");
  t.innerHTML = `<svg class="ci" viewBox="0 0 24 24" aria-hidden="true" focusable="false">${body}</svg>`;
  return t.content.firstElementChild;
}

/** Every id with an icon and the icon's name, for the test that each one is in the icon set. */
export const MENU_ICONS = BY_ID;
