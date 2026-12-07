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

/**
 * Let the browser skip style, layout and paint for pages far from the viewport (`content-visibility:auto`), so a
 * long document costs what is near the screen instead of every one of its ~100k spans. Pages within a couple of
 * screens stay plain: paint containment changes how Chrome rasterises text, and what is on screen must look the
 * same as it always did. The page boxes keep their explicit size, so the scroll height is exact either way, and
 * the DOM stays whole: find, selection, spell and comments keep reading it.
 */
export function virtualize(el) {
  const sr = el.shadowRoot;
  const dom = sr && sr.querySelector(".dom");
  if (!dom || el._nxVirt || typeof IntersectionObserver === "undefined") return;
  el._nxVirt = 1;
  const st = document.createElement("style");
  st.textContent =
    ".dve-print-page[data-nxf]{content-visibility:auto}@media print{.dve-print-page[data-nxf]{content-visibility:visible!important}}";
  sr.appendChild(st);
  const io = new IntersectionObserver(
    (entries) => {
      for (const e of entries) e.target.toggleAttribute("data-nxf", !e.isIntersecting);
    },
    { root: dom, rootMargin: "2400px 0px" },
  );
  const each = (n, fn) => {
    if (!n.classList) return;
    if (n.classList.contains("dve-print-page")) fn(n);
    else if (n.classList.contains("dve-print-pages")) for (const p of n.children) fn(p);
  };
  const mo = new MutationObserver((records) => {
    for (const r of records) {
      for (const n of r.removedNodes) each(n, (p) => io.unobserve(p));
      for (const n of r.addedNodes) each(n, (p) => io.observe(p));
    }
  });
  mo.observe(dom, { childList: true, subtree: true });
  for (const p of dom.querySelectorAll(".dve-print-page")) io.observe(p);
}
