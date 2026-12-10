// SPDX-License-Identifier: MIT
// Live slide thumbnails (#557, lane 7): after an edit settles, the slide the viewer is showing is copied into its
// rail thumbnail. The edit model has already painted that slide, so this costs one DOM clone: no save, no second
// parse, no reopen of the hidden renderer. Work waits for the edit to go quiet and then for an idle moment, and any
// further change to the slide cancels it, so typing never pays for a thumbnail until the typist pauses.
const OVERLAY = ".pptx-overlay";
const SETTLE_MS = 120;
const idle = (fn) =>
  typeof requestIdleCallback === "function"
    ? [requestIdleCallback(fn, { timeout: 200 }), (h) => cancelIdleCallback(h)]
    : [setTimeout(fn, 0), (h) => clearTimeout(h)];

/**
 * @param {{ el: HTMLElement, thumbs: ReturnType<typeof import("./thumbs.js").createThumbs>,
 *   current: () => string|null, show: (g: string, r: object) => void }} o
 *   `current` is the slide the viewer shows (read from its own chrome, which updates with the paint);
 *   `show` puts a finished render into that slide's rail thumbnail.
 */
export function attachLiveThumbs(o) {
  let timer = 0;
  let pending = null; // [handle, cancel] of the idle callback
  let mo = null;
  let dom = null;

  const cancel = () => {
    clearTimeout(timer);
    timer = 0;
    if (pending) pending[1](pending[0]);
    pending = null;
  };
  function run() {
    pending = null;
    const g = o.current();
    if (!g) return;
    const slide = dom.querySelector("[aria-roledescription=slide]");
    // A shape mid-drag is drawn through a preview wrapper: wait for the commit.
    if (!slide || slide.querySelector("[data-pptx-live]")) return;
    // Shapes still being measured or outlined: this paint is partial, and a copy of it would be a blank thumbnail.
    // Look again once the viewer has settled.
    const doc = o.el.document;
    if (doc && ((doc.measureCount | 0) > 0 || (doc.outlineCount | 0) > 0)) return arm();
    const r = o.thumbs.capture(o.el, g);
    // Null: the paint on screen is not slide g's (a slide change is in flight); that paint re-arms this.
    if (r) o.show(g, r);
  }
  const arm = () => {
    cancel();
    timer = setTimeout(() => {
      timer = 0;
      const [h, c] = idle(run);
      pending = [h, c];
    }, SETTLE_MS);
  };
  // Selection handles, guides and the marquee live in an overlay layer: changing them is not changing the slide.
  const overlayOnly = (r) => {
    const t = r.target.nodeType === 1 ? r.target : r.target.parentElement;
    if (t && t.closest(OVERLAY)) return true;
    if (r.type !== "childList") return false;
    const isOverlay = (n) => n.nodeType === 1 && n.matches(OVERLAY);
    return [...r.addedNodes, ...r.removedNodes].every(isOverlay);
  };

  return {
    /** (Re)start watching the viewer's slide surface; call once the element has rendered. */
    watch() {
      const next = o.el.shadowRoot && o.el.shadowRoot.querySelector(".dom");
      if (!next || next === dom) return;
      if (mo) mo.disconnect();
      dom = next;
      mo = new MutationObserver((records) => {
        if (!records.every(overlayOnly)) arm();
      });
      mo.observe(dom, { subtree: true, childList: true, attributes: true, characterData: true });
    },
    /** Drop work queued for the document that was just replaced. */
    reset() {
      cancel();
      // Catches: a deck whose paint settled before the host reported it opened (a slow runner, or any one-slide deck,
      // whose rail pane is hidden so only this path fills its thumbnail) losing its thumbnail for good. The cancel
      // above drops the capture the paint armed, and nothing paints after it to arm another, so the slide on screen
      // is looked at again once the new document has settled.
      if (dom) arm();
    },
    destroy() {
      cancel();
      if (mo) mo.disconnect();
      mo = dom = null;
    },
  };
}
