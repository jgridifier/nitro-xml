// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { readShapes } from "../lazy/pptx-selection-pane.js";

const entries = (node, out = []) => {
  if (Array.isArray(node)) for (const n of node) entries(n, out);
  else if (node && typeof node === "object") {
    if (node.tid === "selection-pane") out.push(node);
    for (const v of Object.values(node)) if (v && typeof v === "object") entries(v, out);
  }
  return out;
};

describe("PowerPoint Selection Pane", () => {
  it("is on Home > Arrange and on Arrange of both format tabs, and only in PowerPoint", () => {
    // Catches: the pane unreachable from the ribbon, sending an engine command (it is a pane toggle), or showing up in
    // Word or Excel, which have no pane to open.
    const tabs = tabsFor("pptx", "Slide", true);
    for (const tab of ["Home", "Shape Format", "Picture Format"]) {
      const found = entries(tabs[tab]);
      assert.ok(found.length, `${tab} has no Selection Pane entry`);
      for (const e of found) {
        assert.equal(e.sel, 1);
        assert.equal(e.c, undefined, "a pane toggle sends no command");
      }
    }
    for (const [format, unit] of [["docx", "Page"], ["xlsx", "Sheet"]]) assert.equal(entries(tabsFor(format, unit, true)).length, 0, format);
  });

  it("reads the slide's shapes from the engine, and an empty list with no document", async () => {
    // Catches: the pane asking the worker for the wrong op, or failing on a viewer that has not loaded yet.
    assert.deepEqual(await readShapes({}), { schema: 1, slide: 0, shapes: [] });
    const sent = [];
    const shapes = { schema: 1, slide: 2, shapes: [{ id: "a", name: "Logo", type: "picture", hidden: true, selected: false }] };
    const el = {
      _d: {
        _worker: { postMessage: (m) => sent.push(m) },
        _request: async (kind, post) => (post(), { result: JSON.stringify(shapes) }),
      },
    };
    assert.deepEqual(await readShapes(el), shapes);
    assert.deepEqual(sent, [{ type: "sa", op: "pptx-shapes", arg: "" }]);
  });
});
