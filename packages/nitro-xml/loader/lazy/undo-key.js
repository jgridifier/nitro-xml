// SPDX-License-Identifier: MIT
/**
 * Ctrl+Z, Ctrl+Y and Ctrl+Shift+Z for the parts beside the sheet or slide that take the focus themselves (a slicer's
 * buttons, a side pane): the last step of the document is undone, as with the focus on the sheet. Text being typed in a
 * box keeps the browser's own undo. True when the key was one of these; the step runs once `after` has settled.
 */
export function undoKey(el, e, after = Promise.resolve()) {
  const key = (e.key || "").toLowerCase();
  if ((!e.ctrlKey && !e.metaKey) || e.altKey || (key !== "z" && key !== "y") || el._readonly !== false) return false;
  const at = e.composedPath()[0];
  if (at.localName === "textarea" || at.isContentEditable || (at.localName === "input" && !/^(checkbox|radio|button)$/.test(at.type))) return false;
  e.preventDefault();
  e.stopPropagation();
  after
    .then(() => el.shellAction("cmd", key === "y" || e.shiftKey ? "edit.redo" : "edit.undo"))
    .then(() => el._tick())
    .catch((err) => el._emitError(err));
  return true;
}
