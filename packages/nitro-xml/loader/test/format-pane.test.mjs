// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { colorArgs, points, readFormat, reason, shadowCommand, shown, stepped, typedNumber } from "../lazy/pptx-format-pane.js";

const find = (node, tid, out = []) => {
  if (Array.isArray(node)) for (const n of node) find(n, tid, out);
  else if (node && typeof node === "object") {
    if (node.tid === tid) out.push(node);
    for (const v of Object.values(node)) if (v && typeof v === "object") find(v, tid, out);
  }
  return out;
};

describe("PowerPoint Format Shape pane", () => {
  it("opens from Shape Format and Picture Format, only while editing PowerPoint", () => {
    // Catches: the pane unreachable while a shape or a picture is selected, sending an engine command (it is a pane
    // toggle), or offered read-only or in Word and Excel.
    const tabs = tabsFor("pptx", "Slide", true);
    for (const name of ["Shape Format", "Picture Format"]) {
      const [b, ...more] = find(tabs[name], "format-pane");
      assert.ok(b && !more.length, name);
      assert.equal(b.fp, 1);
      assert.equal(b.c, undefined, "a pane toggle sends no command");
    }
    assert.equal(find(tabsFor("pptx", "Slide", false), "format-pane").length, 0, "read-only");
    for (const [format, unit] of [["docx", "Page"], ["xlsx", "Sheet"]]) assert.equal(find(tabsFor(format, unit, true), "format-pane").length, 0, format);
  });

  it("asks the engine what the selected shapes have, and shows nothing with no document", async () => {
    // Catches: the pane asking the worker for the wrong op, or failing on a viewer that has not loaded yet.
    assert.deepEqual(await readFormat({}), { schema: 1, count: 0, kind: "none" });
    const sent = [];
    const el = { _d: { _worker: { postMessage: (m) => sent.push(m) }, _request: async (kind, post) => (post(), { result: '{"count":2}' }) } };
    assert.deepEqual(await readFormat(el), { count: 2 });
    assert.deepEqual(sent, [{ type: "sa", op: "pptx-format", arg: "" }]);
  });

  it("reads and steps what is typed", () => {
    // Catches: "40%", a decimal comma or a minus sign refused, words read as 0, an arrow key dropping the unit typed in,
    // or a length in centimetres sent as inches.
    assert.equal(typedNumber(" 40 % "), 40);
    assert.equal(typedNumber("1,5 pt"), 1.5);
    assert.equal(typedNumber("\u221220"), -20);
    assert.equal(typedNumber("lots"), null);
    assert.equal(typedNumber(""), null);
    assert.equal(stepped('1.25"', 0.1), '1.35"');
    assert.equal(stepped("6 cm", -0.1), "5.9 cm");
    assert.equal(stepped("", 0.1), "0.1");
    assert.equal(points("0.1"), 7.2);
    assert.equal(points("2.54 cm"), 72);
    assert.equal(points("-1"), null);
    assert.equal(reason(new Error("size_invalid: format.position: `lots` is not a length.")), "`lots` is not a length.");
    assert.equal(shown(null, "%"), "");
    assert.equal(shown(5.66667, '"'), '5.67"');
  });

  it("changes one thing of a shadow and keeps the rest", () => {
    // Catches: a new blur putting the distance, the angle or the colour back to the preset's, or a theme colour sent as
    // the fixed colour it looks like now (it would stop following the theme).
    const now = { type: "inner", blur: 4, distance: 3, angle: 45, size: 100, transparency: 60, color: "ED7D31", scheme: { scheme: "accent2", lumMod: 75000 } };
    const args = (c) => JSON.parse(c.slice("format.shadow=".length));
    assert.deepEqual(args(shadowCommand(now, { blur: 9 })), { type: "inner", blur: 9, distance: 3, angle: 45, size: 100, transparency: 60, scheme: "accent2", lumMod: 75000 });
    assert.equal(args(shadowCommand({ ...now, scheme: null }, { blur: 9 })).color, "ED7D31");
    const red = args(shadowCommand(now, colorArgs("C00000")));
    assert.equal(red.color, "C00000");
    assert.equal(red.scheme, undefined);
    assert.deepEqual(colorArgs("scheme:accent1:60000:40000"), { scheme: "accent1", lumMod: 60000, lumOff: 40000 });
  });
});
