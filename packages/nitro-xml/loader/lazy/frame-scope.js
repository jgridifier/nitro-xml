// SPDX-License-Identifier: MIT
// Where the document ends and the Office frame begins, for an element that draws the frame around itself (office-frame.js).
//
// The frame lives in the element's shadow root, so a click or key on the ribbon passes through `el.shadowRoot` and `el`
// on its way out, which it never does when a host puts the element inside a frame of its own (`mountOffice`). The editor's
// listeners there (arrow keys, paste, the format brush) are about the document: without this module an arrow key in the Font
// box would move the cell selection. `scopeEvents` keeps frame events from every listener on the shadow root; a listener
// on the element itself, where the host page listens too, is wrapped one by one with `offFrame`.

const roots = new WeakSet(); // the frame's root (`.ox`)
const surfaces = new WeakSet(); // the box in its stage that shows the document
const boxes = new WeakSet(); // the frame's node in the element's shadow root
const scoped = new WeakSet(); // shadow roots whose listeners are scoped
const routes = new WeakMap(); // shadow root -> its own appendChild while a frame is up

export const markRoot = (root) => void roots.add(root);
export const markSurface = (surface, box) => void (surfaces.add(surface), boxes.add(box));

/** The event came from the frame an element draws around its document: the ribbon, a pane, the status bar. */
export function fromFrame(e) {
  for (const n of e.composedPath?.() || []) {
    if (surfaces.has(n)) return false;
    if (roots.has(n)) return true;
  }
  return false;
}

/** `fn` for the document's own events only. */
export const offFrame = (fn) =>
  function (e) {
    if (!fromFrame(e)) return fn.call(this, e);
  };

/** Every listener added to `target` (an element's shadow root) from now on skips the frame's events. */
export function scopeEvents(target) {
  if (!target || scoped.has(target)) return;
  scoped.add(target);
  const add = target.addEventListener;
  const remove = target.removeEventListener;
  const wrapped = new WeakMap(); // one wrapper per listener, so adding twice or removing works as on any target
  const wrap = (fn) => {
    if (!fn) return fn;
    if (!wrapped.has(fn)) wrapped.set(fn, offFrame(typeof fn === "function" ? fn : (e) => fn.handleEvent(e)));
    return wrapped.get(fn);
  };
  target.addEventListener = (type, fn, opts) => add.call(target, type, wrap(fn), opts);
  target.removeEventListener = (type, fn, opts) => remove.call(target, type, wrap(fn), opts);
}

/**
 * A node placed in viewport terms (`position:fixed`: a right-click menu, the paste options). It stays a child of the shadow
 * root: the frame is a size container, which in some engines is what a fixed node inside it is placed in.
 */
export const isFixed = (n) => n.nodeType === 1 && getComputedStyle(n).position === "fixed";

/** While a frame is up, what a module appends to the shadow root (a dialog, a scrollbar, a message) goes into `box`, with the document. */
export function routeNodes(sr, box) {
  const own = sr.appendChild;
  const put = (n) => {
    if (n.localName === "style") return own.call(sr, n);
    box.appendChild(n);
    return isFixed(n) ? own.call(sr, n) : n;
  };
  routes.set(sr, (n) => own.call(sr, n));
  sr.appendChild = put;
  sr.append = (...nodes) => nodes.forEach(put);
}
export function unrouteNodes(sr) {
  if (!routes.delete(sr)) return;
  delete sr.appendChild;
  delete sr.append;
}

/** Append a layer that covers the whole element, frame included: the slide show, the printed pages. */
export const appendWhole = (sr, node) => (routes.has(sr) ? routes.get(sr)(node) : sr.appendChild(node));

/** The Office frame around `el`: the one it drew itself, or the host's `mountOffice`. */
export const frameOf = (el) => (el._officeFrame && el._officeFrame.root) || (el.closest ? el.closest(".ox") : null);

/** The box that popups in the shadow root are positioned in: the frame's stage, or the element. */
export const surfaceOf = (el) => (el._officeFrame && el._officeFrame.surface) || el;

/** Where the document view sits in that box. */
export function viewOffset(el) {
  const v = el._v;
  const s = surfaceOf(el);
  if (!v) return { left: 0, top: 0 };
  if (s === el) return { left: v.offsetLeft, top: v.offsetTop };
  const [a, b] = [v.getBoundingClientRect(), s.getBoundingClientRect()];
  return { left: a.left - b.left, top: a.top - b.top };
}

/** `node`, the active element of an element's shadow root, is the frame: a ribbon control has the focus, not the document. */
export const isFrameBox = (node) => !!node && boxes.has(node);

/** The focused element as the frame at `root` sees it: a control of its own, the viewer element, or something else on the page. */
export function focused(root) {
  const own = root.getRootNode();
  if (own.activeElement) return own.activeElement;
  if (own.host && boxes.has(own.host)) {
    const el = own.host.getRootNode().host;
    if (el && el.getRootNode().activeElement === el) return el;
  }
  return document.activeElement;
}
