// SPDX-License-Identifier: MIT
/**
 * A range of table cells selected as one (lazy; pptx-caret.js imports it): a drag from one cell into another, or Shift+click
 * in another cell of the table the caret is in, as PowerPoint does. The range is the rectangle between the two corner cells; its
 * cells are drawn tinted over the table. The engine is told the range (`pptx-cell-range`) so Merge Cells and the cell alignments
 * know what they act on and the ribbon enables Merge Cells only for more than one cell; any press, key or edit ends it.
 */
const STYLE =
  ".nxpr{position:absolute;z-index:4;pointer-events:none;top:0;left:0;width:100%;height:100%;overflow:hidden}" +
  ".nxpr-c{position:absolute;box-sizing:border-box;background:var(--nx-canvas-text-sel,rgba(15,108,189,.3));outline:1px solid var(--nx-canvas-select,#0f6cbd);outline-offset:-1px}";

/**
 * The rectangle of cells between the corners of `range`, `[top, left, bottom, right]`, grown until it cuts through no merged
 * cell, as PowerPoint selects them. `tds` are the table's painted cells (a cell that a merge covers is not painted).
 */
export function wholeCells({ from, to }, tds) {
  let [r0, c0, r1, c1] = [Math.min(from[0], to[0]), Math.min(from[1], to[1]), Math.max(from[0], to[0]), Math.max(from[1], to[1])];
  const spans = [...tds].filter((td) => td.rowSpan > 1 || td.colSpan > 1);
  for (let grew = spans.length > 0; grew; ) {
    grew = false;
    for (const td of spans) {
      const [top, left] = [+td.dataset.rowIndex, +td.dataset.cellIndex];
      const [bottom, right] = [top + td.rowSpan - 1, left + td.colSpan - 1];
      if (top > r1 || bottom < r0 || left > c1 || right < c0) continue;
      if (top >= r0 && bottom <= r1 && left >= c0 && right <= c1) continue;
      [r0, c0, r1, c1] = [Math.min(r0, top), Math.min(c0, left), Math.max(r1, bottom), Math.max(c1, right)];
      grew = true;
    }
  }
  return [r0, c0, r1, c1];
}

/**
 * @param {{ el: any, sr: ShadowRoot, v: HTMLElement, dom: HTMLElement, send: (arg: string) => Promise<unknown> }} o
 */
export function attachCellRange(o) {
  const st = document.createElement("style");
  st.textContent = STYLE;
  o.sr.appendChild(st);
  const layer = document.createElement("div");
  layer.className = "nxpr";
  layer.dataset.testid = "cell-range";
  o.v.appendChild(layer);
  /** `{ table, from: [row, col], to: [row, col] }` while cells are selected as a range. */
  let range = null;

  const tds = (table) => o.dom.querySelectorAll(`[data-element-id="${CSS.escape(table)}"] td[data-row-index]`);
  const draw = () => {
    layer.textContent = "";
    if (!range) return;
    const vr = o.v.getBoundingClientRect();
    const painted = tds(range.table);
    const [r0, c0, r1, c1] = wholeCells(range, painted);
    for (const td of painted) {
      const r = +td.dataset.rowIndex;
      const c = +td.dataset.cellIndex;
      if (r < r0 || r > r1 || c < c0 || c > c1) continue;
      const b = td.getBoundingClientRect();
      const box = document.createElement("div");
      box.className = "nxpr-c";
      box.style.left = b.left - vr.left + "px";
      box.style.top = b.top - vr.top + "px";
      box.style.width = b.width + "px";
      box.style.height = b.height + "px";
      layer.appendChild(box);
    }
  };
  const tell = () => {
    const arg = range ? [range.table, ...wholeCells(range, tds(range.table))].join(":") : "";
    return o.send(arg).catch((err) => o.el._fail && o.el._fail(err));
  };

  return {
    /** The cells are selected as a range. */
    get active() {
      return !!range;
    },
    /** The range, as `{ table, from, to }` (0-based `[row, col]` corners), or null. */
    get range() {
      return range && { table: range.table, from: [...range.from], to: [...range.to] };
    },
    /** Select the rectangle of cells between `from` and `to` of `table`; the same range again changes nothing. */
    set(table, from, to) {
      const same = range && range.table === table && range.from[0] === from[0] && range.from[1] === from[1] && range.to[0] === to[0] && range.to[1] === to[1];
      range = { table, from: [...from], to: [...to] };
      draw();
      return same ? Promise.resolve() : tell();
    },
    /** Let go of the range; the engine is told only when there was one. */
    clear() {
      if (!range) return Promise.resolve();
      range = null;
      draw();
      return tell();
    },
    /** Forget the range without telling the engine (it dropped the range itself when an edit ran). */
    reset() {
      range = null;
      draw();
    },
    redraw: draw,
  };
}
