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
  ".nxpic{position:absolute;z-index:6;display:none;box-sizing:border-box;border:1px solid var(--nx-canvas-select,#0f6cbd);pointer-events:none}" +
  ".nxpic[data-free]{pointer-events:auto;cursor:move}" +
  ".nxpic i{position:absolute;width:9px;height:9px;margin:-5px;box-sizing:border-box;border:1px solid var(--nx-canvas-handle-border,#8a8a8a);border-radius:50%;background:var(--nx-canvas-handle-fill,#fff);pointer-events:auto;touch-action:none}" +
  ".nxpic i::after{content:'';position:absolute;inset:-6px}" +
  ":host([readonly=false]) img.dve-print-picture{cursor:pointer}" +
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
    if (over?.classList?.contains("dve-print-picture")) return over.localName === "img" ? over : null;
    if (!over?.closest || over.closest("span,a")) return null;
    return el.shadowRoot.elementsFromPoint(e.clientX, e.clientY).find((n) => n.localName === "img" && n.classList.contains("dve-print-float")) || null;
  };

  const place = () => {
    const img = key && !el.readonly ? find(key) : null;
    if (!img) return void (frame.style.display = "none");
    const r = img.getBoundingClientRect();
    const d = dom.getBoundingClientRect();
    const b = v.getBoundingClientRect();
    if (r.bottom < d.top || r.top > d.bottom) return void (frame.style.display = "none");
    frame.style.cssText = `display:block;left:${r.left - b.left}px;top:${r.top - b.top}px;width:${r.width}px;height:${r.height}px`;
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
    const r = img.getBoundingClientRect();
    // The page is zoomed: what is dragged on screen is that much smaller or larger in the document.
    const zoom = r.width / (parseFloat(img.style.width) || r.width);
    drag = { id: e.pointerId, handle: e.target.dataset.h || "", x: e.clientX, y: e.clientY, w: r.width, h: r.height, left: parseFloat(frame.style.left), top: parseFloat(frame.style.top), zoom };
    frame.setPointerCapture(e.pointerId);
  });
  frame.addEventListener("pointermove", (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const [dx, dy] = [e.clientX - drag.x, e.clientY - drag.y];
    drag.moved = drag.moved || Math.hypot(dx, dy) > 2;
    if (!drag.moved) return;
    if (!drag.handle) {
      drag.to = [dx, dy];
      frame.style.left = drag.left + dx + "px";
      frame.style.top = drag.top + dy + "px";
      return;
    }
    const [w, h] = (drag.to = dragged(drag.handle, drag.w, drag.h, dx, dy));
    frame.style.width = w + "px";
    frame.style.height = h + "px";
    if (drag.handle.includes("w")) frame.style.left = drag.left + drag.w - w + "px";
    if (drag.handle.includes("n")) frame.style.top = drag.top + drag.h - h + "px";
  });
  const end = (e) => {
    if (!drag || e.pointerId !== drag.id) return;
    const { to, zoom, handle } = drag;
    drag = null;
    if (!to || e.type !== "pointerup") return place();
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
