// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { SYMBOL_SUBSETS, charOfCode } from "../lazy/ribbon/symbol-dialog.js";
import { tabsFor } from "../lazy/ribbon/commands.js";

describe("Insert > Symbol (#1434)", () => {
  it("reads a typed character code the ways Office takes it, and refuses what is not a character", () => {
    // Catches: a code typed with U+ or 0x not found, lower case refused, or a control character / surrogate half pasted.
    assert.equal(charOfCode("00A9"), "©");
    assert.equal(charOfCode("U+2122"), "™");
    assert.equal(charOfCode("0x20ac"), "€");
    assert.equal(charOfCode("1F600"), "😀");
    for (const bad of ["", "zz", "0009", "D800", "110000", "9f"]) assert.equal(charOfCode(bad), null, bad);
  });
  it("lists each subset once, with no control characters", () => {
    // Catches: a duplicated subset name, or a stray newline/tab pasted as a symbol.
    const names = SYMBOL_SUBSETS.map(([n]) => n);
    assert.equal(new Set(names).size, names.length);
    for (const [, chars] of SYMBOL_SUBSETS) for (const ch of chars) assert.ok(ch.codePointAt(0) >= 0x20, JSON.stringify(ch));
  });
  it("puts a Symbol button on PowerPoint's and Word's Insert tab", () => {
    // Catches: the Symbols group missing from either editor, or wired to an engine command the strip does not emit.
    for (const [format, unit] of [["pptx", "Slide"], ["docx", "Page"]]) {
      const tabs = tabsFor(format, unit, true);
      const g = tabs.Insert.find((x) => x.g === "Symbols");
      assert.ok(g, `${format} Insert has no Symbols group`);
      const symbol = g.big.find((b) => b.dlg === "symbol");
      assert.ok(symbol, `${format} Symbols has no Symbol button`);
      assert.equal(symbol.c, undefined);
    }
  });
});
