// SPDX-License-Identifier: MIT
// Host `gridlines="hide" | "show"` attribute on <nitro-xlsx>: paint-only view default. It is not an
// edit (never dirties the document, never saved); the ribbon's Gridlines checkbox supersedes it.
const apply = (el) => {
  if (!el._d) return;
  const v = el.getAttribute("gridlines");
  return el.shellAction("gridlines", v === "hide" || v === "show" ? v : "");
};
export function attach(el) {
  if (el.localName !== "nitro-xlsx") return;
  if (!el._glObs) {
    el._glObs = new MutationObserver(() => void apply(el)?.catch((e) => el._emitError(e)));
    el._glObs.observe(el, { attributes: true, attributeFilter: ["gridlines"] });
  }
  if (el.hasAttribute("gridlines")) void apply(el)?.catch((e) => el._emitError(e));
}
