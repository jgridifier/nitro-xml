// SPDX-License-Identifier: MIT
// Catches: a large button's name cut into lines that lose or add a letter (its accessible name is that text), or a renamed
// button that loses its arrow; a right-click row whose icon is not in the icon set, so it shows an empty gap; a dialog that
// its title does not move, that can be dragged out of reach, whose close mark drags it, or whose fields take a stray press.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { MENU_ICONS } from "../lazy/menu-icons.js";
import { bigLabel, setFace, twoLines } from "../lazy/ribbon/big-label.js";
import { attachDialogFrame } from "../lazy/ribbon/dialog-frame.js";
import { ICONS } from "../lazy/ribbon/icons.js";

const text = (html) => html.replace(/<svg.*?<\/svg>/g, "").replace(/<[^>]+>/g, "").replace(/&amp;/g, "&");

describe("the name of a large button", () => {
  it("takes two lines of about the same width and keeps its words", () => {
    assert.deepEqual(twoLines("Text to Columns"), ["Text to", "Columns"]);
    assert.deepEqual(twoLines("Conditional Formatting"), ["Conditional", "Formatting"]);
    assert.deepEqual(twoLines("Table"), ["Table"]);
    for (const l of ["Text to Columns", "Header & Footer", "Table", "Different Odd & Even Pages"]) {
      assert.equal(text(bigLabel(l)).trim(), l);
      assert.equal(text(bigLabel(l, "<svg></svg>")).trim(), l);
    }
  });
  it("keeps the arrow when the button gets another name, and leaves one with that name alone", () => {
    const face = { textContent: "Protect Sheet", outerHTML: "", classList: { contains: (c) => c === "ll" }, querySelector: () => ({ outerHTML: "<svg id=a></svg>" }) };
    const button = { querySelector: () => face };
    assert.equal(setFace(button, "Protect Sheet"), false);
    assert.equal(setFace(button, "Unprotect Sheet"), true);
    assert.match(face.outerHTML, /Unprotect.*Sheet.*<svg id=a>/);
  });
});

describe("right-click row icons", () => {
  it("are all in the ribbon's icon set", () => {
    for (const [id, icon] of Object.entries(MENU_ICONS)) assert.ok(ICONS[icon], `${id}: no icon "${icon}"`);
  });
});

/** A frame 1000 x 600 with one dialog 400 x 200 at (300, 100), its title 40 px high. */
function frame(localName = "div") {
  const on = {};
  const root = { addEventListener: (t, f) => (on[t] = f), getBoundingClientRect: () => ({ left: 0, top: 0, right: 1000, bottom: 600 }) };
  const sent = [];
  const button = { dispatchEvent: (e) => sent.push(e.key) };
  const moved = () => (box.style.translate || "0px 0px").split(" ").map(parseFloat);
  const rect = (h) => {
    const [x, y] = moved();
    return { left: 300 + x, right: 700 + x, top: 100 + y, bottom: 100 + y + h, width: 400, height: h };
  };
  const box = { localName, style: {}, matches: () => true, getBoundingClientRect: () => rect(200), querySelector: () => button, close: () => sent.push("close()") };
  const h2 = { localName: "h2", parentElement: box, dataset: {}, getBoundingClientRect: () => rect(40), setPointerCapture() {} };
  attachDialogFrame(root, undefined);
  let prevented = 0;
  const fire = (type, x, y, target = h2) => on[type]({ type, button: 0, pointerId: 1, clientX: x, clientY: y, composedPath: () => [target], preventDefault: () => prevented++ });
  return { fire, moved, sent, h2, prevented: () => prevented };
}
globalThis.KeyboardEvent ??= class {
  constructor(type, init) {
    Object.assign(this, { type }, init);
  }
};

describe("the title bar of a dialog", () => {
  it("moves it, from where it was left, and never out of reach", () => {
    const f = frame();
    f.fire("pointerdown", 400, 110);
    f.fire("pointermove", 450, 140);
    f.fire("pointerup", 450, 140);
    assert.deepEqual(f.moved(), [50, 30]);
    f.fire("pointerdown", 450, 140);
    f.fire("pointermove", 440, 150);
    f.fire("pointerup", 440, 150);
    assert.deepEqual(f.moved(), [40, 40]);
    f.fire("pointerdown", 440, 150);
    f.fire("pointermove", 5000, -5000);
    const [x, y] = f.moved();
    assert.ok(300 + x <= 940 && 100 + y >= 0, `dragged to ${300 + x}, ${100 + y}`);
    assert.deepEqual(f.sent, []);
  });
  it("closes it from its mark, as Escape does, and only when the press ends there", () => {
    const f = frame();
    f.fire("pointerdown", 690, 120);
    f.fire("pointermove", 500, 300);
    f.fire("pointerup", 500, 300);
    assert.deepEqual([f.sent, f.moved()], [[], [0, 0]]);
    f.fire("pointerdown", 690, 120);
    f.fire("pointerup", 690, 120);
    assert.deepEqual(f.sent, ["Escape"]);
    const native = frame("dialog");
    native.fire("pointerdown", 690, 120);
    native.fire("pointerup", 690, 120);
    assert.deepEqual(native.sent, ["close()"]);
  });
  it("leaves every other press alone", () => {
    const f = frame();
    f.fire("pointerdown", 400, 200, { localName: "input", parentElement: {} });
    f.fire("pointermove", 450, 240, { localName: "input", parentElement: {} });
    assert.deepEqual([f.prevented(), f.moved()], [0, [0, 0]]);
  });
});
