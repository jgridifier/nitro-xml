// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { linkAddress } from "../lazy/ribbon/spacing-dialog.js";

const chrome = (plink) => ({ querySelector: (sel) => (sel === "[data-plink]" && plink != null ? { dataset: { plink } } : null) });

describe("Insert Hyperlink starts from the current link (#558)", () => {
  it("reads the chrome's data-plink, and starts blank with no link or no chrome", () => {
    // Catches: Edit Link over linked text or a linked shape opening an empty box (the address typed again), or the
    // dialog throwing when it opens from Ctrl+K before the chrome exists.
    assert.equal(linkAddress(chrome("https://example.com/c?a=1&b=2")), "https://example.com/c?a=1&b=2");
    assert.equal(linkAddress(chrome("")), "");
    assert.equal(linkAddress(chrome(null)), "");
    assert.equal(linkAddress(null), "");
  });
});
