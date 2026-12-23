// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { parseState, thumbOf, zoomStep } from "../lazy/xlsx-scrollbars.js";

describe("Excel scrollbars", () => {
  it("reads the engine's scroll state by axis", () => {
    // Catches: a row number read as a column, or a frame without the attribute (a chart sheet) drawn as a sheet at 0.
    const s = parseState("100 50 192 2000 40 20 1 2 28 36 10 11");
    assert.deepEqual(s.x, { pos: 100, content: 192, start: 40, first: 1, next: 28, back: 36 });
    assert.deepEqual(s.y, { pos: 50, content: 2000, start: 20, first: 2, next: 10, back: 11 });
    assert.equal(parseState(null), null);
    assert.equal(parseState(""), null);
  });

  it("puts the thumb where the sheet is", () => {
    // Catches: a thumb too small to grab on a long sheet, one that leaves its track past the last used row, and a drag to
    // the end that stops short of the last row.
    assert.deepEqual(thumbOf({ pos: 0, view: 500, content: 1000, track: 400 }), { at: 0, len: 200, max: 500, travel: 200, range: 1000 });
    assert.equal(thumbOf({ pos: 500, view: 500, content: 1000, track: 400 }).at, 200);
    const long = thumbOf({ pos: 0, view: 500, content: 1_000_000, track: 400 });
    assert.deepEqual([long.len, long.max], [20, 999_500]);
    const past = thumbOf({ pos: 1500, view: 500, content: 1000, track: 400 });
    assert.deepEqual([past.at, past.len], [300, 100]);
    assert.deepEqual(thumbOf({ pos: 0, view: 500, content: 100, track: 400 }), { at: 0, len: 400, max: 0, travel: 0, range: 500 });
    assert.equal(thumbOf({ pos: 0, view: 0, content: 0, track: 0 }).len, 0);
  });

  it("zooms by 15% and stays in Excel's limits", () => {
    // Catches: a wheel turn past 10% or 400%, which Excel refuses.
    assert.deepEqual([zoomStep(100, true), zoomStep(100, false), zoomStep(395, true), zoomStep(20, false)], [115, 85, 400, 10]);
  });
});
