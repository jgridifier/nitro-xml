// SPDX-License-Identifier: MIT
// pptx zoom, fit and the status-bar zoom readout (lane 9).
//
// The engine's shell zoom is relative to the fit scale (100 = fit), so the number the engine reports is not what
// the user sees. This module speaks true percent: slide width on screen / slide width in px. It zooms in two steps:
// an instant compositor-only preview (the slide's `scale` and `translate` properties, composed on top of the
// engine's own `transform: scale()`), then one `zoom-set` so the engine repaints crisply. The first repaint that
// lands swaps the preview for the real layout in the same task, and re-anchors the scroll offset, so nothing jumps.
// Buttons tween the preview over the motion tokens; Ctrl+wheel and pinch follow the pointer 1:1.
import { fromFrame } from "./frame-scope.js";
const CSS = `
.dom [aria-roledescription=slide][data-nxz]{will-change:scale,translate}
.dom [aria-roledescription=slide][data-nxz=tw]{transition:scale var(--nx-dur-2,150ms) var(--nx-ease-out,cubic-bezier(.1,.9,.2,1)),translate var(--nx-dur-2,150ms) var(--nx-ease-out,cubic-bezier(.1,.9,.2,1))}
@media(prefers-reduced-motion:reduce){.dom [aria-roledescription=slide][data-nxz=tw]{transition:none}}
`;
const MIN_REL = 10;
const MAX_REL = 400;
const WHEEL_K = 0.0025; // ln(zoom factor) per px of wheel delta: a 40 px notch is about 10%
const IDLE_MS = 100; // a wheel burst commits to the engine once it pauses this long
const GESTURE_MS = 250; // plain wheel events closer together than this are one gesture: one slide change
const SAY_MS = 600; // the screen-reader announcement waits for the zoom to settle

/**
 * @param {{ el: HTMLElement, root: HTMLElement, relNow: () => number, onChange: () => void, nav: (dir: 1 | -1) => void }} o
 *   `relNow` reads the engine's own (relative) zoom; `onChange` re-syncs the ribbon after a gesture;
 *   `nav` goes to the next (+1) or previous (-1) slide, for the wheel over a slide that fits.
 */
export function attachZoom(o) {
  const { el, root } = o;
  const sr = el.shadowRoot;
  const dom = sr && sr.querySelector(".dom");
  if (!dom) return null;
  const st = document.createElement("style");
  st.textContent = CSS;
  sr.appendChild(st);

  const slide = () => dom.querySelector("[aria-roledescription=slide]");
  const report = (e) => (el._emitError ? el._emitError(e) : console.error("nitro-xml: zoom", e));
  let rel = o.relNow(); // the engine's relative zoom as last sent or read
  let seenZ = rel; // the chrome's own (rounded) reading when we last looked, to tell an outside change from a stale one
  let g = null; // the gesture in flight (see begin)
  let say = 0;
  const ms = (v) => (/\d\s*ms/.test(v) ? parseFloat(v) : parseFloat(v) * 1000);
  /** Pick up a zoom somebody else set (Ctrl+= hotkey, host `zoom-set`): the chrome reading changed and is not ours. */
  function syncRel() {
    const z = o.relNow();
    if (z === seenZ) return;
    seenZ = z;
    if (Number.isFinite(z) && Math.round(rel) !== z) rel = z;
  }

  /** The slide's true on-screen scale and position (preview included while one is showing). */
  function measure() {
    const s = slide();
    if (!s || !s.offsetWidth) return null;
    const r = s.getBoundingClientRect();
    return { s, L: r.left, T: r.top, sc: r.width / s.offsetWidth };
  }
  const view = () => {
    const r = dom.getBoundingClientRect();
    return { x: r.left, y: r.top, w: dom.clientWidth, h: dom.clientHeight };
  };
  /** Engine zoom for a true scale, from the state the gesture started in; near fit it snaps onto fit. */
  const relFor = (t) => {
    const r = Math.min(MAX_REL, Math.max(MIN_REL, (g.relBase * t) / g.sBase));
    return Math.abs(r - 100) < 0.4 ? 100 : r;
  };
  const scaleFor = (r) => (g.sBase * r) / g.relBase;
  const clearPreview = (s) => {
    if (!s) return;
    s.style.removeProperty("scale");
    s.style.removeProperty("translate");
    s.removeAttribute("data-nxz");
  };

  function begin() {
    if (g) return g;
    const m = measure();
    if (!m) return null;
    syncRel();
    g = { s: m.s, tf0: m.s.style.transform, relBase: rel, sBase: m.sc, L: m.L, T: m.T, t: m.sc, a: null, p: null, timer: 0, sent: false, guard: 0, done: null };
    return g;
  }
  /** Keep the slide point now under `a` (client px) under it from here on. */
  function anchor(a) {
    const Ld = g.a ? g.a.x - g.t * g.p.x : g.L;
    const Td = g.a ? g.a.y - g.t * g.p.y : g.T;
    g.a = a;
    g.p = { x: (a.x - Ld) / g.t, y: (a.y - Td) / g.t };
  }
  function show() {
    const s = g.s;
    s.dataset.nxz = s.dataset.nxz || "1";
    s.style.scale = String(g.t / g.sBase);
    s.style.translate = `${g.a.x - g.t * g.p.x - g.L}px ${g.a.y - g.t * g.p.y - g.T}px`;
    paint();
  }
  function commit() {
    clearTimeout(g.timer);
    const r = relFor(g.t);
    if (Math.abs(r - g.relBase) < 1e-6) return end();
    g.sent = true;
    rel = r;
    el.shellAction("zoom-set", String(Math.round(r * 1e4) / 1e4)).catch(report);
    // A render that never lands (the engine refused the value) must not leave the preview on the slide.
    g.guard = setTimeout(() => g && g.sent && landed(true), 2000);
  }
  function end() {
    if (!g) return;
    clearTimeout(g.timer);
    if (g.done) dom.removeEventListener("transitionend", g.done);
    clearTimeout(g.guard);
    clearPreview(g.s);
    g = null;
    paint();
    o.onChange();
  }
  let slack = null; // over-scroll room `landed` added after the stage frame, with the frame it went on
  function clearSlack() {
    if (!slack) return;
    slack.f.style.removeProperty("margin-right");
    slack.f.style.removeProperty("margin-bottom");
    slack = null;
  }
  const putSlack = () => {
    // `margin: auto` on the frame collapsed to 0 because it overflows, so these are the only space after it.
    if (slack.x > 0.5) slack.f.style.marginRight = `${slack.x}px`;
    if (slack.y > 0.5) slack.f.style.marginBottom = `${slack.y}px`;
  };
  /** The engine's repaint is in the DOM: drop the preview and re-anchor the scroll offset in the same task. */
  function landed(forced) {
    if (!g) return;
    const s = slide();
    if (!forced && s && s.style.transform === g.tf0) {
      // The engine repaints the slide as a fresh element now and then (same scale, same place): keep the preview on it.
      if (s !== g.s) {
        g.s = s;
        s.dataset.nxz = "1";
        show();
      }
      return;
    }
    // A repaint at another scale that is not ours (a late refit): the preview no longer fits the layout.
    if (!g.sent) return end();
    clearTimeout(g.guard);
    clearPreview(g.s);
    clearPreview(s);
    clearSlack();
    let m = measure();
    if (!m || forced) return end();
    // A slide that only just overflows the desk cannot be scrolled far enough to keep the pointer's slide point
    // in place (the preview showed it there, so landing would snap). Give the scroller the missing room at its
    // far edges, like an editor's over-scroll; it is dropped again at the next landing and on Fit.
    const needX = dom.scrollLeft + m.L + m.sc * g.p.x - g.a.x - (dom.scrollWidth - dom.clientWidth);
    const needY = dom.scrollTop + m.T + m.sc * g.p.y - g.a.y - (dom.scrollHeight - dom.clientHeight);
    const frame = m.s.parentElement;
    if (frame && (needX > 0.5 || needY > 0.5)) {
      slack = { f: frame, x: needX, y: needY };
      putSlack();
      m = measure() || m;
    }
    dom.scrollLeft += m.L + m.sc * g.p.x - g.a.x;
    dom.scrollTop += m.T + m.sc * g.p.y - g.a.y;
    const m2 = measure();
    if (Math.abs(g.t - m2.sc) / m2.sc < 0.004) return end();
    // The pointer moved on while the engine was painting: carry on from the new layout.
    g.s = m2.s;
    g.tf0 = m2.s.style.transform;
    g.relBase = rel;
    g.sBase = m2.sc;
    g.L = m2.L;
    g.T = m2.T;
    g.sent = false;
    show();
    g.timer = setTimeout(commit, IDLE_MS);
  }
  // A repaint of the slide itself (a window-resize refit, a hotkey or host zoom) moves the true scale with no sync
  // after it (the ribbon's 400 ms poll is gone): the readout and the Fit state follow it here. Shape-level and
  // overlay mutations under the slide do not touch the scale, so they cost nothing.
  const mo = new MutationObserver((recs) => {
    if (g) return landed(false);
    if (slack && isFit()) clearSlack();
    const s = slide();
    // The engine repaints the stage frame itself now and then (an overlay or thumbnail pass after the zoom landed): the
    // room went on the old frame, so put it on the new one before layout can clamp the scroll offset.
    if (slack && s && s.parentElement && s.parentElement !== slack.f) {
      slack.f = s.parentElement;
      putSlack();
    }
    if (s && recs.some((r) => r.target === s || r.target.contains(s))) paint();
  });
  mo.observe(dom, { childList: true, subtree: true, attributes: true, attributeFilter: ["style"] });

  /** Move a gesture to true scale `t`, keeping client point `a` over slide point `pin` (default: what is under it now). */
  function go(t, a, tween, pin) {
    if (!begin()) return;
    clearTimeout(g.timer);
    if (g.done) dom.removeEventListener("transitionend", g.done);
    t = scaleFor(relFor(t));
    if (pin) {
      g.a = a;
      g.p = pin;
    } else anchor(a);
    g.t = t;
    const s = g.s;
    if (g.sent) {
      // A repaint is on its way: show where this tick lands; `landed` carries on from the new layout.
      s.dataset.nxz = "1";
      return show();
    }
    if (!tween) {
      s.dataset.nxz = "1";
      show();
      g.timer = setTimeout(commit, IDLE_MS);
      return;
    }
    if (s.dataset.nxz !== "tw") {
      s.style.scale = s.style.scale || "1";
      s.style.translate = s.style.translate || "0px 0px";
      s.dataset.nxz = "tw";
      void s.offsetWidth; // the transition starts from the values above
    }
    show();
    const d = ms(getComputedStyle(s).transitionDuration.split(",")[0]);
    if (!(d > 0)) return commit();
    // transitionend bubbles from the shapes inside the slide, which have transitions of their own; and the engine
    // may swap the slide element mid-tween, so the timer is the backstop.
    const done = (e) => {
      if (e && (e.target !== g.s || e.propertyName !== "scale")) return;
      dom.removeEventListener("transitionend", done);
      if (g && !g.sent) commit();
    };
    g.done = done;
    dom.addEventListener("transitionend", done);
    g.timer = setTimeout(done, d + 80);
  }
  const centre = () => {
    const v = view();
    return { x: v.x + v.w / 2, y: v.y + v.h / 2 };
  };
  const nowScale = () => (g ? g.t : (measure() || { sc: 1 }).sc);

  // A plain wheel. The viewer's input layer cancels every wheel event (the engine reads it), so the desk is scrolled
  // here. Over a slide that fits (no vertical scroll range) the wheel changes slide instead, as PowerPoint's Normal
  // view does: one gesture (a trackpad swipe with its inertia tail, or a run of notches) moves one slide, where wheel
  // events less than GESTURE_MS apart (by the events' own timestamps) belong to the same gesture.
  let wheelAt = -Infinity;
  function slides(e) {
    if (e.altKey || e.metaKey || g) return;
    e.preventDefault();
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? dom.clientHeight : 1;
    let dx = e.deltaX * unit;
    let dy = e.deltaY * unit;
    if (e.shiftKey && !dx) [dx, dy] = [dy, 0];
    if (dom.scrollHeight > dom.clientHeight + 1 || !dy || Math.abs(dx) > Math.abs(dy)) return void dom.scrollBy(dx, dy);
    const fresh = e.timeStamp - wheelAt >= GESTURE_MS;
    wheelAt = e.timeStamp;
    if (fresh) o.nav(dy > 0 ? 1 : -1);
  }
  function wheel(e) {
    if (fromFrame(e)) return; // over the ribbon or a pane: that part scrolls itself
    if (!e.ctrlKey) return slides(e);
    e.preventDefault();
    const px = e.deltaMode === 1 ? e.deltaY * 16 : e.deltaMode === 2 ? e.deltaY * 400 : e.deltaY;
    go(nowScale() * Math.exp(-Math.max(-40, Math.min(40, px)) * WHEEL_K), { x: e.clientX, y: e.clientY }, false);
  }
  el.addEventListener("wheel", wheel, { passive: false });

  // ---- readout, announcement and the Fit state ----
  const pct = () => {
    const m = g ? { sc: g.t } : measure();
    return m ? Math.round(m.sc * 100) : null;
  };
  const isFit = () => (g ? Math.abs(relFor(g.t) - 100) < 1e-6 : Math.abs(rel - 100) < 1e-6);
  function paint() {
    if (!g) syncRel();
    const p = pct();
    if (p == null) return;
    const text = `${p}%`;
    for (const n of root.querySelectorAll(".sb .zl, .rd[data-r=zoom]")) if (n.textContent !== text) n.textContent = text;
    const zl = root.querySelector(".sb .zl");
    if (zl) zl.setAttribute("aria-label", `${text}. Reset zoom to 100%`);
    const rg = root.querySelector(".sb input[type=range]");
    // Not while the thumb is held: the drag's own value is the newer one.
    if (rg && !rg.matches(":active") && rg.value !== String(p)) rg.value = String(p);
    const fit = isFit();
    for (const b of root.querySelectorAll("[data-fit]")) b.setAttribute("aria-pressed", String(fit));
    const live = root.querySelector("[data-zlive]");
    if (live && live.dataset.said === undefined) live.dataset.said = text; // the first reading is not news
    else if (live && live.dataset.said !== text) {
      clearTimeout(say);
      say = setTimeout(() => {
        live.dataset.said = text;
        live.textContent = `Zoom ${text}`;
      }, SAY_MS);
    }
  }

  return {
    text() {
      const p = pct();
      return p == null ? null : `${p}%`;
    },
    paint,
    isFit,
    /** Zoom buttons: the next multiple of 10 percent, around the centre of the viewport. */
    step(dir) {
      const p = nowScale() * 100;
      const to = dir > 0 ? (Math.floor(p / 10 + 1e-9) + 1) * 10 : (Math.ceil(p / 10 - 1e-9) - 1) * 10;
      go(Math.max(0.01, to / 100), centre(), true);
    },
    /** Slider (`instant`: it follows the thumb) and the 100% buttons: an exact true percent, around the viewport centre. */
    set(percent, instant) {
      if (!Number.isFinite(percent) || percent <= 0) throw new RangeError(`nitro-xml: zoom must be a positive number, got ${percent}`);
      go(percent / 100, centre(), !instant);
    },
    /** Fit slide to window: engine zoom 100 is the fit scale, and the slide ends centred on the desk. */
    fit() {
      if (!begin()) return;
      const v = view();
      const s = g.s;
      const t = scaleFor(100);
      // Pin the slide's top-left to where the centred layout will put it.
      go(t, { x: v.x + (v.w - t * s.offsetWidth) / 2, y: v.y + (v.h - t * s.offsetHeight) / 2 }, true, { x: 0, y: 0 });
    },
    destroy() {
      mo.disconnect();
      el.removeEventListener("wheel", wheel);
      clearTimeout(say);
      if (g) {
        clearTimeout(g.timer);
        clearTimeout(g.guard);
        clearPreview(g.s);
      }
      st.remove();
    },
  };
}
