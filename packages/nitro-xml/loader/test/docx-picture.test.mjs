// SPDX-License-Identifier: MIT
import { it } from "node:test";
import assert from "node:assert/strict";
import { dragged, snapped, turnedCursor } from "../lazy/docx-picture.js";

it("a corner drag keeps a Word picture's proportions and a side drag stretches it", () => {
  // Catches: a corner handle squashing the picture, a left or top handle growing it the wrong way, or a side dragged past nothing.
  assert.deepEqual(dragged("se", 200, 100, 100, 0), [300, 150]);
  assert.deepEqual(dragged("nw", 200, 100, 0, 50), [100, 50]);
  assert.deepEqual(dragged("e", 200, 100, 40, 90), [240, 100]);
  assert.deepEqual(dragged("n", 200, 100, 40, -20), [200, 120]);
  assert.deepEqual(dragged("w", 200, 100, 900, 0), [8, 100]);
  const [w, h] = dragged("se", 200, 100, -900, -900);
  assert.ok(h >= 8 && Math.abs(w / h - 2) < 0.001);
});

it("the turn handle holds at the quarter turns", () => {
  // Catches: a picture that cannot be set upright again by hand, or an angle past a full turn.
  assert.deepEqual([snapped(88.4), snapped(-91.2), snapped(359), snapped(40.4), snapped(-10)], [90, 270, 0, 40, 350]);
  assert.deepEqual([snapped(40.4, true), snapped(-10, true)], [45, 345]);
  // Catches: the pointer over a side handle showing the wrong way once the picture lies on its side.
  assert.deepEqual([turnedCursor("ns", 90), turnedCursor("nwse", 45), turnedCursor("ew", 180)], ["ew", "ns", "ew"]);
});
