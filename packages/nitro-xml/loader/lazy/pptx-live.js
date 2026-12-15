// SPDX-License-Identifier: MIT
/**
 * pptx direct-manipulation chrome (lazy; off the eager budget): cursors, no native text selection while
 * dragging, and Escape cancelling a drag in progress. The drag itself (live move, resize and rotate preview,
 * marquee) is painted by the engine from `pptx_drag.rs`; this file only adds what the page must do around it.
 */
import { EventKind } from "../events.js";

// Cursors over shapes and text, and no native selection, are the caret layer's STYLE (pptx-caret.js); only the
// armed-insert crosshair is here, since it must beat both.
const STYLE =
  // Insert > Shape / Text Box armed (ribbon/place.js sets data-placing): the whole slide is a drawing surface.
  ":host([data-placing]) .dom,:host([data-placing]) .dom *{cursor:crosshair!important}";

export function attach(el) {
  if (el._nxpl) return;
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  if (!v) return;
  el._nxpl = 1;
  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const ac = new AbortController();
  const on = (target, type, fn, capture) => target.addEventListener(type, fn, { capture, signal: ac.signal });
  let pressed = false;
  let moving = false;
  let last = [0, 0];
  const end = () => {
    pressed = moving = false;
    v.style.cursor = "";
  };
  // Ctrl (Option on a Mac) held while a shape is dragged copies it, so the pointer wears the "+" cursor.
  const copies = (e) => e.ctrlKey || (el._nxMacModifier === 16 && e.altKey);
  const cursor = (e) => { if (moving) v.style.cursor = copies(e) ? "copy" : "move"; };
  on(v, "pointerdown", (e) => {
    if (e.button !== 0) return;
    pressed = true;
    moving = false;
    last = [e.clientX, e.clientY];
    // Pointer capture keeps the pointer over `.v`, so the cursor of the thing grabbed is set there.
    const t = e.target.closest && e.target.closest(".pptx-handle, [data-element-id]");
    if (!t) return;
    const handle = t.classList.contains("pptx-handle");
    moving = !handle;
    v.style.cursor = handle && t.dataset.handle === "rot" ? "grabbing" : handle ? getComputedStyle(t).cursor : "move";
    cursor(e);
  }, true);
  on(v, "pointermove", (e) => { last = [e.clientX, e.clientY]; cursor(e); }, true);
  // The engine reads Ctrl, Alt and Shift off pointer events, so a modifier pressed or released with the mouse still is
  // sent as a move at the last position: the copy preview (or the centre resize) follows at once, not on the next move.
  const modifier = (e) => {
    if (!pressed || e.repeat || !el._d || !/^(Control|Alt|Meta|Shift)$/.test(e.key)) return;
    const r = el._pr();
    el._d.pushEvent({
      kind: EventKind.Pointer,
      time_ms: performance.now(),
      x: last[0] - r.left,
      y: last[1] - r.top,
      type: 1,
      button: 0,
      buttons: 1,
      mods: el._nxMacModifier | 0,
      shiftKey: e.shiftKey,
      ctrlKey: e.ctrlKey,
      altKey: e.altKey,
      metaKey: e.metaKey,
    });
    cursor(e);
    el._tick();
  };
  on(sr, "keydown", modifier, true);
  on(sr, "keyup", modifier, true);
  on(v, "pointerup", end, true);
  on(v, "pointercancel", end, true);
  on(v, "lostpointercapture", end, true);
  on(v, "selectstart", (e) => { if (pressed) e.preventDefault(); }, true);
  // Escape mid-drag: tell the engine to drop the gesture (pointer type 3); the shapes repaint where they were.
  on(sr, "keydown", (e) => {
    if (e.key !== "Escape" || !pressed || !el._d) return;
    const r = el._pr();
    el._d.pushEvent({
      kind: EventKind.Pointer,
      time_ms: performance.now(),
      x: last[0] - r.left,
      y: last[1] - r.top,
      type: 3,
      button: 0,
      buttons: 0,
    });
    el._tick();
  }, true);
}
