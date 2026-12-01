// SPDX-License-Identifier: MIT
import { attachHyperlinks } from "./hyperlink.js";
import { attachTestIds } from "./testids.js";
const RESIZE = 6; // EventKind.Resize
export function attach(el) {
  // The element's ResizeObserver ignores sizes seen before `_d` exists, so docx fit-width/-page
  // would not know the surface size of a freshly opened document until the next real resize.
  if (el.localName === "nitro-docx" && el._d && el._v) {
    el._d.pushEvent({ kind: RESIZE, time_ms: performance.now(), width: el._v.clientWidth, height: el._v.clientHeight, dpr: window.devicePixelRatio || 1 });
  }
  attachHyperlinks(el);
  el._testIdsOff?.();
  el._testIdsOff = attachTestIds(el.shadowRoot, el.localName.slice(6));
  import("./s.js").then((m) => m.attach(el)).catch(() => {});
  if (!el._readonly) import("./input-proxy.js").then((m) => m.attach(el)).catch(() => {});
}
