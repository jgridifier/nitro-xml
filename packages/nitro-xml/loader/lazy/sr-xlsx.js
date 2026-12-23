// SPDX-License-Identifier: MIT
// Excel-style speech for the grid (lazy): moving the active cell says "B3, 42, formula, merged, comment: <the note's text>";
// a multi-cell selection says "A1 to C5 selected". Values come from the painted cell (what the user sees),
// "formula" from the formula bar's content, state from the cell's own marks.
import { announce, announceMore } from "./sr-live.js";

/** What a screen reader says for the active cell `ref` (e.g. "B3"), read from the settled DOM. */
export function describeCell(el, ref) {
  const sr = el.shadowRoot;
  const cell = sr.querySelector(`[data-testid="cell-${ref}"]`);
  const value = cell ? cell.textContent.trim() : "";
  const bar = sr.querySelector(".xfb-field");
  const parts = [ref, value || "blank"];
  if (bar && bar.textContent.trim().startsWith("=")) parts.push("formula");
  if (cell) {
    if (cell.classList.contains("xg-merged")) parts.push("merged");
    if (cell.querySelector(".xg-cm")) {
      // The note's own text, once the notes module has read it; the bare word before that.
      const note = el._nxNoteTexts && el._nxNoteTexts.get(ref);
      parts.push(note ? `comment: ${note.replace(/\s+/g, " ").trim()}` : "comment");
    }
    if (cell.querySelector(".xg-er")) parts.push("error");
  }
  return parts.join(", ");
}

/**
 * Speak a selection change. `range` is the selected area for more than one cell (e.g. "A1:C5"), else null.
 * The focus sink takes the cell's description as its label so a Tab back into the grid reads it too.
 */
export function announceSelection(el, ref, range) {
  announce(el, () => {
    const cell = describeCell(el, ref);
    const text = range ? `${range.replaceAll(":", " to ")} selected` : cell;
    // The field's name is the active cell, which a range has too.
    if (el._nxpTa && !el.shadowRoot.querySelector(".xg-edit, .xfb-editing")) el._nxpTa.setAttribute("aria-label", cell);
    return text;
  });
}

/** A data-validation input message ("Answer: Yes or No") joins the cell announcement. */
export function announcePrompt(el, title, prompt) {
  announceMore(el, [title, prompt].filter(Boolean).join(": "));
}
