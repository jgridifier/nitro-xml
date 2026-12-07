// SPDX-License-Identifier: MIT
// Click / drag placement of a new PowerPoint shape or text box (Insert > Shape, Insert > Text Box).
// Picking a gallery entry arms the slide; the next press on it either drops the default size at the
// pointer (click) or sizes the box by dragging. Enter or Space places the default size at the slide's
// default position so the gallery is usable without a pointer. Escape cancels. The result is one
// undoable `insert.shape` / `insert.text-box` edit carrying the real preset and box.
import { applyChromePatch } from "../chrome-patch.js";

const DEFAULT = { "text-box": [240, 48], shape: [200, 120] };
const DRAG_PX = 4;
const BAND =
  "position:fixed;z-index:40;pointer-events:none;box-sizing:border-box;border:1px dashed var(--acc,currentColor);background:transparent";

/**
 * @param {HTMLElement} el the nitro-pptx element
 * @param {string} kind "text-box" or an `a:prstGeom` preset
 * @param {() => void} touched called after the document changed (dirty tracking, panes)
 * @returns {() => void} cancel
 */
export function armPlacement(el, kind, touched) {
  const sr = el.shadowRoot;
  const stage = () => sr && sr.querySelector("[aria-roledescription=slide]");
  const isBox = kind === "text-box";
  const size = DEFAULT[isBox ? "text-box" : "shape"];
  const ac = new AbortController();
  const on = (t, type, fn, opts) => t.addEventListener(type, fn, { ...opts, signal: ac.signal });
  let band = null;
  let start = null;
  let pending = false;
  const prevCursor = el.style.cursor;
  el.style.cursor = "crosshair";
  el.dataset.placing = kind;

  const end = () => {
    ac.abort();
    band && band.remove();
    el.style.cursor = prevCursor;
    delete el.dataset.placing;
  };
  /** Client point -> slide px (the stage is laid out at its natural size, then scaled). */
  const toSlide = (x, y) => {
    const s = stage();
    const r = s.getBoundingClientRect();
    const k = r.width / s.offsetWidth;
    return { x: (x - r.left) / k, y: (y - r.top) / k, w: s.offsetWidth, h: s.offsetHeight };
  };
  const commit = async (x0, y0, x1, y1) => {
    const s = stage();
    const w = s.offsetWidth;
    const h = s.offsetHeight;
    const dragged = Math.abs(x1 - x0) >= DRAG_PX && Math.abs(y1 - y0) >= DRAG_PX;
    let left = Math.min(x0, x1);
    let top = Math.min(y0, y1);
    let width = dragged ? Math.abs(x1 - x0) : size[0];
    let height = dragged ? Math.abs(y1 - y0) : size[1];
    width = Math.min(width, w);
    height = Math.min(height, h);
    left = Math.max(0, Math.min(left, w - width));
    top = Math.max(0, Math.min(top, h - height));
    const spec = isBox
      ? { command: "insert.text-box", x: left, y: top, width, height }
      : { command: "insert.shape", shapeType: kind, x: left, y: top, width, height };
    const patch = await el._d.applyEdit(JSON.stringify(spec));
    patch && el._ch && applyChromePatch(el._ch, JSON.parse(patch));
    el._tick();
    touched();
    // The new shape is the selection: older text selections go, and a new text box takes the caret.
    if (el._nxPptxInserted) await el._nxPptxInserted(isBox);
    if (isBox) {
      // Typing starts at once: Backspace edits the box's text, and the box goes if left empty.
      el._nxFreshBox = true;
      el._nxpTa && el._nxpTa.focus({ preventScroll: true });
    }
  };
  const fail = (e) => console.error("insert placement", (e && e.message) || e);
  const place = (...box) => {
    pending = true;
    // Keep input blocked until the new shape owns the selection and caret.
    void commit(...box).catch(fail).finally(end);
  };
  const swallow = (e) => {
    e.preventDefault();
    e.stopPropagation();
  };
  // Soft keyboards, IME and paste bypass keydown but must not edit the old selection either.
  for (const type of ["beforeinput", "compositionstart", "compositionupdate", "compositionend", "paste", "cut"]) {
    on(el, type, swallow, { capture: true });
  }

  // Capture on the host runs before the viewer's own pointer handling inside its shadow root.
  on(
    el,
    "pointerdown",
    (e) => {
      const s = stage();
      if (pending || e.button !== 0 || !s) return;
      const r = s.getBoundingClientRect();
      if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) return;
      e.preventDefault();
      e.stopPropagation();
      start = { ...toSlide(e.clientX, e.clientY), cx: e.clientX, cy: e.clientY };
      band = document.createElement("div");
      band.style.cssText = BAND;
      document.body.appendChild(band);
      el.setPointerCapture && el.setPointerCapture(e.pointerId);
    },
    { capture: true },
  );
  on(
    el,
    "pointermove",
    (e) => {
      if (pending || !start) return;
      const left = Math.min(start.cx, e.clientX);
      const top = Math.min(start.cy, e.clientY);
      band.style.left = left + "px";
      band.style.top = top + "px";
      band.style.width = Math.abs(e.clientX - (start.cx)) + "px";
      band.style.height = Math.abs(e.clientY - (start.cy)) + "px";
    },
    { capture: true },
  );
  on(
    el,
    "pointerup",
    (e) => {
      if (pending || !start) return;
      e.preventDefault();
      e.stopPropagation();
      const a = start;
      const b = toSlide(e.clientX, e.clientY);
      place(a.x, a.y, b.x, b.y);
    },
    { capture: true },
  );
  on(
    document,
    "keydown",
    (e) => {
      if (e.key === "Escape") {
        swallow(e);
        if (!pending) end();
        return;
      }
      if (sr.activeElement !== el._nxpTa) return;
      // Tab can leave the tool; all editing keys belong to placement until it finishes.
      if (e.key === "Tab" && !pending) return;
      swallow(e);
      if (!pending && !start && (e.key === "Enter" || e.key === " ")) place(80, 80, 80, 80);
    },
    { capture: true },
  );
  // Focus the viewer's input proxy so the keyboard can place or cancel.
  el._nxpTa && el._nxpTa.focus({ preventScroll: true });
  return end;
}
