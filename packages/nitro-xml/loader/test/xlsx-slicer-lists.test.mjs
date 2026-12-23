// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { covered, keepLists } from "../lazy/xlsx-slicer-press.js";

/** A slicer's list as a frame makes it: `n` buttons, nothing scrolled, no focus. */
const listOf = (name, n, page) => {
  const items = Array.from({ length: n }, (_, i) => {
    const on = new Set();
    return { dataset: { i: String(i) }, on, classList: { toggle: (c, yes) => (yes ? on.add(c) : on.delete(c)) } };
  });
  const list = { name, items, scrollTop: 0, querySelectorAll: () => items, focus: () => (page.active = list) };
  list.closest = (q) => (q === ".xg-sl-list" ? list : { dataset: { slicer: name } });
  return list;
};

describe("a slicer's list across the frames of the grid", () => {
  const page = { active: null };
  let lists = [];
  let frame = null;
  globalThis.MutationObserver = class {
    constructor(fn) { frame = fn; }
    observe() {}
  };
  const heard = {};
  const root = { addEventListener: (type, fn) => (heard[type] = fn), querySelectorAll: () => lists };
  const kept = keepLists(root, () => page.active);
  /** The grid is drawn anew: the old nodes and their focus are gone before the page hears of it. */
  const draw = () => {
    lists = [listOf("Region", 4, page), listOf("Product", 9, page)];
    page.active = null;
    frame();
  };

  it("keeps the keyboard, the scrolling and the marked button of the slicer that was used", () => {
    // Catches: Ctrl+Z, arrows and Delete that go nowhere after a press, and a long list that jumps to its top.
    draw();
    assert.equal(page.active, null, "a frame alone takes no focus");
    page.active = lists[1];
    heard.focusin({ target: lists[1] });
    Object.assign(kept.view("Product"), { top: 80, at: 3 });
    // Chrome says that the focus went, the others do not.
    heard.focusout({ relatedTarget: null });
    draw();
    assert.equal(page.active, lists[1]);
    assert.equal(lists[1].scrollTop, 80);
    assert.deepEqual(lists[1].items.map((n) => n.on.has("xg-sl-at")).indexOf(true), 3);
    assert.equal(lists[0].scrollTop, 0);
  });

  it("lets the keyboard go when the person does", async () => {
    // Catches: a slicer that pulls the focus back out of a cell, a dialog or the ribbon.
    heard.focusin({ target: lists[1] });
    heard.focusout({ relatedTarget: {} });
    draw();
    assert.equal(page.active, null);
    heard.focusin({ target: lists[1] });
    heard.focusout({ relatedTarget: null });
    await new Promise((r) => setTimeout(r, 5));
    draw();
    assert.equal(page.active, null);
  });

  it("asks for a frame only when the list comes to buttons that are not painted", () => {
    // Catches: a blank stretch in a long list, and a frame for every step of the wheel.
    const items = (from, to) => Array.from({ length: to - from }, (_, k) => ({ dataset: { i: String(from + k) }, offsetTop: (from + k) * 30, offsetHeight: 28 }));
    assert.equal(covered(items(0, 5), 5, 60, 90), true);
    assert.equal(covered(items(0, 40), 900, 300, 120), true);
    assert.equal(covered(items(0, 40), 900, 1150, 120), false);
    assert.equal(covered(items(100, 140), 900, 2900, 120), false);
    assert.equal(covered(items(860, 900), 900, 26_880, 120), true);
  });
});
