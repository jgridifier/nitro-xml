// SPDX-License-Identifier: MIT
/**
 * The grid's scrollbars and Ctrl+wheel zoom (#1261). Editable sheets show them; `scrollbars="hide"` on the element takes
 * them away and `scrollbars="show"` gives them to a read-only one. The engine says on every frame where the sheet is
 * scrolled to and how far it goes (`data-scroll` on the grid root, `render/scroll_state.rs`), and a drag, arrow or track
 * press is sent to it as the wheel would be. The bars stand beside the grid's own surface, so none of its pointer
 * handlers sees a press on them, and they are hidden from screen readers and never take the focus, as in Excel.
 */
import { EventKind as EK } from "../events.js";
import { surfaceOf } from "./frame-scope.js";

const SIZE = 14; // px, the bar and its arrows
const MIN_THUMB = 20;
const ZOOM_STEP = 15; // percent, as Excel's Ctrl+wheel
const STYLE = `
.xg-sb,.xg-sbc{position:absolute;z-index:3;box-sizing:border-box;background:var(--nx-bg-subtle,#f3f2f1);user-select:none;touch-action:none}
.xg-sb i{position:absolute;display:block;width:${SIZE}px;height:${SIZE}px}
.xg-sb i::before{content:"";position:absolute;left:3px;top:4px;border:4px solid transparent;border-bottom:5px solid var(--nx-border-strong,#8a8886);border-top:0}
.xg-sb i.dn{bottom:0}
.xg-sb i.dn::before{transform:rotate(180deg)}
.xg-sb.h i::before{transform:rotate(-90deg)}
.xg-sb.h i.dn{right:0}
.xg-sb.h i.dn::before{transform:rotate(90deg)}
.xg-sb i:hover::before{border-bottom-color:var(--nx-ink,#242424)}
.xg-sb b{position:absolute;left:0;top:0;width:${SIZE}px;height:${SIZE}px}
.xg-sb b::before{content:"";position:absolute;inset:0 3px;border-radius:4px;background:var(--nx-border-strong,#8a8886)}
.xg-sb.h b::before{inset:3px 0}
.xg-sb b:hover::before,.xg-sb.on b::before{background:var(--nx-ink-muted,#605e5c)}
.xg-sbt{position:absolute;z-index:20;pointer-events:none;padding:2px 6px;white-space:nowrap;font:12px/16px var(--nx-font-sans,"Segoe UI",system-ui,sans-serif);color:var(--nx-ink,#242424);background:var(--nx-surface-3,#fff);border:1px solid var(--nx-border,#e1dfdd);border-radius:2px;box-shadow:var(--nx-shadow,0 2px 6px rgb(0 0 0 / .2))}
@media (forced-colors:active){.xg-sb b::before{background:ButtonText}.xg-sb i::before{border-bottom-color:ButtonText}}
`;

/** `data-scroll` as `{ x: {...}, y: {...} }`: the position, content length, start on screen, first index and the two steps. */
export function parseState(text) {
  const n = (text || "").split(" ").map(Number);
  if (n.length !== 12 || n.some((v) => !Number.isFinite(v))) return null;
  return {
    x: { pos: n[0], content: n[2], start: n[4], first: n[6], next: n[8], back: n[9] },
    y: { pos: n[1], content: n[3], start: n[5], first: n[7], next: n[10], back: n[11] },
  };
}

/** Where the thumb is in a track of `track` px, and the furthest position it can take the sheet to. */
export function thumbOf({ pos, view, content, track, range = Math.max(content, pos + view) }) {
  const max = Math.max(0, range - view);
  const len = range > 0 ? Math.min(track, Math.max(Math.min(MIN_THUMB, track), Math.round((track * view) / range))) : track;
  const travel = track - len;
  return { at: max ? Math.round((travel * Math.min(pos, max)) / max) : 0, len, max, travel, range };
}

/** Percent after one Ctrl+wheel step. */
export const zoomStep = (percent, inwards) => Math.min(400, Math.max(10, Math.round(percent) + (inwards ? ZOOM_STEP : -ZOOM_STEP)));

const colLabel = (i) => {
  let s = "";
  for (let n = i + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
};

export function attach(el) {
  const sr = el.shadowRoot;
  const v = el._v;
  if (!sr || !v || v === el || el._nxScrollbars) return;
  el._nxScrollbars = 1;
  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);

  const wanted = () => {
    const a = el.getAttribute("scrollbars");
    return a === "show" || (a !== "hide" && el._readonly === false);
  };
  let state = null;
  let frames = 0; // engine frames seen: a held arrow takes its next step from a new one
  let root = null;
  let [w, h] = [0, 0];

  const push = (dx, dy) => {
    if (!el._d || (!dx && !dy)) return;
    el._d.pushEvent({ kind: EK.Wheel, time_ms: performance.now(), x: 1, y: 1, dx, dy });
    el._tick();
  };

  const make = (axis) => {
    const down = axis === "y";
    const bar = document.createElement("div");
    bar.className = down ? "xg-sb" : "xg-sb h";
    bar.dataset.nxUi = "";
    bar.dataset.testid = down ? "scrollbar-vertical" : "scrollbar-horizontal";
    bar.setAttribute("aria-hidden", "true");
    bar.hidden = true;
    const [up, dn, thumb] = [document.createElement("i"), document.createElement("i"), document.createElement("b")];
    dn.className = "dn";
    thumb.dataset.testid = `${bar.dataset.testid}-thumb`;
    bar.append(up, dn, thumb);
    sr.appendChild(bar);

    let held = null; // the range at the start of a drag: the thumb must not change size under the pointer
    let tip = null;
    let timer = 0;
    const view = () => Math.max(0, (down ? h : w) - state[axis].start);
    const track = () => Math.max(0, (down ? h : w) - 2 * SIZE);
    const now = () => thumbOf({ ...state[axis], view: view(), track: track(), ...(held && { range: held.range }) });
    const by = (d) => push(down ? 0 : d, down ? d : 0);

    const showTip = () => {
      if (!tip) {
        tip = document.createElement("div");
        tip.className = "xg-sbt";
        tip.dataset.nxUi = "";
        tip.dataset.testid = "scrollbar-tip";
        tip.setAttribute("aria-hidden", "true");
        sr.appendChild(tip);
      }
      const first = state[axis].first;
      tip.textContent = down ? `Row: ${first + 1}` : `Column: ${colLabel(first)}`;
      const at = SIZE + now().at + now().len / 2;
      const [left, top] = [parseFloat(bar.style.left), parseFloat(bar.style.top)];
      tip.style.left = `${Math.round(down ? left - 8 - tip.offsetWidth : left + at - tip.offsetWidth / 2)}px`;
      tip.style.top = `${Math.round(down ? top + at - tip.offsetHeight / 2 : top - 6 - tip.offsetHeight)}px`;
    };

    const draw = () => {
      if (bar.hidden) return;
      const t = now();
      thumb.style.transform = down ? `translateY(${SIZE + t.at}px)` : `translateX(${SIZE + t.at}px)`;
      thumb.style[down ? "height" : "width"] = `${t.len}px`;
      if (held) showTip();
    };

    /** Run `step` now and again while the button stays down, each time from the frame the last one made. */
    const repeat = (step) => {
      let seen = frames;
      step();
      const again = () => {
        if (frames !== seen && state) {
          seen = frames;
          if (step() === false) return;
        }
        timer = setTimeout(again, 40);
      };
      timer = setTimeout(again, 350);
    };
    const release = () => {
      clearTimeout(timer);
      held = null;
      tip?.remove();
      tip = null;
      bar.classList.remove("on");
      if (state) draw();
    };

    bar.addEventListener("pointerdown", (e) => {
      e.preventDefault(); // the sheet keeps the keyboard, and the cell being edited its caret
      if (e.button || !state) return;
      release();
      bar.setPointerCapture(e.pointerId);
      const s = () => state[axis];
      if (e.target === up || e.target === dn) {
        repeat(() => by(e.target === dn ? s().next : -s().back));
        return;
      }
      const at = down ? e.clientY : e.clientX;
      const t = now();
      if (e.target === thumb) {
        held = { ...t, from: at, pos: s().pos, sent: s().pos };
        bar.classList.add("on");
        showTip();
        return;
      }
      // A press on the track goes a screen that way, until the thumb is under the pointer.
      const box = bar.getBoundingClientRect();
      const spot = at - (down ? box.top : box.left) - SIZE;
      const forward = spot > t.at;
      repeat(() => {
        const c = now();
        if (forward ? c.at + c.len >= spot : c.at <= spot) return false;
        const screen = Math.max(1, view() - s().next);
        by(forward ? Math.min(screen, c.max - s().pos) : -Math.min(screen, s().pos));
        return true;
      });
    });
    bar.addEventListener("pointermove", (e) => {
      if (!held || !held.travel) return;
      const moved = (down ? e.clientY : e.clientX) - held.from;
      const to = Math.round(Math.min(held.max, Math.max(0, held.pos + (moved * held.max) / held.travel)));
      by(to - held.sent);
      held.sent = to;
    });
    bar.addEventListener("pointerup", release);
    bar.addEventListener("pointercancel", release);
    bar.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      e.stopPropagation();
    });
    bar.addEventListener("wheel", (e) => {
      e.preventDefault();
      push(Math.trunc(e.deltaX), Math.trunc(e.deltaY));
    });
    return { bar, draw };
  };

  let bars = null;
  let corner = null;
  const place = () => {
    const on = wanted();
    // The bars' room comes off the grid; its size observer lays it out again.
    // A host's side pane (`ext-ui.js`) stands to the right of the bar and has its own width reserved.
    const px = (n) => (n ? `${n}px` : "");
    const [right, bottom] = [px((el._nxPaneRoom || 0) + (on ? SIZE : 0)), px(on ? SIZE : 0)];
    if (v.style.marginRight !== right) v.style.marginRight = right;
    if (v.style.marginBottom !== bottom) v.style.marginBottom = bottom;
    if (on && !bars) {
      bars = { y: make("y"), x: make("x") };
      corner = document.createElement("div");
      corner.className = "xg-sbc";
      corner.setAttribute("aria-hidden", "true");
      sr.appendChild(corner);
    }
    if (!bars) return;
    [w, h] = [v.clientWidth, v.clientHeight];
    const show = on && !!state && w > 0 && h > 0;
    bars.x.bar.hidden = bars.y.bar.hidden = corner.hidden = !show;
    if (!show) return;
    const box = surfaceOf(el);
    const [a, b] = [v.getBoundingClientRect(), box.getBoundingClientRect()];
    const [left, top] = [a.left - b.left - box.clientLeft, a.top - b.top - box.clientTop];
    bars.y.bar.style.cssText = `left:${left + w}px;top:${top}px;width:${SIZE}px;height:${h}px`;
    bars.x.bar.style.cssText = `left:${left}px;top:${top + h}px;width:${w}px;height:${SIZE}px`;
    corner.style.cssText = `left:${left + w}px;top:${top + h}px;width:${SIZE}px;height:${SIZE}px`;
    bars.x.draw();
    bars.y.draw();
  };

  const read = () => {
    const had = !!state;
    state = parseState(root?.getAttribute("data-scroll"));
    frames++;
    if (had !== !!state) place();
    else if (state && bars) {
      bars.x.draw();
      bars.y.draw();
    }
  };
  const onRoot = new MutationObserver(read);
  const bind = () => {
    const next = el._r?.querySelector(".xg-root") || null;
    if (next !== root) {
      onRoot.disconnect();
      root = next;
      if (root) onRoot.observe(root, { attributes: true, attributeFilter: ["data-scroll"] });
    }
    read();
  };
  if (el._r) new MutationObserver(bind).observe(el._r, { childList: true });
  if (typeof ResizeObserver !== "undefined") new ResizeObserver(place).observe(v);
  new MutationObserver(place).observe(el, { attributes: true, attributeFilter: ["scrollbars"] });

  // Ctrl+wheel, and a trackpad pinch, which browsers report as one in many small parts.
  let turned = 0;
  let zooming = false;
  const zoom = async () => {
    if (zooming) return;
    zooming = true;
    try {
      while (Math.abs(turned) >= 40) {
        const inwards = turned < 0;
        turned = 0;
        const at = el.document?._position?.zoom || 100;
        const to = zoomStep(at, inwards);
        if (to !== at) await el.shellAction("zoom-set", String(to));
      }
    } finally {
      zooming = false;
    }
  };
  v.addEventListener(
    "wheel",
    (e) => {
      if (!e.ctrlKey || !el._d) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if (e.deltaY < 0 !== turned < 0) turned = 0;
      turned += e.deltaY * (e.deltaMode ? 40 : 1);
      zoom().catch((err) => el._emitError(err));
    },
    { capture: true, passive: false },
  );

  el._nxFitRoom = place;
  place();
  bind();
}
