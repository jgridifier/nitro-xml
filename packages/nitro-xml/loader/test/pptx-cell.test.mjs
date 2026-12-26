// SPDX-License-Identifier: MIT
// Which cell Up and Down go to from the first and last line of a pptx table cell (loader/lazy/pptx-cell.js).
import { test } from "node:test";
import assert from "node:assert/strict";
import { cellAcross, splitCell } from "../lazy/pptx-cell.js";

globalThis.CSS ??= { escape: (s) => s };

/** A painted table: one entry per `<td>` as `[row, col, rowSpan, colSpan]` (cells a merge covers are not painted). */
function slide(cells) {
  const table = { dataset: { elementId: "t" }, querySelectorAll: () => tds };
  const tds = cells.map(([row, col, rowSpan = 1, colSpan = 1]) => ({
    dataset: { rowIndex: String(row), cellIndex: String(col) }, rowSpan, colSpan, closest: () => table,
  }));
  return {
    querySelector: (sel) => {
      const [, r, c] = /row-index="(\d+)"\]\[data-cell-index="(\d+)"/.exec(sel);
      return tds.find((td) => td.dataset.rowIndex === r && td.dataset.cellIndex === c) ?? null;
    },
  };
}
const from = (dom, id, down) => {
  const c = splitCell(cellAcross(dom, id, down) ?? "");
  return c && [c.row, c.col];
};

test("Up and Down go to the cell above and below in the same column", () => {
  // Catches: Up / Down on a cell's first / last line staying in the cell, or landing in another column.
  const dom = slide([[0, 0], [0, 1], [1, 0], [1, 1], [2, 0], [2, 1]]);
  assert.deepEqual(from(dom, "t#1,1", true), [2, 1]);
  assert.deepEqual(from(dom, "t#1,1", false), [0, 1]);
  assert.equal(from(dom, "t#0,0", false), null);
  assert.equal(from(dom, "t#2,0", true), null);
});

test("merged cells are entered at the merge and left past its last row", () => {
  // Catches: Down from a cell merged over two rows looking in a row the merge covers, and a merge over columns missed
  // because the covered cell itself is not painted.
  const dom = slide([[0, 0, 2], [0, 1], [1, 1], [2, 0, 1, 2]]);
  assert.deepEqual(from(dom, "t#0,0", true), [2, 0]);
  assert.deepEqual(from(dom, "t#1,1", true), [2, 0]);
  assert.deepEqual(from(dom, "t#2,0", false), [0, 0]);
});
