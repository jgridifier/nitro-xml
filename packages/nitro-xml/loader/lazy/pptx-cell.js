// SPDX-License-Identifier: MIT
/**
 * Table cells for the pptx text caret (lazy; pptx-caret.js imports it). A cell is named `<table element id>#<row>,<col>`
 * everywhere a text box is named by its element id, so the caret, selection and key code treat its text like any shape's:
 * one flat string, paragraphs joined by '\n'. This module only knows how the painter lays a cell out:
 *   - `<td data-row-index data-cell-index>` inside `[data-pptx-kind="table"]`;
 *   - paragraphs are `div.pptxv-table-para` blocks, or runs (`span.pptxv-table-run`, `br`) directly in the cell with a
 *     zero-height `div.pptxv-table-para-break` between paragraphs;
 *   - an empty cell paints one span marked `data-pptx-empty-cell` holding a single space, which is no text (a cell whose
 *     text is one space paints a `span.pptxv-table-run`).
 */

const ID = /^(.*)#(\d+),(\d+)$/;

/** `{ table, row, col }` of a cell id, or null for a shape id. */
export const splitCell = (id) => {
  const m = ID.exec(id);
  return m && { table: m[1], row: +m[2], col: +m[3] };
};

export const cellId = (table, row, col) => `${table}#${row},${col}`;

/** The `<td>` a cell id names in the slide DOM, or null. */
export const cellEl = (dom, id) => {
  const c = splitCell(id);
  return c && dom.querySelector(`[data-element-id="${CSS.escape(c.table)}"] td[data-row-index="${c.row}"][data-cell-index="${c.col}"]`);
};

/** The id of the cell a `<td>` is. */
export const idOfCell = (td) => {
  const table = td.closest('[data-pptx-kind="table"]');
  return table && cellId(table.dataset.elementId, td.dataset.rowIndex, td.dataset.cellIndex);
};

/** The id of the cell below (`down`) or above the cell `id` in its column, a merged cell that reaches there included; null at the table's edge. */
export const cellAcross = (dom, id, down) => {
  const c = splitCell(id);
  const here = c && cellEl(dom, id);
  if (!here) return null;
  const row = down ? c.row + here.rowSpan : c.row - 1;
  const table = here.closest('[data-pptx-kind="table"]');
  const hit = [...table.querySelectorAll("td[data-row-index]")].find((td) => {
    const [r, k] = [+td.dataset.rowIndex, +td.dataset.cellIndex];
    return r <= row && row < r + td.rowSpan && k <= c.col && c.col < k + td.colSpan;
  });
  return hit ? idOfCell(hit) : null;
};

const isPara = (n) => n.classList && n.classList.contains("pptxv-table-para");
const isBreak = (n) => n.classList && n.classList.contains("pptxv-table-para-break");

/**
 * The paragraphs of a cell as objects the caret code reads like `.pptxv-para` elements: `atomNodes` (spans and line breaks in
 * order) and a bounding rect. An empty cell has one paragraph with no atoms.
 */
export const cellParas = (td) => {
  const paras = [];
  const open = () => paras.push({ cell: true, atomNodes: [], nodes: [] });
  for (const n of td.children) {
    if (isPara(n)) {
      paras.push({ cell: true, nodes: [n], atomNodes: [...n.querySelectorAll("span, br")] });
    } else if (isBreak(n)) {
      open();
    } else if (n.localName === "span" || n.localName === "br") {
      if (!paras.length || paras[paras.length - 1].nodes[0] && isPara(paras[paras.length - 1].nodes[0])) open();
      const p = paras[paras.length - 1];
      p.nodes.push(n);
      p.atomNodes.push(n);
    }
  }
  if (!paras.length) open();
  // The painter's stand-in for an empty cell holds no text. Only the span the painter marks is one: a cell whose text is
  // one space is a run like any other, and is one character long.
  if (paras.length === 1 && paras[0].atomNodes.length === 1 && paras[0].atomNodes[0].hasAttribute("data-pptx-empty-cell")) paras[0].atomNodes = [];
  for (const p of paras) {
    p.getBoundingClientRect = () => {
      const rects = p.nodes.map((n) => n.getBoundingClientRect()).filter((r) => r.width || r.height);
      if (!rects.length) return emptyBox(td);
      const left = Math.min(...rects.map((r) => r.left));
      const top = Math.min(...rects.map((r) => r.top));
      const right = Math.max(...rects.map((r) => r.right));
      const bottom = Math.max(...rects.map((r) => r.bottom));
      return { left, top, right, bottom, width: right - left, height: bottom - top, x: left, y: top };
    };
  }
  return paras;
};

/** The content box of a cell (its rect inside the padding). */
const emptyBox = (td) => {
  const r = td.getBoundingClientRect();
  const s = getComputedStyle(td);
  const pl = parseFloat(s.paddingLeft) || 0;
  const pt = parseFloat(s.paddingTop) || 0;
  const pr = parseFloat(s.paddingRight) || 0;
  const line = parseFloat(s.fontSize) * 1.2 || 0;
  const left = r.left + pl;
  const top = r.top + pt;
  const right = r.right - pr;
  return { left, top, right, bottom: top + line, width: right - left, height: line, x: left, y: top };
};

/** Caret rect of an empty cell: where its first typed letter will land. */
export const emptyCellCaret = (td) => {
  const b = emptyBox(td);
  const a = getComputedStyle(td).textAlign;
  const x = a === "center" ? (b.left + b.right) / 2 : a === "right" || a === "end" ? b.right : b.left;
  return { x, top: b.top, h: b.height };
};

/**
 * A status message under the slide (a refusal: why nothing changed). One node per element, shown until the next press
 * or key. Shares the Format Painter message's look (`.stage>.pnt-msg`) where the shell has a stage.
 */
export const messenger = (sr, v) => {
  let note = null;
  return {
    say(message) {
      if (!note) {
        note = document.createElement("div");
        note.className = "pnt-msg";
        note.setAttribute("role", "alert");
        note.dataset.testid = "table-cell-message";
        const stage = sr.querySelector(".stage");
        if (stage) stage.appendChild(note);
        else {
          note.style.cssText = "position:absolute;left:50%;bottom:12px;transform:translateX(-50%);z-index:30;max-width:90%;padding:6px 12px;background:#fff;color:#111;border:1px solid #888;border-radius:4px;font:13px sans-serif";
          v.appendChild(note);
        }
      }
      note.textContent = message;
      note.hidden = false;
    },
    clear() {
      if (note) note.hidden = true;
    },
    remove() {
      if (note) note.remove();
      note = null;
    },
  };
};

/** Report an engine refusal (`pe`): the status message, and an `error` event for the host. Never fatal. */
export const refusal = (el, m, pe) => {
  m.say(pe.message);
  el._emitError(Object.assign(new Error(pe.message), { code: pe.code }));
};
