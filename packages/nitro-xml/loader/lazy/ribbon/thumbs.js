// SPDX-License-Identifier: MIT
// Real slide thumbnails for the pptx pane, with no renderer change. A second, hidden <nitro-pptx>
// opens the same bytes and steps through the slides with the existing `sheet` shell action; after
// each paint the slide's DOM (the renderer lays a slide out as a 1280x720 box scaled by a CSS
// transform) is cloned into a small shadow root and re-scaled. One slide at a time, only for
// thumbnails that scroll into view, so opening a large deck costs nothing until the pane is read.
const tick = (n) => new Promise((r) => (n > 0 ? requestAnimationFrame(() => tick(n - 1).then(r)) : r()));

/** Frames a thumbnail paint may take before it is reported as failed. */
const PAINT_FRAMES = 120;

export function createThumbs(TAG = "nitro-pptx") {
  let host = null;
  let ready = null;
  let queue = Promise.resolve();
  let gen = 0;
  let slides = null; // slide count of the deck the renderer was opened on (null: unknown)
  const cache = new Map();
  const got = new Map(); // slide -> its resolved render, for a synchronous mount when the rail is rebuilt
  const parts = new Map(); // slide -> its package part (ppt/slides/slideN.xml), to tell which slide a painted DOM is
  const done = new Set(); // slides whose thumbnail rendered

  function start(bytes, name, count = null) {
    stop();
    slides = count;
    const mine = gen;
    host = document.createElement(TAG);
    host.setAttribute("readonly", "");
    host.setAttribute("aria-hidden", "true");
    host.inert = true;
    // Off-screen but laid out: the renderer sizes slides from the host's real box.
    host.style.cssText = "position:fixed;left:-4000px;top:0;width:640px;height:400px;visibility:hidden;pointer-events:none";
    document.body.append(host);
    // Replaced before it finished opening (the viewer disposed it): stale, not a failure. Other errors reject.
    ready = host.loadBuffer(bytes.slice(0), name).then(
      () => mine === gen,
      (e) => {
        if (mine !== gen) return false;
        throw e;
      },
    );
  }
  function stop() {
    gen++;
    cache.clear();
    got.clear();
    parts.clear();
    done.clear();
    ready = null;
    queue = Promise.resolve();
    if (host) {
      host.remove();
      host = null;
    }
  }

  async function paint(g) {
    const el = host;
    await el.shellAction("sheet", g);
    // The slide element exists before its shapes do (the renderer paints the slide frame, then the shapes as measuring
    // and outlining settle). It is cloned only once nothing is pending and its shape count held across two frames.
    let shapes = -1;
    for (let i = 0; i < PAINT_FRAMES; i++) {
      if (el.document) el.document.pushEvent({ kind: 6, time_ms: performance.now(), width: 640, height: 400, dpr: 1 });
      if (typeof el._tick === "function") el._tick();
      await tick(2);
      const slide = el.shadowRoot && el.shadowRoot.querySelector(".dom [aria-roledescription=slide]");
      if (!slide) continue;
      const now = slide.querySelectorAll("[data-element-id]").length;
      const pending = el.document ? (el.document.measureCount | 0) + (el.document.outlineCount | 0) : 0;
      if (i >= 1 && pending === 0 && now === shapes) return slide;
      shapes = now;
    }
    // Reported by the caller (the rail's error path), and the job is dropped so a later request paints again.
    throw new Error(`the thumbnail renderer did not finish painting slide ${g} in ${PAINT_FRAMES} frames`);
  }

  /** A detached copy of a painted slide plus the renderer's slide styles (cloneNode drops canvas pixels, so copy them). */
  function snap(slide, styleRoot) {
    const w = parseFloat(slide.style.width) || 1280;
    const h = parseFloat(slide.style.height) || 720;
    const clone = slide.cloneNode(true);
    const from = slide.querySelectorAll("canvas");
    clone.querySelectorAll("canvas").forEach((c, i) => from[i] && c.getContext("2d").drawImage(from[i], 0, 0));
    clone.removeAttribute("aria-label");
    clone.setAttribute("aria-hidden", "true");
    for (const n of clone.querySelectorAll("[id]")) n.removeAttribute("id");
    // A thumbnail is a picture: nothing inside it may take focus or editing.
    for (const n of clone.querySelectorAll("[tabindex],[contenteditable]")) {
      n.removeAttribute("tabindex");
      n.removeAttribute("contenteditable");
    }
    clone.style.position = "absolute";
    clone.style.left = clone.style.top = "0";
    clone.style.transformOrigin = "0 0";
    clone.style.pointerEvents = "none";
    const css = [...styleRoot.querySelectorAll("style")].filter((s) => s.textContent.includes("pptxv")).map((s) => s.cloneNode(true));
    // Shape ids carry the slide's package part, which identifies the slide whatever its position in the deck.
    const id = slide.querySelector("[data-element-id]");
    const m = id && /^(.+?\.xml)-/.exec(id.getAttribute("data-element-id"));
    return { clone, css, w, h, part: m ? m[1] : null };
  }

  /**
   * Replace slide `g`'s thumbnail with the slide the live viewer `el` is showing now: the edit model has already
   * painted it, so an edit costs one DOM clone, not a save and a second parse. Null when nothing is painted, or when
   * the painted slide is not the one `g` names (the viewer's chrome and its paint land separately, so a slide change
   * in flight must not write one slide's picture into another's thumbnail).
   */
  function capture(el, g) {
    const slide = el.shadowRoot && el.shadowRoot.querySelector(".dom [aria-roledescription=slide]");
    if (!slide) return null;
    const r = snap(slide, el.shadowRoot);
    const key = String(g);
    if (r.part && parts.has(key) && parts.get(key) !== r.part) return null;
    if (r.part) parts.set(key, r.part);
    got.set(key, r);
    cache.set(key, Promise.resolve(r));
    done.add(key);
    return r;
  }

  /** Resolves a ready-to-insert <span> (own shadow root) showing slide `g`, or null. */
  function render(g) {
    g = String(g);
    // The rail can be ahead of the renderer for a moment (it lists a new slide before the renderer is reopened
    // on the new bytes). Nothing to render yet: the reopen rebuilds the rail, which asks again.
    if (slides !== null && Number(g) >= slides) return Promise.resolve(null);
    if (cache.has(g)) return cache.get(g);
    // The renderer generation is fixed now, not when the job gets its turn: a request made for a deck
    // that has since been replaced must not run against the new deck (it asks for slides it lacks).
    const mine = gen;
    const job = queue.then(async () => {
      // A renderer replaced mid-job is disposed under it: that is a stale request, not a failure.
      // Any other error still rejects.
      const stale = (e) => {
        if (mine !== gen) return null;
        throw e;
      };
      if (!ready || !(await ready) || mine !== gen) return null;
      const slide = await paint(g).catch(stale);
      if (!slide || mine !== gen) return null;
      done.add(String(g));
      const r = snap(slide, host.shadowRoot);
      got.set(String(g), r);
      if (r.part) parts.set(String(g), r.part);
      return r;
    });
    // Keep the queue alive if a job fails, and drop a failed job from the cache so the next request retries it
    // (a transient failure must not leave the slide unavailable for the whole session). The rejection itself still
    // reaches the callers, who report it.
    queue = job.catch(() => {
      if (cache.get(g) === job) cache.delete(g);
      return null;
    });
    cache.set(g, job);
    return job;
  }

  const calm = () => typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

  /**
   * Mount a rendered thumbnail into `box`, scaled to the box width. A thumbnail that is already showing, or one
   * arriving over its placeholder, cross-fades in over 120 ms (none under reduced motion, or when `fade` is false).
   */
  function mount(box, r, fade = true) {
    if (!r) return;
    const root = box.shadowRoot || box.attachShadow({ mode: "open" });
    const first = !box.dataset.live;
    const next = r.clone.cloneNode(true);
    box._thumb = r;
    // Every box of the list takes the slide's shape at once (4:3 decks are taller), so the list settles in one step.
    const list = box.closest(".ox,.vw-rail") || box;
    list.style.setProperty("--nx-slide-shape", `${r.w}/${r.h}`);
    if (!fade || calm() || typeof next.animate !== "function") {
      root.replaceChildren(...r.css.map((s) => s.cloneNode(true)), next);
    } else {
      // Anything still fading out from an earlier update is dropped: only the newest layer ever sits under the new one.
      const under = [...root.children].filter((c) => c.tagName !== "STYLE" && c.tagName !== "SLOT");
      for (const c of under.slice(0, -1)) c.remove();
      const old = under[under.length - 1] || null;
      if (first) {
        // The placeholder label (light DOM) shows through a slot while the slide fades in over it.
        root.replaceChildren(...r.css.map((s) => s.cloneNode(true)), document.createElement("slot"), next);
      } else {
        root.append(next);
      }
      const gone = () => {
        if (old) old.remove();
        for (const sl of root.querySelectorAll("slot")) sl.remove();
      };
      const a = next.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 120, easing: "linear" });
      a.onfinish = gone;
      a.oncancel = gone;
    }
    box.dataset.live = "1";
    delete box.dataset.old;
    fit(box);
  }
  function fit(box) {
    const r = box._thumb;
    if (!r || !box.shadowRoot) return;
    const k = box.clientWidth / r.w;
    if (!k) return;
    const s = box.shadowRoot.lastElementChild;
    if (s) s.style.transform = `scale(${k})`;
  }

  /**
   * A slide moved: reopen the hidden host on the reordered bytes and carry over the thumbnails
   * already rendered, under their new positions.
   */
  function reorder(from, to, bytes, name) {
    carry((g) => (g === from ? to : from < to ? (g > from && g <= to ? g - 1 : g) : g >= to && g < from ? g + 1 : g), bytes, name);
  }

  /** Several slides moved together (ascending `moved`, the first landing at `to`) in a deck of `count` slides. */
  function reorderMany(moved, to, count, bytes, name) {
    const order = [...Array(count).keys()].filter((i) => !moved.includes(i));
    order.splice(to, 0, ...moved);
    const now = new Map(order.map((was, i) => [was, i]));
    carry((g) => now.get(g), bytes, name);
  }

  /** Reopen on the new bytes, keeping each rendered thumbnail under the slide position `at` maps its old one to. */
  function carry(at, bytes, name) {
    const kept = [...cache].filter(([g]) => done.has(String(g))).map(([g, job]) => [String(at(Number(g))), job, got.get(String(g)), parts.get(String(g))]);
    start(bytes, name, slides);
    for (const [g, job, r, part] of kept) {
      cache.set(g, job);
      done.add(g);
      if (r) got.set(g, r);
      if (part) parts.set(g, part);
    }
  }

  /** The slide's finished render if there is one yet (lets a rebuilt rail mount at once, with no placeholder frame). */
  const peek = (g) => got.get(String(g)) || null;

  return { start, stop, render, mount, fit, reorder, reorderMany, capture, peek };
}
