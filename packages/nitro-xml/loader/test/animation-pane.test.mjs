// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { readAnimations, rowCommand, rowLabel, rowName } from "../lazy/pptx-animation-pane.js";

const entries = (node, out = []) => {
  if (Array.isArray(node)) for (const n of node) entries(n, out);
  else if (node && typeof node === "object") {
    if (node.tid === "animation-pane") out.push(node);
    for (const v of Object.values(node)) if (v && typeof v === "object") entries(v, out);
  }
  return out;
};

describe("PowerPoint Animation Pane", () => {
  it("is on Animations > Advanced Animation, as a pane toggle, only while editing PowerPoint", () => {
    // Catches: the pane unreachable from the ribbon, sending an engine command (it is a pane toggle), or offered in
    // read-only mode (no Animations tab) or in Word and Excel.
    const tabs = tabsFor("pptx", "Slide", true);
    const adv = tabs.Animations.find((g) => g.g === "Advanced Animation");
    const found = entries(adv);
    assert.equal(found.length, 1);
    assert.equal(found[0].ap, 1);
    assert.equal(found[0].c, undefined, "a pane toggle sends no command");
    assert.equal(entries(tabsFor("pptx", "Slide", false)).length, 0, "read-only");
    for (const [format, unit] of [["docx", "Page"], ["xlsx", "Sheet"]]) assert.equal(entries(tabsFor(format, unit, true)).length, 0, format);
  });

  it("reads the slide's effects from the engine, and an empty list with no document", async () => {
    // Catches: the pane asking the worker for the wrong op, or failing on a viewer that has not loaded yet.
    assert.deepEqual(await readAnimations({}), { schema: 1, slide: 0, effects: [] });
    const sent = [];
    const data = { schema: 1, slide: 1, effects: [{ index: 0, id: "s-1", name: "Title 1", type: "text", class: "entr", effect: "fade", label: "Fade", start: "click", step: 1, selected: false, part: false }] };
    const el = { _d: { _worker: { postMessage: (m) => sent.push(m) }, _request: async (kind, post) => (post(), { result: JSON.stringify(data) }) } };
    assert.deepEqual(await readAnimations(el), data);
    assert.deepEqual(sent, [{ type: "sa", op: "pptx-animations", arg: "" }]);
  });

  it("names rows and sends row edits by their place in the play order", () => {
    // Catches: a row edit sent without its index (the engine would act on the selected shapes instead of the row),
    // or a row with no name for an unnamed shape or an effect on part of a shape.
    assert.equal(rowCommand("reorder", 2, { to: 0 }), 'animations.reorder={"index":2,"to":0}');
    assert.equal(rowCommand("start", 1, { value: "after" }), 'animations.start={"index":1,"value":"after"}');
    assert.equal(rowCommand("remove", 0), 'animations.remove={"index":0}');
    assert.equal(rowName({ type: "picture" }), "Picture");
    assert.equal(rowName({ part: true, name: "Body" }), "Part of a shape");
    assert.equal(rowLabel({ index: 1, name: "Logo", label: "Spin", class: "emph", start: "after" }), "2. Logo: Spin (Emphasis), After Previous");
  });
});
