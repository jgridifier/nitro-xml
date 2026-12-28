// SPDX-License-Identifier: MIT
// Catches: text typed in the search box of an Excel filter menu also typed into the active cell, which replaced the
// column's header on OK, and Tab in the menu moving the active cell behind it.
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { bindShell } from "../lazy/shell-bind.js";

const press = async (key, nodeName, { proxy = false, inChrome = false, ctrlKey = false } = {}) => {
  const keys = [];
  const node = { nodeName, classList: { contains: () => false } };
  const host = {
    _readonly: false,
    _nxpTa: proxy ? node : { nodeName: "TEXTAREA" },
    _d: { editorKey: async (e) => (keys.push(e.key), { handled: false }), matchShortcut: async (e) => (keys.push(`match ${e.key}`), { action: "none" }) },
    _ch: { querySelector: () => null, contains: () => inChrome },
    shellAction: async () => {},
  };
  bindShell.call(host);
  host.onkeydown({ key, ctrlKey, target: { classList: { contains: () => false } }, composedPath: () => [node], preventDefault() {} });
  await new Promise((r) => setImmediate(r));
  return keys;
};

describe("keys typed in a text box that is not the document's", () => {
  it("do not reach the editor", async () => {
    for (const [key, node] of [["7", "INPUT"], ["Tab", "INPUT"], ["Backspace", "TEXTAREA"], ["a", "SELECT"]]) assert.deepEqual(await press(key, node), [], `${key} in ${node}`);
  });
  it("reach it from the document's own key target, the formula bar and a plain element, and shortcuts from anywhere", async () => {
    assert.deepEqual(await press("7", "TEXTAREA", { proxy: true }), ["7"]);
    assert.deepEqual(await press("7", "INPUT", { inChrome: true }), ["7"]);
    assert.deepEqual(await press("7", "DIV"), ["7"]);
    assert.deepEqual(await press("s", "INPUT", { ctrlKey: true }), ["match s"]);
  });
});
