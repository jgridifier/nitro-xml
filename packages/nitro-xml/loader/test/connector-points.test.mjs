// SPDX-License-Identifier: MIT
import test from "node:test";
import assert from "node:assert/strict";
import { aimAt } from "../lazy/ribbon/place.js";

const box = (x, y, w, h) => [x, y, x + w, y + h, x + w / 2, y, x, y + h / 2, x + w / 2, y + h, x + w, y + h / 2];

test("a line end jumps to the near connection point of the shape in front", () => {
  // Catches: the end jumping to a point of a panel behind the box under the pointer, or to a far point of the right
  // shape; and dots showing with the pointer away from every shape.
  const shapes = [box(0, 0, 400, 300), box(100, 100, 100, 60)];
  assert.deepEqual(aimAt(shapes, { x: 205, y: 133 }, 10).hit, [200, 130]);
  const inside = aimAt(shapes, { x: 150, y: 130 }, 10);
  assert.equal(inside.hit, null);
  assert.deepEqual(inside.points, [[150, 100], [100, 130], [150, 160], [200, 130]]);
  assert.deepEqual(aimAt(shapes, { x: 30, y: 30 }, 10).points[0], [200, 0]);
  assert.equal(aimAt(shapes, { x: 600, y: 30 }, 10), null);
  assert.equal(aimAt([], { x: 0, y: 0 }, 10), null);
});
