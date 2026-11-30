// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { normalizeAddress } from "../lazy/link-ui.js";

describe("link box address normalisation", () => {
  it("adds a scheme the way Word does, and never invents one for a scheme already typed", () => {
    // Catches: "example.com" saved as a relative target Word cannot open, or a typed javascript: scheme rewritten into https.
    assert.equal(normalizeAddress(" example.com/a "), "https://example.com/a");
    assert.equal(normalizeAddress("team@example.com"), "mailto:team@example.com");
    assert.equal(normalizeAddress("http://a.io"), "http://a.io");
    assert.equal(normalizeAddress("javascript:alert(1)"), "javascript:alert(1)");
    assert.equal(normalizeAddress(""), "");
  });
});
