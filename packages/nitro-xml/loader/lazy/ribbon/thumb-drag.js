// SPDX-License-Identifier: MIT
// Drag-to-reorder for the pptx slide pane. Pointer-driven (not HTML5 drag and drop) so it behaves the same in
// Chromium and WebKit; touch keeps scrolling the pane. The dragged thumbnail lifts (scale 1.02, elevated) and
// follows the pointer while its neighbours slide apart to open the drop gap, and a line (the insertion line, as in
// PowerPoint) marks where it will land. The lifted picture is a copy in a fixed layer outside the frame, so neither the
// pane's nor the frame's overflow clips it at the rail's edge; the real thumbnail moves into the open gap, dimmed, so no
// slot of the rail is ever blank. Dragging a thumbnail of the selected set (`selected(button)`: the set's slide indexes, or none)
// moves the whole set: each member sits dimmed in the gap, and the lifted copy carries a count. Everything per frame is a transform,
// so a move costs no layout: slot rectangles are measured once, when the drag starts. Dropping settles the lifted
// thumbnail into its slot before the edit is applied; Esc (or a cancelled pointer) settles it back. The rail
// edges auto-scroll. Alt+Up / Alt+Down (Alt+Left / Alt+Right in the sorter grid) moves the focused slide one step
// for keyboard users. `move(from, to, set)` does the actual edit and resolves once the rail shows it (`set`: the slides
// moving, ascending; just `[from]` for one slide).
const SLOP = 5;
const LIFT = 1.02;
const EDGE = 40; // px from the pane's top or bottom edge where auto-scroll starts
const SETTLE_MS = 160; // the neighbours' slide and the drop settle (the --nx-dur-2 token is 150 ms; 200 ms is --nx-dur-3)

export function attachThumbDrag(pl, { enabled, move, selected }) {
  let d = null;
  // Opt-in test trace (window.__nxTraceOn): which drag steps ran. A no-op otherwise.
  const tr = (k, o) => {
    if (window.__nxTraceOn) (window.__nxTrace ||= []).push({ k, t: Math.round(performance.now()), ...o });
  };
  const items = () => [...pl.children];
  const calm = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
  const grid = () => pl.dataset.grid === "1";

  // The slot a pointer at (x, y) in content coordinates would drop into, from the rectangles measured at drag start.
  // The rail is one column (compare y with each midline). The sorter is a wrapping grid: a thumbnail's row is its
  // top..bottom band, and within it the pointer's x against the midline picks before or after.
  const slotAt = (rects, x, y) => {
    const g = grid();
    for (let i = 0; i < rects.length; i++) {
      const r = rects[i];
      if (g) {
        if (y < r.y) return i;
        if (y <= r.y + r.h && x < r.x + r.w / 2) return i;
      } else if (y < r.y + r.h / 2) return i;
    }
    return rects.length;
  };

  /** Where each thumbnail sits once the slides in `set` (ascending) have been dropped together at index `to`: item -> slot. */
  const layout = (n, set, to) => {
    const order = [...Array(n).keys()].filter((i) => !set.includes(i));
    order.splice(to, 0, ...set);
    const slot = [];
    order.forEach((item, at) => (slot[item] = at));
    return slot;
  };

  const place = (el, dx, dy, lift) => {
    el.style.transform = dx || dy || lift ? `translate3d(${dx}px,${dy}px,0)${lift ? ` scale(${LIFT})` : ""}` : "";
  };

  /** Resolves once `el`'s transform transition has run (at once when there is none to wait for). */
  const settled = (el, moves) =>
    new Promise((resolve) => {
      if (!moves || calm()) return resolve();
      const done = () => {
        clearTimeout(t);
        el.removeEventListener("transitionend", on);
        resolve();
      };
      const on = (e) => e.target === el && e.propertyName === "transform" && done();
      const t = setTimeout(done, SETTLE_MS + 80);
      el.addEventListener("transitionend", on);
    });

  const reset = () => {
    for (const b of items()) {
      b.style.transform = "";
      b.style.willChange = "";
      b.classList.remove("lifted");
    }
    // The insertion line and the count badge live in the lifted layer, which goes with it.
    if (d && d.gh) d.gh.remove();
    delete pl.dataset.lift;
    delete pl.dataset.settle;
  };

  /** Copy the dragged thumbnail into a fixed layer on the document (or shadow root) that holds the frame. */
  function lift(g) {
    const ox = pl.closest(".ox");
    const gh = ox ? ox.cloneNode(false) : document.createElement("div");
    gh.removeAttribute("id");
    gh.classList.add("ox", "nx-ghost");
    const r = g.b.getBoundingClientRect();
    gh.style.cssText += `;position:fixed;left:${r.left}px;top:${r.top}px;width:${r.width}px;height:${r.height}px;margin:0;overflow:visible;container-type:normal;pointer-events:none;z-index:2147483000;display:block`;
    const pane = document.createElement("div");
    pane.className = "pane";
    const copy = g.b.cloneNode(true);
    copy.removeAttribute("id");
    copy.tabIndex = -1;
    copy.setAttribute("aria-hidden", "true");
    // Live thumbnails keep their picture in a shadow root, which a deep clone leaves behind.
    const src = g.b.querySelectorAll(".th");
    copy.querySelectorAll(".th").forEach((th, i) => {
      const sr = src[i] && src[i].shadowRoot;
      if (sr) th.attachShadow({ mode: "open" }).append(...[...sr.childNodes].map((n) => n.cloneNode(true)));
    });
    pane.append(copy);
    gh.append(pane);
    // The insertion line marks the drop position between thumbnails (its place is set every frame); several slides show a count.
    const line = document.createElement("div");
    line.className = "nx-ins";
    line.setAttribute("aria-hidden", "true");
    gh.append(line);
    if (g.set.length > 1) {
      const badge = document.createElement("span");
      badge.className = "nx-badge";
      badge.textContent = String(g.set.length);
      gh.append(badge);
    }
    g.line = line;
    g.origin = [r.left, r.top];
    const root = pl.getRootNode();
    (root.body || root).append(gh);
    g.gh = gh;
    g.copy = copy;
  }

  function start() {
    const sc = pl.closest(".pane") || pl;
    const top = sc.scrollTop;
    const left = sc.scrollLeft;
    const l = items();
    d.sc = sc;
    d.sc0 = [left, top];
    d.view = sc.getBoundingClientRect();
    d.rects = l.map((b) => {
      const r = b.getBoundingClientRect();
      return { x: r.left + left, y: r.top + top, w: r.width, h: r.height };
    });
    d.to = -1; // the first frame lays the thumbnails out for wherever the pointer is
    d.on = true;
    pl.dataset.lift = "1";
    for (const b of l) b.style.willChange = "transform";
    for (const i of d.set) l[i].classList.add("lifted");
    lift(d);
    try {
      pl.setPointerCapture(d.id);
    } catch {
      /* capture is optional */
    }
    document.addEventListener("keydown", onKey, true);
    // The click that follows a drag must not navigate (also after Esc, when the button is released later).
    pl.addEventListener("click", eat, true);
    eating = true;
    d.raf = requestAnimationFrame(frame);
  }
  const eat = (c) => {
    c.stopPropagation();
    c.preventDefault();
  };
  let eating = false;
  const release = () => {
    if (!eating) return;
    eating = false;
    setTimeout(() => pl.removeEventListener("click", eat, true), 0);
  };

  /** The index the dragged slide lands at for the pointer's latest position. */
  function dropAt(g) {
    const gap = slotAt(g.rects, g.cx + g.sc.scrollLeft, g.cy + g.sc.scrollTop);
    // The gap is counted with the dragged slides still in the list: the ones before it are not in the list the rest lands in.
    return gap - g.set.filter((i) => i < gap).length;
  }

  /** Put the insertion line at the top (the left edge, in the sorter grid) of the slot the first dragged slide lands in. */
  function showLine(g, to) {
    const r = g.rects[to];
    const [ox, oy] = g.origin;
    const x = r.x - g.sc.scrollLeft - ox;
    const y = r.y - g.sc.scrollTop - oy;
    const s = g.line.style;
    const at = grid() ? [x - 1.5, y, 3, r.h] : [g.view.left - ox, y - 1.5, g.view.width, 3];
    [s.left, s.top, s.width, s.height] = at.map((n) => `${n}px`);
  }

  function frame() {
    if (!d || !d.on || d.over) return;
    const { sc, rects, from } = d;
    // Auto-scroll while the pointer is near the pane's top or bottom edge, faster the closer it is.
    const up = d.view.top + EDGE - d.cy;
    const down = d.cy - (d.view.bottom - EDGE);
    if (up > 0) sc.scrollTop -= Math.ceil((Math.min(up, EDGE) / EDGE) * 14);
    else if (down > 0) sc.scrollTop += Math.ceil((Math.min(down, EDGE) / EDGE) * 14);
    // The lifted copy is fixed to the viewport, so it stays under the pointer whatever the pane does.
    place(d.copy, d.cx - d.x, d.cy - d.y, true);
    const to = dropAt(d);
    if (to !== d.to) {
      d.to = to;
      neighbours(to);
    }
    showLine(d, d.to);
    d.raf = requestAnimationFrame(frame);
  }

  /**
   * Slide every thumbnail to where it sits with the dragged slides dropped at `to` (the dragged ones sit dimmed in the gap
   * that opens); `null` puts every thumbnail back where it started (the drag was cancelled).
   */
  function neighbours(to) {
    const l = items();
    const slot = to === null ? l.map((_, i) => i) : layout(l.length, d.set, to);
    l.forEach((b, i) => {
      const a = d.rects[i];
      const z = d.rects[slot[i]];
      place(b, z.x - a.x, z.y - a.y, false);
    });
  }

  /** True when dropping the set at `to` changes the order of the deck. */
  const reorders = (g, to) => to !== g.set[0] || g.set[g.set.length - 1] - g.set[0] !== g.set.length - 1;

  /** Finish the gesture: settle the lifted thumbnail into its slot for a drop at `to` (`null`: back where it started), then apply the edit when it moved. */
  async function finish(g, to) {
    g.over = true;
    cancelAnimationFrame(g.raf);
    document.removeEventListener("keydown", onKey, true);
    neighbours(to);
    pl.dataset.settle = "1";
    g.gh.dataset.settle = "1";
    const a = g.rects[g.from];
    const z = g.rects[to === null ? g.from : layout(g.rects.length, g.set, to)[g.from]];
    // Slot rectangles are in content coordinates; the copy sits in the viewport, where the pane may have scrolled since.
    place(g.copy, z.x - a.x - (g.sc.scrollLeft - g.sc0[0]), z.y - a.y - (g.sc.scrollTop - g.sc0[1]), false);
    await settled(g.copy, true);
    try {
      tr("drag.finish", { from: g.from, to });
      if (to !== null && (g.set.length > 1 ? reorders(g, to) : to !== g.from)) {
        await move(g.from, to, g.set);
        tr("drag.moved", { from: g.from, to });
      }
    } finally {
      reset();
      if (d === g) d = null;
    }
  }

  function onKey(e) {
    if (e.key !== "Escape" || !d || !d.on || d.over) return;
    e.preventDefault();
    e.stopPropagation();
    // Cancelled: settle back to where the slide started. The pointer is still down; its release is ignored.
    d.cancelled = true;
    finish(d, null).catch((err) => console.error("slide drag", (err && err.message) || err));
  }

  pl.addEventListener("pointerdown", (e) => {
    const b = e.target.closest && e.target.closest("button[data-g]");
    if (d || e.button !== 0 || e.pointerType === "touch" || !b || !enabled()) return;
    tr("drag.down", { from: items().indexOf(b) });
    const from = items().indexOf(b);
    const set = selected(b);
    d = { b, from, set: set.length > 1 ? set : [from], x: e.clientX, y: e.clientY, cx: e.clientX, cy: e.clientY, on: false, id: e.pointerId };
  });
  pl.addEventListener("pointermove", (e) => {
    if (!d || d.over || d.cancelled) return;
    if (!(e.buttons & 1)) return abort();
    d.cx = e.clientX;
    d.cy = e.clientY;
    if (!d.on && Math.hypot(e.clientX - d.x, e.clientY - d.y) >= SLOP) {
      start();
      tr("drag.start", { from: d.from });
    }
  });
  // The pointer vanished or the button came up without an event: drop the gesture where it started, no edit.
  function abort() {
    const g = d;
    if (!g) return;
    if (g.on) {
      cancelAnimationFrame(g.raf);
      document.removeEventListener("keydown", onKey, true);
      release();
    }
    reset();
    d = null;
  }
  const end = (e) => {
    // The release can come after Esc already settled the gesture: the click it makes is still swallowed.
    release();
    const g = d;
    if (!g) return;
    if (!g.on) {
      d = null;
      return;
    }
    // Already settling (Esc, or a second release event): nothing more to decide.
    if (g.over) return;
    // The drop slot is decided by the last animation frame, which may not have run since the final pointermove (a
    // quick release, or a throttled frame in WebKit): take it from the release position itself.
    if (e.type === "pointerup") {
      g.cx = e.clientX;
      g.cy = e.clientY;
      g.to = dropAt(g);
    }
    tr("drag.end", { type: e.type, from: g.from, to: g.to });
    finish(g, e.type === "pointercancel" ? null : g.to).catch((err) => console.error("slide drag", (err && err.message) || err));
  };
  pl.addEventListener("pointerup", end);
  pl.addEventListener("pointercancel", end);
  pl.addEventListener("keydown", (e) => {
    const back = e.key === "ArrowUp" || (pl.dataset.grid === "1" && e.key === "ArrowLeft");
    const fwd = e.key === "ArrowDown" || (pl.dataset.grid === "1" && e.key === "ArrowRight");
    if (!e.altKey || (!back && !fwd) || !enabled() || d) return;
    const b = e.target.closest && e.target.closest("button[data-g]");
    if (!b) return;
    const from = items().indexOf(b);
    const to = from + (back ? -1 : 1);
    if (to < 0 || to >= pl.children.length) return;
    e.preventDefault();
    move(from, to, [from]);
  });
}
