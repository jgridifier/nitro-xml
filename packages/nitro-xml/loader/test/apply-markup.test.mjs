// SPDX-License-Identifier: MIT
import { it } from "node:test";
import assert from "node:assert/strict";
import { Op, applyCommandBuffer } from "../apply.js";

it("markup is read as a child of the element it goes into", () => {
  // Catches: an equation's `<math>` parsed inside an SVG element, where it is an unknown element and draws nothing.
  const got = [];
  const root = { replaceChildren() {}, insertAdjacentHTML: (...a) => got.push(a) };
  const b = new Uint8Array(9);
  b[0] = Op.SetInnerMarkup;
  const view = new DataView(b.buffer);
  view.setUint32(5, 7, true);
  const res = applyCommandBuffer(b, { root, resolve: (i) => (i === 7 ? "<math><mi>a</mi></math>" : null) });
  assert.equal(res.ops, 1);
  assert.deepEqual(got, [["beforeend", "<math><mi>a</mi></math>"]]);
});
