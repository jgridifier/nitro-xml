// SPDX-License-Identifier: MIT
// Letters in menus: the right-click menus (ctxmenu.js) and the ribbon's menus and their badges (ribbon/keytips.js), with real key
// presses over a small DOM (mini-dom.mjs). The same behaviour in a browser: tests/interaction/ribbon-keytips.mjs.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { openMenu } from "../lazy/ctxmenu.js";
import { accessLetter } from "../lazy/menu-letters.js";
import { attachKeyTips } from "../lazy/ribbon/keytips.js";
import { page } from "./mini-dom.mjs";

const settle = () => new Promise((r) => setTimeout(r, 0));

/** A grid with the keyboard and a right-click menu of these rows open over it. */
function cellMenu(rows) {
  const p = page();
  const ran = [];
  const typed = [];
  const grid = p.h("div.grid");
  p.doc.body.append(grid);
  grid.addEventListener("keydown", (e) => typed.push(e.key));
  grid.focus();
  const row = (r) => (r === "-" ? r : typeof r === "string" ? { label: r, run: () => ran.push(r) } : r.sub ? { ...r, sub: r.sub.map(row) } : r);
  openMenu({ root: p.doc.body, x: 0, y: 0, label: "Cell", items: rows.map(row), onError: (e) => assert.fail(e) });
  return { ...p, grid, ran, typed, at: () => p.doc.activeElement.textContent, open: () => !!p.doc.body.querySelector(".nx-cx") };
}

describe("letters in a right-click menu", () => {
  it("runs the one row with that letter", async () => {
    // Catches: Shift+F10, C, Enter cutting the cells: C did nothing and Enter ran the first row, Cut.
    const m = cellMenu(["Cut", "Copy", "Paste", "Paste Special…", "-", "Clear Contents"]);
    m.key("c");
    await settle();
    assert.deepEqual(m.ran, ["Copy"]);
    assert.equal(m.open(), false);
    assert.equal(m.doc.activeElement, m.grid);
    assert.deepEqual(m.typed, [], "the letter reached the grid");
  });

  it("moves between rows that share a letter, and runs none of them", async () => {
    // Catches: a shared letter deleting something at once, or sticking on the first of its rows.
    const m = cellMenu(["Cut", "Row Height…", "Remove Link", "Reapply"]);
    m.key("r");
    assert.equal(m.at(), "Row Height…");
    m.key("r");
    assert.equal(m.at(), "Remove Link");
    m.key("R", { shiftKey: true });
    m.key("r");
    assert.equal(m.at(), "Row Height…", "it did not wrap");
    await settle();
    assert.deepEqual(m.ran, []);
    m.key("Escape");
    assert.equal(m.doc.activeElement, m.grid);
  });

  it("opens a submenu and takes letters there; a greyed row and a chord run nothing", async () => {
    // Catches: letters of a submenu matched against the menu it hangs from; a letter running a disabled row; Ctrl+C read as C.
    const m = cellMenu([{ label: "Copy", disabled: true, run: () => assert.fail("ran a greyed row") }, { label: "Sort", sub: ["Sort A to Z", "Sort Z to A", "Custom Sort…"] }]);
    m.key("c");
    m.key("c", { ctrlKey: true });
    m.key("o"); // Sort
    assert.equal(m.at(), "Sort A to Z");
    m.key("o"); // Sort Z to A
    await settle();
    assert.deepEqual(m.ran, ["Sort Z to A"]);
  });

  it("knows Office's letters whatever the ellipsis", () => {
    assert.deepEqual(["Cut", "Copy", "Paste", "Paste Special…", "Format Cells...", "Insert…", "Hide Slide"].map(accessLetter), ["T", "C", "P", "S", "F", "I", "H"]);
  });
});

/** An Excel-like frame: the Home tab with Borders, Format (with a submenu drawn in place) and a menu whose code loads late. */
function ribbon() {
  const p = page();
  const { h, doc } = p;
  const ran = [];
  const typed = [];
  const id = (x) => "ribbon-command-" + x;
  const entry = (tid, label, more = {}) => h("button", { role: "menuitem", "data-testid": id(tid), ...more }, h("span", {}, label));
  const dm = h("div.dm", { role: "menu", hidden: true });
  const grid = h("div.stage");
  grid.addEventListener("keydown", (e) => e.key.length === 1 && typed.push(e.key));
  const show = (rows) => {
    dm.replaceChildren(...rows);
    dm.hidden = false;
    dm.querySelector("button").focus();
  };
  const HIDE = () => [entry("format.hide-rows", "Hide Rows"), entry("format.hide-columns", "Hide Columns")];
  const MENUS = {
    "borders-menu": () => [entry("home.border-bottom", "Bottom Border"), entry("home.border-top", "Top Border"), entry("home.border-all", "All Borders", { disabled: true })],
    "cells.format": () => [entry("format.row-height", "Row Height..."), entry("format.autofit-columns", "AutoFit Column Width"), entry("format.hide-unhide", "Hide & Unhide", { "aria-haspopup": "menu" })],
    "home.font-size": () => ["8", "10", "11"].map((n) => h("button.tx", { role: "menuitem", "data-testid": id(`home.font-size=${n}`) }, h("span", {}, n))),
  };
  const btn = (tid, label) => h("button.rb.dd", { "aria-label": label, "aria-haspopup": "menu", "data-testid": id(tid) }, h("span", {}, label));
  const late = { load: null };
  const bar = h("div.rbn-in", {}, btn("borders-menu", "Borders"), btn("cells.format", "Format"), btn("home.font-size", "Size"), btn("conditional-formatting", "Conditional Formatting"), h("button.rb", { "aria-label": "Bold", "data-testid": id("home.bold") }));
  const root = h("div.ox", { "data-app": "xlsx" }, h("div.rib", {}, h("div.tabs", {}, h("div", { role: "tablist" }, h("button", { role: "tab", "data-t": "Home", "aria-selected": "true" }, "Home"))), dm, h("div.rbn", {}, bar)), grid);
  doc.body.append(root);
  bar.addEventListener("click", (e) => {
    const tid = e.target.closest("button").dataset.testid.slice(id("").length);
    if (tid === "conditional-formatting") late.load = () => show([entry("cf-highlight", "Highlight Cells Rules"), entry("cf-iconsets", "Icon Sets")]);
    else if (MENUS[tid]) show(MENUS[tid]());
    else ran.push(tid);
  });
  // As index.js: a submenu replaces the entries in place; any other entry closes the menu, gives the keyboard back and runs.
  dm.addEventListener("click", (e) => {
    const b = e.target.closest("button");
    const tid = b.dataset.testid.slice(id("").length);
    if (tid === "format.hide-unhide") return show(HIDE());
    dm.hidden = true;
    grid.focus();
    ran.push(tid);
  });
  const tips = attachKeyTips({ root, refocus: () => grid.focus() });
  grid.focus();
  const badges = () => root.querySelectorAll(".kt-b").filter((b) => !b.hidden).map((b) => b.dataset.tip);
  return { ...p, root, dm, grid, ran, typed, late, tips, badges, keys: (...ks) => ks.forEach((k) => p.key(k)), mode: () => root.dataset.keytips, at: () => doc.activeElement.textContent };
}

describe("letters in a ribbon menu", () => {
  it("badges the entries of a menu a key tip opened, and a letter runs one", () => {
    // Catches: Alt, H, B leaving a menu that no letter works in, and the letter going to the cell instead.
    const r = ribbon();
    r.keys("Alt", "h", "b");
    assert.equal(r.mode(), "menu");
    assert.deepEqual(r.badges(), ["O", "P", "A"]);
    r.keys("a"); // greyed: nothing
    r.keys("p");
    assert.deepEqual(r.ran, ["home.border-top"]);
    assert.equal(r.mode(), undefined);
    assert.deepEqual(r.badges(), []);
    assert.equal(r.doc.activeElement, r.grid);
    assert.deepEqual(r.typed, []);
  });

  it("goes on into a submenu", () => {
    // Catches: Alt, H, O, U, C stopping at Hide & Unhide: the submenu's entries keep the tips of the menu they replaced.
    const r = ribbon();
    r.keys("Alt", "h", "o", "u");
    assert.deepEqual(r.badges(), ["R", "C"]);
    r.keys("c");
    assert.deepEqual(r.ran, ["format.hide-columns"]);
  });

  it("takes the same letters without badges in a menu the mouse opened", () => {
    // Catches: letters that work only after Alt; and bare values (sizes) that cannot be reached by typing their first digit.
    const r = ribbon();
    r.root.querySelector("[data-testid=ribbon-command-borders-menu]").click();
    assert.deepEqual([r.mode(), r.badges()], [undefined, []]);
    r.keys("o");
    assert.deepEqual(r.ran, ["home.border-bottom"]);
    r.root.querySelector("[data-testid=ribbon-command-home.font-size]").click();
    r.keys("1");
    assert.equal(r.at(), "10");
    r.keys("1");
    assert.equal(r.at(), "11");
    assert.deepEqual(r.ran, ["home.border-bottom"], "a value was picked by a letter it shares");
  });

  it("keeps letters typed while a menu is still loading", async () => {
    // Catches: Alt, H, L, H typed at speed, with the last H starting an edit in the cell because the menu was not up yet.
    const r = ribbon();
    r.keys("Alt", "h", "l", "i");
    assert.deepEqual(r.typed, []);
    r.late.load();
    await settle();
    assert.deepEqual(r.ran, ["cf-iconsets"]);
  });

  it("gives the keyboard to the document after a command, even from a ribbon button", () => {
    // Catches: Alt, H, 1 run while a ribbon button held the focus leaving it there, so the next arrow moved along the ribbon.
    const r = ribbon();
    r.root.querySelector("[data-testid=ribbon-command-home.bold]").focus();
    r.keys("Alt", "h", "1");
    assert.deepEqual(r.ran, ["home.bold"]);
    assert.equal(r.doc.activeElement, r.grid);
  });
});
