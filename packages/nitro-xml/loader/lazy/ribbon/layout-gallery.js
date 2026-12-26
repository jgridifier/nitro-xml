// SPDX-License-Identifier: MIT
// PowerPoint's layout galleries (#1172): New Slide's arrow and the Layout button open a grid of the master's real layouts,
// each a thumbnail drawn from the layout itself with its name under it. New Slide's gallery also holds Duplicate, Delete and
// Move; picking a layout adds a slide with it (New Slide) or applies it to the current slide (Layout).
// A pick is the command id `insert.slide=<index>` / `home.layout=<index>`; the engine resolves it and refuses a bad one.
// The layout names and the current slide's layout come from the strip (`data-playouts`, `data-player`, `data-playername`).
// The thumbnails are rendered when a gallery first opens, not at load: the engine builds a deck of one slide per layout
// (shell op `pptx-layout-deck`) and the same hidden renderer as the slide rail paints it, one thumbnail at a time.

import { createThumbs } from "./thumbs.js";
import { hostRead } from "../s.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");
const COLS = 3;

/**
 * @param {{ root: HTMLElement, el: any, act: (op: string, arg?: string) => Promise<unknown>, ch: () => Element | null,
 *   testId: (x: any) => string, svg: (name: string) => string, refocus: () => void, fail: (e: unknown) => void, sync: () => void }} o
 */
export function attachLayoutGallery(o) {
  const thumbs = createThumbs();
  let deck = null; // the preview deck's load, started the first time a gallery opens
  const pop = document.createElement("div");
  // `dm` keeps keys and presses in it away from the document; `lgm` is this gallery.
  pop.className = "dm lgm";
  pop.setAttribute("role", "menu");
  pop.hidden = true;
  pop.dataset.testid = "layout-gallery";
  o.root.append(pop);
  let opener = null;
  let kind = null;

  const state = () => {
    const s = o.ch() && o.ch().querySelector("[data-playouts]");
    let names = [];
    try {
      names = s && s.dataset.playouts ? JSON.parse(s.dataset.playouts) : [];
    } catch (e) {
      o.fail(e);
    }
    return { names, current: s && s.dataset.player !== "" && s.dataset.player != null ? Number(s.dataset.player) : -1 };
  };

  /** The preview deck, loaded once per document. A failure is reported and the next open tries again. */
  function load(count) {
    if (deck) return deck;
    deck = (async () => {
      // A read through the worker: the element's own shellAction drops the payload.
      const r = await hostRead(o.el, "pptx-layout-deck", "");
      const bin = atob(r.deck);
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      thumbs.start(bytes, "layouts.pptx", count);
    })();
    deck.catch((e) => {
      deck = null;
      o.fail(e);
    });
    return deck;
  }
  function paintThumbs(count) {
    load(count).then(
      () => {
        for (const box of pop.querySelectorAll(".th")) {
          const i = box.closest("[data-i]").dataset.i;
          thumbs
            .render(i)
            .then((r) => box.isConnected && r && thumbs.mount(box, r))
            .catch(o.fail);
        }
      },
      () => {},
    );
  }

  function render(k, it, names, current) {
    let h = `<div class="lgm-h">${k === "new" ? "Office Theme" : "Layouts"}</div><div class="lgm-g" role="group" aria-label="Layouts">`;
    names.forEach((n, i) => {
      h += `<button type="button" role="menuitemradio" class="lgi" tabindex="-1" data-i="${i}" data-testid="layout-item-${i}" aria-checked="${i === current}" aria-label="${esc(n)}" title="${esc(n)}"${i === current ? ' data-current="1"' : ""}><span class="th" aria-hidden="true"></span><span class="lgn">${esc(n)}</span></button>`;
    });
    h += "</div>";
    if (k === "new" && it.m && it.m.length) {
      h += '<div class="lgm-s" role="separator"></div>';
      for (const m of it.m) {
        h += `<button type="button" role="menuitem" class="it" tabindex="-1" data-testid="${esc(o.testId(m))}" data-c="${esc(m.c)}">${m.i ? o.svg(m.i) : ""}<span>${esc(m.l)}</span></button>`;
      }
    }
    pop.innerHTML = h;
    pop.setAttribute("aria-label", k === "new" ? "New Slide" : "Layout");
  }
  /** Rows of focusable controls, for the arrow keys: the grid's rows, then one control per extra item. */
  const rows = () => {
    const tiles = [...pop.querySelectorAll(".lgi")];
    const out = [];
    for (let i = 0; i < tiles.length; i += COLS) out.push(tiles.slice(i, i + COLS));
    for (const b of pop.querySelectorAll(":scope > button.it")) out.push([b]);
    return out;
  };

  function close(focus) {
    if (!opener) return;
    const b = opener;
    opener = null;
    kind = null;
    pop.hidden = true;
    b.setAttribute("aria-expanded", "false");
    focus && o.refocus();
  }
  function open(btn, it) {
    if (opener === btn) return close(true);
    close(false);
    const { names, current } = state();
    kind = it.lay;
    opener = btn;
    render(kind, it, names, current);
    const r = (btn.closest(".spl") || btn).getBoundingClientRect();
    const b = o.root.getBoundingClientRect();
    pop.hidden = false;
    pop.style.left = Math.max(0, Math.min(r.left - b.left, b.width - pop.offsetWidth)) + "px";
    pop.style.top = r.bottom - b.top + "px";
    btn.setAttribute("aria-expanded", "true");
    (pop.querySelector(".lgi[data-current]") || pop.querySelector("button")).focus();
    if (names.length) paintThumbs(names.length);
  }

  const run = (cmd) =>
    Promise.resolve(o.act("cmd", cmd)).then(
      () => o.sync(),
      (e) => o.fail(e),
    );
  pop.addEventListener("click", (e) => {
    const t = e.target.closest("button");
    if (!t || t.disabled) return;
    // The root's own menu handling must not also act on a press in this menu.
    e.stopPropagation();
    const k = kind;
    close(false);
    if (t.dataset.c) run(t.dataset.c);
    else if (t.dataset.i != null) run(`${k === "new" ? "insert.slide" : "home.layout"}=${t.dataset.i}`);
    o.refocus();
  });
  pop.addEventListener("keydown", (e) => {
    e.stopPropagation();
    const t = e.target.closest("button");
    if (!t) return;
    if (e.key === "Escape") {
      e.preventDefault();
      return close(true);
    }
    if (e.key === "Tab") return close(false);
    const grid = rows();
    const ri = grid.findIndex((r) => r.includes(t));
    const ci = grid[ri].indexOf(t);
    const at = (r, c) => grid[r][Math.min(c, grid[r].length - 1)];
    let to = null;
    if (e.key === "ArrowRight") to = ci + 1 < grid[ri].length ? grid[ri][ci + 1] : ri + 1 < grid.length ? grid[ri + 1][0] : grid[0][0];
    else if (e.key === "ArrowLeft") to = ci > 0 ? grid[ri][ci - 1] : ri > 0 ? grid[ri - 1][grid[ri - 1].length - 1] : at(grid.length - 1, COLS);
    else if (e.key === "ArrowDown") to = at((ri + 1) % grid.length, ci);
    else if (e.key === "ArrowUp") to = at((ri - 1 + grid.length) % grid.length, ci);
    else if (e.key === "Home") to = grid[0][0];
    else if (e.key === "End") to = at(grid.length - 1, COLS);
    if (!to) return;
    e.preventDefault();
    to.focus();
  });
  const onPointer = (e) => opener && !e.composedPath().some((n) => n === pop || n === opener || n === opener.closest(".spl")) && close(false);
  document.addEventListener("pointerdown", onPointer);
  const onResize = () => thumbs && [...pop.querySelectorAll(".th[data-live]")].forEach((b) => thumbs.fit(b));
  addEventListener("resize", onResize);

  return {
    /** A press on New Slide's arrow or on Layout (`it.lay`): open the gallery. */
    press: (btn, it) => open(btn, it),
    close: () => close(false),
    /** A new document: the previews belong to the old one. */
    reset() {
      close(false);
      thumbs.stop();
      deck = null;
    },
    destroy() {
      document.removeEventListener("pointerdown", onPointer);
      removeEventListener("resize", onResize);
      thumbs.stop();
      pop.remove();
    },
  };
}
