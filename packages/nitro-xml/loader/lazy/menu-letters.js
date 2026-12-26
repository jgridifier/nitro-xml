// SPDX-License-Identifier: MIT
// Letters in menus, as in Office: with a menu open, the letter of one row runs it, and a letter that several rows share moves
// between them. Shared by the right-click menus (ctxmenu.js, ribbon/sheet-tabs.js) and the ribbon's menus (ribbon/keytips.js,
// where each row has its own key tip and this is only the way to step to a row by the start of its name).
// Pure functions over buttons, so a node test drives them without a browser.

/**
 * Office's access letters for right-click rows, by label (a trailing "…" is dropped). Cut is T, so C is Copy alone. A row that
 * is not here answers to the first letter of its label.
 */
const ACCESS = {
  Cut: "T",
  "Paste Special": "S",
  // Excel's cell, row and column menus.
  "Clear Contents": "N",
  Filter: "E",
  Sort: "O",
  "Filter by Selected Cell's Value": "V",
  "Sort A to Z": "S",
  "Sort Z to A": "O",
  "Custom Sort": "U",
  "Insert Chart": "H",
  "New Comment": "M",
  "Delete Comment": "M",
  "Insert Note": "N",
  "Delete Note": "M",
  "Show/Hide Note": "H",
  "Format Cells": "F",
  "Pick From Drop-down List": "K",
  "Define Name": "A",
  "Edit Link": "H",
  "Column Width": "W",
  // PowerPoint's shape and slide menus.
  "Edit Text": "X",
  "Bring to Front": "R",
  "Send to Back": "K",
  Duplicate: "A",
  "Duplicate Slide": "A",
};

/** The first letter or digit of a label, upper case ("" when it has none). */
export const firstLetter = (label) => (/[\p{L}\p{N}]/u.exec(label)?.[0] || "").toUpperCase();
/** The letter a right-click row answers to. */
export const accessLetter = (label) => ACCESS[label.replace(/\s*(…|\.\.\.)\s*$/, "").trim()] || firstLetter(label);

/** The letter or digit a key press types, upper case, or "" (a chord, an arrow, Space, a dead key, text being composed). */
export const typedLetter = (e) => (!e.ctrlKey && !e.metaKey && !e.altKey && !e.isComposing && /^[\p{L}\p{N}]$/u.test(e.key) ? e.key.toUpperCase() : "");

const off = (row) => !!row.disabled || row.getAttribute("aria-disabled") === "true";

/** The enabled row a letter goes to when it is not run: the next one after `at` that `letterOf` gives `ch`, or null. */
export function nextRow(rows, ch, at, letterOf) {
  const hits = rows.filter((r) => !off(r) && letterOf(r) === ch);
  return hits.find((r) => rows.indexOf(r) > rows.indexOf(at)) || hits[0] || null;
}

/**
 * A key press in a right-click menu: runs the one enabled row with that letter (a submenu row opens), or moves to the next of
 * several. True when the key was a letter, whether or not a row has it: a letter never reaches the document behind a menu.
 * @param {{ key: string }} e
 * @param {HTMLElement[]} rows the menu's rows, in order
 * @param {Element | null} at the focused row
 */
export function letterKey(e, rows, at) {
  const ch = typedLetter(e);
  if (!ch) return false;
  const letterOf = (r) => accessLetter(r.textContent);
  const to = nextRow(rows, ch, at, letterOf);
  if (to && rows.filter((r) => !off(r) && letterOf(r) === ch).length === 1) to.click();
  else if (to) to.focus();
  return true;
}
