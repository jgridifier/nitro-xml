// SPDX-License-Identifier: MIT
// Click / drag placement of a new PowerPoint shape or text box (Insert > Shape, Insert > Text Box).
// Picking a gallery entry arms the slide; the next press on it either drops the default size at the
// pointer (click) or sizes the box by dragging. Enter or Space places the default size at the slide's
// default position so the gallery is usable without a pointer. Escape cancels. The result is one
// undoable `insert.shape` / `insert.text-box` edit carrying the real preset and box.
import { applyChromePatch } from "../chrome-patch.js";
import { fromFrame } from "../frame-scope.js";

const DEFAULT = { "text-box": [240, 48], shape: [200, 120], line: [200, 0] };
const DRAG_PX = 4;
const BAND_LINE =
  "position:fixed;z-index:40;pointer-events:none;box-sizing:border-box;height:0;border-top:1px dashed var(--acc,currentColor);transform-origin:0 0";
const BAND =
  "position:fixed;z-index:40;pointer-events:none;box-sizing:border-box;border:1px dashed var(--acc,currentColor);background:transparent";

/**
 * @param {HTMLElement} el the nitro-pptx element
 * @param {string} kind "text-box" or an `a:prstGeom` preset
 * @param {() => void} touched called after the document changed (dirty tracking, panes)
 * @param {boolean} [now] the pick came from the keyboard: place the default size at the default position at once
 * @param {{ headEnd?: object, tailEnd?: object }} [ends] arrowheads of the line being drawn (Arrow, Double Arrow)
 * @returns {() => void} cancel
 */
export function armPlacement(el, kind, touched, now, ends) {
  const sr = el.shadowRoot;
  const stage = () => sr && sr.querySelector("[aria-roledescription=slide]");
  const isBox = kind === "text-box";
  // A Line, Arrow or Double Arrow is drawn from the press point to the release point, not sized as a box (PowerPoint).
  const isLine = kind === "line" || kind === "straightConnector1";
  const size = DEFAULT[isBox ? "text-box" : isLine ? "line" : "shape"];
  const ac = new AbortController();
  const on = (t, type, fn, opts) => t.addEventListener(type, fn, { ...opts, signal: ac.signal });
  let band = null;
  let start = null;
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
  /** The release point of a line drawn from `a` to `p`; Shift pulls it onto the nearest 45 degree ray (PowerPoint). */
  const lineEnd = (a, p, shift) => {
    if (!shift) return { x: p.x, y: p.y };
    const dx = p.x - a.x;
    const dy = p.y - a.y;
    const step = Math.PI / 4;
    const angle = Math.round(Math.atan2(dy, dx) / step) * step;
    const len = Math.hypot(dx, dy);
    // cos(90 degrees) is not exactly 0: round so a vertical line is exactly vertical.
    return { x: a.x + Math.round(len * Math.cos(angle) * 1e9) / 1e9, y: a.y + Math.round(len * Math.sin(angle) * 1e9) / 1e9 };
  };
  /**
   * Where a shape placed by keyboard goes: the middle of the slide, as in PowerPoint, and a step down and right of anything
   * that already starts there, so a second one doesn't hide the first.
   */
  const middle = () => {
    const s = stage();
    const at = toSlide(0, 0);
    const taken = [...s.querySelectorAll("[data-element-id]")].map((n) => {
      const r = n.getBoundingClientRect();
      return toSlide(r.left, r.top);
    });
    let x = (at.w - size[0]) / 2;
    let y = (at.h - size[1]) / 2;
    while (y + size[1] < at.h - 20 && taken.some((t) => Math.abs(t.x - x) < 8 && Math.abs(t.y - y) < 8)) {
      x += 20;
      y += 20;
    }
    return [x, y, x, y];
  };
  const commit = async (x0, y0, x1, y1, shift) => {
    const s = stage();
    const w = s.offsetWidth;
    const h = s.offsetHeight;
    let spec;
    if (isLine) {
      const dragged = Math.hypot(x1 - x0, y1 - y0) >= DRAG_PX;
      const end = dragged ? lineEnd({ x: x0, y: y0 }, { x: x1, y: y1 }, shift) : { x: x0 + size[0], y: y0 + size[1] };
      const clamp = (v, max) => Math.max(0, Math.min(v, max));
      const ax = clamp(x0, w);
      const ay = clamp(y0, h);
      const bx = clamp(end.x, w);
      const by = clamp(end.y, h);
      spec = {
        command: "insert.shape",
        shapeType: kind,
        x: Math.min(ax, bx),
        y: Math.min(ay, by),
        width: Math.abs(bx - ax),
        height: Math.abs(by - ay),
        flipH: bx < ax,
        flipV: by < ay,
        ...(ends && ends.headEnd ? { headEnd: ends.headEnd } : {}),
        ...(ends && ends.tailEnd ? { tailEnd: ends.tailEnd } : {}),
      };
    } else {
      const dragged = Math.abs(x1 - x0) >= DRAG_PX && Math.abs(y1 - y0) >= DRAG_PX;
      let left = Math.min(x0, x1);
      let top = Math.min(y0, y1);
      let width = dragged ? Math.abs(x1 - x0) : size[0];
      let height = dragged ? Math.abs(y1 - y0) : size[1];
      width = Math.min(width, w);
      height = Math.min(height, h);
      left = Math.max(0, Math.min(left, w - width));
      top = Math.max(0, Math.min(top, h - height));
      spec = isBox
        ? { command: "insert.text-box", x: left, y: top, width, height }
        : { command: "insert.shape", shapeType: kind, x: left, y: top, width, height };
    }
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

  // Capture on the host runs before the viewer's own pointer handling inside its shadow root.
  on(
    el,
    "pointerdown",
    (e) => {
      const s = stage();
      if (e.button !== 0 || !s || fromFrame(e)) return;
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
      if (!start) return;
      if (isLine) {
        // The band is the line itself: from the press point, turned and sized to the (constrained) release point.
        const end = lineEnd({ x: start.cx, y: start.cy }, { x: e.clientX, y: e.clientY }, e.shiftKey);
        const dx = end.x - start.cx;
        const dy = end.y - start.cy;
        band.style.cssText = BAND_LINE;
        band.style.left = start.cx + "px";
        band.style.top = start.cy + "px";
        band.style.width = Math.hypot(dx, dy) + "px";
        band.style.transform = `rotate(${Math.atan2(dy, dx)}rad)`;
        return;
      }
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
      if (!start) return;
      e.preventDefault();
      e.stopPropagation();
      const a = start;
      const b = toSlide(e.clientX, e.clientY);
      end();
      void commit(a.x, a.y, b.x, b.y, e.shiftKey).catch(fail);
    },
    { capture: true },
  );
  on(
    document,
    "keydown",
    (e) => {
      if (e.key === "Escape") return void end();
      if ((e.key === "Enter" || e.key === " ") && !start && sr.activeElement === el._nxpTa) {
        e.preventDefault();
        e.stopPropagation();
        end();
        void commit(...middle()).catch(fail);
        return;
      }
      // Nothing is placed yet: text and navigation keys must not reach the shapes already on the slide (PowerPoint
      // waits for the click or drag). Ctrl / Meta / Alt chords (undo, zoom, save) and Tab stay live.
      if (!start && !e.ctrlKey && !e.metaKey && !e.altKey && e.composedPath().includes(el) && !fromFrame(e) && ([...e.key].length === 1 || /^(Backspace|Delete|Arrow|Home$|End$|Page)/.test(e.key))) {
        e.preventDefault();
        e.stopPropagation();
      }
    },
    { capture: true },
  );
  // Focus the viewer's input proxy so the keyboard can place or cancel.
  el._nxpTa && el._nxpTa.focus({ preventScroll: true });
  if (now) {
    end();
    void commit(...middle()).catch(fail);
  }
  return end;
}
