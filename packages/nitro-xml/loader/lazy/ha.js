// SPDX-License-Identifier: MIT
<<<<<<< HEAD
export async function attach(el) {
  await (await import("./s.js")).attach(el);
  if (el.localName === "nitro-xlsx") await (await import("./xlsx-selection.js")).attach(el);
  if (!el._readonly) await (await import("./input-proxy.js")).attach(el);
=======
import { attachHyperlinks } from "./hyperlink.js";
import { attachTestIds } from "./testids.js";
export function attach(el) {
  attachHyperlinks(el);
  el._testIdsOff?.();
  el._testIdsOff = attachTestIds(el.shadowRoot, el.localName.slice(6));
  import("./s.js").then((m) => m.attach(el)).catch(() => {});
  if (!el._readonly) import("./input-proxy.js").then((m) => m.attach(el)).catch(() => {});
>>>>>>> origin/main
}
