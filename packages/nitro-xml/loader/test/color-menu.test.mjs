// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { STANDARD, swatchHex, themeGrid, tint } from "../lazy/ribbon/color-menu.js";

// Office 2007's theme: what the demo deck carries.
const THEME = ["FFFFFF", "000000", "EEECE1", "1F497D", "4F81BD", "C0504D", "9BBB59", "8064A2", "4BACC6", "F79646"];

describe("colour picker grid", () => {
  it("shows the tints the painter resolves, and names them as PowerPoint does", () => {
    // Catches: the swatch math drifting from the painter's lumMod/lumOff (the Rust test
    // catches_grid_swatch_colours_differing_from_what_the_saved_tint_paints asserts the same five values), or a swatch
    // without PowerPoint's "Colour, Slot, Lighter N%" name.
    const accent1 = themeGrid(THEME).map((row) => row[4]);
    assert.deepEqual(
      accent1.map((c) => c.hex),
      ["4F81BD", "DCE6F2", "B9CDE5", "95B3D7", "376092", "254061"],
    );
    assert.deepEqual(
      accent1.map((c) => c.value),
      ["scheme:accent1", "scheme:accent1:20000:80000", "scheme:accent1:40000:60000", "scheme:accent1:60000:40000", "scheme:accent1:75000", "scheme:accent1:50000"],
    );
    assert.equal(accent1[3].name, "Blue, Accent 1, Lighter 40%");
    assert.equal(accent1[4].name, "Blue, Accent 1, Darker 25%");
    assert.equal(themeGrid(THEME)[0][0].name, "White, Background 1");
  });

  it("is ten columns of six rows, with PowerPoint's own steps for the black and white columns", () => {
    // Catches: the Background and Text columns using the accents' steps (white has no lighter tint).
    const grid = themeGrid(THEME);
    assert.equal(grid.length, 6);
    assert.ok(grid.every((r) => r.length === 10));
    assert.deepEqual(
      grid.map((r) => r[0].value),
      ["scheme:bg1", "scheme:bg1:95000", "scheme:bg1:85000", "scheme:bg1:75000", "scheme:bg1:65000", "scheme:bg1:50000"],
    );
    assert.equal(grid[1][1].value, "scheme:tx1:50000:50000");
    assert.equal(STANDARD.length, 10);
  });

  it("shows a stored last-used choice through the open deck's theme", () => {
    // Catches: the swatch under the face button staying on an old deck's colour after another deck (or theme) opened.
    assert.equal(swatchHex("scheme:accent1:60000:40000", THEME), tint("4F81BD", 60, 40));
    assert.equal(swatchHex("scheme:accent2", ["FFFFFF", "000000", "EEECE1", "1F497D", "4F81BD", "00FF00", "9BBB59", "8064A2", "4BACC6", "F79646"]), "00FF00");
    assert.equal(swatchHex("#c00000", THEME), "C00000");
    assert.equal(swatchHex("none", THEME), null);
  });
});
