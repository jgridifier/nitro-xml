// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { command, dragged } from "../lazy/pptx-crop.js";

const near = (got, want) => got.forEach((n, i) => assert.ok(Math.abs(n - want[i]) < 1e-9, `${got} is not ${want}`));

describe("Crop handles", () => {
  it("moves the edge that is dragged, inside the image", () => {
    // Catches: an edge going the wrong way, past the image's own edge or past the opposite one.
    near(dragged([0, 0, 0, 0], "l", 0.25, 0.4), [0.25, 0, 0, 0]);
    near(dragged([0, 0, 0.1, 0], "r", 0.05, 0), [0, 0, 0.05, 0]);
    near(dragged([0.1, 0, 0, 0], "l", -0.5, 0), [0, 0, 0, 0]);
    near(dragged([0, 0, 0.4, 0], "l", 0.9, 0), [0.58, 0, 0.4, 0]);
    near(dragged([0, 0.1, 0, 0.1], "rb", -0.2, -0.3), [0, 0.1, 0.2, 0.4]);
    near(dragged([0, 0.1, 0, 0.1], "lt", 0.2, 0.3), [0.2, 0.4, 0, 0.1]);
  });

  it("moves the image behind a frame that keeps its size", () => {
    // Catches: a gap beside the image, and a frame that grows or shrinks as the image is dragged.
    near(dragged([0.2, 0.1, 0.2, 0], "", 0.1, 0.05), [0.1, 0.05, 0.3, 0.05]);
    near(dragged([0.2, 0.1, 0.2, 0], "", 0.9, -0.9), [0, 0.1, 0.4, 0]);
    assert.equal(command([0.1, 0, 0.3, -1e-17], true), 'picture.crop={"left":10,"top":0,"right":30,"bottom":0,"keepBox":true}');
    assert.equal(command([0.123456789, 0, 0, 0], false), 'picture.crop={"left":12.3457,"top":0,"right":0,"bottom":0}');
  });
});
