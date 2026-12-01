// SPDX-License-Identifier: MIT
// Adopt the `.xg-*` grid stylesheet into a <nitro-xlsx> shadow root so a plain page shows the grid
// without host CSS (#635). Lazy chunk: the stylesheet never counts toward the eager loader budget.
import { GRID_CSS } from "./xlsx-grid-css.js";

/** Idempotent; hosts may still inject their own later `<style>` to override. Prepended so it loses to overrides. */
export function adoptGridStyle(el) {
  const root = el.shadowRoot;
  if (!root || root.querySelector("style[data-nitro-grid]")) return;
  const style = document.createElement("style");
  style.dataset.nitroGrid = "";
  style.textContent = GRID_CSS;
  root.prepend(style);
}
