// SPDX-License-Identifier: MIT
import { attachHyperlinks } from "./hyperlink.js";
import { attachTestIds } from "./testids.js";
export async function attach(el) {
  attachHyperlinks(el);
  el._testIdsOff?.();
  el._testIdsOff = attachTestIds(el.shadowRoot, el.localName.slice(6));
  await (await import("./s.js")).attach(el);
  if (el.localName === "nitro-xlsx") await (await import("./xlsx-selection.js")).attach(el);
  if (!el._readonly) await (await import("./input-proxy.js")).attach(el);
  if (el.localName === "nitro-xlsx") import("./xlsx-header-resize.js").then((m) => m.attach(el)).catch(() => {});
}
