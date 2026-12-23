// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { undoKey } from "../lazy/undo-key.js";

const press = (key, node, more = {}) => {
  const e = { key, ctrlKey: true, metaKey: false, altKey: false, shiftKey: false, composedPath: () => [node], stopped: false, preventDefault() {}, stopPropagation() { this.stopped = true; }, ...more };
  return e;
};

describe("Undo from a slicer or a side pane", () => {
  it("runs the document's undo and redo, after what is still being done", async () => {
    // Catches: Ctrl+Z that does nothing while a slicer's button or a pane has the focus.
    const ran = [];
    const el = { _readonly: false, shellAction: async (op, arg) => void ran.push(arg), _tick: () => ran.push("tick"), _emitError: (e) => ran.push(e) };
    const after = Promise.resolve().then(() => void ran.push("press"));
    const button = { localName: "button" };
    const e = press("z", button);
    assert.equal(undoKey(el, e, after), true);
    assert.equal(e.stopped, true);
    await new Promise((r) => setTimeout(r));
    assert.deepEqual(ran, ["press", "edit.undo", "tick"]);
    assert.equal(undoKey(el, press("Z", button, { shiftKey: true })), true);
    assert.equal(undoKey(el, press("y", button)), true);
    await new Promise((r) => setTimeout(r));
    assert.deepEqual(ran.filter((r) => r === "edit.redo").length, 2);
  });
  it("leaves typed text, other keys and read-only files alone", () => {
    // Catches: Ctrl+Z in a search box or a reply that undoes the sheet instead of the typing.
    const el = { _readonly: false };
    for (const node of [{ localName: "textarea" }, { localName: "input", type: "search" }, { localName: "div", isContentEditable: true }]) assert.equal(undoKey(el, press("z", node)), false);
    assert.equal(undoKey(el, press("x", { localName: "li" })), false);
    assert.equal(undoKey(el, press("z", { localName: "li" }, { ctrlKey: false })), false);
    assert.equal(undoKey({ _readonly: true }, press("z", { localName: "li" })), false);
  });
});
