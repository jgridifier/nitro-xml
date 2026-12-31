// Catches: Paste Values writing the copied formulas (or Transpose silently writing formulas whose references would point at the wrong cells), and Paste Formulas losing the formulas' relative shift.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { CLIP_OPTIONS, PASTE_MODES, pasteBlock, specOf } from "../lazy/xlsx-paste-modes.js";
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

test("every Paste option is one the engine knows", () => {
  const rust = readFileSync(new URL("../../../../rs/crates/nitro-xml-xlsx/src/edit/paste_special.rs", import.meta.url), "utf8");
  const modes = new Set([...rust.matchAll(/^ {4}\("(\w+)", PasteMode::/gm)].map((m) => m[1]));
  assert.ok(modes.size >= 12);
  for (const option of [...CLIP_OPTIONS, ...Object.values(PASTE_MODES)]) assert.ok(modes.has(specOf(option).mode), option);
  assert.deepEqual(specOf("transpose"), { mode: "all", transpose: true });
  assert.deepEqual(specOf("columnWidths"), { mode: "all", keepColumnWidths: true });
  assert.equal(PASTE_MODES["constructor"], undefined);
});
