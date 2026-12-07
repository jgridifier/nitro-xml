// SPDX-License-Identifier: MIT
/**
 * Page-window helpers for the docx caret and spell checker (lazy; off the eager budget).
 *
 * A long document is hundreds of `.dve-print-page` boxes holding ~100k line spans. Anything that walks every
 * `.dve-print-line` and reads its rect forces a full-document layout and costs O(document) per call; these
 * helpers find the pages overlapping the viewport first (O(pages) rect reads on page boxes, whose size is
 * explicit) and let callers touch only those pages.
 */

/** Pages overlapping the scroll viewport `dom`, padded by `pad` pages each side, in document order. */
export function pagesNear(dom, pad = 1) {
  const pages = dom.querySelectorAll(".dve-print-page");
  if (!pages.length) return [];
  const d = dom.getBoundingClientRect();
  let lo = -1;
  let hi = -1;
  for (let i = 0; i < pages.length; i++) {
    const r = pages[i].getBoundingClientRect();
    if (r.bottom >= d.top && r.top <= d.bottom) {
      if (lo < 0) lo = i;
      hi = i;
    } else if (lo >= 0) break;
  }
  if (lo < 0) return [];
  return Array.prototype.slice.call(pages, Math.max(0, lo - pad), hi + pad + 1);
}

/** Text lines (those inside a block with a `data-bid`) of the pages near the viewport. */
export function linesNear(dom, pad = 1) {
  const out = [];
  for (const page of pagesNear(dom, pad)) {
    for (const l of page.querySelectorAll(".dve-print-line")) if (l.closest("[data-bid]")) out.push(l);
  }
  return out;
}
