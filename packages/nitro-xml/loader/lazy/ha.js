// SPDX-License-Identifier: MIT
import { attachHyperlinks } from "./hyperlink.js";
import { attachTestIds } from "./testids.js";
const RESIZE = 6; // EventKind.Resize
// How each step attaches: 0 attach and go on, 1 wait for the attach, 2 wait but report a failure instead of throwing.
// The chunks are fetched all at once (`chunks`) and attached in this order, which several of them depend on.
// Each `import()` stays a literal so bundlers still find every chunk.
function steps(el) {
  const X = el.localName === "nitro-xlsx", D = el.localName === "nitro-docx", P = el.localName === "nitro-pptx";
  const E = !el._readonly;
  return [
    [1, () => import("./gridlines.js"), "attach", 2],
    [1, () => import("./s.js"), "attach", 1],
    [X, () => import("./autofilter.js"), "attach", 1],
    [D, () => import("./docx-comments.js"), "attach", 0],
    [P, () => import("./pptx-comments.js"), "attach", 0],
    [X, () => import("./xlsx-selection.js"), "attach", 1],
    // Bars on editable sheets (or `scrollbars="show"`), Ctrl+wheel zoom on every one.
    [X, () => import("./xlsx-scrollbars.js"), "attach", 0],
    [E, () => import("./input-proxy.js"), "attach", 1],
    [X && E, () => import("./xlsx-drag-move.js"), "attach", 0],
    [X && E, () => import("./xlsx-validation.js"), "attach", 0],
    [X && E, () => import("./xlsx-cell-shift.js"), "attach", 0],
    [X && E, () => import("./xlsx-names.js"), "attach", 0],
    [X && E, () => import("./xlsx-formulas.js"), "attach", 0],
    [X && E, () => import("./xlsx-error-check.js"), "attach", 0],
    [X && E, () => import("./xlsx-page-layout.js"), "attach", 0],
    [X && E, () => import("./xlsx-fill.js"), "attach", 0],
    [X && E, () => import("./xlsx-pivot.js"), "attach", 0],
    // Slicers filter in a read-only viewer too, for the view alone.
    [X, () => import("./xlsx-slicer-press.js"), "attach", 0],
    [X && E, () => import("./xlsx-outline.js"), "attach", 0],
    [X && E, () => import("./xlsx-rules.js"), "attach", 0],
    // Notes are shown in a read-only viewer too; New / Edit Note need the editor.
    [X, () => import("./xlsx-notes.js"), "attach", 0],
    [X, () => import("./xlsx-comments.js"), "attach", 0],
    [(X || P) && E, () => import("./find-replace.js"), "attach", 0],
    [1, () => import("./host-ribbon.js"), "attachRibbon", 1],
    [1, () => import("./ext.js"), "attach", 1],
    [1, () => import("./print.js"), "attach", 0],
    [X && E, () => import("./xlsx-header-resize.js"), "attach", 0],
    [X && E, () => import("./xlsx-font-advances.js"), "attach", 0],
    // After the cell-shift dialogs, the header resize and the ribbon's sheet tabs it builds on.
    [X && E, () => import("./xlsx-home-cells.js"), "attach", 0],
    // Before the cell menu: its capture-phase handlers see a chart's right-click first.
    [X && E, () => import("./xlsx-chart-menu.js"), "attach", 0],
    [X && E, () => import("./xlsx-ctxmenu.js"), "attach", 0],
    [X && E, () => import("./xlsx-cell-menu.js"), "attach", 0],
    [P && E, () => import("./pptx-ctxmenu.js"), "attach", 0],
  ].filter((s) => s[0]);
}
const settled = () => {/* a failed fetch is reported when its step awaits it */};
/** Start fetching every chunk this element attaches, in parallel. Imports are cached, so a second call
 * (prefetch while the file opens, then attach) fetches nothing new. One fetch at a time cost a round trip
 * per chunk, about 30 of them for an editable workbook, before the first paint (#1399). */
export function chunks(el) {
  return steps(el).map((s) => {
    const p = s[1]();
    p.catch(settled);
    return [p, s[2], s[3]];
  });
}
export async function attach(el) {
  const pending = chunks(el);
  // The element's ResizeObserver ignores sizes seen before `_d` exists, so docx fit-width/-page
  // would not know the surface size of a freshly opened document until the next real resize.
  if (el.localName === "nitro-docx" && el._d && el._v) {
    el._d.pushEvent({ kind: RESIZE, time_ms: performance.now(), width: el._v.clientWidth, height: el._v.clientHeight, dpr: window.devicePixelRatio || 1 });
  }
  attachHyperlinks(el);
  el._testIdsOff?.();
  el._testIdsOff = attachTestIds(el.shadowRoot, el.localName.slice(6));
  for (const [p, fn, how] of pending) {
    if (how === 2) await p.then((m) => m[fn](el)).catch((e) => el._emitError(e));
    else if (how === 1) await (await p)[fn](el);
    else (await p)[fn](el);
  }
}
