// SPDX-License-Identifier: MIT
/**
 * Ordered key queue for the pptx viewer (lazy). Every key still reaches the engine in the order it was pressed, one
 * worker round trip at a time, with two refinements for the keys that pile up behind a slow commit:
 *  - plain characters typed meanwhile are sent as ONE `text:` key (the engine inserts them as if typed one by
 *    one: same text, same single undo run, caret after the last);
 *  - arrow presses on a selected shape (plain: nudge, Shift: resize, Alt+Left / Right: rotate) are sent as ONE
 *    `ArrowX*N` key with the same modifiers (N separate edits, N undo steps).
 * Anything else (Backspace, Enter, shortcuts, IME replays) closes the open run and is queued behind it.
 * A plain or Ctrl arrow press also moves the shape and its outline at once with CSS `translate`, until the real paint lands.
 */
// Slide px per plain / Ctrl arrow press; mirrors NUDGE in rs/crates/nitro-xml-wasm/src/pptx_drag.rs.
const STEP = 8;
const FINE = 1;
const DIR = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };
const CONTROL = /\p{Cc}/u;

/**
 * @param el        the viewer
 * @param inner     sends one key event (the selection-aware per-key path) and resolves its result
 * @param hasSel    true while a text range is selected (the first typed character then replaces it)
 * @param canNudge  true when an arrow press acts on the selected shape (select mode, not text edit)
 */
export function keyQueue(el, inner, hasSel, canNudge) {
  const sr = el.shadowRoot;
  let tail = Promise.resolve();
  let busy = 0;
  let open = null; // the queued run still collecting keys: { t: "t" | "a", key, ctrl, mac, text, n, p }
  let opt = null; // the shapes showing a nudge preview: { ids, t: { id: [x, y] } } (targets, slide px)
  const dom = sr.querySelector(".dom");
  let watch = null;
  const settled = () => {
    busy--;
    show();
  };
  const chain = (fn) => {
    busy++;
    const p = tail.then(fn);
    tail = p.then(settled, settled);
    return p;
  };

  const nodes = (id) => [
    sr.querySelector(`[data-element-id="${CSS.escape(id)}"]`),
    sr.querySelector(`.pptx-sel[data-for="${CSS.escape(id)}"]`),
  ];
  /** Drop every preview offset: the paint is the truth (or the nudge was refused). */
  const end = () => {
    if (!opt) return;
    for (const id of opt.ids) for (const n of nodes(id)) if (n && n._nxT) n.style.translate = n._nxT = "";
    opt = null;
    watch.disconnect();
    watch = null;
  };
  /**
   * Each shape shows at (target - painted): the target is where every press so far puts it, the painted spot is the
   * shape's own `left` / `top`. Re-run after each patch of the slide DOM, so a paint that lands (or lands half way)
   * never shows the shape at the wrong spot, and the offset is gone exactly when the paint caught up.
   */
  function show() {
    if (!opt) return;
    let moving = false;
    for (const id of opt.ids) {
      const [shape, sel] = nodes(id);
      if (!shape) continue;
      const dx = opt.t[id][0] - parseFloat(shape.style.left);
      const dy = opt.t[id][1] - parseFloat(shape.style.top);
      const off = Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5;
      moving ||= off;
      const v = off ? `${dx}px ${dy}px` : "";
      for (const n of [shape, sel]) if (n && (n._nxT || "") !== v) n.style.translate = n._nxT = v;
    }
    if (!moving && !busy) end();
  }
  /** Add this press to where the selected shapes are headed, and show it now (sync, before the engine hears of it). */
  const preview = (ev) => {
    const ids = [...sr.querySelectorAll(".pptx-sel[data-for]")].map((n) => n.dataset.for);
    if (opt && opt.ids.join("\n") !== ids.join("\n")) end();
    if (!opt) {
      const t = {};
      for (const id of ids) {
        const shape = nodes(id)[0];
        t[id] = shape ? [parseFloat(shape.style.left), parseFloat(shape.style.top)] : [NaN, NaN];
      }
      if (!ids.length || Object.values(t).some((p) => !(isFinite(p[0]) && isFinite(p[1])))) return;
      opt = { ids, t };
      watch = new MutationObserver(show);
      watch.observe(dom, { childList: true, subtree: true, attributes: true, attributeFilter: ["style"] });
    }
    const s = ev.ctrlKey ? FINE : STEP;
    for (const id of opt.ids) {
      opt.t[id][0] += DIR[ev.key][0] * s;
      opt.t[id][1] += DIR[ev.key][1] * s;
    }
    show();
  };

  const plain = (ev) =>
    typeof ev.key === "string" && ev.key.length === 1 && !CONTROL.test(ev.key) && !ev.ctrlKey && !ev.metaKey && !ev.altKey && !ev.isComposing && ev.keyCode !== 229;
  // Plain / Ctrl arrows nudge, Shift(+Ctrl) arrows resize, Alt+Left / Alt+Right rotate; Alt+Shift and Alt+Up / Down are not ours.
  const arrow = (ev) =>
    DIR[ev.key] && !ev.metaKey && canNudge() &&
    (ev.altKey ? !ev.shiftKey && !ev.ctrlKey && (ev.key === "ArrowLeft" || ev.key === "ArrowRight") : true);

  const send = async (run) => {
    if (run.t === "a") return inner({ key: run.n > 1 ? `${run.key}*${run.n}` : run.key, ctrlKey: run.ctrl, shiftKey: run.shift, altKey: run.alt }, run.mac);
    let text = run.text;
    let r;
    // The first character of a run typed over a selection replaces it atomically; the rest follow as one insert.
    if (text.length > 1 && hasSel()) {
      r = await inner({ key: text[0] }, run.mac);
      text = text.slice(1);
    }
    if (text.length === 1) return inner({ key: text }, run.mac); // a lone key takes the ordinary path
    return text ? inner({ key: `text:${text}`, run: true }, run.mac) : r;
  };
  const flush = async (run) => {
    if (open === run) open = null;
    let r;
    try {
      r = await send(run);
    } catch (err) {
      el._emitError(err); // the buffered keys were not applied: say so, never drop them silently
      r = { handled: false };
    }
    if (run.t === "a" && !(r && r.handled)) end(); // refused: nothing will paint, so nothing may stay moved
    return r;
  };

  return {
    /** Send one key from inside `order`: the queue is not re-entrant, and keys pressed since must land after this one. */
    now: inner,
    key(ev, mac) {
      const t = plain(ev) ? "t" : arrow(ev) ? "a" : "";
      if (!t) {
        open = null;
        end(); // a key that is not a nudge (undo, delete, ...) changes the shape under any pending preview
        return chain(() => inner(ev, mac));
      }
      const ctrl = !!ev.ctrlKey;
      const shift = !!ev.shiftKey;
      const alt = !!ev.altKey;
      let run = open;
      if (run && run.t === t && run.mac === mac && (t === "t" || (run.key === ev.key && run.ctrl === ctrl && run.shift === shift && run.alt === alt))) {
        run.n++;
        run.text += t === "t" ? ev.key : "";
      } else {
        run = { t, key: ev.key, ctrl, shift, alt, mac, text: t === "t" ? ev.key : "", n: 1, p: null };
        open = run;
        // Nothing in flight: send it right away (a lone key pays no extra wait).
        run.p = chain(() => flush(run));
      }
      if (t === "a" && !shift && !alt) preview(ev); // a resize or turn has no cheap preview: the paint shows it
      return run.p;
    },
    /** Run `fn` after every key sent so far has been applied (a caret move must see the typed text). */
    after(fn) {
      if (!busy) return fn();
      open = null;
      chain(async () => fn()).catch((err) => el._emitError(err));
    },
    /** Like `after`, but resolves with `fn`'s result: a command (a shortcut such as Ctrl+Shift+V reads the caret and selection) runs in order with the keys pressed before it. */
    order(fn) {
      open = null;
      if (busy) return chain(fn);
      const r = fn();
      if (!r || typeof r.then !== "function") return r;
      // An async `fn` that starts at once still holds the queue until it settles: the next key or move waits for it.
      busy++;
      tail = r.then(settled, settled);
      return r;
    },
    /** True while keys are still on their way to the engine. */
    get busy() { return busy > 0; },
  };
}
