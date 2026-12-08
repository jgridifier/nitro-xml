// SPDX-License-Identifier: MIT
// Screen-reader layer, shared part (lazy: off the eager budget). One polite live region per element carries
// every spoken update (active cell, caret line, slide change); announcements are debounced so a held key
// speaks the cell or line it stops on instead of every one it passed. The region lives in the shadow root
// outside the painted frame, so a repaint never replaces it.

/** Quiet period before an announcement is spoken: long enough to collapse key repeat, short enough to feel live. */
export const SETTLE_MS = 150;

const HIDDEN = {
  position: "absolute",
  width: "1px",
  height: "1px",
  margin: "-1px",
  padding: "0",
  border: "0",
  overflow: "hidden",
  clip: "rect(0 0 0 0)",
  "white-space": "nowrap",
};

const slots = new WeakMap();

function slotOf(el) {
  let slot = slots.get(el);
  if (!slot) {
    const node = document.createElement("div");
    node.setAttribute("role", "status");
    node.setAttribute("aria-live", "polite");
    node.setAttribute("aria-atomic", "true");
    node.setAttribute("data-nx-sr-live", "");
    for (const k in HIDDEN) node.style.setProperty(k, HIDDEN[k]);
    slot = { node, timer: 0, source: "" };
    slots.set(el, slot);
  }
  const host = el.shadowRoot || el;
  if (slot.node.parentNode !== host) host.appendChild(slot.node);
  return slot;
}

/** The live region of `el`, created on first use. */
export function liveRegion(el) {
  return slotOf(el).node;
}

/**
 * Speak `source` (a string, or a function read when the quiet period ends so it sees the settled DOM) after
 * `delay` ms. A newer call replaces a pending one. An empty result is not spoken.
 */
export function announce(el, source, delay = SETTLE_MS) {
  const slot = slotOf(el);
  clearTimeout(slot.timer);
  slot.source = source;
  slot.timer = setTimeout(() => {
    slot.timer = 0;
    let text;
    try {
      text = typeof slot.source === "function" ? slot.source() : slot.source;
    } catch (e) {
      el._emitError(e);
      return;
    }
    if (!text) return;
    // A live region speaks changes only: an identical repeat needs a different node text.
    slot.node.textContent = text === slot.node.textContent ? text + " " : text;
  }, delay);
}

/** Add `note` to the announcement still pending, or speak it alone when none is. */
export function announceMore(el, note, delay = SETTLE_MS) {
  const slot = slotOf(el);
  if (!slot.timer) return announce(el, note, delay);
  const first = slot.source;
  announce(el, () => [typeof first === "function" ? first() : first, note].filter(Boolean).join(". "), delay);
}

const attached = new WeakSet();

/**
 * Per-element wiring: the Word document region takes the file's name, and a PowerPoint slide change (the
 * stage label's "Slide n of m" part, not a title edit) is spoken.
 */
export function attach(el) {
  if (attached.has(el)) return;
  const sr = el.shadowRoot;
  const dom = sr && sr.querySelector(".dom");
  if (!dom) return;
  attached.add(el);
  if (el.localName === "nitro-docx") {
    const name = () => {
      const n = el.document && el.document._name;
      if (!n) return;
      dom.setAttribute("role", "document");
      dom.setAttribute("aria-label", n);
    };
    el.addEventListener("nitro-load", name);
    name();
  }
  if (el.localName === "nitro-pptx") {
    const label = () => {
      const stage = dom.querySelector("[aria-roledescription=slide]");
      return (stage && stage.getAttribute("aria-label")) || "";
    };
    const position = (s) => s.split(",")[0];
    let last = label();
    new MutationObserver(() => {
      const now = label();
      if (!now || now === last) return;
      // The first label after open (or after a reload from nothing) is not a slide change.
      const moved = !!last && position(now) !== position(last);
      last = now;
      if (moved) announce(el, () => label());
    }).observe(dom, { childList: true, subtree: true, attributes: true, attributeFilter: ["aria-label"] });
  }
}
