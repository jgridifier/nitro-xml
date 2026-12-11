// SPDX-License-Identifier: MIT
// Excel's Home > Conditional Formatting menu (#1262, slice G2): Highlight Cells Rules, Top/Bottom Rules, Data Bars, Color
// Scales and Icon Sets open to the right, the three galleries as grids of preview tiles, then New Rule, Clear Rules and
// Manage Rules. The entries are `CF_MENU` (commands.js); this file only draws and drives them. Loaded by the ribbon on the
// first press of the button, so none of it is in the first-load budget.
//
// Keys: Down / Up move through a menu, Right or Enter on a submenu row opens it, Left or Esc closes it back to its row, Esc
// on the first level closes the menu, and focus goes back to the grid. A gallery is a grid: the arrow keys move by tile.
// Pointer: resting on a submenu row opens it after a short delay; the pointer may cross the rows between it and the open
// submenu on a diagonal (the menu waits while it is heading into the submenu). A submenu that would leave the window opens
// to the left, or higher up.
// Tile previews are drawn from the engine (`host-cf-gallery`): the colours a rule paints and the icons a cell shows.

import { hostRead } from "../s.js";

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => "&#" + c.charCodeAt(0) + ";");
/** How long the pointer rests before a submenu opens or a switch happens. */
const DELAY = 220;
const EDGE = 4;
const COLS = { bar: 3, scale: 4, icons: 4 };

/** A colour from the engine: `#RRGGBB` only, so a bad payload cannot put markup in a tile. */
function colour(c) {
  if (!/^#[0-9A-Fa-f]{6}$/.test(c)) throw new Error(`conditional formatting preview colour "${c}" is not #RRGGBB`);
  return c;
}

/** The kind of preview tile a menu entry is (`bar`, `scale`, `icons`), or null for a plain row. */
const tileKind = (m) => /^home\.cf-(bar|scale|icons)-/.exec(m.c || "")?.[1] || null;
const presetId = (m) => m.c.slice("home.cf-".length);

/** Whether `p` lies inside the triangle a, b, c. */
function inside(p, a, b, c) {
  const s = (u, v, w) => (u.x - w.x) * (v.y - w.y) - (v.x - w.x) * (u.y - w.y);
  const d1 = s(p, a, b);
  const d2 = s(p, b, c);
  const d3 = s(p, c, a);
  return !((d1 < 0 || d2 < 0 || d3 < 0) && (d1 > 0 || d2 > 0 || d3 > 0));
}

/**
 * @param {{ root: HTMLElement, el: any, testId: (x: any) => string, svg: (name: string) => string,
 *   run: (id: string) => Promise<unknown>, disabled: (id: string) => boolean, dialog: (start: string) => void, refocus: () => void,
 *   fail: (e: unknown) => void, sync: () => void }} o
 */
export function attachCfMenu(o) {
  const panel = (cls, label) => {
    const p = document.createElement("div");
    // `dm` keeps presses and keys in it away from the ribbon's own menu handling; `cfm` is this menu.
    p.className = `dm cfm ${cls}`;
    p.setAttribute("role", "menu");
    p.setAttribute("aria-label", label);
    p.hidden = true;
    o.root.append(p);
    return p;
  };
  const top = panel("cfm-top", "Conditional Formatting");
  top.dataset.testid = "cf-menu";
  const sub = panel("cfm-sub", "");
  /** The entries each panel shows, by the `data-i` of its buttons. */
  const items = { top: [], sub: [] };
  let opener = null;
  let subRow = null;
  let timer = 0;
  let origin = null; // where the pointer last was on the row whose submenu is open
  let gallery = null; // the previews' data, once read
  let loading = null;

  const clearTimer = () => {
    clearTimeout(timer);
    timer = 0;
    delete top.dataset.switch;
  };

  /** The previews' data: read once, and a failed read is not kept (the next open asks again). */
  function load() {
    if (gallery) return Promise.resolve(gallery);
    loading ||= hostRead(o.el, "host-cf-gallery", "").then(
      (d) => (loading = null, (gallery = d)),
      (e) => ((loading = null), Promise.reject(e)),
    );
    return loading;
  }
  function paint(el, id, kind, data) {
    const row = data[kind === "bar" ? "bars" : kind === "scale" ? "scales" : "icons"].find((x) => x.id === id);
    if (!row) throw new Error(`the engine has no preview for ${id}`);
    if (kind === "bar") {
      el.style.setProperty("--c", colour(row.color));
      el.innerHTML = "<i></i><i></i><i></i>";
    } else if (kind === "scale") el.style.background = `linear-gradient(to bottom, ${row.colors.map(colour).join(", ")})`;
    else {
      // Excel lists the highest bucket first; the engine lists the lowest first.
      el.innerHTML = [...row.icons]
        .reverse()
        .map((s) => {
          if (!String(s).startsWith("<svg")) throw new Error(`the engine's icon for ${id} is not an svg`);
          return s;
        })
        .join("");
    }
  }
  const paintAll = (p) =>
    p.querySelector(".cfp")
      ? load().then((data) => {
          for (const el of p.querySelectorAll(".cfp[data-id]")) paint(el, el.dataset.id, el.dataset.kind, data);
        })
      : Promise.resolve();

  const rowHtml = (m, i) => {
    const kind = tileKind(m);
    const off = m.c && o.disabled(m.c) ? " disabled" : "";
    if (kind) {
      return `<button type="button" role="menuitem" class="cfi" tabindex="-1"${off} data-i="${i}" data-testid="${esc(o.testId(m))}" aria-label="${esc(m.l)}" title="${esc(m.l)}"><span class="cfp" data-kind="${kind}" data-id="${esc(presetId(m))}"></span></button>`;
    }
    const has = m.m ? ' class="hasm" aria-haspopup="menu" aria-expanded="false"' : "";
    return `<button type="button" role="menuitem" tabindex="-1"${off} data-i="${i}" data-testid="${esc(o.testId(m))}" title="${esc(m.t || m.l)}"${has}>${m.i ? o.svg(m.i) : ""}<span>${esc(m.l)}</span></button>`;
  };
  /** The markup of a list of entries: rows, separators, headings, and a grid for each run of tiles. */
  function html(list) {
    let h = "";
    let tiles = "";
    let kind = null;
    let head = "";
    const flush = () => {
      if (tiles) h += `<div class="cfg" role="group" aria-label="${esc(head)}" data-cols="${COLS[kind]}">${tiles}</div>`;
      tiles = "";
    };
    list.forEach((m, i) => {
      if (m.sepBefore) {
        flush();
        h += '<div class="lgm-s" role="separator"></div>';
      }
      if (m.h) {
        flush();
        head = m.h;
        h += `<div class="lgm-h" role="presentation">${esc(m.h)}</div>`;
      } else if (tileKind(m)) {
        kind = tileKind(m);
        tiles += rowHtml(m, i);
      } else {
        flush();
        h += rowHtml(m, i);
      }
    });
    flush();
    return h;
  }

  /** The rows of focusable controls, for the arrow keys: one row per grid line of tiles, one per plain row. */
  function rowsOf(p) {
    const out = [];
    for (const c of p.children) {
      if (c.classList.contains("cfg")) {
        const tiles = [...c.querySelectorAll("button")];
        const n = Number(c.dataset.cols);
        for (let i = 0; i < tiles.length; i += n) out.push(tiles.slice(i, i + n));
      } else if (c.localName === "button" && !c.disabled) out.push([c]);
    }
    return out;
  }

  function placeTop(btn) {
    const r = (btn.closest(".spl") || btn).getBoundingClientRect();
    const b = o.root.getBoundingClientRect();
    top.style.left = "0";
    top.style.top = "0";
    top.hidden = false;
    const t = top.getBoundingClientRect();
    let x = r.left;
    if (x + t.width > innerWidth - EDGE) x = Math.max(EDGE, innerWidth - EDGE - t.width);
    let y = r.bottom;
    if (y + t.height > innerHeight - EDGE && r.top - t.height - EDGE >= 0) y = r.top - t.height;
    top.style.left = x - b.left + "px";
    top.style.top = y - b.top + "px";
  }
  function placeSub(row) {
    const b = o.root.getBoundingClientRect();
    const p = top.getBoundingClientRect();
    const r = row.getBoundingClientRect();
    sub.style.left = "0";
    sub.style.top = "0";
    sub.hidden = false;
    const s = sub.getBoundingClientRect();
    // To the right of the menu; to its left when that would leave the window.
    let x = p.right - 2;
    sub.dataset.side = "right";
    if (x + s.width > innerWidth - EDGE) {
      x = Math.max(EDGE, p.left - s.width + 2);
      sub.dataset.side = "left";
    }
    // Level with its row; higher up when that would leave the window.
    let y = r.top - EDGE;
    sub.dataset.flip = "";
    if (y + s.height > innerHeight - EDGE) {
      y = Math.max(EDGE, r.bottom + EDGE - s.height);
      sub.dataset.flip = "up";
    }
    sub.style.left = x - b.left + "px";
    sub.style.top = y - b.top + "px";
  }

  function closeSub(focusRow) {
    clearTimer();
    const row = subRow;
    sub.hidden = true;
    subRow = null;
    origin = null;
    if (row) {
      row.setAttribute("aria-expanded", "false");
      if (focusRow) row.focus();
    }
  }
  function close(focusGrid) {
    if (!opener) return;
    closeSub(false);
    const b = opener;
    opener = null;
    top.hidden = true;
    b.setAttribute("aria-expanded", "false");
    if (focusGrid) o.refocus();
  }
  function openSub(row, focus) {
    const m = items.top[Number(row.dataset.i)];
    clearTimer();
    if (subRow && subRow !== row) subRow.setAttribute("aria-expanded", "false");
    subRow = row;
    row.setAttribute("aria-expanded", "true");
    items.sub = m.m;
    sub.innerHTML = html(m.m);
    sub.setAttribute("aria-label", m.l);
    sub.dataset.testid = `cf-submenu-${m.tid}`;
    sub.classList.toggle("cfm-gal", !!sub.querySelector(".cfg"));
    placeSub(row);
    // The tiles are usable (and named) before the engine's drawings arrive.
    paintAll(sub).catch((e) => o.fail(e));
    if (focus) sub.querySelector("button").focus();
  }
  function open(btn, it) {
    if (opener === btn) return close(true);
    close(false);
    opener = btn;
    btn.setAttribute("aria-expanded", "true");
    items.top = it.m;
    top.innerHTML = html(it.m);
    placeTop(btn);
    top.querySelector("button").focus();
  }

  /** Run a leaf: close the menu, then the command or the dialog it opens; the grid has focus again. */
  function pick(m) {
    close(false);
    if (m.cf) o.dialog(m.cf);
    else {
      Promise.resolve(o.run(m.c)).then(
        () => o.sync(),
        (e) => o.fail(e),
      );
      o.refocus();
    }
  }
  for (const [p, list] of [
    [top, "top"],
    [sub, "sub"],
  ]) {
    p.addEventListener("click", (e) => {
      const t = e.target.closest("button");
      if (!t || t.disabled) return;
      // The ribbon's own menu handling must not also act on a press in this menu.
      e.stopPropagation();
      const m = items[list][Number(t.dataset.i)];
      if (m.m) return openSub(t, true);
      pick(m);
    });
  }

  // ---- keys ----
  const moveTo = (grid, ri, ci) => {
    const r = grid[(ri + grid.length) % grid.length];
    r[Math.min(ci, r.length - 1)].focus();
  };
  top.addEventListener("keydown", (e) => {
    e.stopPropagation();
    const t = e.target.closest("button");
    if (!t) return;
    if (e.key === "Escape") {
      e.preventDefault();
      return subRow ? closeSub(true) : close(true);
    }
    if (e.key === "Tab") return close(false);
    const grid = rowsOf(top);
    const ri = grid.findIndex((r) => r[0] === t);
    if (e.key === "ArrowDown") moveTo(grid, ri + 1, 0);
    else if (e.key === "ArrowUp") moveTo(grid, ri - 1, 0);
    else if (e.key === "Home") moveTo(grid, 0, 0);
    else if (e.key === "End") moveTo(grid, grid.length - 1, 0);
    else if (e.key === "ArrowRight" && t.getAttribute("aria-haspopup")) openSub(t, true);
    else return;
    e.preventDefault();
  });
  sub.addEventListener("keydown", (e) => {
    e.stopPropagation();
    const t = e.target.closest("button");
    if (!t) return;
    if (e.key === "Escape" || e.key === "ArrowLeft") {
      const grid = rowsOf(sub);
      const ri = grid.findIndex((r) => r.includes(t));
      // In a gallery Left walks back along its row; from the first tile (or any plain row) it closes the submenu.
      if (e.key === "ArrowLeft" && ri >= 0 && grid[ri].indexOf(t) > 0) {
        e.preventDefault();
        return grid[ri][grid[ri].indexOf(t) - 1].focus();
      }
      e.preventDefault();
      return closeSub(true);
    }
    if (e.key === "Tab") return close(false);
    const grid = rowsOf(sub);
    const ri = grid.findIndex((r) => r.includes(t));
    const ci = grid[ri].indexOf(t);
    if (e.key === "ArrowDown") moveTo(grid, ri + 1, ci);
    else if (e.key === "ArrowUp") moveTo(grid, ri - 1, ci);
    else if (e.key === "ArrowRight" && ci + 1 < grid[ri].length) grid[ri][ci + 1].focus();
    else if (e.key === "ArrowRight" && ri + 1 < grid.length && grid[ri].length > 1) grid[ri + 1][0].focus();
    else if (e.key === "Home") moveTo(grid, 0, 0);
    else if (e.key === "End") moveTo(grid, grid.length - 1, 0);
    else return;
    e.preventDefault();
  });

  // ---- pointer ----
  /** Whether the pointer is on its way from the open row into the open submenu (inside the triangle between them). */
  const heading = (p) => {
    if (!subRow || !origin) return false;
    const s = sub.getBoundingClientRect();
    const near = sub.dataset.side === "left" ? s.right : s.left;
    return inside(p, origin, { x: near, y: s.top }, { x: near, y: s.bottom });
  };
  let at = null; // the pointer's last position over the menu
  let hovered = null; // the row it is on
  top.addEventListener("pointermove", (e) => {
    at = { x: e.clientX, y: e.clientY };
    if (subRow && subRow.contains(e.target)) origin = at;
  });
  top.addEventListener("pointerover", (e) => {
    const b = e.target.closest("button");
    // A separator or the gap between rows changes nothing; moving between the parts of one row is not a new row.
    if (!b || b === hovered) return;
    hovered = b;
    clearTimer();
    if (b === subRow) return;
    const wantOpen = !!items.top[Number(b.dataset.i)].m;
    const apply = () => {
      timer = 0;
      delete top.dataset.switch;
      if (wantOpen) openSub(b, false);
      else closeSub(false);
    };
    if (!subRow) {
      if (wantOpen) timer = setTimeout(apply, DELAY);
      return;
    }
    // Leaving the open row: wait, and keep waiting while the pointer is crossing towards the open submenu.
    const settle = () => {
      if (heading(at)) {
        top.dataset.switch = "hold";
        timer = setTimeout(settle, DELAY);
      } else apply();
    };
    top.dataset.switch = "wait";
    timer = setTimeout(settle, DELAY);
  });
  top.addEventListener("pointerleave", () => (hovered = null));
  // Reaching the submenu ends any pending switch: it stays open.
  sub.addEventListener("pointerenter", () => {
    hovered = null;
    clearTimer();
  });

  const onPointer = (e) => opener && !e.composedPath().some((n) => n === top || n === sub || n === opener) && close(false);
  document.addEventListener("pointerdown", onPointer);

  return {
    /** A press on the Conditional Formatting button (`it.cfm`): open the menu, or close it again. */
    press: (btn, it) => open(btn, it),
    close: () => close(false),
    destroy() {
      clearTimer();
      document.removeEventListener("pointerdown", onPointer);
      top.remove();
      sub.remove();
    },
  };
}
