// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { lightMutResult, chromeFromResult } from "../lazy/frame-build.js";

describe("mut-frame result lightening", () => {
  it("keeps copy text and promotes chrome onto the frame path", () => {
    // Catches: lightMutResult dropping shellAction `c`/`h` so pptx shape-copy
    // clipboard is empty and embedded Find/Next never see chrome updates (#351).
    const raw = JSON.stringify({
      h: "<div class=\"f\">find</div>",
      c: "Hello shape",
      copyText: "Hello shape",
      p: null,
      ui: { chromeHtml: "<div class=\"f\">find</div>", find: { open: true } },
      save: false,
    });
    const light = JSON.parse(lightMutResult(raw));
    assert.equal(light.c, "Hello shape");
    assert.equal(light.p, null);
    assert.equal(light.h, undefined);
    assert.equal(light.ui, undefined);
    assert.deepEqual(chromeFromResult(raw), { h: "<div class=\"f\">find</div>" });
  });

  it("keeps a Format Painter refusal so a pptx paint can say why it did nothing", () => {
    // Catches: lightMutResult dropping `pe`, so a refused pptx paint (nothing copied, no text) is silent.
    const raw = JSON.stringify({ save: false, pe: { code: "painter_nothing_copied", message: "Copy formatting first" } });
    assert.deepEqual(JSON.parse(lightMutResult(raw)).pe, { code: "painter_nothing_copied", message: "Copy formatting first" });
  });

  it("keeps a paste's count of removed control characters so the loader can warn", () => {
    // Catches: lightMutResult dropping `removedControlChars`, so a paste that lost characters never raised its warning event.
    const raw = JSON.stringify({ save: false, k: ["s", 3], removedControlChars: 2, ui: { x: 1 } });
    assert.equal(JSON.parse(lightMutResult(raw)).removedControlChars, 2);
  });

  it("keeps the answers pptx keys act on: a paragraph start for Tab, the next placeholder for Ctrl+Enter", () => {
    // Catches: lightMutResult dropping `ps` (Tab in a new bullet then typed a tab instead of indenting it) or `id`.
    assert.equal(JSON.parse(lightMutResult(JSON.stringify({ k: ["s", 3], ps: true }))).ps, true);
    assert.equal(JSON.parse(lightMutResult(JSON.stringify({ id: "s" }))).id, "s");
  });

  it("keeps what Word's Copy and a press on a Word picture answer", () => {
    // Catches: lightMutResult dropping `rich`, so copied text pastes without its look, or `picked`, so no picture could be picked.
    const rich = { exact: true, lines: [] };
    assert.deepEqual(JSON.parse(lightMutResult(JSON.stringify({ rich }))).rich, rich);
    const light = JSON.parse(lightMutResult(JSON.stringify({ picked: true, key: "p2:0", free: false })));
    assert.deepEqual([light.picked, light.key, light.free], [true, "p2:0", false]);
  });
});
