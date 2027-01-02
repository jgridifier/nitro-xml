// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { slideOf } from "../lazy/hyperlink.js";

describe("links to a slide of the same deck", () => {
  it("names the slide a jump leads to, skipping what a show skips", () => {
    // Catches: a link to slide 3 opening slide 4 (numbers from 1, slides from 0), Next slide on a hidden slide landing on
    // it, a jump past either end wrapping round, or a web address taken for a slide.
    assert.equal(slideOf("#slide=3", 0, 10), 2);
    assert.equal(slideOf("#slide=11", 0, 10), null);
    assert.equal(slideOf("#first", 4, 10), 0);
    assert.equal(slideOf("#last", 4, 10), 9);
    assert.equal(slideOf("#previous", 0, 10), null);
    assert.equal(slideOf("#next", 9, 10), null);
    const hidden = (at, dir) => at + 2 * dir; // the slide next to this one is hidden
    assert.equal(slideOf("#next", 4, 10, hidden), 6);
    assert.equal(slideOf("#previous", 4, 10, hidden), 2);
    assert.equal(slideOf("#next", 9, 10, () => -1), null);
    assert.equal(slideOf("#end", 4, 10), null);
    assert.equal(slideOf("https://example.com/#slide=3", 4, 10), null);
  });
});
