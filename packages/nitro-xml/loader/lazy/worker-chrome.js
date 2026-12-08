// SPDX-License-Identifier: MIT
// Worker `editor-chrome` (an editable open asks for the editor UI) and `host-mode` (the host flips read-only on a live
// document). Both run on the worker's serial message chain, so loading this chunk cannot reorder them against other
// messages.
export function chrome(handle, msg) {
  if (msg.type === "host-mode") {
    self._pendingEditorChrome = 0;
    self._erOwed = 0;
    handle.setReadOnly(msg.readonly);
    if (!msg.readonly) handle.loadEditorChrome();
    return { type: "host-mode" };
  }
  if (self._pendingEditorChrome) {
    self._pendingEditorChrome = 0;
    handle.setReadOnly(false);
  }
  handle.loadEditorChrome();
  return { type: "editor-chrome", ok: true };
}
