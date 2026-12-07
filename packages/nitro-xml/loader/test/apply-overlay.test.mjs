// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { applyCommandBuffer } from "../apply.js";

const el = () => ({
  children: [],
  parent: null,
  appendChild(c) {
    c.parent = this;
    this.children.push(c);
  },
  remove() {
    if (this.parent) this.parent.children.splice(this.parent.children.indexOf(this), 1);
    this.parent = null;
  },
  replaceChildren() {
    this.children = [];
  },
});

const create = (id, parent) => {
  const b = new Uint8Array(13);
  b[0] = 5;
  new DataView(b.buffer).setUint32(1, id, true);
  new DataView(b.buffer).setUint32(9, parent, true);
  return b;
};
const OVERLAY = Uint8Array.of(12);
const frame = (...parts) => Uint8Array.from(parts.flatMap((p) => [...p]));

describe("overlay frames", () => {
  it("replace only the overlay and keep the grid nodes on the page", () => {
    // Catches: a selection-only frame wiping the cells, or leaving the previous selection's nodes behind.
    globalThis.document = { createElement: () => el() };
    try {
      const root = el();
      const target = { root, nodes: new Map(), resolve: () => "div" };
      applyCommandBuffer(frame(create(1, 0), create(2, 1), OVERLAY, create(3, 1)), target);
      const grid = target.nodes.get(1);
      const cell = target.nodes.get(2);
      assert.deepEqual(grid.children, [cell, target.nodes.get(3)]);

      const res = applyCommandBuffer(frame(OVERLAY, create(4, 1)), target);
      assert.equal(res.part, true);
      assert.deepEqual(grid.children, [cell, target.nodes.get(4)]);
      assert.equal(target.nodes.has(3), false);
      assert.equal(target.nodes.get(2), cell);

      // A whole frame afterwards starts over and does not remove nodes of the overlay it replaces twice.
      const whole = applyCommandBuffer(frame(create(1, 0), create(5, 1), OVERLAY, create(6, 1)), target);
      assert.equal(whole.part, false);
      assert.equal(root.children.length, 1);
      assert.equal(root.children[0].children.length, 2);
    } finally {
      delete globalThis.document;
    }
  });
});
