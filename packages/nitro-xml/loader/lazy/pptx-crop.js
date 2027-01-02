// SPDX-License-Identifier: MIT
/**
 * Picture Format > Crop (#1466), in PowerPoint and in Word: black handles on the edges and corners of the selected picture, the cut parts shown dark, and
 * the image itself dragged behind the frame, as in PowerPoint. Lazy: loaded by `host-ribbon.js` with the first press of Crop.
 * Each drag is one `picture.crop` command, so one undo step. Enter, Escape, Crop again, a press elsewhere or any other
 * command ends it. The arrow keys move the focused edge, or the image when the frame has the focus, by 1%.
 */
import { fromFrame, viewOffset } from "./frame-scope.js";
const LOOK = `.nxcr{position:absolute;overflow:hidden;pointer-events:none;z-index:6}
.nxcr-f{position:absolute;transform-origin:center;outline:none}
.nxcr-s{position:absolute;overflow:hidden}
.nxcr-i{position:absolute;inset:0;width:100%;height:100%;max-width:none;max-height:none;user-select:none;-webkit-user-drag:none}
.nxcr-d{position:absolute;box-shadow:0 0 0 9999px rgba(0,0,0,.5)}
.v[data-cropping] .pptx-sel{visibility:hidden}
.nxcr-w{position:absolute;box-sizing:border-box;pointer-events:auto;cursor:move;touch-action:none;outline:1px solid rgba(255,255,255,.8)}
.nxcr-h{position:absolute;box-sizing:border-box;padding:0;border:1px solid #fff;background:#000;pointer-events:auto;touch-action:none;border-radius:1px}
.nxcr-h::after{content:"";position:absolute;inset:-7px}
.nxcr-h:focus-visible,.nxcr-w:focus-visible{outline:2px solid var(--nx-canvas-select,#0f6cbd);outline-offset:1px}
@media (forced-colors:active){.nxcr-h{background:CanvasText;border-color:Canvas}}`;

/** The least of the image that stays, as a share of it. */
const LEAST = 0.02;
/** Each handle: the sides it moves, in the order left, top, right, bottom. */
const HANDLES = [
  ["l", "Left edge"],
  ["t", "Top edge"],
  ["r", "Right edge"],
  ["b", "Bottom edge"],
  ["lt", ""],
  ["rt", ""],
  ["rb", ""],
  ["lb", ""],
];
const SIDES = "ltrb";
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

/**
 * The crop `[left, top, right, bottom]` (fractions of the image) after a drag of `dx`, `dy` (fractions of the image, along
 * its own axes): the sides in `sides` move, or with none the image does, behind a frame that keeps its size.
 */
export function dragged([l, t, r, b], sides, dx, dy) {
  if (!sides) {
    const [x, y] = [clamp(dx, -r, l), clamp(dy, -b, t)];
    return [l - x, t - y, r + x, b + y];
  }
  const out = [l, t, r, b];
  const has = (s) => sides.includes(s);
  if (has("l")) out[0] = clamp(l + dx, 0, 1 - r - LEAST);
  if (has("r")) out[2] = clamp(r - dx, 0, 1 - l - LEAST);
  if (has("t")) out[1] = clamp(t + dy, 0, 1 - b - LEAST);
  if (has("b")) out[3] = clamp(b - dy, 0, 1 - t - LEAST);
  return out;
}

/** The `picture.crop` command for `crop`; `pan` when the image moved and the frame stays. */
export function command(crop, pan) {
  const pct = (v) => Math.round(Math.max(0, v) * 1e6) / 1e4;
  const [left, top, right, bottom] = crop.map(pct);
  return `picture.crop=${JSON.stringify({ left, top, right, bottom, ...(pan ? { keepBox: true } : {}) })}`;
}

const mk = (tag, cls) => Object.assign(document.createElement(tag), { className: cls });
/** The one selected picture as the engine tells it (`{ id, crop }`), or null. */
function told(el) {
  const raw = el.shadowRoot?.querySelector(".chrome [data-pcrop]")?.dataset.pcrop || el._ch?.querySelector("[data-pcrop]")?.dataset.pcrop;
  return raw ? JSON.parse(raw) : null;
}

/** PowerPoint's slide: where its pictures are. Word's page tells it for itself (`el._nxCropHost`, docx-picture.js). */
function slideHost(sr, v) {
  const stage = () => sr.querySelector("[aria-roledescription=slide]");
  const find = (id) => stage()?.querySelector(`[data-element-id="${CSS.escape(id)}"]`);
  return {
    image: (id) => find(id)?.querySelector("img"),
    /** Where the picture's box is on the page now: in the layer's pixels, with its turn and its mirroring. */
    place(id) {
      const [s, p] = [stage(), find(id)];
      if (!s || !p) return null;
      const [r, o] = [s.getBoundingClientRect(), v.getBoundingClientRect()];
      const k = r.width / s.offsetWidth;
      const n = (key) => parseFloat(p.style[key]) || 0;
      return { x: r.left - o.left + n("left") * k, y: r.top - o.top + n("top") * k, w: n("width") * k, h: n("height") * k, turn: p.style.transform, k };
    },
  };
}

/** Starts cropping the selected picture, or ends it when it is on. False when no single picture is selected. */
export function toggle(el) {
  if (el._nxCrop) return el._nxCrop.end(true), true;
  const sr = el.shadowRoot;
  const v = sr.querySelector(".v");
  const at = told(el);
  const host = el._nxCropHost || slideHost(sr, v);
  const image = host.image;
  if (!at || !image(at.id)) return false;

  const style = mk("style", "");
  style.textContent = LOOK;
  const layer = mk("div", "nxcr");
  layer.dataset.testid = "crop";
  const frame = mk("div", "nxcr-f");
  const whole = mk("img", "nxcr-i");
  whole.alt = "";
  whole.draggable = false;
  const win = mk("div", "nxcr-w");
  win.tabIndex = 0;
  win.dataset.testid = "crop-frame";
  win.setAttribute("role", "group");
  win.setAttribute("aria-label", "Crop: drag the edges, or press Tab and the arrow keys. Enter when done.");
  // What is cut away stands in the shade.
  const under = mk("div", "nxcr-s");
  const shade = mk("div", "nxcr-d");
  under.append(whole, shade);
  const handles = HANDLES.map(([sides, label]) => {
    const h = mk("button", "nxcr-h");
    h.type = "button";
    h.dataset.testid = `crop-${sides}`;
    h.dataset.sides = sides;
    if (label) {
      h.setAttribute("role", "slider");
      h.setAttribute("aria-label", label);
      h.setAttribute("aria-valuemin", "0");
      h.setAttribute("aria-valuemax", "98");
    } else {
      h.tabIndex = -1;
      h.setAttribute("aria-hidden", "true");
    }
    win.append(h);
    return h;
  });
  frame.append(under, win);
  layer.append(style, frame);
  sr.append(layer);
  v.dataset.cropping = "1";

  let crop = at.crop;
  let base = at.crop;
  let pan = false;
  let held = null;
  let sent = 0;
  let timer = 0;
  let raf = 0;
  let drawn = "";
  let waiting = null;
  let calm = 0;

  const place = () => host.place(at.id);
  let box = place();
  /** How wide the whole image is, in slide pixels, when `at` shows it cropped by `c`: no crop changes it. */
  const imageWidth = (at, c) => at.w / at.k / (1 - c[0] - c[2]);
  let width = imageWidth(box, base);
  const draw = () => {
    const [l, t, r, b] = base;
    // The whole image, at the scale the committed crop gives it.
    const [w, h] = [box.w / (1 - l - r), box.h / (1 - t - b)];
    const view = viewOffset(el);
    Object.assign(layer.style, { left: `${view.left}px`, top: `${view.top}px`, width: `${v.offsetWidth}px`, height: `${v.offsetHeight}px` });
    Object.assign(frame.style, { left: `${box.x}px`, top: `${box.y}px`, width: `${box.w}px`, height: `${box.h}px`, transform: box.turn });
    const px = (n) => `${n}px`;
    // While the image is dragged the frame stays; while an edge is, the image does.
    const [x, y] = pan ? [-crop[0] * w, -crop[1] * h] : [-l * w, -t * h];
    const [wx, wy] = [x + crop[0] * w, y + crop[1] * h];
    const [ww, wh] = [(1 - crop[0] - crop[2]) * w, (1 - crop[1] - crop[3]) * h];
    Object.assign(under.style, { left: px(x), top: px(y), width: px(w), height: px(h) });
    Object.assign(shade.style, { left: px(wx - x), top: px(wy - y), width: px(ww), height: px(wh) });
    Object.assign(win.style, { left: px(wx), top: px(wy), width: px(ww), height: px(wh) });
    const [long, thick] = [Math.max(8, Math.min(24, ww / 3, wh / 3)), 5];
    for (const e of handles) {
      const s = e.dataset.sides;
      const has = (c) => s.includes(c);
      const corner = s.length === 2;
      const upright = has("l") || has("r");
      const [hw, hh] = corner ? [long * 0.6, long * 0.6] : upright ? [thick, long] : [long, thick];
      const cut = corner ? { clipPath: cornerOf(s, thick) } : {};
      Object.assign(e.style, {
        width: px(hw),
        height: px(hh),
        left: px(has("l") ? -thick / 2 : has("r") ? ww - hw + thick / 2 : (ww - hw) / 2),
        top: px(has("t") ? -thick / 2 : has("b") ? wh - hh + thick / 2 : (wh - hh) / 2),
        cursor: corner ? (s === "lt" || s === "rb" ? "nwse-resize" : "nesw-resize") : upright ? "ew-resize" : "ns-resize",
        ...cut,
      });
      if (!corner) e.setAttribute("aria-valuenow", String(Math.round(crop[SIDES.indexOf(s)] * 100)));
    }
  };
  const copy = () => {
    const from = image(at.id);
    if (whole.src !== from.src) whole.src = from.src;
    whole.style.filter = from.style.filter;
    whole.style.opacity = from.style.opacity;
  };

  const commit = async () => {
    clearTimeout(timer);
    timer = 0;
    if (crop.every((n, i) => Math.abs(n - base[i]) < 1e-5)) return;
    sent++;
    try {
      const r = await el.shellAction("cmd", command(crop, pan));
      if (r && r.pe) throw Object.assign(new Error(r.pe.message), { code: r.pe.code });
      el._tick();
    } catch (e) {
      el._emitError(e);
    } finally {
      sent--;
      drawn = "";
    }
  };
  function end(focus) {
    if (el._nxCrop !== mode) return;
    void commit();
    el._nxCrop = null;
    cancelAnimationFrame(raf);
    off.abort();
    layer.remove();
    delete v.dataset.cropping;
    if (focus) (el._nxpTa || v).focus({ preventScroll: true });
  }
  const off = new AbortController();
  const mode = (el._nxCrop = { end });
  const on = (node, type, fn, capture) => node.addEventListener(type, fn, { signal: off.signal, capture: !!capture });

  // The slide moves under the frame when it is scrolled, zoomed or repainted.
  const follow = () => {
    raf = requestAnimationFrame(follow);
    if (held || sent || timer) return void (calm = 0);
    const now = told(el);
    const next = place();
    if (!now || now.id !== at.id || !next || !image(at.id)) return end(false);
    const view = viewOffset(el);
    const key = JSON.stringify([now.crop, next, view.left, view.top, v.offsetWidth, v.offsetHeight]);
    // The crop is told before the slide shows it: until then the picture's box and its crop make an image of another size.
    if (key === drawn) return void (waiting && ++calm > (Math.abs(imageWidth(next, now.crop) - width) < 1 ? 1 : 30) && start(waiting));
    calm = 0;
    drawn = key;
    [box, base, crop, pan] = [next, now.crop, now.crop, false];
    copy();
    draw();
  };

  on(win, "pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    if (timer) void commit();
    const sides = e.target.dataset.sides || "";
    const press = { id: e.pointerId, sides, x: e.clientX, y: e.clientY, at: null, up: "" };
    win.setPointerCapture(e.pointerId);
    (sides.length === 1 ? e.target : win).focus({ preventScroll: true });
    // The crop before this one is still on its way: the drag begins once the slide shows it, with the moves made since.
    if (sent || drawn === "") waiting = press;
    else start(press);
  });
  function start(press) {
    waiting = null;
    // The move on the page as a move along the picture's own axes.
    width = imageWidth(box, base);
    held = { ...press, m: new DOMMatrix(box.turn || "none").inverse(), from: crop };
    pan = !press.sides;
    if (press.at) dragTo(press.at);
    if (press.up) release(press.up);
  }
  function dragTo([cx, cy]) {
    const { m, sides, from } = held;
    const [px, py] = [cx - held.x, cy - held.y];
    const [dx, dy] = [m.a * px + m.c * py, m.b * px + m.d * py];
    const [w, h] = [box.w / (1 - base[0] - base[2]), box.h / (1 - base[1] - base[3])];
    crop = dragged(from, sides, dx / w, dy / h);
    draw();
  }
  function release(how) {
    held = null;
    if (how === "pointercancel") crop = base;
    void commit();
    drawn = "";
  }
  on(win, "pointermove", (e) => {
    const at = [e.clientX, e.clientY];
    if (waiting?.id === e.pointerId && !waiting.up) waiting.at = at;
    else if (held?.id === e.pointerId) dragTo(at);
  });
  for (const type of ["pointerup", "pointercancel"]) {
    on(win, type, (e) => {
      if (waiting?.id === e.pointerId) waiting.up = type;
      else if (held?.id === e.pointerId) release(type);
    });
  }
  on(layer, "keydown", (e) => {
    e.stopPropagation();
    const step = { ArrowLeft: [-0.01, 0], ArrowRight: [0.01, 0], ArrowUp: [0, -0.01], ArrowDown: [0, 0.01] }[e.key];
    const z = (e.ctrlKey || e.metaKey) && e.key.toLowerCase();
    if (e.key === "Enter" || e.key === "Escape") end(true);
    else if (z === "z" || z === "y") void commit().then(() => el.shellAction("cmd", z === "y" || e.shiftKey ? "edit.redo" : "edit.undo")).then(() => el._tick(), (err) => el._emitError(err));
    else if (step) {
      if (sent) return e.preventDefault();
      const sides = e.target.dataset.sides || "";
      // A frame that moves and an image that moves are two commands.
      if (timer && pan !== !sides) void commit();
      pan = !sides;
      crop = dragged(crop, sides, step[0], step[1]);
      draw();
      clearTimeout(timer);
      timer = setTimeout(commit, 400);
    } else return;
    e.preventDefault();
  });
  // The ribbon may leave the focus on the slide: Enter and Escape end the crop from there too.
  on(document, "keydown", (e) => {
    const path = e.composedPath();
    if ((e.key !== "Enter" && e.key !== "Escape") || path.includes(layer) || !path.includes(el) || fromFrame(e)) return;
    e.preventDefault();
    e.stopPropagation();
    end(true);
  }, true);
  // A press anywhere else ends it, and does what it does.
  on(document, "pointerdown", (e) => !e.composedPath().includes(layer) && !e.composedPath().some((n) => n.dataset?.testid === "ribbon-command-picture.crop") && end(false), true);
  on(el, "nitro-command", (e) => !/^(picture\.crop(=|$)|edit\.(undo|redo|repeat)$)/.test(e.detail.id) && end(false));

  copy();
  draw();
  raf = requestAnimationFrame(follow);
  win.focus({ preventScroll: true });
  return true;
}

/** An L shape in the corner a handle stands in. */
function cornerOf(sides, t) {
  const [l, top] = [sides.includes("l"), sides.includes("t")];
  const x = (n) => (l ? `${n}` : `calc(100% - ${n})`);
  const y = (n) => (top ? `${n}` : `calc(100% - ${n})`);
  const w = `${t}px`;
  const pts = [["0%", "0%"], ["100%", "0%"], ["100%", w], [w, w], [w, "100%"], ["0%", "100%"]];
  return `polygon(${pts.map(([a, b]) => `${x(a)} ${y(b)}`).join(",")})`;
}
