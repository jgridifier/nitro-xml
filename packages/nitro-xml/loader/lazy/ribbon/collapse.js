// SPDX-License-Identifier: MIT
// Office-style ribbon collapse for the Office frame: Ctrl+F1 and tab double-click hide the ribbon body
// (tabs stay), and a tab click on a collapsed ribbon shows the body as an overlay that does not move the
// document. The state logic lives in index.js; this module owns the persisted flag and the overlay CSS.
// Lazy: loaded with the frame, never part of the eager loader.

const KEY = "nitro-ribbon-collapsed";

/** Saved collapsed state. Storage can be blocked (private mode, disabled site data): the ribbon then starts expanded. */
export function getRibbonCollapsed() {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

/** Saves the collapsed state; a failed write only costs the persistence, the in-page state still changes. */
export function setRibbonCollapsed(on) {
  try {
    localStorage.setItem(KEY, on ? "1" : "0");
  } catch {
    // Storage unavailable: the ribbon keeps its in-page state until reload.
  }
}

/** While `data-peek` is set (collapsed ribbon opened from a tab), the body floats over the document under the tab row. */
export const COLLAPSE_CSS = `
.ox[data-peek] .rbn{position:absolute;left:0;right:0;z-index:35;box-shadow:var(--sh);border-bottom:1px solid var(--bd)}
/* A menu opened from the floating body hangs over it, or its first item is under the body. */
.ox[data-peek] .dm{z-index:36}
`;
