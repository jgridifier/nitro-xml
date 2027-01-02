// SPDX-License-Identifier: MIT
/**
 * PowerPoint Slide Show (#921), thin UI only. Lazy: imported by `<nitro-pptx>` at first use.
 *
 * The show is the element's own slide paint (same Rust painter, same DOM and canvas as the editor), so
 * presenting renders identically to the editor view. The element goes full-viewport (Fullscreen API, or a
 * fixed full-viewport fallback when the browser refuses) with its ribbon chrome hidden. Rust owns the
 * document logic: the current slide (`sheet` shell action; `ui.tabs[].active` reads it back) and the
 * presenting mode (`present` shell action: slide fills the viewport past 100%, no selection chrome, no
 * editing input). This module owns the overlay, the letterbox box, the keys and the focus, plus playing
 * the file's own transitions (`pptx-show-transition.js`) and build steps (`pptx-show-builds.js`).
 * Rust parses `p:transition` / `p:timing` (`host-slideshow` shell action); nothing here edits the file.
 */
import { createBuilds } from "./pptx-show-builds.js";
import { plan, play } from "./pptx-show-transition.js";
import { emit as emitLink, slideOf } from "./hyperlink.js";
import { appendWhole, frameOf } from "./frame-scope.js";

const STYLE =
  ":host([data-slideshow]){background:#000!important}" +
  ":host([data-slideshow]) .chrome{display:none!important}" +
  // Editor-only layers: spell squiggles, text-selection highlight, text caret.
  ":host([data-slideshow]) :is(.nxs,.nxph,.nxpc){display:none!important}" +
  ":host([data-slideshow]) .v,:host([data-slideshow]) canvas{background:#000!important}" +
  ":host([data-slideshow]) .v{flex:1}" +
  ".nxss{position:absolute;inset:0;z-index:2147483000;outline:none;cursor:default;background:transparent}" +
  ".nxss-n{position:absolute;right:12px;bottom:10px;padding:2px 8px;border-radius:4px;background:rgba(0,0,0,.55);" +
  "color:#fff;font:12px/1.4 system-ui,sans-serif;opacity:0;transition:opacity .2s;pointer-events:none}" +
  ".nxss[data-peek] .nxss-n{opacity:1}" +
  ".nxss[data-blank]{background:var(--nxss-blank,#000)}" +
  ".nxss-tr{background:#000}" +
  // The end screen covers the slide: black, the message small and grey at the top left, as PowerPoint draws it.
  ".nxss-end{position:absolute;inset:0;background:#000;color:#9a9a9a;padding:12px 16px;font:16px/1.4 'Segoe UI',system-ui,sans-serif}";

const END_TEXT = "End of slide show, click to exit.";

/** Pptx elements with a live show. */
const shows = new WeakMap();
/** Shows that are closing, by element: a new show waits for them. */
const ending = new WeakMap();
/** A show that fails to close is reported (the host's error event), never dropped; _emitError ignores a repeat of the same error. */
const closeFailed = (el, x) => {
  if (x && typeof x === "object" && !x.code) x.code = "slideshow_close_failed";
  el._emitError(x);
};

const err = (code, message) => Object.assign(new Error(message), { code });

/** Slide list and the active slide index from Rust (`ui.tabs`). */
async function slides(el) {
  const r = await el.shellAction("ui");
  const tabs = (r && r.ui && r.ui.tabs) || [];
  const active = tabs.find((t) => t.active);
  return { count: tabs.length, at: active ? active.index : 0 };
}

/** The slides hidden from the show (`p:sld/@show="0"`), as the editor's chrome lists them (`data-phidden`: comma separated indexes). */
function hiddenSlides(el) {
  const s = el._ch && el._ch.querySelector("[data-phidden]");
  return new Set(s && s.dataset.phidden ? s.dataset.phidden.split(",").map(Number) : []);
}

/**
 * Set Up Slide Show (#1443): how the file says to run the show, from the editor's chrome (`data-pshow`) or the
 * engine's slide show snapshot. `range` is zero-based and inclusive; null is every slide.
 */
function setupFrom(j, count) {
  const s = { kind: "speaker", loop: false, timings: true, animations: true, range: null };
  if (!j || typeof j !== "object") return s;
  if (j.kind === "browse" || j.kind === "kiosk") s.kind = j.kind;
  s.loop = !!j.loop || s.kind === "kiosk";
  s.timings = j.timings !== false;
  s.animations = j.animations !== false;
  const r = Array.isArray(j.range) ? j.range : j.from != null ? [j.from, j.to] : null;
  if (r && Number.isFinite(r[0]) && Number.isFinite(r[1]) && count) {
    const lo = Math.max(0, Math.min(count - 1, r[0] - 1));
    const hi = Math.max(lo, Math.min(count - 1, r[1] - 1));
    if (lo > 0 || hi < count - 1) s.range = [lo, hi];
  }
  return s;
}

function chromeSetup(el) {
  const n = el._ch && el._ch.querySelector("[data-pshow]");
  if (!n || !n.dataset.pshow) return null;
  try {
    return JSON.parse(n.dataset.pshow);
  } catch {
    return null;
  }
}

/** The slides the show moves through from `at`: the set-up range when `at` is inside it, else the whole deck. */
function bounds(show, at) {
  const r = show.setup.range;
  return r && at >= r[0] && at <= r[1] ? r : [0, show.count - 1];
}

/** The next slide from `from` in direction `dir` (1 or -1) that is not hidden, or -1 when there is none. */
function nextShown(show, from, dir) {
  const [lo, hi] = bounds(show, from);
  for (let i = from + dir; i >= lo && i <= hi; i += dir) if (!show.hidden.has(i)) return i;
  return -1;
}

/** The slide after `from`, starting over at the first one when the show loops; -1 at the end. */
function following(show, from) {
  const to = nextShown(show, from, 1);
  if (to >= 0 || !show.setup.loop) return to;
  const [lo] = bounds(show, from);
  const first = show.hidden.has(lo) ? nextShown(show, lo, 1) : lo;
  return first === from ? -1 : first;
}

function emit(el, state, slide, extra) {
  el.dispatchEvent(new CustomEvent("nitro-slideshow", { detail: { state, slide, ...extra }, bubbles: true, composed: true }));
}

/**
 * Registers F5 / Shift+F5 for one pptx element. The browser keeps F5 (reload) unless focus is in this viewer
 * or in the Office-style frame around it (ribbon, slide rail).
 */
export function attach(el) {
  if (el._nxss) return;
  el._nxss = 1;
  const onKey = (e) => {
    if (!el.isConnected) {
      document.removeEventListener("keydown", onKey, true);
      el._nxss = 0;
      return;
    }
    if (shows.has(el) || e.key !== "F5" || e.ctrlKey || e.metaKey) return;
    const path = e.composedPath();
    const frame = frameOf(el);
    if (!path.includes(el) && !(frame && path.includes(frame))) return;
    e.preventDefault();
    e.stopPropagation();
    // Alt+F5: Presenter View in this window (PowerPoint's monitor-less mode), from the first slide.
    const o = e.altKey ? { from: 0, presenter: "inline" } : e.shiftKey ? {} : { from: 0 };
    start(el, o).catch((x) => el._emitError(x));
  };
  document.addEventListener("keydown", onKey, true);
}

/**
 * Start the show. `from` is a zero-based slide index (clamped, like `setPosition({ slide })`);
 * omitted means the slide currently shown in the editor.
 */
export async function start(el, opts = {}) {
  if (!el.document) throw err("no_document", "Slide show needs a loaded presentation");
  // A show still closing (leaving fullscreen, restoring the editor paint) must finish first: its late fullscreenchange
  // and "present 0" would otherwise land on the show starting now and end it.
  const closing = ending.get(el);
  if (closing) await closing.catch((x) => closeFailed(el, x));
  if (shows.has(el)) return;
  const sr = el.shadowRoot;
  const { count, at } = await slides(el);
  if (!count) throw err("no_slides", "The presentation has no slides");
  if (shows.has(el)) return;
  const from = opts && opts.from != null ? opts.from : at;
  if (!Number.isFinite(from)) throw new TypeError("startSlideShow: from must be a finite slide index");
  const slide = sr.querySelector("[aria-roledescription=slide]");
  const sb = slide && slide.getBoundingClientRect();
  if (!sb || !sb.width || !sb.height) throw err("slide_not_painted", "Slide show needs the first slide painted");
  const show = { aspect: sb.width / sb.height, at: Math.max(0, Math.min(count - 1, Math.trunc(from))), count, num: "", chain: Promise.resolve(), peek: 0, models: new Map(), pvLive: false, pv: null, fx: null, tr: null, cur: null, timer: 0, reducedOverride: opts && opts.reducedMotion != null ? !!opts.reducedMotion : null, debug: [], hidden: hiddenSlides(el), endScreen: null, setup: setupFrom(null, count) };
  // Set Up Slide Show: the editor's chrome has it at hand; a viewer without chrome reads it from the engine.
  let setup = chromeSetup(el);
  if (!setup) {
    const m = read(el, String(show.at));
    show.models.set(show.at, m);
    setup = (await m).setup;
    if (shows.has(el)) return;
  }
  show.setup = setupFrom(setup, count);
  // From the beginning is the first slide of the set-up range, skipping the slides hidden from the show, as
  // PowerPoint does.
  if (opts && opts.from === 0) {
    const lo = show.setup.range ? show.setup.range[0] : 0;
    show.at = show.hidden.has(lo) ? Math.max(lo, nextShown(show, lo, 1)) : lo;
  }
  shows.set(el, show);

  const style = document.createElement("style");
  style.textContent = STYLE;
  sr.appendChild(style);
  const ov = document.createElement("div");
  ov.className = "nxss";
  ov.setAttribute("data-nitro-slideshow", "");
  ov.setAttribute("role", "dialog");
  ov.setAttribute("aria-modal", "true");
  ov.setAttribute("aria-roledescription", "slide show");
  ov.setAttribute("aria-label", "Slide show");
  ov.tabIndex = -1;
  const live = document.createElement("div");
  live.className = "nxss-n";
  live.setAttribute("aria-live", "polite");
  live.setAttribute("aria-atomic", "true");
  ov.appendChild(live);
  appendWhole(sr, ov);
  Object.assign(show, { style, ov, live, prevFocus: sr.activeElement || document.activeElement });

  // Presenter View first: a popup opened after the audience window went fullscreen would end the fullscreen.
  if (opts && opts.presenter) await openPv(el, show, opts.presenter === "inline" ? "inline" : "popup");
  // Fullscreen when the browser allows it, otherwise a fixed full-viewport element (the overlay fallback). A show
  // set up to be browsed by an individual stays in the window.
  let mode = "fullscreen";
  let fullscreenError = null;
  if (show.setup.kind === "browse") {
    mode = "overlay";
    toOverlay(el, show);
  } else {
    try {
      if (!el.requestFullscreen) throw err("fullscreen_unsupported", "Fullscreen API unavailable");
      await el.requestFullscreen({ navigationUI: "hide" });
    } catch (x) {
      // Refused (no user activation, iframe without allow=fullscreen, policy): present in the fixed overlay and say so.
      mode = "overlay";
      fullscreenError = { code: (x && x.code) || (x && x.name) || "fullscreen_refused", message: (x && x.message) || String(x) };
      toOverlay(el, show);
    }
  }
  show.mode = mode;
  el.setAttribute("data-slideshow", mode);

  const keys = (e) => key(el, show, e);
  const swallow = (e) => {
    e.stopPropagation();
  };
  document.addEventListener("keydown", keys, true);
  const onFs = () => {
    // The browser left fullscreen itself (Esc, F11, tab switch): the show ends where it stands.
    if (show.mode !== "fullscreen" || document.fullscreenElement === el || shows.get(el) !== show) return;
    // A presenter popup taking focus also leaves fullscreen: the show carries on in the overlay, and Esc ends it.
    if (show.pv && show.pv.mode === "popup") {
      show.mode = "overlay";
      toOverlay(el, show);
      el.setAttribute("data-slideshow", "overlay");
    } else void end(el).catch((x) => closeFailed(el, x));
  };
  document.addEventListener("fullscreenchange", onFs);
  ov.addEventListener("click", (e) => {
    e.stopPropagation();
    if (e.button !== 0) return;
    // A link on the slide (a text run or a whole shape) is followed, as in PowerPoint: to another slide here, anywhere
    // else by the host.
    const link = !show.endScreen && linkAt(el, e.clientX, e.clientY);
    if (link && link.href[0] === "#") {
      if (link.href === "#end") return void end(el).catch((x) => closeFailed(el, x));
      const to = slideOf(link.href, show.at, show.count, (at, dir) => (dir > 0 ? following(show, at) : nextShown(show, at, dir)));
      if (to != null) go(el, show, to);
      else if (link.href === "#next") showEndScreen(show); // past the last slide
      return;
    }
    if (link) return emitLink(el, link);
    // A kiosk moves on only by its timings and links.
    if (show.setup.kind !== "kiosk") advance(el, show, true);
  });
  ov.addEventListener("mousemove", (e) => {
    ov.style.cursor = linkAt(el, e.clientX, e.clientY) ? "pointer" : "";
  });
  ov.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (show.setup.kind !== "kiosk") retreat(el, show);
  });
  for (const t of ["pointerdown", "pointerup", "dblclick", "wheel"]) ov.addEventListener(t, swallow);
  show.off = () => {
    document.removeEventListener("keydown", keys, true);
    document.removeEventListener("fullscreenchange", onFs);
  };

  announce(show);
  ov.focus({ preventScroll: true });
  // Rust presents the slide (fills the viewport, no selection chrome) and shows the starting slide; the box
  // below letterboxes it at the slide's aspect, so the Resize it causes re-fits the paint exactly.
  await el.shellAction("present", "1");
  await goto(el, show, show.at);
  show.ro = new ResizeObserver(() => letterbox(el, show));
  show.ro.observe(el);
  letterbox(el, show);
  // A replaced paint (resize, repaint) loses inline build states: put them back.
  show.mo = new MutationObserver(() => show.fx && show.fx.sync());
  show.mo.observe(el._v, { childList: true, subtree: true });
  emit(el, "start", show.at, { mode, fullscreenError, setup: show.setup });
  const first = await model(el, show, show.at);
  mountBuilds(el, show, show.at, first, {});
  await arrive(el, show, show.at, {}, first);
  show.pvLive = true;
  sync(show);
}

/** The fixed full-viewport element that stands in for fullscreen. */
function toOverlay(el, show) {
  show.styled = ["position", "inset", "width", "height", "margin", "z-index"];
  el.style.cssText += ";position:fixed;inset:0;width:100vw;height:100vh;margin:0;z-index:2147483000";
}

/** Centre the viewer in the full-viewport host at the slide's aspect ratio (black bars, like PowerPoint). */
function letterbox(el, show) {
  const v = el._v;
  const W = el.clientWidth;
  const H = el.clientHeight;
  if (!v || !W || !H) return;
  const w = Math.min(W, H * show.aspect);
  const h = w / show.aspect;
  const box = { position: "absolute", flex: "none", left: `${(W - w) / 2}px`, top: `${(H - h) / 2}px`, width: `${w}px`, height: `${h}px` };
  for (const k in box) v.style.setProperty(k, box[k]);
}

function announce(show) {
  show.live.textContent = `Slide ${show.at + 1} of ${show.count}` + (show.num ? ` (go to ${show.num})` : "");
  show.ov.setAttribute("data-peek", "");
  clearTimeout(show.peek);
  show.peek = setTimeout(() => show.ov.removeAttribute("data-peek"), 1600);
}

const reducedMotion = (show) => (show.reducedOverride != null ? show.reducedOverride : matchMedia("(prefers-reduced-motion: reduce)").matches);

/** One read-only engine snapshot (`host-slideshow`): raw JSON, so the chrome-result handling of `shellAction` is skipped. */
export async function read(el, arg) {
  const d = el._d;
  if (d._worker && d._request && d._events) {
    d._events.flushNow();
    const msg = await d._request("sa", () => d._worker.postMessage({ type: "sa", op: "host-slideshow", arg }));
    return JSON.parse(msg.result);
  }
  return JSON.parse(d._handle.shellAction("host-slideshow", arg));
}

/** The slide's transition and build model (cached per show). */
function model(el, show, index) {
  let m = show.models.get(index);
  if (!m) {
    m = read(el, String(index));
    show.models.set(index, m);
  }
  return m;
}

/** Debug notes: what Rust skipped and which transition types fell back (never silent). */
function debugNote(el, show, slide, notes) {
  if (!notes.length) return;
  show.debug.push(...notes);
  console.debug("nitro-xml slide show:", `slide ${slide + 1}:`, notes.join("; "));
  emit(el, "debug", slide, { notes });
}

/** Queue a slide change in order; the counter updates at once, the paint follows the worker. */
function go(el, show, to, o = {}) {
  // Any move off the last slide (Back, Home, a slide number) takes the end screen down first.
  hideEndScreen(show);
  const next = Math.max(0, Math.min(show.count - 1, to));
  if (next === show.at || show.ending) return;
  const from = show.at;
  show.at = next;
  announce(show);
  clearTimeout(show.timer);
  if (show.tr) show.tr.finish();
  show.chain = show.chain.then(() => change(el, show, from, next, o)).catch((x) => el._emitError(x));
  emit(el, "slide", next, { from });
  sync(show, true);
}

const sync = (show, light) => show.pv && show.pvLive && show.pv.update(light);

/** Open Presenter View (a popup, or in-page when blocked / asked for) and report which. */
async function openPv(el, show, mode) {
  const { openPresenter } = await import("./pptx-presenter.js");
  if (shows.get(el) !== show) return;
  const ctl = {
    live: () => !!show.pvLive,
    at: () => show.at,
    count: () => show.count,
    read: (i) => model(el, show, i),
    blank: () => show.ov.getAttribute("data-blank"),
    builds: () => (show.fx && show.fx.count ? { index: show.fx.index, count: show.fx.count } : null),
    cmd(name, n) {
      if (name === "next") advance(el, show, false);
      else if (name === "prev") retreat(el, show);
      else if (name === "goto") go(el, show, Math.min(n, show.count - 1));
      else if (name === "black" || name === "white") blank(show, name);
      else if (name === "end") void end(el).catch((x) => closeFailed(el, x));
      else throw new Error(`Presenter View sent an unknown command "${name}"`);
    },
  };
  show.pv = openPresenter(el, ctl, { mode });
  emit(el, "presenter", show.at, { mode: show.pv.mode, reason: show.pv.reason });
}

/**
 * The link under a point of the shown slide, or null: the overlay covers the paint, so this hit-tests the
 * painted links by their boxes. Text-run links win over a linked shape (they sit inside it); among shapes the
 * one painted last (on top) wins. Shapes hidden (Selection Pane) or not yet built (animations) are skipped.
 */
export function linkAt(el, x, y) {
  const dom = el._v && el._v.querySelector(".dom");
  if (!dom) return null;
  const shown = (n) => {
    const r = n.getBoundingClientRect();
    if (!(r.width > 0 && r.height > 0 && x >= r.left && x <= r.right && y >= r.top && y <= r.bottom)) return false;
    for (let a = n; a && a !== dom; a = a.parentElement) {
      const cs = getComputedStyle(a);
      if (cs.display === "none" || cs.visibility === "hidden" || cs.opacity === "0") return false;
    }
    return true;
  };
  for (const n of dom.querySelectorAll("[data-nitro-href]")) {
    if (shown(n)) return { href: n.getAttribute("data-nitro-href"), text: n.textContent || "" };
  }
  const shapes = [...dom.querySelectorAll("[data-nitro-shape-href]")];
  for (let i = shapes.length - 1; i >= 0; i--) {
    if (shown(shapes[i])) return { href: shapes[i].getAttribute("data-nitro-shape-href"), text: "" };
  }
  return null;
}

/** A fresh layer showing the current paint (a DOM snapshot: the same slide, the same fonts). */
function layer(el) {
  const dom = el._v.querySelector(".dom");
  const l = document.createElement("div");
  l.setAttribute("data-nxss-layer", "");
  l.setAttribute("aria-hidden", "true");
  l.inert = true;
  l.style.cssText = "position:absolute;inset:0;overflow:hidden;will-change:transform,opacity,clip-path";
  const c = dom.cloneNode(true);
  for (const n of c.querySelectorAll("[id]")) n.removeAttribute("id");
  l.appendChild(c);
  return l;
}

const frame = () => new Promise((r) => requestAnimationFrame(() => r()));

async function change(el, show, from, to, o) {
  if (shows.get(el) !== show) return;
  show.fx = null;
  const m = await model(el, show, to);
  const reduced = reducedMotion(show);
  const p = o.back || show.ending ? null : plan(m.transition, reduced);
  let box = null;
  let old = null;
  if (p && p.dur > 0 && el._v) {
    // Old slide stays on top of the live paint while the worker swaps the slide underneath.
    const v = el._v;
    box = document.createElement("div");
    box.className = "nxss-tr";
    box.setAttribute("data-nxss-transition", m.transition.type);
    box.style.cssText = `position:absolute;overflow:hidden;z-index:3;pointer-events:none;left:${v.style.left};top:${v.style.top};width:${v.style.width};height:${v.style.height}`;
    old = layer(el);
    box.appendChild(old);
    v.parentNode.appendChild(box);
  }
  await goto(el, show, to);
  if (shows.get(el) !== show) {
    if (box) box.remove();
    return;
  }
  if (show.ending) return;
  mountBuilds(el, show, to, m, o);
  await frame();
  await frame();
  if (box) {
    const fresh = layer(el);
    box.appendChild(fresh);
    el._v.style.visibility = "hidden";
    const notes = [];
    if (p.unsupported) notes.push(`transition "${p.unsupported}" is not drawn; cross-fade used`);
    if (p.approx && !reduced) notes.push(`transition "${p.approx}" is approximated`);
    debugNote(el, show, to, notes);
    const tr = play(box, old, fresh, p);
    show.tr = tr;
    emit(el, "transition-start", to, { type: m.transition.type, dur: p.dur, animations: tr.count });
    await tr.finished;
    emit(el, "transition-end", to, { type: m.transition.type, animations: tr.count, states: tr.states });
    tr.cancel();
    box.remove();
    el._v.style.visibility = "";
    if (show.tr === tr) show.tr = null;
    if (shows.get(el) !== show) return;
  }
  await arrive(el, show, to, o, m);
}

/** Put the slide's builds in their starting state at once, before anything is drawn from it (no flash of the finished slide). */
function mountBuilds(el, show, index, m, o) {
  show.cur = m;
  const notes = [...(m.debug || [])];
  show.fx = createBuilds(() => el._v && el._v.querySelector("[aria-roledescription=slide]"), m, {
    reduced: reducedMotion(show),
    debug: (s) => notes.push(s),
  });
  // With animations off (Set Up Slide Show) every slide shows finished, as PowerPoint does.
  if (o.end || !show.setup.animations) show.fx.jump();
  debugNote(el, show, index, notes);
}

/** The slide is showing: the first automatic step, the advance-after timer. */
async function arrive(el, show, index, o, m) {
  if (shows.get(el) !== show || show.at !== index) return;
  const fx = show.fx;
  if (!o.end && show.setup.animations && fx.firstStepAuto()) void fx.next().then(() => sync(show));
  const t = m.transition;
  // The slide's saved "After" time moves on (past hidden slides, round again when the show loops), unless the show
  // is set up to ignore timings.
  const to = following(show, index);
  if (t && t.advTmMs != null && show.setup.timings && to >= 0) {
    show.timer = setTimeout(() => {
      if (shows.get(el) === show && show.at === index) go(el, show, to);
    }, t.advTmMs);
  }
  sync(show);
}

/** Next click: finish a build in flight, else play the next build, else the next slide. */
function advance(el, show, click) {
  // The end screen is up: the next advance leaves the show, as in PowerPoint.
  if (show.endScreen) return void end(el).catch((x) => closeFailed(el, x));
  if (show.tr) show.tr.finish();
  const fx = show.fx;
  if (fx && fx.busy) {
    fx.finish();
    return;
  }
  if (fx && fx.hasNext()) {
    const done = fx.next();
    const step = { index: fx.index, animations: fx.played };
    sync(show);
    void done.then(() => {
      sync(show);
      built(el, show, fx, step);
    });
    return;
  }
  if (click && show.cur && show.cur.transition && show.cur.transition.advClick === false) return;
  const to = following(show, show.at);
  // After the last slide: a black screen that says so, then the next advance exits.
  if (to < 0) return showEndScreen(show);
  go(el, show, to);
}

/** PowerPoint's black "End of slide show, click to exit." screen after the last slide. */
function showEndScreen(show) {
  const end = document.createElement("div");
  end.className = "nxss-end";
  end.setAttribute("data-nxss-end", "");
  end.textContent = END_TEXT;
  show.ov.appendChild(end);
  show.endScreen = end;
  show.live.textContent = END_TEXT;
  sync(show);
}

function hideEndScreen(show) {
  if (!show.endScreen) return;
  show.endScreen.remove();
  show.endScreen = null;
  announceBlank(show, false);
  sync(show);
}

/** A build step settled (played to its end or undone): the state a script can wait on instead of a transient animation. */
function built(el, show, fx, step) {
  if (shows.get(el) === show && show.fx === fx) emit(el, "build", show.at, { index: step.index, count: fx.count, animations: step.animations });
}

/** Back: undo the last build step, else the previous slide in its finished state. */
function retreat(el, show) {
  // Back from the end screen is the last slide as it was left.
  if (show.endScreen) return hideEndScreen(show);
  if (show.tr) show.tr.finish();
  const fx = show.fx;
  if (fx && fx.busy) fx.finish();
  if (fx && fx.index > 0) {
    fx.back();
    sync(show);
    built(el, show, fx, { index: fx.index, animations: 0 });
    return;
  }
  const to = nextShown(show, show.at, -1);
  if (to >= 0) go(el, show, to, { back: true, end: true });
}

async function goto(el, show, index) {
  if (!shows.has(el)) return;
  await el.shellAction("sheet", String(index));
}

/** B / . black screen, W / , white screen; again (or any key) returns to the slide. */
function blank(show, color) {
  const on = show.ov.getAttribute("data-blank") === color;
  if (on) show.ov.removeAttribute("data-blank");
  else show.ov.setAttribute("data-blank", color);
  show.ov.style.setProperty("--nxss-blank", color === "white" ? "#fff" : "#000");
  announceBlank(show, !on);
  sync(show);
}
function announceBlank(show, on) {
  show.live.textContent = on ? "Screen blanked" : `Slide ${show.at + 1} of ${show.count}`;
}

function key(el, show, e) {
  if (shows.get(el) !== show) return;
  if (show.ending) {
    // The show is closing: its keys are spent, and the editor must not see them.
    e.stopImmediatePropagation();
    e.preventDefault();
    return;
  }
  if (e.key === "Escape") {
    e.preventDefault();
    e.stopImmediatePropagation();
    void end(el).catch((x) => closeFailed(el, x));
    return;
  }
  // Browser and OS chords (Ctrl+R, Alt+Tab, ...) keep their meaning.
  if (e.ctrlKey || e.metaKey || e.altKey) return;
  // A kiosk ignores the keyboard apart from Esc: it moves on by its timings and links.
  if (show.setup.kind === "kiosk") {
    e.stopImmediatePropagation();
    e.preventDefault();
    return;
  }
  const k = e.key;
  const lk = k.toLowerCase();
  if (show.ov.hasAttribute("data-blank") && !["b", "w", ".", ","].includes(lk)) {
    // Any other key returns to the slide and is spent doing so.
    show.ov.removeAttribute("data-blank");
    announceBlank(show, false);
    sync(show);
    e.preventDefault();
    e.stopImmediatePropagation();
    return;
  }
  let to = null;
  let step = 0; // +1 next build or slide, -1 previous build or slide
  let own = true; // the key is the show's: no browser default (F5 reload, Tab, Space scroll)
  if (k === "ArrowRight" || k === "ArrowDown" || k === " " || k === "Spacebar" || k === "PageDown" || lk === "n") step = 1;
  else if (k === "ArrowLeft" || k === "ArrowUp" || k === "PageUp" || lk === "p") step = -1;
  else if (k === "Home") to = bounds(show, show.at)[0];
  else if (k === "End") to = bounds(show, show.at)[1];
  else if (lk === "b" || k === ".") blank(show, "black");
  else if (lk === "w" || k === ",") blank(show, "white");
  else if (/^[0-9]$/.test(k)) {
    show.num = (show.num + k).slice(0, 4);
    announce(show);
  } else if (k === "Backspace") {
    show.num = show.num.slice(0, -1);
    announce(show);
  } else if (k === "Enter") {
    if (show.num) to = Number(show.num) - 1;
    else step = 1;
    show.num = "";
  } else own = k === "F5" || k === "Tab";
  // Whatever the key, the ribbon and the editor underneath never see it.
  e.stopImmediatePropagation();
  if (own) e.preventDefault();
  if (step > 0) advance(el, show, false);
  else if (step < 0) retreat(el, show);
  else if (to !== null) go(el, show, to);
}

/** End the show; the editor stays on the slide that was showing. */
export function end(el) {
  const show = shows.get(el);
  if (!show || show.ending) return Promise.resolve();
  const p = endShow(el, show);
  ending.set(el, p);
  const done = () => ending.get(el) === p && ending.delete(el);
  p.then(done, done);
  return p;
}

async function endShow(el, show) {
  // Slide changes already queued (a key just before Esc) land first, so the editor ends on the slide shown.
  show.ending = true;
  clearTimeout(show.timer);
  if (show.tr) show.tr.finish();
  await show.chain;
  shows.delete(el);
  show.off();
  show.ro && show.ro.disconnect();
  show.mo && show.mo.disconnect();
  clearTimeout(show.peek);
  clearTimeout(show.timer);
  if (show.pv) show.pv.close();
  if (show.tr) show.tr.cancel();
  for (const b of el._v ? el._v.parentNode.querySelectorAll("[data-nxss-transition]") : []) b.remove();
  if (el._v) el._v.style.visibility = "";
  if (show.fx) show.fx.clear();
  show.ov.remove();
  show.style.remove();
  el.removeAttribute("data-slideshow");
  if (el._v) for (const k of ["position", "flex", "left", "top", "width", "height"]) el._v.style.removeProperty(k);
  if (show.styled) for (const p of show.styled) el.style.removeProperty(p);
  let fsError = null;
  if (show.mode === "fullscreen" && document.fullscreenElement === el) {
    try {
      await document.exitFullscreen();
    } catch (x) {
      fsError = x;
    }
  }
  // Back to the editor paint: selection chrome and the 100% fit return, sized to the restored viewport.
  await el.shellAction("present", "0");
  const prev = show.prevFocus;
  if (prev && prev.isConnected && prev.focus) prev.focus({ preventScroll: true });
  else el._v && el._v.focus({ preventScroll: true });
  emit(el, "end", show.at);
  if (fsError) throw fsError;
}

/** For tests: how a set-up show picks its slides. */
export const _setup = { setupFrom, nextShown, following };
