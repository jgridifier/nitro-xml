// SPDX-License-Identifier: MIT
// Catches: the stale read-only chrome hotkey table (ArrowRight:nav-next) turning slides under the arrow presses of an
// editable pptx, so the selected shape never nudged (flaky "10 nudges: want left 166, have 86", lane 10 #557).
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { bindShell } from "../lazy/shell-bind.js";

const press = async (readonly) => {
  const actions = [];
  const keys = [];
  const host = {
    _readonly: readonly,
    _d: { editorKey: async (e) => (keys.push(e.key), { handled: false }) },
    // The chrome still carries the read-only table: arrows turn slides.
    _ch: { querySelector: () => ({ dataset: { hk: "Escape:find-close|ArrowRight:nav-next|PageDown:nav-next" } }) },
    shellAction: async (op) => void actions.push(op),
  };
  bindShell.call(host);
  host.onkeydown({ key: "ArrowRight", target: { classList: { contains: () => false } }, preventDefault() {} });
  await new Promise((r) => setImmediate(r));
  return { actions, keys };
};

describe("shell arrow hotkeys", () => {
  it("an editable viewer sends arrows to the editor even before the chrome drops its nav table", async () => {
    assert.deepEqual(await press(false), { actions: [], keys: ["ArrowRight"] });
    assert.deepEqual((await press(true)).actions, ["nav-next"]);
  });
});
