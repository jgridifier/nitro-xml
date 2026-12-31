// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { CONTEXT_TABS, tabsFor } from "../lazy/ribbon/commands.js";

const commands = (node, out = new Set()) => {
  if (Array.isArray(node)) for (const n of node) commands(n, out);
  else if (node && typeof node === "object") {
    if (typeof node.c === "string") out.add(node.c.split("=")[0]);
    for (const v of Object.values(node)) if (v && typeof v === "object") commands(v, out);
  }
  return out;
};

describe("PowerPoint Picture Format", () => {
  it("holds the picture tools, and Shape Format holds none of them", () => {
    // Catches: Corrections, Color, Transparency and Crop offered as working buttons while a text box is selected, or no
    // way to reach them for a picture.
    const tabs = tabsFor("pptx", "Slide", true);
    const picture = commands(tabs["Picture Format"]);
    for (const c of ["picture.corrections", "picture.color", "picture.transparency", "picture.crop-aspect", "picture.change", "picture.reset", "home.shape-outline", "format.shadow", "format.width", "format.alt-text"]) assert.ok(picture.has(c), c);
    const shape = commands(tabs["Shape Format"]);
    assert.deepEqual([...shape].filter((c) => c.startsWith("picture.")), []);
    assert.ok(shape.has("format.alt-text") && shape.has("format.width"));
    assert.equal(CONTEXT_TABS["Picture Format"], "picture");
    assert.equal(tabsFor("xlsx", "Sheet", true)["Picture Format"], undefined);
    // Word has its own, without the tools its engine lacks.
    const word = commands(tabsFor("docx", "Page", true)["Picture Format"]);
    for (const c of ["picture.crop", "picture.crop-aspect", "picture.reset", "arrange.rotate-right", "arrange.flip-horizontal", "format.rotation"]) assert.ok(word.has(c), c);
    assert.ok(!word.has("picture.corrections"));
  });
});
