// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { SMARTART_LAYOUTS, shiftLevels, smartartCommand } from "../lazy/ribbon/smartart-dialog.js";

const find = (node, pred, out = []) => {
  if (Array.isArray(node)) for (const n of node) find(n, pred, out);
  else if (node && typeof node === "object") {
    if (pred(node)) out.push(node);
    for (const v of Object.values(node)) if (v && typeof v === "object") find(v, pred, out);
  }
  return out;
};

describe("PowerPoint Insert > SmartArt", () => {
  it("is on Insert > Illustrations while editing PowerPoint, and not in Word or read-only", () => {
    // Catches: the button missing, sent straight to the engine (it opens the gallery), or shown where nothing handles it.
    const sa = find(tabsFor("pptx", "Slide", true), (n) => n.dlg === "smartart");
    assert.equal(sa.length, 1);
    assert.equal(sa[0].c, "insert.smartart");
    const group = find(tabsFor("pptx", "Slide", true), (n) => n.g === "Illustrations")[0];
    assert.ok(group.big.some((b) => b.dlg === "smartart"));
    assert.equal(find(tabsFor("pptx", "Slide", false), (n) => n.dlg === "smartart").length, 0);
    assert.equal(find(tabsFor("docx", "Page", true), (n) => n.dlg === "smartart").length, 0);
  });

  it("moves the lines the selection touches one level in or out, as the Text Pane's Tab and Shift+Tab do", () => {
    // Catches: Tab typing a tab mid-line (the outline needs it at the line's start), Shift+Tab doing nothing on a line
    // indented with spaces, only the caret's line moving when several are selected, and the selection drifting.
    assert.deepEqual(shiftLevels("A\nB\nC", 2, 2, 1), { text: "A\n\tB\nC", start: 3, end: 3 });
    assert.deepEqual(shiftLevels("A\n\tB\n\tC", 3, 7, -1), { text: "A\nB\nC", start: 2, end: 5 });
    assert.deepEqual(shiftLevels("A\n  B", 4, 4, -1), { text: "A\nB", start: 2, end: 2 });
    assert.equal(shiftLevels("A\nB", 0, 3, 1).text, "\tA\n\tB");
    assert.equal(shiftLevels("A", 0, 0, -1).text, "A");
  });

  it("sends the layout and the outline as JSON in one command, so Update is one undo step", () => {
    // Catches: Update inserting a second diagram, the layout change sent as its own step, and text with = or quotes
    // cut short.
    assert.equal(smartartCommand("process", 'a="b"\n\tc', false), 'insert.smartart={"layout":"process","text":"a=\\"b\\"\\n\\tc"}');
    assert.ok(smartartCommand("venn", "x", true).startsWith("smartart.text="));
    assert.deepEqual(
      SMARTART_LAYOUTS.map((l) => l.key),
      ["blockList", "verticalBlockList", "process", "cycle", "orgChart", "venn"],
    );
  });
});
