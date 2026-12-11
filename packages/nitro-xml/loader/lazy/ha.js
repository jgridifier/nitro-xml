// SPDX-License-Identifier: MIT
import { attachHyperlinks } from "./hyperlink.js";
import { attachTestIds } from "./testids.js";
const RESIZE = 6; // EventKind.Resize
export async function attach(el) {
  // The element's ResizeObserver ignores sizes seen before `_d` exists, so docx fit-width/-page
  // would not know the surface size of a freshly opened document until the next real resize.
  if (el.localName === "nitro-docx" && el._d && el._v) {
    el._d.pushEvent({ kind: RESIZE, time_ms: performance.now(), width: el._v.clientWidth, height: el._v.clientHeight, dpr: window.devicePixelRatio || 1 });
  }
  attachHyperlinks(el);
  el._testIdsOff?.();
  el._testIdsOff = attachTestIds(el.shadowRoot, el.localName.slice(6));
  await import("./gridlines.js").then((m) => m.attach(el)).catch((e) => el._emitError(e));
  await (await import("./s.js")).attach(el);
  if (el.localName === "nitro-xlsx") await (await import("./autofilter.js")).attach(el);
  if (el.localName === "nitro-docx") (await import("./docx-comments.js")).attach(el);
  if (el.localName === "nitro-xlsx") await (await import("./xlsx-selection.js")).attach(el);
  if (!el._readonly) await (await import("./input-proxy.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-drag-move.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-validation.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-cell-shift.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-names.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-formulas.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-error-check.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-page-layout.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-fill.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-pivot.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-rules.js")).attach(el);
  // Notes are shown in a read-only viewer too; New / Edit Note need the editor.
  if (el.localName === "nitro-xlsx") (await import("./xlsx-notes.js")).attach(el);
  if ((el.localName === "nitro-xlsx" || el.localName === "nitro-pptx") && !el._readonly) (await import("./find-replace.js")).attach(el);
  await (await import("./host-ribbon.js")).attachRibbon(el);
  await (await import("./ext.js")).attach(el);
  (await import("./print.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-header-resize.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-font-advances.js")).attach(el);
  // After the cell-shift dialogs, the header resize and the ribbon's sheet tabs it builds on.
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-home-cells.js")).attach(el);
  // Before the cell menu: its capture-phase handlers see a chart's right-click first.
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-chart-menu.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-ctxmenu.js")).attach(el);
  if (el.localName === "nitro-xlsx" && !el._readonly) (await import("./xlsx-cell-menu.js")).attach(el);
  if (el.localName === "nitro-pptx" && !el._readonly) (await import("./pptx-ctxmenu.js")).attach(el);
}
