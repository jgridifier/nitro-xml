// SPDX-License-Identifier: MIT
/**
 * Pictures on a Word page: a press picks one, the frame's handles resize it, and one that text flows around can be dragged.
 * Picture Format (`picture.*`, `format.height` ...) acts on the picked picture; the engine holds which one that is and says
 * where it is now (`docx-picture`), so the frame finds it again after every edit, undo and repaint.
 *
 * A key names a picture: `<paragraph id>:<n>` is the n-th one in a paragraph's lines, `float:<page>:<n>` the n-th one beside
 * the text of a page.
 */

const STYLE =
  ".v[data-cropping] .nxpic{visibility:hidden}" +
  ".nxpic{position:absolute;z-index:6;display:none;box-sizing:border-box;border:1px solid var(--nx-canvas-select,#0f6cbd);pointer-events:none}" +
  ".nxpic[data-free]{pointer-events:auto;cursor:move}" +
  ".nxpic i{position:absolute;width:9px;height:9px;margin:-5px;box-sizing:border-box;border:1px solid var(--nx-canvas-handle-border,#8a8a8a);border-radius:50%;background:var(--nx-canvas-handle-fill,#fff);pointer-events:auto;touch-action:none}" +
  ".nxpic i::after{content:'';position:absolute;inset:-6px}" +
  ".nxpic i[data-h=turn]{left:50%;top:-22px;cursor:grab}.nxpic i[data-h=turn]:active{cursor:grabbing}" +
  ".nxpic i[data-h=turn]::before{content:'';position:absolute;left:3px;top:8px;height:14px;border-left:1px solid var(--nx-canvas-select,#0f6cbd)}" +
  ":host([readonly=false]) .dve-print-picture:is(img,:has(>img)){cursor:pointer}" +
  "@media print{.nxpic{display:none!important}}";

/** The handles: name, place in the frame (0 to 1), and the pointer over it. */
const HANDLES = [
  ["nw", 0, 0, "nwse"],
  ["n", 0.5, 0, "ns"],
  ["ne", 1, 0, "nesw"],
  ["e", 1, 0.5, "ew"],
  ["se", 1, 1, "nwse"],
  ["s", 0.5, 1, "ns"],
  ["sw", 0, 1, "nesw"],
  ["w", 0, 0.5, "ew"],
];
const CURSORS = ["ns", "nesw", "ew", "nwse"];
/** The pointer over a handle once its frame is turned by `degrees`. */
export const turnedCursor = (cursor, degrees) => CURSORS[(CURSORS.indexOf(cursor) + Math.round((((degrees % 180) + 180) % 180) / 45)) % 4];

/** The turn a drag gives: `raw` degrees, held at the quarter turns, and with Shift at every 15. */
export function snapped(raw, shift) {
  const turn = ((raw % 360) + 360) % 360;
  const quarter = Math.round(turn / 90) * 90;
  const to = shift ? Math.round(turn / 15) * 15 : Math.abs(turn - quarter) < 3 ? quarter : Math.round(turn);
  return to % 360;
}

/** The least a side is dragged to, in CSS pixels at 100%. */
const LEAST = 8;

/** The size a drag of `handle` by (`dx`, `dy`) gives a `w` x `h` picture: a corner keeps its proportions, a side stretches it. */
export function dragged(handle, w, h, dx, dy) {
  const x = handle.includes("e") ? dx : handle.includes("w") ? -dx : 0;
  const y = handle.includes("s") ? dy : handle.includes("n") ? -dy : 0;
  if (handle.length === 2) {
    // The side dragged further, for its length, decides.
    const k = Math.max(Math.abs(x / w) > Math.abs(y / h) ? (w + x) / w : (h + y) / h, LEAST / Math.min(w, h));
    return [w * k, h * k];
  }
  return [Math.max(LEAST, w + x), Math.max(LEAST, h + y)];
}

/**
 * @param {any} el the nitro-docx element
 * @param {{ v: HTMLElement, dom: HTMLElement, blocksOf: (bid: string) => HTMLElement[], hideCaret: () => void, signal: AbortSignal }} o
 */
export function attachPictures(el, o) {
  const { v, dom } = o;
  const st = document.createElement("style");
  st.textContent = STYLE;
  el.shadowRoot.appendChild(st);
  const frame = document.createElement("div");
  frame.className = "nxpic";
  frame.dataset.testid = "docx-picture-frame";
  for (const [name, x, y, cursor] of HANDLES) {
    const i = document.createElement("i");
    i.dataset.h = name;
    i.style.cssText = `left:${x * 100}%;top:${y * 100}%;cursor:${cursor}-resize`;
    frame.appendChild(i);
  }
  const turnHandle = document.createElement("i");
  turnHandle.dataset.h = "turn";
  turnHandle.dataset.testid = "docx-picture-turn";
  frame.appendChild(turnHandle);
  v.appendChild(frame);
  o.signal.addEventListener("abort", () => (frame.remove(), st.remove()));

  let key = "";
  let drag = null;
  let asking = false;
  const fail = (e) => el._emitError && el._emitError(e);
  const inline = (bid) => o.blocksOf(bid).flatMap((b) => [...b.querySelectorAll(".dve-print-picture:not(.dve-print-float)")]);
  const pages = () => [...dom.querySelectorAll(".dve-print-page")];
  const floats = (page) => (page ? [...page.children].filter((c) => c.classList.contains("dve-print-float")) : []);
  const find = (k) => {
    const at = k.lastIndexOf(":");
    const n = Number(k.slice(at + 1));
    const place = k.slice(0, at);
    return (place.startsWith("float:") ? floats(pages()[Number(place.slice(6))]) : inline(place))[n] || null;
  };
  const keyOf = (img) => {
    if (img.classList.contains("dve-print-float")) {
      const page = img.closest(".dve-print-page");
      const n = floats(page).indexOf(img);
      return n < 0 ? "" : `float:${pages().indexOf(page)}:${n}`;
    }
    const bid = img.closest("[data-bid]")?.dataset.bid;
    return bid ? `${bid}:${inline(bid).indexOf(img)}` : "";
  };
  /** The picture under a press; one behind the text only where no text is over it. */
  const under = (e) => {
    const over = e.composedPath()[0];
    const own = over?.closest?.(".dve-print-picture");
    if (own) return over.localName === "img" ? own : null;
    if (!over?.closest || over.closest("span,a")) return null;
    return el.shadowRoot.elementsFromPoint(e.clientX, e.clientY).find((n) => n.localName === "img" && n.closest(".dve-print-float"))?.closest(".dve-print-float") || null;
  };

  /** A picture's own box in the pixels of the view, before its turn: the frame turns with it about its middle. */
  const boxOf = (pic) => {
    const [r, b] = [pic.getBoundingClientRect(), v.getBoundingClientRect()];
    const page = pic.closest(".dve-print-page");
    // The page is zoomed: what is dragged on screen is that much smaller or larger in the document.
    const zoom = page.getBoundingClientRect().width / (parseFloat(page.style.width) || page.offsetWidth || 1) || 1;
    const [w, h] = ["width", "height"].map((side) => (parseFloat(pic.style[side]) || 0) * zoom);
    const turn = Number(/rotate\(([-\d.]+)deg\)/.exec(pic.style.transform)?.[1] || 0);
    return { x: (r.left + r.right) / 2 - b.left - w / 2, y: (r.top + r.bottom) / 2 - b.top - h / 2, w, h, turn, zoom, r };
  };
  // Crop (pptx-crop.js) finds the picture and its image here.
  el._nxCropHost = {
    image: (k) => {
      const pic = find(k);
      return pic && (pic.localName === "img" ? pic : pic.querySelector("img"));
    },
    place: (k) => {
      const pic = find(k);
      if (!pic) return null;
      const { x, y, w, h, zoom } = boxOf(pic);
      return { x, y, w, h, turn: pic.style.transform, k: zoom };
    },
  };

  const place = () => {
    const img = key && !el.readonly ? find(key) : null;
    if (!img) return void (frame.style.display = "none");
    const { x, y, w, h, turn, r } = boxOf(img);
    const d = dom.getBoundingClientRect();
    if (r.bottom < d.top || r.top > d.bottom) return void (frame.style.display = "none");
    frame.style.cssText = `display:block;left:${x}px;top:${y}px;width:${w}px;height:${h}px;transform:rotate(${turn}deg)`;
    for (const [name, , , cursor] of HANDLES) frame.querySelector(`[data-h=${name}]`).style.cursor = `${turnedCursor(cursor, turn)}-resize`;
  };
  const show = (state) => {
    const was = key;
    key = (state && state.picked && state.key) || "";
    el._nxPicked = !!key;
    frame.toggleAttribute("data-free", !!(key && state.free));
    if (key) o.hideCaret();
    place();
    if (!!was !== !!key) el.dispatchEvent(new CustomEvent("nitro-picture-context", { detail: { picked: !!key } }));
  };
  const drop = () => {
    if (!key) return;
    show(null);
    void el.shellAction("docx-picture", "").catch(fail);
  };
  /** After a repaint: where the picked picture is now, if it still is. */
  const follow = async () => {
    if (!key || asking || drag) return;
    asking = true;
    try {
      const state = await el.shellAction("docx-picture", "?");
      if (key) show(state);
    } catch (e) {
      fail(e);
    } finally {
      asking = false;
    }
  };
  const run = (id) => el.shellAction("cmd", id).then((r) => r && r.pe && fail(r.pe), fail).then(follow);

  frame.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    const img = find(key);
    if (!img) return;
    e.preventDefault();
    e.stopPropagation();
    const box = boxOf(img);
    const [mx, my] = [(box.r.left + box.r.right) / 2, (box.r.top + box.r.bottom) / 2];
    drag = { id: e.pointerId, handle: e.target.dataset.h || "", x: e.clientX, y: e.clientY, w: box.w, h: box.h, left: box.x, top: box.y, zoom: box.zoom, turn: box.turn, mx, my, img, look: img.style.transform };
    frame.setPointerCapture(e.pointerId);
  });
  frame.addEventListener("pointermove", (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    let [dx, dy] = [e.clientX - drag.x, e.clientY - drag.y];
    drag.moved = drag.moved || Math.hypot(dx, dy) > 2;
    if (!drag.moved) return;
    if (!drag.handle) {
      drag.to = [dx, dy];
      frame.style.left = drag.left + dx + "px";
      frame.style.top = drag.top + dy + "px";
      return;
    }
    if (drag.handle === "turn") {
      const from = Math.atan2(drag.y - drag.my, drag.x - drag.mx);
      const by = ((Math.atan2(e.clientY - drag.my, e.clientX - drag.mx) - from) * 180) / Math.PI;
      drag.to = [snapped(drag.turn + by, e.shiftKey)];
      const turn = `rotate(${drag.to[0]}deg)`;
      frame.style.transform = turn;
      drag.img.style.transform = `${turn} ${drag.look.replace(/rotate\([^)]*\)/, "")}`;
      return;
    }
    // Along the picture's own sides.
    const a = (-drag.turn * Math.PI) / 180;
    [dx, dy] = [dx * Math.cos(a) - dy * Math.sin(a), dx * Math.sin(a) + dy * Math.cos(a)];
    const [w, h] = (drag.to = dragged(drag.handle, drag.w, drag.h, dx, dy));
    frame.style.width = w + "px";
    frame.style.height = h + "px";
    // The side across from the handle stays where it is, turned or not.
    const [gx, gy] = [drag.handle.includes("w") ? (drag.w - w) / 2 : drag.handle.includes("e") ? (w - drag.w) / 2 : 0, drag.handle.includes("n") ? (drag.h - h) / 2 : drag.handle.includes("s") ? (h - drag.h) / 2 : 0];
    const mx = drag.left + drag.w / 2 + gx * Math.cos(a) + gy * Math.sin(a);
    const my = drag.top + drag.h / 2 - gx * Math.sin(a) + gy * Math.cos(a);
    frame.style.left = mx - w / 2 + "px";
    frame.style.top = my - h / 2 + "px";
    drag.to = [w, h, mx - w / 2 - drag.left, my - h / 2 - drag.top];
  });
  const end = (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const { to, zoom, handle, img, look } = drag;
    drag = null;
    if (!to || e.type !== "pointerup") {
      img.style.transform = look;
      return place();
    }
    if (handle === "turn") return void run(`format.rotation=${to[0]}`);
    void run(`picture.${handle ? "size" : "move"}=${to.map((n) => Math.round(n / zoom)).join()}`);
  };
  frame.addEventListener("pointerup", end);
  frame.addEventListener("pointercancel", end);

  // Ahead of the page's own keys: with a picture picked, Delete takes it away and Escape lets it go.
  el.shadowRoot.addEventListener(
    "keydown",
    (e) => {
      if (!key || el.readonly || e.ctrlKey || e.metaKey || e.altKey || !e.composedPath().includes(v)) return;
      if (e.key === "Shift") return;
      if (e.key === "Delete" || e.key === "Backspace" || e.key === "Escape") {
        e.preventDefault();
        e.stopImmediatePropagation();
        if (e.key === "Escape") return drop();
        return void run("picture.delete");
      }
      drop();
    },
    { capture: true, signal: o.signal },
  );
  dom.addEventListener("scroll", place, { passive: true, signal: o.signal });

  return {
    /** A press on the page: true when it picked a picture (the caret stays where it is). */
    press(e) {
      const img = under(e);
      const k = img && keyOf(img);
      if (!k) {
        // The caret goes where the press is, and with it the engine lets the picture go.
        if (key) show(null);
        return false;
      }
      e.preventDefault();
      void el.shellAction("docx-picture", k).then(show, fail);
      return true;
    },
    /** The page was painted again. */
    painted() {
      place();
      void follow();
    },
    place,
  };
}
