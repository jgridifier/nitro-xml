// SPDX-License-Identifier: MIT
import { it } from "node:test";
import assert from "node:assert/strict";
import { holdKeys } from "../lazy/key-hold.js";

class Key extends Event {
  constructor(type, init) {
    super(type, init);
    for (const [k, v] of Object.entries(init)) if (!(k in this)) this[k] = v;
  }
}

/** A window whose grid writes down the keys it gets, and what `settle` found given by then. */
const setUp = () => {
  const win = Object.assign(new EventTarget(), { KeyboardEvent: Key });
  const log = [];
  const grid = { dispatchEvent: (e) => send(e, grid) };
  const other = {};
  // Capture on the window first, then the element the key is aimed at, as in a page.
  const send = (e, at) => {
    e.composedPath = () => [at];
    let stopped = false;
    const stop = e.stopImmediatePropagation.bind(e);
    e.stopImmediatePropagation = () => { stopped = true; stop(); };
    win.dispatchEvent(e);
    if (!stopped) log.push((at === grid ? "" : "elsewhere:") + (e.ctrlKey ? "Ctrl+" : "") + e.key);
  };
  const press = (key, init = {}, at = grid) => {
    const e = new Key("keydown", { key, cancelable: true, ...init });
    send(e, at);
    return e;
  };
  const hold = () => holdKeys({ mine: (n) => n === grid, target: () => grid, settle: async () => void log.push("drawn"), win });
  return { log, press, hold, other };
};

it("keys pressed after Enter in the Name Box wait for the go-to, then reach the grid in order", async () => {
  // Catches: the first keys typed after Enter lost, or acting on the cell the selection is leaving (#1482).
  const { log, press, hold } = setUp();
  const release = hold();
  assert.equal(press("0").defaultPrevented, true);
  press(".");
  press("Enter");
  assert.deepEqual(log, []);
  await release(true);
  assert.deepEqual(log, ["0", ".", "Enter"]);
  press("7");
  assert.equal(log.at(-1), "7");
});

it("a refused go-to drops the keys", async () => {
  // Catches: a value typed after a mistyped reference written over the cell that was selected before.
  const { log, press, hold } = setUp();
  const release = hold();
  press("5");
  press("Delete");
  await release(false);
  assert.deepEqual(log, []);
  press("6");
  assert.deepEqual(log, ["6"]);
});

it("an arrow waits until the grid is drawn at the new cell, and after typing until the editor shows", async () => {
  // Catches: an arrow right after the go-to scrolling from the old view, or moving off a cell whose typing had just begun.
  const { log, press, hold } = setUp();
  const release = hold();
  for (const k of ["ArrowDown", "ArrowDown", "5", "ArrowRight", "ArrowRight"]) press(k);
  await release(true);
  assert.deepEqual(log, ["drawn", "ArrowDown", "ArrowDown", "5", "drawn", "ArrowRight", "drawn", "ArrowRight"]);
});

it("a key pressed while the held ones are given out comes after them", async () => {
  // Catches: a fast typist's next key overtaking the ones still waiting.
  const { log, press, hold } = setUp();
  const release = hold();
  press("ArrowDown");
  press("1");
  const given = release(true);
  press("2");
  await given;
  assert.deepEqual(log, ["drawn", "ArrowDown", "1", "2"]);
});

it("keys meant for something else, the clipboard's and a key still held down from the entry are left alone", async () => {
  // Catches: typing in the formula bar held back, Ctrl+C or an accent swallowed, or a long press of Enter moving off the new cell.
  const { log, press, hold, other } = setUp();
  const release = hold();
  press("=", {}, other);
  assert.equal(press("c", { ctrlKey: true }).defaultPrevented, false);
  press("Shift");
  press("Dead");
  press("Enter", { repeat: true });
  press("b", { ctrlKey: true });
  await release(true);
  assert.deepEqual(log, ["elsewhere:=", "Ctrl+c", "Shift", "Dead", "drawn", "Ctrl+b"]);
});
