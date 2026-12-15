// SPDX-License-Identifier: MIT
// Drag-move of the selected cells by their border (lazy: off the eager budget). Hovering the border shows the move
// cursor; dragging it shows the target outline and its address; dropping moves the cells (`moveCells`: references to
// them follow), Ctrl+drop copies them (`pasteCells`). Dropping onto cells that hold data asks first. Escape cancels.
// The engine owns every rule and refusal (el._nxClip); this file is the pointer handling and the drawing.
import { applyChromePatch } from "./chrome-patch.js";
import { hostAction } from "./autofilter.js";
import { confirmReplace, injectStyle, showRefusal } from "./xlsx-clip-ui.js";

const MAX_ROW = 1048575;
const MAX_COL = 16383;
const DRAG_PX = 4; // a press that moves less than this is a click on the border, not a drag

const colName = (c) => {
  let n = c + 1;
  let s = "";
  while (n > 0) {
    const m = (n - 1) % 26;
    s = String.fromCharCode(65 + m) + s;
    n = Math.floor((n - 1) / 26);
  }
  return s;
};
const a1 = (r, c) => colName(c) + (r + 1);
const refOf = (rg) => (rg.r0 === rg.r1 && rg.c0 === rg.c1 ? a1(rg.r0, rg.c0) : `${a1(rg.r0, rg.c0)}:${a1(rg.r1, rg.c1)}`);

export function attach(el) {
  const sr = el.shadowRoot;
  // attach runs again for every document opened in this element: the listeners below belong to the element.
  if (el._nxDragMoveAttached) return;
  el._nxDragMoveAttached = 1;
  injectStyle(el);
  const isMac = /Mac|iPhone|iPad/.test(navigator.platform || "");
  const copies = (e) => (isMac ? e.altKey : e.ctrlKey);
  const view = () => sr.querySelector(".v");
  let drag = null;

  const clear = () => {
    if (!drag) return;
    drag.off.abort();
    drag.target && drag.target.remove();
    drag.tip && drag.tip.remove();
    drag = null;
  };

  const destOf = (d, e) => {
    const at = el._nxGridSel.cellAt(e.clientX, e.clientY);
    if (at) d.last = at;
    const cur = d.last;
    const h = d.src.r1 - d.src.r0;
    const w = d.src.c1 - d.src.c0;
    const row = Math.min(Math.max(d.src.r0 + cur.row - d.grab.row, 0), MAX_ROW - h);
    const col = Math.min(Math.max(d.src.c0 + cur.col - d.grab.col, 0), MAX_COL - w);
    return { r0: row, c0: col, r1: row + h, c1: col + w };
  };

  const draw = (d, e) => {
    const dest = destOf(d, e);
    d.dest = dest;
    const box = el._nxGridSel.rangeBox(dest);
    if (!box) return;
    const copy = copies(e);
    if (!d.target) {
      d.target = document.createElement("div");
      d.target.className = "nx-move-target";
      d.target.dataset.testid = "move-target";
      d.target.dataset.nxUi = "";
      d.tip = document.createElement("div");
      d.tip.className = "nx-move-tip";
      d.tip.dataset.testid = "move-tip";
      d.tip.dataset.nxUi = "";
      sr.append(d.target, d.tip);
    }
    d.target.toggleAttribute("data-copy", copy);
    Object.assign(d.target.style, { left: `${box.left}px`, top: `${box.top}px`, width: `${box.right - box.left}px`, height: `${box.bottom - box.top}px` });
    d.tip.textContent = refOf(dest);
    Object.assign(d.tip.style, { left: `${Math.round(box.right + 6)}px`, top: `${Math.round(box.bottom + 6)}px` });
  };

  const drop = async (d, copy) => {
    const dest = d.dest;
    if (d.sheet == null || !dest) return;
    if (dest.r0 === d.src.r0 && dest.c0 === d.src.c0) return; // dropped where it was: nothing changes
    const clip = el._nxClip;
    if (!clip) throw new Error("drag-move: the clipboard module is not attached");
    const grid = el._nxGridSel;
    await grid.settled();
    const res = await hostAction(el, "host-range-occupied", JSON.stringify({ sheet: d.sheet, range: refOf(dest), skip: copy ? undefined : refOf(d.src) }));
    if (res.action !== "range-occupied" || typeof res.occupied !== "boolean") throw new Error("drag-move: the engine did not say whether the target holds data");
    if (res.occupied && !(await confirmReplace(el, copy ? "Copy" : "Move"))) return;
    const done = copy ? await clip.copyTo(dest.r0, dest.c0) : await clip.move(d.sheet, d.src, d.sheet, dest.r0, dest.c0);
    if (!done) return;
    // The block is selected where it landed.
    const moved = await hostAction(el, "host-goto", refOf(dest));
    if (moved.action !== "goto") throw new Error("drag-move: the engine did not select the dropped cells");
    if ((moved.h != null || moved.hf != null) && el._ch) applyChromePatch(el._ch, moved);
    await grid.afterGoto(moved);
  };

  const finish = (d, e) => {
    const copy = copies(e);
    const moved = d.target !== null;
    clear();
    if (!moved) return;
    void drop(d, copy).catch((err) => void showRefusal(el, err, copy ? "Copy" : "Move").catch((x) => el._emitError(x)));
  };

  sr.addEventListener(
    "pointermove",
    (e) => {
      const grid = el._nxGridSel;
      const v = view();
      if (!grid || !v || drag) return;
      v.classList.toggle("nx-move-cur", !!grid.borderAt(e.clientX, e.clientY));
    },
    { passive: true },
  );

  sr.addEventListener(
    "pointerdown",
    (e) => {
      const grid = el._nxGridSel;
      if (!grid || e.button !== 0 || e.shiftKey || drag) return;
      const rg = grid.borderAt(e.clientX, e.clientY);
      const grab = rg && grid.cellAt(e.clientX, e.clientY);
      if (!rg || !grab) return;
      e.preventDefault();
      e.stopPropagation();
      const off = new AbortController();
      const d = (drag = { src: rg, grab, last: grab, x: e.clientX, y: e.clientY, target: null, tip: null, dest: null, sheet: null, off });
      // The sheet the cells are on, asked while the pointer moves; the drop waits for it.
      const sheetKnown = el.shellAction("ui").then((r) => {
        const tab = ((r.ui || {}).tabs || []).find((t) => t.active);
        d.sheet = tab ? tab.index : 0;
      });
      sheetKnown.catch((err) => {
        clear();
        el._emitError(err);
      });
      const { signal } = off;
      window.addEventListener(
        "pointermove",
        (m) => {
          if (!d.target && Math.hypot(m.clientX - d.x, m.clientY - d.y) < DRAG_PX) return;
          m.preventDefault();
          draw(d, m);
        },
        { signal },
      );
      window.addEventListener(
        "pointerup",
        (u) => {
          if (u.button !== 0) return;
          if (d.target) draw(d, u);
          sheetKnown.then(() => finish(d, u), () => {});
        },
        { signal },
      );
      window.addEventListener("pointercancel", clear, { signal });
      window.addEventListener(
        "keydown",
        (k) => {
          if (k.key !== "Escape") return;
          k.preventDefault();
          k.stopPropagation();
          clear();
        },
        { signal, capture: true },
      );
    },
    { capture: true },
  );
}
