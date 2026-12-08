// SPDX-License-Identifier: MIT
export function v(handle, msg) {
  if (msg.type === "cell-text") {
    // Read-only xlsx validation ops (#777) ride this channel: it neither dirties nor repaints.
    if (msg.va) return { type: "cell-text", result: handle.shellAction(msg.va, msg.arg || "") };
    return { type: "cell-text", result: handle.cellText(msg.sheet | 0, msg.range || "") };
  }
  if (msg.type === "edit-pos") return { type: "edit-pos", ep: handle.editPosition() };
  if (msg.type === "editor-key") {
    return { type: "editor-key", result: handle.editorKey(msg.key || "", !!msg.ctrl, !!msg.meta, !!msg.alt, !!msg.shift, !!msg.mac) };
  }
  return { type: "match-shortcut", result: handle.matchShortcut(msg.key || "", msg.code || "", !!msg.ctrl, !!msg.meta, !!msg.alt, !!msg.shift, !!msg.mac) };
}
