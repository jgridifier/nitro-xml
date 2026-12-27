// SPDX-License-Identifier: MIT
// Which cell Up and Down go to from the first and last line of a pptx table cell, and the lines of a text that hold no text
// (loader/lazy/pptx-cell.js).
import { test } from "node:test";
import assert from "node:assert/strict";
import { wholeCells } from "../lazy/pptx-cell-range.js";
import { blankLineNear, blankLines, cellAcross, onBlankLine, splitCell } from "../lazy/pptx-cell.js";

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

/**
 * Paragraphs as the painter lays them out, 20 px a line from y = 0: each is a list of lines, each a string (`""` for a line
 * without text). A paragraph's lines are parted by line breaks.
 */
function paragraphs(list, cell = false) {
  let y = 0;
  const box = () => { const top = y; return () => ({ top, bottom: top + 20, height: 20 }); };
  return list.map((lines) => {
    const start = y;
    const atoms = [];
    let eol = null;
    let holder = null;
    lines.forEach((text, i) => {
      const rect = box();
      if (text) atoms.push({ firstChild: { data: text }, getBoundingClientRect: rect });
      if (i < lines.length - 1) atoms.push({ br: true, firstChild: { data: "\u000b" }, getBoundingClientRect: rect });
      else if (!text && i) eol = { eol: true, hasAttribute: () => true, getBoundingClientRect: rect };
      else if (!text) holder = { hasAttribute: () => false, getBoundingClientRect: rect };
      y += 20;
    });
    const end = y;
    const block = { querySelector: (sel) => (sel.includes("eol") ? eol : eol || holder) };
    return {
      ...block, atoms, nodes: cell ? [block] : undefined, atomNodes: cell ? [eol, holder].filter(Boolean) : undefined,
      getBoundingClientRect: () => ({ top: start, bottom: end, height: end - start }),
    };
  });
}

test("a press on a line without text puts the caret on that line", () => {
  // Catches: a click on an empty paragraph, on the empty line after a trailing line break or between two breaks putting the
  // caret in the nearest line that has text, in a text box and in a table cell; and one on a text line going to a blank line.
  for (const cell of [false, true]) {
    // "One" / "" / "Four", break, "" / "a", break, break, "b": lines at 0, 20, 40, 60, 80, 100, 120.
    const paras = paragraphs([["One"], [""], ["Four", ""], ["a", "", "b"]], cell);
    const lines = blankLines(paras, (p) => p.atoms);
    assert.deepEqual(lines.map((l) => l.offset), [4, 10, 13]);
    const press = (y, textTop) => {
      const blank = blankLineNear(lines, y);
      return onBlankLine(blank, { top: textTop, bottom: textTop + 20 }, y) ? blank.offset : null;
    };
    assert.equal(press(28, 40), 4);
    assert.equal(press(65, 40), 10);
    assert.equal(press(110, 120), 13);
    assert.equal(press(45, 40), null);
    assert.equal(press(5, 0), null);
  }
});

test("the caret of a line without text is drawn on that line", () => {
  // Catches: the caret of an empty paragraph drawn at the start of the next one, or, after Enter at the end of the text, still
  // at the end of the line above.
  const paras = paragraphs([["One"], [""]]);
  const line = blankLines(paras, (p) => p.atoms).find((l) => l.offset === 4);
  assert.equal(line.node.getBoundingClientRect().top, 20);
  // A shape with nothing in it is placed by its prompt or by the cell's box.
  assert.deepEqual(blankLines(paragraphs([[""]]), (p) => p.atoms), []);
});

test("a range of cells takes in the whole of a merged cell it touches", () => {
  // Catches: dragging over part of a merged cell selecting a range that cuts through it, so Merge Cells was refused and a
  // fill or a format missed the rest of the area shown as one cell.
  const cell = ([row, col, rowSpan = 1, colSpan = 1]) => ({ dataset: { rowIndex: String(row), cellIndex: String(col) }, rowSpan, colSpan });
  // Row 0: A, B over two columns. Row 1: D over two rows, E, F. Row 2: H, I.
  const tds = [[0, 0], [0, 1, 1, 2], [1, 0, 2, 1], [1, 1], [1, 2], [2, 1], [2, 2]].map(cell);
  assert.deepEqual(wholeCells({ from: [1, 1], to: [0, 1] }, tds), [0, 1, 1, 2]);
  // B's area reaches D's row only through E, so D joins too when the range starts there.
  assert.deepEqual(wholeCells({ from: [0, 1], to: [1, 0] }, tds), [0, 0, 2, 2]);
  assert.deepEqual(wholeCells({ from: [2, 2], to: [1, 1] }, tds), [1, 1, 2, 2]);
});
