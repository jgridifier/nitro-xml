// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { EQ_STRUCTURES, EQ_SYMBOLS, equationCommand, insertAt } from "../lazy/ribbon/equation-dialog.js";

const find = (node, pred, out = []) => {
  if (Array.isArray(node)) for (const n of node) find(n, pred, out);
  else if (node && typeof node === "object") {
    if (pred(node)) out.push(node);
    for (const v of Object.values(node)) if (v && typeof v === "object") find(v, pred, out);
  }
  return out;
};

describe("PowerPoint Insert > Equation", () => {
  it("is on Insert > Symbols before Symbol while editing PowerPoint or Word, and not read-only", () => {
    // Catches: the button missing, sent straight to the engine (it opens the editor), or shown where nothing handles
    // it (a read-only document).
    const eq = find(tabsFor("pptx", "Slide", true), (n) => n.dlg === "equation");
    assert.equal(eq.length, 1);
    assert.equal(eq[0].c, "insert.equation");
    const group = find(tabsFor("pptx", "Slide", true), (n) => n.g === "Symbols")[0];
    assert.deepEqual(
      group.big.map((b) => b.l),
      ["Equation", "Symbol"],
    );
    assert.equal(find(tabsFor("pptx", "Slide", false), (n) => n.dlg === "equation").length, 0);
    const word = find(tabsFor("docx", "Page", true), (n) => n.dlg === "equation");
    assert.equal(word.length, 1);
    assert.equal(word[0].c, "insert.equation");
    assert.deepEqual(
      find(tabsFor("docx", "Page", true), (n) => n.g === "Symbols")[0].big.map((b) => b.l),
      ["Equation", "Symbol"],
    );
    assert.equal(find(tabsFor("docx", "Page", false), (n) => n.dlg === "equation").length, 0);
  });

  it("builds the engine command as JSON, so text with = or quotes reaches it whole", () => {
    // Catches: `insert.equation=x=1` (the engine would split at the first `=`), quotes breaking the argument, and
    // Update inserting a second equation.
    assert.equal(equationCommand(' x="a"=1 ', false), 'insert.equation={"linear":"x=\\"a\\"=1"}');
    assert.equal(equationCommand("E=mc^2", true), 'equation.edit={"linear":"E=mc^2"}');
  });

  it("puts a symbol or a structure at the caret, replacing the selection, with the caret in its first box", () => {
    // Catches: templates appended at the end instead of the caret, the selection kept, and the caret left after the
    // template instead of in the box to fill.
    assert.deepEqual(insertAt("a+b", 1, 1, "±"), { text: "a±+b", caret: 2 });
    assert.deepEqual(insertAt("a+b", 0, 3, "()/()", 1), { text: "()/()", caret: 1 });
    assert.deepEqual(insertAt("x", 9, 9, "^()", 2), { text: "x^()", caret: 3 });
    for (const [name, tpl, at] of EQ_STRUCTURES) {
      assert.ok(name && tpl.length > 0, name);
      assert.ok(at >= 0 && at <= tpl.length, `${name} caret inside its template`);
    }
    assert.ok([...EQ_SYMBOLS].length > 40);
  });
});
