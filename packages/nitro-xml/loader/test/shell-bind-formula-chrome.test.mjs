// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { bindShell } from "../lazy/shell-bind.js";

describe("shell keydown chrome patch", () => {
  it("applies a formula-only hf reply so the name box follows a Tab/Enter commit", async () => {
    // Catches: #729 name box stuck on the edited cell after Tab/Enter (paintEdit ignored `hf`)
    let replaced = null;
    const xfb = { set outerHTML(v) { replaced = v; } };
    const ch = {
      querySelector: (q) => (q === ".xfb" ? xfb : null),
      firstElementChild: null,
    };
    const host = {
      _ch: ch,
      _readonly: false,
      _tick() {},
      shellAction() {},
      _d: { editorKey: async () => ({ handled: true, hf: '<div class="xfb">G2</div>' }) },
    };
    bindShell.call(host);
    let prevented = false;
    host.onkeydown({
      key: "Tab",
      target: { classList: { contains: () => false } },
      preventDefault() { prevented = true; },
    });
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(replaced, '<div class="xfb">G2</div>');
    assert.ok(prevented);
  });
});
