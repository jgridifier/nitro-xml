// Catches: Paste Values writing the copied formulas (or Transpose silently writing formulas whose references would point at the wrong cells), and Paste Formulas losing the formulas' relative shift.
import test from "node:test";
import assert from "node:assert/strict";
import { PASTE_MODES, pasteBlock } from "../lazy/xlsx-paste-modes.js";
import { parseTsv } from "../lazy/input-proxy.js";

const copied = { rows: [["5", "=A1*2"]], row: 0, col: 0 };
const mine = { text: "5\t10", copied, copiedText: "5\t10", parse: parseTsv };

test("Values writes the displayed text, Formulas keeps the formulas and where they came from", () => {
  assert.deepEqual(pasteBlock("values", mine), { rows: [["5", "10"]], from: null });
  const f = pasteBlock("formulas", mine);
  assert.deepEqual(f.rows, [["5", "=A1*2"]]);
  assert.equal(f.from, copied);
  // Text from outside the app has no formulas to keep.
  assert.deepEqual(pasteBlock("formulas", { ...mine, text: "x\ty" }), { rows: [["x", "y"]], from: null });
});

test("Transpose swaps rows and columns of values and refuses formulas", () => {
  const values = { ...mine, text: "1\t2\t3\n4\t5\t6", copied: null };
  assert.deepEqual(pasteBlock("transpose", values).rows, [["1", "4"], ["2", "5"], ["3", "6"]]);
  const ragged = { ...values, text: "1\t2\n3" };
  assert.deepEqual(pasteBlock("transpose", ragged).rows, [["1", "3"], ["2", ""]]);
  assert.throws(() => pasteBlock("transpose", mine), (e) => e.code === "paste_transpose_formulas");
});

test("only the modes the editor can do are wired", () => {
  assert.deepEqual(Object.keys(PASTE_MODES).sort(), ["home.paste-formatting", "home.paste-formulas", "home.paste-transpose", "home.paste-values"]);
  assert.equal(PASTE_MODES["constructor"], undefined);
});
