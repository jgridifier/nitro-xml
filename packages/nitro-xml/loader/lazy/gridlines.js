// SPDX-License-Identifier: MIT
// Host `gridlines="hide" | "show"` and `headings="hide" | "show"` attributes on <nitro-xlsx>:
// paint-only view defaults. They are not edits (never dirty the document, never saved); the
// ribbon's Gridlines / Headings checkboxes supersede them.
const OPTIONS = ["gridlines", "headings"];
const apply = (el, name) => {
  if (!el._d) return;
  const v = el.getAttribute(name);
  return el.shellAction(name, v === "hide" || v === "show" ? v : "");
};
export function attach(el) {
  if (el.localName !== "nitro-xlsx") return;
  if (!el._glObs) {
    el._glObs = new MutationObserver((list) => {
      for (const m of list) void apply(el, m.attributeName)?.catch((e) => el._emitError(e));
    });
    el._glObs.observe(el, { attributes: true, attributeFilter: OPTIONS });
  }
  for (const name of OPTIONS) if (el.hasAttribute(name)) void apply(el, name)?.catch((e) => el._emitError(e));
}
