// SPDX-License-Identifier: MIT
// Excel's Format as Table gallery (#1145): a grid of the 60 built-in table styles in Light, Medium and Dark sections.
// Each thumbnail is a small sample table drawn from the engine's own style definitions (shell op `host-table-styles`:
// the real fills, lines, bold and text colours of header and banded rows, resolved against the workbook's theme), so a
// thumbnail looks like the table it makes. Hovering or focusing a tile names the style. A pick is the command id
// `home.format-as-table=<StyleName>` (a Create Table dialog for a range, a restyle when the cursor is in a table).
// The tiles carry the ribbon's own test ids, so the gallery replaces the old vertical list without renaming anything.

import { hostRead } from "../s.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");
const COLS = 7;
const W = 48;
const H = 36;
const SECTIONS = ["Light", "Medium", "Dark"];

/** A colour from the engine: `#RRGGBB` only, so a bad payload cannot inject markup into the thumbnail. */
function colour(c) {
  if (!/^#[0-9A-Fa-f]{6}$/.test(c)) throw new Error(`table style colour "${c}" is not #RRGGBB`);
  return c;
}

/** The thumbnail of one style: the sample table's cells (`rows` by `cols`), fills first, then text dashes, then lines. */
export function thumbnail(style, rows, cols) {
  const cw = W / cols;
  const rh = H / rows;
  let fills = "";
  let dashes = "";
  let lines = "";
  style.cells.forEach((row, r) =>
    row.forEach((cell, k) => {
      const x = k * cw;
      const y = r * rh;
      if (cell.fill) fills += `<rect x="${x}" y="${y}" width="${cw}" height="${rh}" fill="${colour(cell.fill)}"/>`;
      const ink = cell.text ? ` stroke="${colour(cell.text)}"` : ' class="tg-d"';
      dashes += `<line${ink} x1="${x + 3}" y1="${y + rh / 2}" x2="${x + cw - 3}" y2="${y + rh / 2}" stroke-width="${cell.bold ? 1.8 : 1}" stroke-linecap="round"/>`;
      const edge = (e, x1, y1, x2, y2) => {
        if (e) lines += `<line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}" stroke="${colour(e.color)}" stroke-width="${e.medium ? 2 : 1}"/>`;
      };
      edge(cell.top, x, y, x + cw, y);
      edge(cell.bottom, x, y + rh, x + cw, y + rh);
      edge(cell.left, x, y, x, y + rh);
      edge(cell.right, x + cw, y, x + cw, y + rh);
    }),
  );
  return `<svg viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" aria-hidden="true" focusable="false">${fills}${dashes}${lines}</svg>`;
}

/**
 * @param {{ root: HTMLElement, el: any, act: (op: string, arg?: string) => Promise<unknown>, testId: (x: any) => string,
 *   svg: (name: string) => string, refocus: () => void, fail: (e: unknown) => void, sync: () => void }} o
 */
export function attachTableGallery(o) {
  const pop = document.createElement("div");
  // `dm` keeps keys and presses in it away from the document; `tgm` is this gallery.
  pop.className = "dm tgm";
  pop.setAttribute("role", "menu");
  pop.setAttribute("aria-label", "Format as Table");
  pop.hidden = true;
  pop.dataset.testid = "table-gallery";
  o.root.append(pop);
  let opener = null;
  // The thumbnails' data by engine op, read the first time each gallery opens.
  let styles = {};
  // Format as Table, or the PivotTable Styles (`it.drawn`): the same grid over the engine's other set of drawings.
  // Word's list names its own families (`it.gallery`), and each entry the one it is in (`fam`).
  const setOf = (it) =>
    it.gallery ? { op: "host-table-styles", mark: "=", ...it.gallery } : (it.drawn === "pivot" ? { op: "host-pivot-styles", mark: "=PivotStyle", title: "PivotTable Style", label: "PivotTable Styles" } : { op: "host-table-styles", mark: "=TableStyle", title: "Table Style", label: "Format as Table" });

  /** The style drawings, once per document. A failed read is not kept: the next open asks again. */
  function load(op) {
    if (!styles[op]) {
      const read = hostRead(o.el, op, "");
      const kept = styles;
      kept[op] = read;
      read.catch(() => {
        if (kept[op] === read) delete kept[op];
      });
    }
    return styles[op];
  }

  /** The sections and their tiles; the thumbnails are drawn into the empty `.tg-p` frames when the engine's drawings arrive. */
  function render(it) {
    const set = setOf(it);
    pop.setAttribute("aria-label", set.label);
    let h = "";
    const tile = (m) => (it.gallery ? !!m.fam : m.c.includes(set.mark));
    for (const family of set.families || SECTIONS) {
      const entries = it.m.filter((m) => (it.gallery ? m.fam === family : m.c && m.c.includes(`${set.mark}${family}`)));
      h += `<div class="lgm-h">${family}</div><div class="tgm-g" role="group" aria-label="${family}">`;
      for (const m of entries) {
        const title = it.gallery ? m.l : `${set.title} ${m.l}`;
        h += `<button type="button" role="menuitem" class="tgi" tabindex="-1" data-c="${esc(m.c)}" data-testid="${esc(o.testId(m))}" aria-label="${esc(title)}" title="${esc(title)}"><span class="tg-p"></span></button>`;
      }
      h += "</div>";
    }
    h += '<div class="tgm-n" role="status" aria-live="polite"></div><div class="lgm-s" role="separator"></div>';
    for (const m of it.m.filter((x) => !tile(x))) {
      h += `<button type="button" role="menuitem" class="it" tabindex="-1" data-testid="${esc(o.testId(m))}" data-c="${esc(m.c)}">${m.i ? o.svg(m.i) : ""}<span>${esc(m.l)}</span></button>`;
    }
    pop.innerHTML = h;
  }
  function paint(data) {
    const byName = new Map(data.styles.map((s) => [s.name, s]));
    for (const tile of pop.querySelectorAll(".tgi")) {
      const name = tile.dataset.c.slice(tile.dataset.c.indexOf("=") + 1);
      const style = byName.get(name);
      if (!style) throw new Error(`the engine has no drawing for ${name}`);
      tile.querySelector(".tg-p").innerHTML = thumbnail(style, data.rows, data.cols);
    }
  }
  /** Rows of focusable controls, for the arrow keys: each section's rows of tiles, then one control per extra item. */
  const rows = () => {
    const out = [];
    for (const g of pop.querySelectorAll(".tgm-g")) {
      const tiles = [...g.querySelectorAll(".tgi")];
      for (let i = 0; i < tiles.length; i += COLS) out.push(tiles.slice(i, i + COLS));
    }
    for (const b of pop.querySelectorAll(":scope > button.it")) out.push([b]);
    return out;
  };

  function close(focus) {
    if (!opener) return;
    const b = opener;
    opener = null;
    pop.hidden = true;
    b.setAttribute("aria-expanded", "false");
    focus && o.refocus();
  }
  function open(btn, it) {
    if (opener === btn) return close(true);
    close(false);
    opener = btn;
    btn.setAttribute("aria-expanded", "true");
    render(it);
    const r = (btn.closest(".spl") || btn).getBoundingClientRect();
    const b = o.root.getBoundingClientRect();
    pop.hidden = false;
    pop.style.left = Math.max(0, Math.min(r.left - b.left, b.width - pop.offsetWidth)) + "px";
    pop.style.top = r.bottom - b.top + "px";
    pop.querySelector(".tgi").focus();
    // The drawings come from the engine; the tiles are usable (and named) before they arrive.
    load(setOf(it).op)
      .then((data) => opener === btn && paint(data))
      .catch((e) => o.fail(e));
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
    close(false);
    if (t.dataset.c) run(t.dataset.c);
    o.refocus();
  });
  // The hovered or focused tile names its style, as Excel's tooltip does; leaving the grid clears the name.
  const name = (t) => {
    const n = pop.querySelector(".tgm-n");
    if (n) n.textContent = t ? t.title : "";
  };
  pop.addEventListener("pointerover", (e) => name(e.target.closest?.(".tgi")));
  pop.addEventListener("pointerleave", () => name(null));
  pop.addEventListener("focusin", (e) => name(e.target.closest?.(".tgi")));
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

  return {
    /** A press on Format as Table (`it.tbl`): open the gallery. */
    press: (btn, it) => open(btn, it),
    close: () => close(false),
    /** A new document: the drawings belong to the old one's theme. */
    reset() {
      close(false);
      styles = {};
    },
    destroy() {
      document.removeEventListener("pointerdown", onPointer);
      pop.remove();
    },
  };
}
