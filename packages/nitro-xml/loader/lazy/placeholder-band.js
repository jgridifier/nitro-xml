// SPDX-License-Identifier: MIT
/**
 * Placeholder row band (#737, lazy; off the eager budget).
 *
 * While the worker is still parsing a large workbook, a scroll to rows it has not painted yet
 * is answered a little later (the lazy first view streams down to them). Until the frame for the
 * new scroll position is applied, the grid shows a striped band at row pitch instead of stale
 * or blank cells; the real rows replace it as soon as that frame lands. The scroller is the
 * wheel handler records the position painted when the scroll was requested; the band hides once a
 * frame with a different position is applied (or parse completes).
 */

const CSS =
  ".nx-ph{position:absolute;inset:0;z-index:3;pointer-events:none;" +
  "background:repeating-linear-gradient(to bottom,var(--xve-sheet-bg,Canvas) 0,var(--xve-sheet-bg,Canvas) 19px," +
  "var(--xve-grid-line,#e1e1e1) 19px,var(--xve-grid-line,#e1e1e1) 20px)}.nx-ph[hidden]{display:none}";

function shadow(doc) {
  const root = doc._root && doc._root.getRootNode && doc._root.getRootNode();
  return root && root.querySelector ? root : null;
}

function bandOf(root) {
  let band = root.querySelector('[data-testid="placeholder-band"]');
  if (band) return band;
  const host = root.querySelector(".xg-root");
  if (!host) return null;
  const style = host.ownerDocument.createElement("style");
  style.textContent = CSS;
  band = host.ownerDocument.createElement("div");
  band.className = "nx-ph";
  band.setAttribute("data-testid", "placeholder-band");
  band.setAttribute("aria-hidden", "true");
  band.hidden = true;
  host.append(style, band);
  return band;
}

/** Hide the band once the applied frame moved off the position it was requested from, or parse is done. */
export function syncPlaceholderBand(doc) {
  const root = shadow(doc);
  const band = root && root.querySelector('[data-testid="placeholder-band"]');
  if (!band || band.hidden) return;
  const painted = (doc._position && doc._position.scrollTop) || 0;
  if (!doc._eR || painted !== doc._phBase) band.hidden = true;
}

/** Watch wheel scrolls once the first grid frame is up. Only spreadsheets have a grid root. */
export function watchScroll(doc) {
  const root = shadow(doc);
  if (!root || !root.querySelector(".xg-root")) return;
  root.addEventListener(
    "wheel",
    (e) => {
      const painted = (doc._position && doc._position.scrollTop) || 0;
      // Parse still running, and the wheel can move the grid (not a no-op at the top edge).
      if (!doc._eR || e.deltaY === 0 || (e.deltaY < 0 && painted <= 0)) return;
      const band = bandOf(root);
      if (!band) return;
      doc._phBase = painted;
      band.hidden = false;
    },
    { capture: true, passive: true },
  );
}
