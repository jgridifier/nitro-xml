// SPDX-License-Identifier: MIT
// Fast main-thread xlsx selection overlay, header selection, edge auto-scroll,
// size tip, and multi-range controller (#612). Lazy chunk: off eager brotli budget.
import { EventKind as EK } from "../events.js";
import { copyText } from "./clipboard-copy.js";
import { applyChromePatch } from "./chrome-patch.js";
import { announceSelection } from "./sr-xlsx.js";

const MAX_ROW = 1_048_575;
const MAX_COL = 16_383;
const CLEAR_CAP = 10_000;

const FORMAT_CMDS = new Set([
  "home.bold", "home.italic", "home.strikethrough", "home.underline", "home.underline-double",
  "home.grow-font", "home.shrink-font", "home.align-left", "home.align-center", "home.align-right",
  "home.align-top", "home.align-middle", "home.align-bottom", "home.wrap-text", "home.indent-increase", "home.indent-decrease",
  "home.percent", "home.format-percent", "home.comma", "home.accounting",
  "home.format-general", "home.format-number", "home.format-currency",
  "home.format-scientific", "home.format-date", "home.format-time",
  "home.decimal-increase", "home.decimal-decrease",
]);
const STRUCT_CMDS = new Set([
  "cells.insert-rows", "cells.delete-rows", "cells.insert-columns", "cells.delete-columns",
  "cells.insert", "cells.delete",
  "cells.insert-shift-down", "cells.insert-shift-right", "cells.delete-shift-up", "cells.delete-shift-left",
]);

const STYLE = `
.nx-live .xg-root .xg-overlay>.xg-shade,.nx-live .xg-root .xg-overlay>.xg-outline,.nx-live .xg-root .xg-overlay>.xg-active,.nx-live .xg-root .xg-overlay>.xg-handle{display:none!important}
.nx-sel-shade,.nx-sel-outline,.nx-sel-active,.nx-sel-handle{display:none}
.nx-live .nx-sel-shade,.nx-live .nx-sel-outline,.nx-live .nx-sel-active,.nx-live .nx-sel-handle{display:block}
.nx-sel-layer{position:absolute;inset:0;pointer-events:none;overflow:hidden;z-index:5}
.nx-sel-q{position:absolute;overflow:hidden;pointer-events:none}
.xg-root .xg-shade,.nx-sel-shade{background:var(--xve-selection,color-mix(in srgb,var(--nx-accent,#217346) 14%,transparent))}
.nx-sel-shade{position:absolute;pointer-events:none}
.nx-sel-outline{position:absolute;box-sizing:border-box;border:2px solid var(--xve-selection-border,#217346);pointer-events:none}
.nx-sel-cut,.nx-sel-copy{position:absolute;box-sizing:border-box;pointer-events:none;--a:var(--xve-selection-border,#217346);--h:linear-gradient(90deg,var(--a) 60%,#fff 60%);--v:linear-gradient(0deg,var(--a) 60%,#fff 60%);background:var(--h) 0 0/10px 2px repeat-x,var(--h) 0 100%/10px 2px repeat-x,var(--v) 0 0/2px 10px repeat-y,var(--v) 100% 0/2px 10px repeat-y;animation:nx-ants .6s linear infinite}
@keyframes nx-ants{to{background-position:10px 0,-10px 100%,0 -10px,100% 10px}}
@media (prefers-reduced-motion:reduce){.nx-sel-cut,.nx-sel-copy{animation:none}}
.nx-sel-active{position:absolute;box-sizing:border-box;border:1px solid var(--xve-selection-border,#217346);pointer-events:none}
.nx-sel-handle{position:absolute;box-sizing:border-box;width:7px;height:7px;background:var(--xve-selection-border,#217346);border:1px solid #fff;pointer-events:none}
.nx-sel-tip{position:absolute;z-index:12;pointer-events:none;background:rgba(32,32,32,.88);color:#fff;font:600 11px/1.2 system-ui,sans-serif;padding:3px 7px;border-radius:3px;white-space:nowrap;box-shadow:0 2px 6px rgba(0,0,0,.22)}
.nx-sel-toast{position:absolute;left:50%;bottom:16px;transform:translateX(-50%);z-index:15;pointer-events:none;background:#252423;color:#fff;font:500 12px/1.35 system-ui,sans-serif;padding:7px 14px;border-radius:4px;box-shadow:0 4px 12px rgba(0,0,0,.25);max-width:90%;text-align:center}
`;

export function colLabel(col) {
  let label = "";
  let n = col + 1;
  while (n > 0) {
    const rem = (n - 1) % 26;
    label = String.fromCharCode(65 + rem) + label;
    n = Math.floor((n - 1) / 26);
  }
  return label;
}

function colIndex(label) {
  if (!label || label.length > 3 || !/^[A-Za-z]+$/.test(label)) return -1;
  let n = 0;
  for (const ch of label.toUpperCase()) n = n * 26 + (ch.charCodeAt(0) - 64);
  return n - 1;
}

/**
 * Fold the headers drawn now into the cache of line rects (`start`/`size` name the rect's offset and extent). Lines
 * scrolled out of view keep their rects, but the cache must never disagree with what is drawn: a hidden, shown or
 * resized line moves every line after it, and a hidden one has no header, so a stale rect still covering the
 * pointer would win the hit test over the line drawn there (#1187). Any drawn rect that moved, or a cached line
 * inside the drawn span that is no longer drawn, drops the cache first.
 */
function syncAxisMap(cache, drawn, start, size) {
  let first = Infinity;
  let last = -1;
  let moved = false;
  for (const [index, rect] of drawn) {
    first = Math.min(first, index);
    last = Math.max(last, index);
    const had = cache.get(index);
    if (had && (had[start] !== rect[start] || had[size] !== rect[size])) moved = true;
  }
  if (!moved) {
    for (const index of cache.keys()) {
      if (index > first && index < last && !drawn.has(index)) {
        moved = true;
        break;
      }
    }
  }
  if (moved) cache.clear();
  for (const [index, rect] of drawn) cache.set(index, rect);
}

export function formatAddr(row, col) {
  return colLabel(col) + (row + 1);
}

export function rangeRef(rg) {
  const r0 = Math.min(rg.r0, rg.r1), r1 = Math.max(rg.r0, rg.r1);
  const c0 = Math.min(rg.c0, rg.c1), c1 = Math.max(rg.c0, rg.c1);
  const wholeRows = c0 === 0 && c1 === MAX_COL;
  const wholeCols = r0 === 0 && r1 === MAX_ROW;
  if (wholeRows && wholeCols) return `1:${MAX_ROW + 1}`;
  if (wholeRows) return `${r0 + 1}:${r1 + 1}`;
  if (wholeCols) return `${colLabel(c0)}:${colLabel(c1)}`;
  if (r0 === r1 && c0 === c1) return formatAddr(r0, c0);
  return `${formatAddr(r0, c0)}:${formatAddr(r1, c1)}`;
}

function parseAddr(ref) {
  const m = /^\$?([A-Za-z]{1,3})\$?(\d+)$/.exec((ref || "").trim());
  if (!m) return null;
  const col = colIndex(m[1]);
  const row = parseInt(m[2], 10) - 1;
  if (col < 0 || col > MAX_COL || row < 0 || row > MAX_ROW) return null;
  return { row, col };
}

export function parseSingleRange(ref) {
  const s = (ref || "").trim();
  if (!s) return null;
  const parts = s.split(":");
  if (parts.length === 1) {
    const p = parseAddr(parts[0]);
    return p ? { r0: p.row, c0: p.col, r1: p.row, c1: p.col, kind: "cell" } : null;
  }
  if (parts.length !== 2) return null;
  const a = parts[0].replace(/\$/g, ""), b = parts[1].replace(/\$/g, "");
  if (/^[A-Za-z]+$/.test(a) && /^[A-Za-z]+$/.test(b)) {
    const c1 = colIndex(a), c2 = colIndex(b);
    if (c1 < 0 || c2 < 0 || c1 > MAX_COL || c2 > MAX_COL) return null;
    return { r0: 0, c0: Math.min(c1, c2), r1: MAX_ROW, c1: Math.max(c1, c2), kind: "col" };
  }
  if (/^\d+$/.test(a) && /^\d+$/.test(b)) {
    const r1 = parseInt(a, 10) - 1, r2 = parseInt(b, 10) - 1;
    if (r1 < 0 || r2 < 0 || r1 > MAX_ROW || r2 > MAX_ROW) return null;
    const whole = (r1 === 0 && r2 === MAX_ROW) || (r2 === 0 && r1 === MAX_ROW);
    return { r0: Math.min(r1, r2), c0: 0, r1: Math.max(r1, r2), c1: MAX_COL, kind: whole ? "all" : "row" };
  }
  const p = parseAddr(a), q = parseAddr(b);
  if (!p || !q) return null;
  return { r0: Math.min(p.row, q.row), c0: Math.min(p.col, q.col), r1: Math.max(p.row, q.row), c1: Math.max(p.col, q.col), kind: "cell" };
}

export function parseSelectionString(str) {
  const out = [];
  for (const part of String(str || "").split(",")) {
    const rg = parseSingleRange(part);
    if (rg) out.push(rg);
  }
  return out;
}

function parseTranslate3d(tr) {
  const m = /translate3d\(\s*(-?[\d.]+)px\s*,\s*(-?[\d.]+)px/.exec(tr || "");
  return m ? { x: parseFloat(m[1]), y: parseFloat(m[2]) } : { x: 0, y: 0 };
}

function autoScrollStep(dist) {
  if (!dist) return 0;
  const a = Math.abs(dist);
  const px = Math.min(240, Math.max(4, Math.round(a * 0.35 + (a > 40 ? (a - 40) * 0.5 : 0))));
  return dist < 0 ? -px : px;
}

export function attach(el) {
  if (el._nxGridSel) {
    el._nxGridSel.onDocAttach();
    return;
  }
  const sr = el.shadowRoot;
  // The grid draws `.xg-edit` in the same pass as the editor state; the formula-bar `.xfb-editing` class arrives with a later chrome patch.
  const isEditing = () => !!sr.querySelector(".xg-edit, .xfb-editing");
  // A press leaves the editor to the engine only while a cell is genuinely being edited. `.xfb-editing` lags the commit
  // (it arrives with a later chrome patch), and an Enter/Tab whose reply is still in flight is already closing the
  // editor, so neither may make the next press look like a press inside an open editor.
  const gridEditorMounted = () => !!sr.querySelector(".xg-edit");
  const editorOpen = () => state.commitsInFlight === 0 && (state.opensInFlight > 0 || gridEditorMounted());
  /** A character that starts an edit is on its way: the keys pressed after it are the editor's, though it isn't drawn yet. */
  const opening = () => state.commitsInFlight === 0 && state.opensInFlight > 0;
  /**
   * An arrow for the cell editor: with one open, on its way or closing, the engine takes it in order with the other keys. It enters
   * what was typed and goes one cell on (as Enter does), moves the caret (after F2), or points a formula at a cell.
   */
  const editorArrow = (e) => /^Arrow/.test(e.key) && !(e.shiftKey || e.ctrlKey || e.metaKey || e.altKey) && el._readonly === false && (isEditing() || state.opensInFlight > 0 || !!(state.leaving && !state.held));
  const v = sr && sr.querySelector(".v");
  if (!sr || !v) return;

  const st = document.createElement("style");
  st.dataset.nxSel = "1";
  st.textContent = STYLE;
  sr.appendChild(st);

  const layer = document.createElement("div");
  layer.className = "nx-sel-layer";
  layer.setAttribute("aria-hidden", "true");
  v.appendChild(layer);

  const tip = document.createElement("div");
  tip.className = "nx-sel-tip";
  tip.hidden = true;
  v.appendChild(tip);

  const toast = document.createElement("div");
  toast.className = "nx-sel-toast";
  toast.setAttribute("role", "status");
  toast.setAttribute("aria-live", "polite");
  toast.hidden = true;
  v.appendChild(toast);

  // Selection state (authoritative on main thread for fast overlay + multi-range)
  const state = {
    ranges: [{ r0: 0, c0: 0, r1: 0, c1: 0, kind: "cell" }],
    active: { row: 0, col: 0 },
    anchor: { row: 0, col: 0 },
    anchors: [{ row: 0, col: 0 }],
    dragging: null, // null | { area: 'cell'|'col'|'row', pointerId, ctrl, x, y }
    scrollX: 0,
    scrollY: 0,
    headerW: 0,
    headerH: 0,
    frozenW: 0,
    frozenH: 0,
    frozenRows: 0,
    frozenCols: 0,
    // First row / column of the frozen band: those before it are scrolled out of view behind the pane.
    bandRow: 0,
    bandCol: 0,
    split: "",
    viewW: 800,
    viewH: 600,
    zoom: 100,
    sheet: 0,
    colMap: new Map(),
    rowMap: new Map(),
    merges: [], // [{ r0, c0, r1, c1 }]
    paintRaf: 0,
    autoRaf: 0,
    scrollTickBusy: false,
    toastTimer: 0,
    lastDoc: null,
    syncSeq: 0,
    spoken: "A1|0,0", // selection key last handed to the screen-reader announcer
    keysChained: 0, // editor keys put on the selection-sync chain so far
    syncPending: Promise.resolve(),
    localGen: 0, // bumped by every local selection change (press, key, explicit select); an engine answer that predates it is stale
    opensInFlight: 0, // text / F2 editor keys sent whose reply has not landed: they may be opening the editor right now
    typed: null, // the character that opened the editor; "" when its arrows move the caret (F2, a click), null after the edit ended
    commitsInFlight: 0, // Enter/Tab editor keys sent whose reply has not landed: the editor is closing, not open
    leaving: null, // while the edit an Enter or Tab ends is still on the screen: resolves to whether it is gone (see afterEdit)
    held: 0, // keys waiting for that
    goal: null, // the scroll offset asked for and not drawn yet (see readAhead)
    live: false, // overlay outline replaces the native one until the worker frame catches up
    awaitFrame: false,
  };

  let suppressViewer = false;
  let wrappedDoc = null;

  function wrapDoc(d) {
    if (!d || wrappedDoc === d) return;
    wrappedDoc = d;
    const origPush = d.pushEvent.bind(d);
    d.pushEvent = (ev) => {
      if (suppressViewer && (ev.kind === EK.Pointer || ev.kind === EK.Keyboard)) return;
      return origPush(ev);
    };
    if (typeof d.editorKey === "function") {
      const origKey = d.editorKey.bind(d);
      const sendKey = async (ev, mac, commit) => {
        const gen = state.localGen;
        const opens = ev.key === "F2" || (ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey && !ev.altKey);
        if (commit) state.commitsInFlight++;
        if (opens) state.opensInFlight++;
        let res;
        try {
          // Input is strictly ordered: the key is a link in the selection-sync chain, so it reaches the worker after every
          // earlier press's selection and before any later one (a bare await let a following click's select overtake it).
          let sent;
          const send = () => { sent = origKey(ev, mac); }; // posts to the worker now; the chain moves on without waiting for the reply
          state.keysChained++;
          const link = state.syncPending.then(send, send);
          state.syncPending = link.then(() => {}, () => {});
          await link;
          res = await sent;
        } finally {
          if (commit) state.commitsInFlight--;
          if (opens) state.opensInFlight--;
        }
        // A press or key made after this one was sent already chose the selection; the engine's answer predates it.
        if (res && res.handled && res.selection && gen === state.localGen) {
          adoptSingleOrMultiRef(res.selection, res.active);
          schedulePaint();
        }
        return res;
      };
      d.editorKey = (ev, mac) => {
        const open = isEditing() || state.opensInFlight > 0;
        if (ev.key === "F2") state.typed = open && state.typed === "" ? "=" : "";
        else if (ev.key.length === 1 && !ev.ctrlKey && !ev.metaKey && !ev.altKey && (!open || (state.leaving && state.typed === null))) state.typed = ev.key;
        else if (ev.key === "Escape") state.typed = null;
        const arrow = editorArrow(ev);
        // In a formula only the engine knows whether an arrow ends the edit or points at a cell.
        const commit = open && (ev.key === "Enter" || ev.key === "Tab" || (arrow && !!state.typed && state.typed !== "="));
        const after = arrow && !!state.leaving;
        const run = sendKey(ev, mac, commit);
        if (commit) state.typed = null;
        if (commit || after) leave(run.then(editorGone, editorGone));
        return run;
      };
    }
  }

  function leave(p) {
    state.leaving = p;
    void p.then(() => { if (state.leaving === p) state.leaving = null; });
  }
  /** Resolves true once the ended edit is off the screen, false when it stays (a refused entry). */
  async function editorGone() {
    for (let i = 0; i < 60 && isEditing(); i++) await new Promise((ok) => requestAnimationFrame(ok));
    return !isEditing();
  }
  /** Runs a key's move once the edit that Enter or Tab just ended is gone, in the order the keys came; not at all if it stays open. */
  function afterEdit(move) {
    state.held++;
    leave(state.leaving.then((gone) => {
      state.held--;
      if (gone) move();
      return gone;
    }));
  }

  // Also wrap el._tick so suppressed events don't schedule a take-frame grid repaint
  const origElTick = el._tick.bind(el);
  el._tick = () => {
    if (suppressViewer) return;
    return origElTick();
  };

  function defaultColW() {
    return Math.max(1, Math.round((64 * state.zoom) / 100));
  }
  function defaultRowH() {
    return Math.max(1, Math.round((20 * state.zoom) / 100));
  }

  function colRect(c) {
    const hit = state.colMap.get(c);
    if (hit) return hit;
    const dw = defaultColW();
    let bestK = -1, bestR = null;
    for (const [k, r] of state.colMap) {
      if (k <= c && k > bestK) { bestK = k; bestR = r; }
    }
    if (bestR) return { left: bestR.left + bestR.width + (c - bestK - 1) * dw, width: dw };
    return { left: c * dw, width: dw };
  }

  function rowRect(r) {
    const hit = state.rowMap.get(r);
    if (hit) return hit;
    const dh = defaultRowH();
    let bestK = -1, bestR = null;
    for (const [k, rect] of state.rowMap) {
      if (k <= r && k > bestK) { bestK = k; bestR = rect; }
    }
    if (bestR) return { top: bestR.top + bestR.height + (r - bestK - 1) * dh, height: dh };
    return { top: r * dh, height: dh };
  }

  function colAtPlaneX(px) {
    if (px <= 0) return 0;
    let bestK = -1, bestR = null;
    for (const [k, r] of state.colMap) {
      if (px >= r.left && px < r.left + r.width) return k;
      if (r.left <= px && k > bestK) { bestK = k; bestR = r; }
    }
    const dw = defaultColW();
    if (bestR) {
      const idx = bestK + 1 + Math.floor(Math.max(0, px - (bestR.left + bestR.width)) / dw);
      return Math.max(0, Math.min(MAX_COL, idx));
    }
    return Math.max(0, Math.min(MAX_COL, Math.floor(px / dw)));
  }

  function rowAtPlaneY(py) {
    if (py <= 0) return 0;
    let bestK = -1, bestR = null;
    for (const [k, r] of state.rowMap) {
      if (py >= r.top && py < r.top + r.height) return k;
      if (r.top <= py && k > bestK) { bestK = k; bestR = r; }
    }
    const dh = defaultRowH();
    if (bestR) {
      const idx = bestK + 1 + Math.floor(Math.max(0, py - (bestR.top + bestR.height)) / dh);
      return Math.max(0, Math.min(MAX_ROW, idx));
    }
    return Math.max(0, Math.min(MAX_ROW, Math.floor(py / dh)));
  }

  function readGridMetrics() {
    const root = el._r && el._r.querySelector(".xg-root");
    if (!root) return false;
    const d = el.document;
    const zoomTxt = el._ch?.querySelector(".z")?.textContent || "";
    const zPos = d?._position?.zoom;
    const nextZoom = parseInt(zoomTxt, 10) || (Number.isFinite(zPos) && zPos > 0 ? Math.round(zPos) : 100);
    const nextSheet = d?._position?.sheet ?? 0;
    if (nextZoom !== state.zoom || nextSheet !== state.sheet) {
      state.zoom = nextZoom;
      state.sheet = nextSheet;
      state.colMap.clear();
      state.rowMap.clear();
      state.merges = [];
    }

    const vr = root.getBoundingClientRect();
    state.viewW = root.clientWidth || Math.round(vr.width) || 800;
    state.viewH = root.clientHeight || Math.round(vr.height) || 600;

    const corner = root.querySelector(".xg-corner");
    state.headerW = corner ? parseFloat(corner.style.width) || 0 : 0;
    state.headerH = corner ? parseFloat(corner.style.height) || 0 : 0;

    const qTop = root.querySelector(".xg-q-top");
    state.frozenH = qTop ? parseFloat(qTop.style.height) || 0 : 0;
    const freezeV = root.querySelector(".xg-freeze-v");
    state.frozenW = freezeV ? Math.max(0, (parseFloat(freezeV.style.left) || 0) + 1 - state.headerW) : 0;

    const hdrCol = root.querySelector(".xg-hdr-col");
    const hdrRow = root.querySelector(".xg-hdr-row");
    const mainPlane = root.querySelector(".xg-q-main .xg-plane");
    if (hdrCol) {
      state.scrollX = Math.max(0, Math.round(-parseTranslate3d(hdrCol.style.transform).x));
    } else if (mainPlane) {
      state.scrollX = Math.max(0, Math.round(-parseTranslate3d(mainPlane.style.transform).x - state.frozenW));
    }
    if (hdrRow) {
      state.scrollY = Math.max(0, Math.round(-parseTranslate3d(hdrRow.style.transform).y));
    } else if (mainPlane) {
      state.scrollY = Math.max(0, Math.round(-parseTranslate3d(mainPlane.style.transform).y - state.frozenH));
    }

    state.bandRow = 0;
    state.bandCol = 0;
    let bandCol = Infinity, bandRow = Infinity;
    // A freeze, unfreeze or undo moves the sheet's pixel offsets (rows scrolled behind the band start again at 0), so rects
    // cached for the old split would match the wrong rows.
    const split = `${state.frozenW}:${state.frozenH}:${[...(hdrCol?.querySelectorAll(".xg-hd-fz") ?? [])].map((h) => h.dataset.index).join(",")}:${[...(hdrRow?.querySelectorAll(".xg-hd-fz") ?? [])].map((h) => h.dataset.index).join(",")}`;
    if (split !== state.split) {
      state.split = split;
      state.colMap.clear();
      state.rowMap.clear();
    }
    if (hdrCol) {
      const drawn = new Map();
      for (const hd of hdrCol.children) {
        const idx = parseInt(hd.dataset.index, 10);
        if (!Number.isFinite(idx)) continue;
        if (hd.classList.contains("xg-hd-fz")) bandCol = Math.min(bandCol, idx);
        const left = parseFloat(hd.style.left);
        const width = parseFloat(hd.style.width);
        if (Number.isFinite(left) && Number.isFinite(width)) drawn.set(idx, { left, width });
      }
      syncAxisMap(state.colMap, drawn, "left", "width");
    }
    if (hdrRow) {
      const drawn = new Map();
      for (const hd of hdrRow.children) {
        const idx = parseInt(hd.dataset.index, 10);
        if (!Number.isFinite(idx)) continue;
        if (hd.classList.contains("xg-hd-fz")) bandRow = Math.min(bandRow, idx);
        const top = parseFloat(hd.style.top);
        const height = parseFloat(hd.style.height);
        if (Number.isFinite(top) && Number.isFinite(height)) drawn.set(idx, { top, height });
      }
      syncAxisMap(state.rowMap, drawn, "top", "height");
    }

    if (state.frozenW > 0 && Number.isFinite(bandCol)) state.bandCol = bandCol;
    if (state.frozenH > 0 && Number.isFinite(bandRow)) state.bandRow = bandRow;
    state.frozenCols = 0;
    if (state.frozenW > 0) {
      for (const [k, r] of state.colMap) {
        if (r.left < state.frozenW && k + 1 > state.frozenCols) state.frozenCols = k + 1;
      }
    }
    state.frozenRows = 0;
    if (state.frozenH > 0) {
      for (const [k, r] of state.rowMap) {
        if (r.top < state.frozenH && k + 1 > state.frozenRows) state.frozenRows = k + 1;
      }
    }

    // Collect visible merged cell extents from `.xg-merged`
    const seenM = new Set();
    const merges = [];
    for (const cell of root.querySelectorAll(".xg-merged")) {
      const x = parseFloat(cell.style.left), y = parseFloat(cell.style.top);
      const w = parseFloat(cell.style.width), h = parseFloat(cell.style.height);
      if (!Number.isFinite(x) || !Number.isFinite(y) || w <= 0 || h <= 0) continue;
      const c0 = colAtPlaneX(x + 1), c1 = colAtPlaneX(x + w - 2);
      const r0 = rowAtPlaneY(y + 1), r1 = rowAtPlaneY(y + h - 2);
      const key = `${r0}:${c0}:${r1}:${c1}`;
      if (!seenM.has(key) && (r1 > r0 || c1 > c0)) {
        seenM.add(key);
        merges.push({ r0, c0, r1, c1 });
      }
    }
    state.merges = merges;
    return true;
  }

  function expandForMerges(rg) {
    if (!state.merges.length || (rg.r0 === 0 && rg.r1 === MAX_ROW) || (rg.c0 === 0 && rg.c1 === MAX_COL)) {
      return { ...rg };
    }
    const out = { ...rg };
    for (let pass = 0; pass < 8; pass++) {
      let grew = false;
      for (const m of state.merges) {
        if (m.r0 <= out.r1 && m.r1 >= out.r0 && m.c0 <= out.c1 && m.c1 >= out.c0) {
          const nr0 = Math.min(out.r0, m.r0), nc0 = Math.min(out.c0, m.c0);
          const nr1 = Math.max(out.r1, m.r1), nc1 = Math.max(out.c1, m.c1);
          if (nr0 !== out.r0 || nc0 !== out.c0 || nr1 !== out.r1 || nc1 !== out.c1) {
            out.r0 = nr0; out.c0 = nc0; out.r1 = nr1; out.c1 = nc1;
            grew = true;
          }
        }
      }
      if (!grew) break;
    }
    return out;
  }

  function mergeAt(row, col) {
    for (const m of state.merges) {
      if (row >= m.r0 && row <= m.r1 && col >= m.c0 && col <= m.c1) return m;
    }
    return { r0: row, c0: col, r1: row, c1: col };
  }

  /** The cell a press means: any part of a merged cell is its upper-left cell, the one that holds the value. */
  function cornerOf({ row, col }) {
    const m = mergeAt(row, col);
    return { row: m.r0, col: m.c0 };
  }

  function selectionText() {
    return state.ranges.map(rangeRef).join(",");
  }

  /**
   * Take the engine's selection. `activeRef` is the engine's active cell (Enter and Tab walk it through a range, so it is
   * not always the range's top-left corner); without one, or outside the last range, the corner is the active cell.
   */
  function adoptSingleOrMultiRef(str, activeRef) {
    const parsed = parseSelectionString(str);
    if (!parsed.length) return;
    state.ranges = parsed;
    const last = parsed[parsed.length - 1];
    const at = activeRef ? parseAddr(activeRef) : null;
    const inside = at && at.row >= last.r0 && at.row <= last.r1 && at.col >= last.c0 && at.col <= last.c1;
    state.active = inside ? { row: at.row, col: at.col } : { row: last.r0, col: last.c0 };
    state.anchor = { row: last.r0, col: last.c0 };
    state.anchors = parsed.map((r) => ({ row: r.r0, col: r.c0 }));
  }

  /** Speak the selection when it moved: the cell for one cell (a merge counts as one), the range for more. */
  function speakSelection() {
    const key = selectionText() + "|" + state.active.row + "," + state.active.col;
    if (state.spoken === key) return;
    state.spoken = key;
    const { row, col } = state.active;
    const only = state.ranges.length === 1 ? rangeRef(state.ranges[0]) : "";
    const m = mergeAt(row, col);
    const single = only === formatAddr(row, col) || only === rangeRef(m);
    announceSelection(el, formatAddr(row, col), single ? null : state.ranges.map(rangeRef).join(", "));
  }

  function updateNameBox() {
    speakSelection();
    const nb = el._ch && el._ch.querySelector(".xfb-name");
    // While the Name Box is being typed into it is the person's text, not the selection's address.
    if (!nb || sr.activeElement === nb) return;
    const txt = selectionText();
    // Rust renders the defined name the selection exactly is (data-name, for the range in data-addr). Any other
    // selection shows its active cell, as Excel does, and its size while the pointer is still dragging it out ("3R x 2C").
    // data-sel is the range the stats read, whatever the box displays.
    let own = formatAddr(state.active.row, state.active.col);
    if (state.dragging) {
      const rg = state.ranges[state.ranges.length - 1];
      own = `${rg.r1 - rg.r0 + 1}R x ${rg.c1 - rg.c0 + 1}C`;
    }
    const shown = nb.dataset.name && nb.dataset.addr === txt ? nb.dataset.name : own;
    if (nb.value === shown && nb.dataset.sel === txt) return;
    nb.value = shown;
    nb.dataset.sel = txt;
    // A value write is not a DOM mutation: tell the status-bar stats the selection moved.
    nb.dispatchEvent(new Event("nx-name-box", { bubbles: true, composed: true }));
  }

  function updateHeaderClasses() {
    // At rest the Rust frame owns header highlighting (parity with the TS viewer).
    if (!state.live) return;
    const root = el._r && el._r.querySelector(".xg-root");
    if (!root) return;
    const hdrCol = root.querySelector(".xg-hdr-col");
    if (hdrCol) {
      for (const hd of hdrCol.children) {
        const c = parseInt(hd.dataset.index, 10);
        if (!Number.isFinite(c)) continue;
        let mode = 0; // 0 none, 1 part, 2 full
        for (const rg of state.ranges) {
          if (c >= rg.c0 && c <= rg.c1) {
            if (rg.r0 === 0 && rg.r1 === MAX_ROW) { mode = 2; break; }
            mode = 1;
          }
        }
        hd.classList.toggle("xg-hd-full", mode === 2);
        hd.classList.toggle("xg-hd-sel", mode === 1);
      }
    }
    const hdrRow = root.querySelector(".xg-hdr-row");
    if (hdrRow) {
      for (const hd of hdrRow.children) {
        const r = parseInt(hd.dataset.index, 10);
        if (!Number.isFinite(r)) continue;
        let mode = 0;
        for (const rg of state.ranges) {
          if (r >= rg.r0 && r <= rg.r1) {
            if (rg.c0 === 0 && rg.c1 === MAX_COL) { mode = 2; break; }
            mode = 1;
          }
        }
        hd.classList.toggle("xg-hd-full", mode === 2);
        hd.classList.toggle("xg-hd-sel", mode === 1);
      }
    }
  }

  function quadrants() {
    const { headerW: hw, headerH: hh, viewW: vw, viewH: vh, frozenW: fw, frozenH: fh, scrollX: sx, scrollY: sy } = state;
    const cw = Math.max(0, vw - hw), ch = Math.max(0, vh - hh);
    const out = [];
    if (fw > 0 && fh > 0) out.push({ x: hw, y: hh, w: Math.min(fw, cw), h: Math.min(fh, ch), sx: 0, sy: 0 });
    if (fh > 0 && cw > fw) out.push({ x: hw + fw, y: hh, w: cw - fw, h: Math.min(fh, ch), sx, sy: 0 });
    if (fw > 0 && ch > fh) out.push({ x: hw, y: hh + fh, w: Math.min(fw, cw), h: ch - fh, sx: 0, sy });
    if (cw > fw && ch > fh) out.push({ x: hw + fw, y: hh + fh, w: cw - fw, h: ch - fh, sx, sy });
    return out;
  }

  function boxInQuad(rg, q) {
    const { headerW: hw, headerH: hh } = state;
    const c0 = colRect(rg.c0);
    const r0 = rowRect(rg.r0);
    const x0 = hw + c0.left - q.sx - q.x;
    const y0 = hh + r0.top - q.sy - q.y;
    let x1;
    if (rg.c1 === MAX_COL) x1 = q.w + 8;
    else {
      const c1 = colRect(rg.c1);
      x1 = hw + c1.left + c1.width - q.sx - q.x;
    }
    let y1;
    if (rg.r1 === MAX_ROW) y1 = q.h + 8;
    else {
      const r1 = rowRect(rg.r1);
      y1 = hh + r1.top + r1.height - q.sy - q.y;
    }
    return { x0, y0, x1, y1 };
  }

  function addBox(parent, cls, l, t, w, h) {
    if (w <= 0 || h <= 0) return null;
    const d = document.createElement("div");
    d.className = cls;
    d.style.cssText = `left:${l}px;top:${t}px;width:${w}px;height:${h}px`;
    parent.appendChild(d);
    return d;
  }

  function paintOverlayNow() {
    if (!readGridMetrics() && !state.colMap.size) return;
    const qs = quadrants();
    const frag = document.createDocumentFragment();
    const activeRg = mergeAt(state.active.row, state.active.col);
    const singleRange = state.ranges.length === 1;
    const editable = el._readonly === false;

    for (const q of qs) {
      const qEl = document.createElement("div");
      qEl.className = "nx-sel-q";
      qEl.style.cssText = `left:${q.x}px;top:${q.y}px;width:${q.w}px;height:${q.h}px`;

      const aBox = boxInQuad(activeRg, q);
      let hasContent = false;

      for (let idx = 0; idx < state.ranges.length; idx++) {
        const rg = state.ranges[idx];
        const b = boxInQuad(rg, q);
        if (b.x1 <= -4 || b.x0 >= q.w + 4 || b.y1 <= -4 || b.y0 >= q.h + 4) continue;
        hasContent = true;

        const isSingleCell = rg.r0 === activeRg.r0 && rg.r1 === activeRg.r1 && rg.c0 === activeRg.c0 && rg.c1 === activeRg.c1;
        const containsActive = rg.r0 <= activeRg.r0 && rg.r1 >= activeRg.r1 && rg.c0 <= activeRg.c0 && rg.c1 >= activeRg.c1;

        // Shaded fill (with active cell left white/unshaded)
        const sx0 = Math.max(0, b.x0), sy0 = Math.max(0, b.y0);
        const sx1 = Math.min(q.w, b.x1), sy1 = Math.min(q.h, b.y1);
        if (!isSingleCell && sx1 > sx0 && sy1 > sy0) {
          if (containsActive) {
            const ax0 = Math.max(sx0, Math.min(sx1, aBox.x0));
            const ay0 = Math.max(sy0, Math.min(sy1, aBox.y0));
            const ax1 = Math.max(sx0, Math.min(sx1, aBox.x1));
            const ay1 = Math.max(sy0, Math.min(sy1, aBox.y1));
            addBox(qEl, "nx-sel-shade", sx0, sy0, sx1 - sx0, ay0 - sy0);
            addBox(qEl, "nx-sel-shade", sx0, ay0, ax0 - sx0, ay1 - ay0);
            addBox(qEl, "nx-sel-shade", ax1, ay0, sx1 - ax1, ay1 - ay0);
            addBox(qEl, "nx-sel-shade", sx0, ay1, sx1 - sx0, sy1 - ay1);
          } else {
            addBox(qEl, "nx-sel-shade", sx0, sy0, sx1 - sx0, sy1 - sy0);
          }
        }

        // Outline box (clipped to quadrant + small margin so off-screen sides stay open)
        const ol = Math.max(-4, b.x0 - 1), ot = Math.max(-4, b.y0 - 1);
        const or = Math.min(q.w + 4, b.x1), ob = Math.min(q.h + 4, b.y1);
        const isSingleOutline = singleRange && isSingleCell;
        addBox(qEl, "nx-sel-outline", ol, ot, or - ol, ob - ot);

        if (editable && singleRange && rg.kind === "cell" && b.x1 >= 0 && b.x1 <= q.w + 4 && b.y1 >= 0 && b.y1 <= q.h + 4) {
          addBox(qEl, "nx-sel-handle", b.x1 - 4, b.y1 - 4, 7, 7);
        }
      }

      // The cells a Cut or Copy marked: moving dashes until they are pasted (Cut), or an edit or Escape ends them.
      for (const [cut, cls] of [[el._nxCut, "nx-sel-cut"], [el._nxCopied, "nx-sel-copy"]]) {
        if (!cut || cut.sheet !== state.sheet) continue;
        const b = boxInQuad(cut.rg, q);
        if (!(b.x1 <= -4 || b.x0 >= q.w + 4 || b.y1 <= -4 || b.y0 >= q.h + 4)) {
          hasContent = true;
          const cl = Math.max(-4, b.x0 - 1), ct = Math.max(-4, b.y0 - 1);
          addBox(qEl, cls, cl, ct, Math.min(q.w + 4, b.x1) - cl, Math.min(q.h + 4, b.y1) - ct);
        }
      }

      // Active cell inner border when selection has >1 cell or >1 range
      const soleSingle = singleRange &&
        state.ranges[0].r0 === activeRg.r0 && state.ranges[0].r1 === activeRg.r1 &&
        state.ranges[0].c0 === activeRg.c0 && state.ranges[0].c1 === activeRg.c1;
      if (!soleSingle && aBox.x1 > -4 && aBox.x0 < q.w + 4 && aBox.y1 > -4 && aBox.y0 < q.h + 4) {
        hasContent = true;
        const al = Math.max(-4, aBox.x0 - 1), at = Math.max(-4, aBox.y0 - 1);
        const ar = Math.min(q.w + 4, aBox.x1), ab = Math.min(q.h + 4, aBox.y1);
        addBox(qEl, "nx-sel-active", al, at, ar - al, ab - at);
      }

      if (hasContent) frag.appendChild(qEl);
    }

    layer.replaceChildren(frag);
    updateHeaderClasses();
    updateNameBox();
    updateSizeTip();
  }

  function updateSizeTip() {
    if (!state.dragging) {
      tip.hidden = true;
      return;
    }
    const rg = state.ranges[state.ranges.length - 1];
    const rows = rg.r1 - rg.r0 + 1;
    const cols = rg.c1 - rg.c0 + 1;
    tip.textContent = `${rows}R × ${cols}C`;
    tip.hidden = false;
    const vr = v.getBoundingClientRect();
    const tw = tip.offsetWidth || 64;
    const th = tip.offsetHeight || 22;
    const lx = Math.max(4, Math.min(state.dragging.x - vr.left + 14, Math.max(4, vr.width - tw - 4)));
    const ly = Math.max(4, Math.min(state.dragging.y - vr.top + 18, Math.max(4, vr.height - th - 4)));
    tip.style.left = lx + "px";
    tip.style.top = ly + "px";
  }

  function setLive(on) {
    state.live = on;
    v.classList.toggle("nx-live", on);
  }

  function schedulePaint(fromNative) {
    if (!fromNative) setLive(true);
    if (state.paintRaf) return;
    state.paintRaf = requestAnimationFrame(() => {
      state.paintRaf = 0;
      paintOverlayNow();
    });
  }

  function showToast(msg) {
    clearTimeout(state.toastTimer);
    toast.textContent = msg;
    toast.hidden = false;
    state.toastTimer = setTimeout(() => { toast.hidden = true; }, 3500);
  }

  function hitTestClient(clientX, clientY) {
    const root = el._r && el._r.querySelector(".xg-root");
    if (!root) return null;
    const gr = root.getBoundingClientRect();
    const vx = clientX - gr.left, vy = clientY - gr.top;
    const { headerW: hw, headerH: hh, frozenW: fw, frozenH: fh, scrollX: sx, scrollY: sy } = state;
    const clampedX = Math.max(hw + 1, Math.min(vx, state.viewW - 2));
    const clampedY = Math.max(hh + 1, Math.min(vy, state.viewH - 2));
    const cx = Math.max(0, clampedX - hw), cy = Math.max(0, clampedY - hh);
    const planeX = cx < fw ? cx : cx + sx;
    const planeY = cy < fh ? cy : cy + sy;
    const col = colAtPlaneX(planeX);
    const row = rowAtPlaneY(planeY);

    let area = "cell";
    if (hw > 0 && hh > 0 && vx < hw && vy < hh) area = "corner";
    else if (hh > 0 && vy < hh && vx >= hw) area = "col";
    else if (hw > 0 && vx < hw && vy >= hh) area = "row";
    return { area, row, col, vx, vy, gr };
  }

  function hitsFillHandle(vx, vy) {
    if (el._readonly !== false || state.ranges.length !== 1) return false;
    const rg = state.ranges[0];
    if (rg.kind !== "cell") return false;
    for (const q of quadrants()) {
      const b = boxInQuad(rg, q);
      const hx = q.x + b.x1, hy = q.y + b.y1;
      if (Math.abs(vx - hx) <= 5 && Math.abs(vy - hy) <= 5) return true;
    }
    return false;
  }

  function applyPointerAt(clientX, clientY, mode) {
    const d = state.dragging;
    if (!d) return;
    const h = hitTestClient(clientX, clientY);
    if (!h) return;
    if (d.area === "cell") {
      const rg = expandForMerges({
        r0: Math.min(state.anchor.row, h.row),
        c0: Math.min(state.anchor.col, h.col),
        r1: Math.max(state.anchor.row, h.row),
        c1: Math.max(state.anchor.col, h.col),
        kind: "cell",
      });
      state.ranges[state.ranges.length - 1] = rg;
    } else if (d.area === "col") {
      const c0 = Math.min(state.anchor.col, h.col), c1 = Math.max(state.anchor.col, h.col);
      state.ranges[state.ranges.length - 1] = { r0: 0, c0, r1: MAX_ROW, c1, kind: "col" };
    } else if (d.area === "row") {
      const r0 = Math.min(state.anchor.row, h.row), r1 = Math.max(state.anchor.row, h.row);
      state.ranges[state.ranges.length - 1] = { r0, c0: 0, r1, c1: MAX_COL, kind: "row" };
    }
    if (mode !== "raf") schedulePaint();
  }

  function updateAutoScroll() {
    const d = state.dragging;
    if (!d) { stopAutoScroll(); return; }
    const root = el._r && el._r.querySelector(".xg-root");
    if (!root) { stopAutoScroll(); return; }
    const gr = root.getBoundingClientRect();
    const minX = gr.left + state.headerW + (d.area === "col" ? 0 : state.frozenW);
    const maxX = gr.right;
    const minY = gr.top + state.headerH + (d.area === "row" ? 0 : state.frozenH);
    const maxY = gr.bottom;

    // A drag that began inside a frozen band cannot scroll that band back: only its far edge scrolls.
    const fx = state.anchor.col < state.frozenCols, fy = state.anchor.row < state.frozenRows;
    const dxOut = d.area === "row" ? 0 : (d.x < minX ? (fx ? 0 : d.x - minX) : d.x > maxX ? d.x - maxX : 0);
    const dyOut = d.area === "col" ? 0 : (d.y < minY ? (fy ? 0 : d.y - minY) : d.y > maxY ? d.y - maxY : 0);
    if (!dxOut && !dyOut) { stopAutoScroll(); return; }
    if (state.autoRaf) return;

    const step = () => {
      state.autoRaf = 0;
      const cur = state.dragging;
      if (!cur) return;
      const r = el._r && el._r.querySelector(".xg-root")?.getBoundingClientRect();
      if (!r) return;
      const lx0 = r.left + state.headerW + (cur.area === "col" ? 0 : state.frozenW);
      const ly0 = r.top + state.headerH + (cur.area === "row" ? 0 : state.frozenH);
      const fx = state.anchor.col < state.frozenCols, fy = state.anchor.row < state.frozenRows;
      const ox = cur.area === "row" ? 0 : (cur.x < lx0 ? (fx ? 0 : cur.x - lx0) : cur.x > r.right ? cur.x - r.right : 0);
      const oy = cur.area === "col" ? 0 : (cur.y < ly0 ? (fy ? 0 : cur.y - ly0) : cur.y > r.bottom ? cur.y - r.bottom : 0);
      if (!ox && !oy) return;

      const sx = autoScrollStep(ox);
      const sy = autoScrollStep(oy);
      const nextX = Math.max(0, state.scrollX + sx);
      const nextY = Math.max(0, state.scrollY + sy);
      const deltaX = nextX - state.scrollX;
      const deltaY = nextY - state.scrollY;
      state.scrollX = nextX;
      state.scrollY = nextY;

      applyPointerAt(cur.x, cur.y, "raf");
      paintOverlayNow();

      const doc = el.document;
      if (doc && (deltaX || deltaY) && !state.scrollTickBusy) {
        doc.pushEvent({ kind: EK.Wheel, time_ms: performance.now(), x: state.headerW + 10, y: state.headerH + 10, dx: deltaX, dy: deltaY });
        state.scrollTickBusy = true;
        Promise.resolve(origElTick()).finally(() => { state.scrollTickBusy = false; });
      }
      state.autoRaf = requestAnimationFrame(step);
    };
    state.autoRaf = requestAnimationFrame(step);
  }

  function stopAutoScroll() {
    if (state.autoRaf) {
      cancelAnimationFrame(state.autoRaf);
      state.autoRaf = 0;
    }
  }

  async function syncSelectionToWorker() {
    const doc = el.document;
    if (!doc || !doc._worker || typeof doc._request !== "function") return;
    const seq = ++state.syncSeq;
    const keys = state.keysChained;
    state.localGen++;
    const last = state.ranges[state.ranges.length - 1];
    // The engine types into its active cell: tell it which cell of the range that is (a Shift+Up selection has it at the bottom).
    const { row: ar, col: ac } = state.active;
    const ref = rangeRef(last) + (ar >= last.r0 && ar <= last.r1 && ac >= last.c0 && ac <= last.c1 && (ar !== last.r0 || ac !== last.c0) ? `|${formatAddr(ar, ac)}` : "");
    const run = async () => {
      // A newer press may supersede this one, unless a key was sent after it: that key must find this selection in the worker.
      if (seq !== state.syncSeq && keys === state.keysChained) return;
      doc._events && doc._events.flushNow && doc._events.flushNow();
      const msg = await doc._request("sa", () => doc._worker.postMessage({ type: "sa", op: "select", arg: ref }));
      if (seq !== state.syncSeq) return;
      try {
        const r = JSON.parse(msg.result || "{}");
        if (el._ch && (r.h != null || r.hf != null)) applyChromePatch(el._ch, r);
        updateNameBox();
      } catch (error) { console.error("[nitro-xlsx] Failed to sync selection chrome:", error); }
      if (state.dragging) return;
      state.awaitFrame = true;
      origElTick();
    };
    state.syncPending = state.syncPending.then(run, run);
    return state.syncPending;
  }

  // ---- pointer handlers (capture on v, clear suppressViewer on sr bubble) ----
  v.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || !el.document) return;
    wrapDoc(el.document);
    if (window.__nxTraceOn) (window.__nxTrace ||= []).push({ k: "loader.pointerdown", t: Math.round(performance.now()), editorOpen: editorOpen(), mounted: gridEditorMounted(), opens: state.opensInFlight, commits: state.commitsInFlight });
    if (editorOpen()) return;
    // Drawing objects and overlay widgets (the validation ▾ and its list) take their own clicks.
    if (e.target && e.target.closest && e.target.closest(".xg-obj,[data-nx-ui]")) return;
    readGridMetrics();
    const h = hitTestClient(e.clientX, e.clientY);
    if (!h) return;
    if (hitsFillHandle(h.vx, h.vy)) return;

    state.localGen++;
    suppressViewer = true;
    const ctrl = (e.ctrlKey || e.metaKey) && !e.altKey;
    const shift = e.shiftKey && !ctrl;

    if (h.area === "corner") {
      state.active = { row: 0, col: 0 };
      state.anchor = { row: 0, col: 0 };
      state.ranges = [{ r0: 0, c0: 0, r1: MAX_ROW, c1: MAX_COL, kind: "all" }];
      state.anchors = [{ row: 0, col: 0 }];
      state.dragging = null;
      schedulePaint();
      return;
    }

    if (h.area === "col") {
      if (shift) {
        const ac = state.anchor.col;
        const rg = { r0: 0, c0: Math.min(ac, h.col), r1: MAX_ROW, c1: Math.max(ac, h.col), kind: "col" };
        state.ranges[state.ranges.length - 1] = rg;
      } else {
        const firstVisRow = rowAtPlaneY(state.scrollY + 1);
        const rg = { r0: 0, c0: h.col, r1: MAX_ROW, c1: h.col, kind: "col" };
        state.active = { row: firstVisRow, col: h.col };
        state.anchor = { row: 0, col: h.col };
        if (ctrl) {
          state.ranges.push(rg);
          state.anchors.push({ ...state.active });
        } else {
          state.ranges = [rg];
          state.anchors = [{ ...state.active }];
        }
      }
      state.dragging = { area: "col", pointerId: e.pointerId, ctrl, x: e.clientX, y: e.clientY };
      try { v.setPointerCapture(e.pointerId); } catch (error) { console.error("[nitro-xlsx] Failed to capture selection pointer:", error); }
      schedulePaint();
      return;
    }

    if (h.area === "row") {
      if (shift) {
        const ar = state.anchor.row;
        const rg = { r0: Math.min(ar, h.row), c0: 0, r1: Math.max(ar, h.row), c1: MAX_COL, kind: "row" };
        state.ranges[state.ranges.length - 1] = rg;
      } else {
        const firstVisCol = colAtPlaneX(state.scrollX + 1);
        const rg = { r0: h.row, c0: 0, r1: h.row, c1: MAX_COL, kind: "row" };
        state.active = { row: h.row, col: firstVisCol };
        state.anchor = { row: h.row, col: 0 };
        if (ctrl) {
          state.ranges.push(rg);
          state.anchors.push({ ...state.active });
        } else {
          state.ranges = [rg];
          state.anchors = [{ ...state.active }];
        }
      }
      state.dragging = { area: "row", pointerId: e.pointerId, ctrl, x: e.clientX, y: e.clientY };
      try { v.setPointerCapture(e.pointerId); } catch (error) { console.error("[nitro-xlsx] Failed to capture selection pointer:", error); }
      schedulePaint();
      return;
    }

    // Cell area
    if (shift) {
      const rg = expandForMerges({
        r0: Math.min(state.anchor.row, h.row),
        c0: Math.min(state.anchor.col, h.col),
        r1: Math.max(state.anchor.row, h.row),
        c1: Math.max(state.anchor.col, h.col),
        kind: "cell",
      });
      state.ranges[state.ranges.length - 1] = rg;
    } else {
      const at = cornerOf(h);
      const rg = expandForMerges({ r0: at.row, c0: at.col, r1: at.row, c1: at.col, kind: "cell" });
      state.active = { ...at };
      state.anchor = { ...at };
      if (ctrl) {
        state.ranges.push(rg);
        state.anchors.push({ ...at });
      } else {
        state.ranges = [rg];
        state.anchors = [{ ...at }];
      }
    }
    state.dragging = { area: "cell", pointerId: e.pointerId, ctrl, x: e.clientX, y: e.clientY };
    try { v.setPointerCapture(e.pointerId); } catch (error) { console.error("[nitro-xlsx] Failed to capture selection pointer:", error); }
    schedulePaint();
  }, true);

  v.addEventListener("pointermove", (e) => {
    if (!state.dragging) return;
    suppressViewer = true;
    state.dragging.x = e.clientX;
    state.dragging.y = e.clientY;
    applyPointerAt(e.clientX, e.clientY, "move");
    updateAutoScroll();
  }, true);

  const endDrag = (e) => {
    if (suppressViewer && e.type === "pointerup") {
      // Corner click also suppressed ViewerElement on pointerdown; sync to worker.
      void syncSelectionToWorker();
    }
    if (!state.dragging) return;
    suppressViewer = true;
    stopAutoScroll();
    try { v.releasePointerCapture(state.dragging.pointerId); } catch (error) { console.error("[nitro-xlsx] Failed to release selection pointer:", error); }
    state.dragging = null;
    schedulePaint();
    void syncSelectionToWorker();
  };
  v.addEventListener("pointerup", endDrag, true);
  v.addEventListener("pointercancel", endDrag, true);

  const clearSuppress = () => { suppressViewer = false; };
  sr.addEventListener("pointerdown", clearSuppress, false);
  sr.addEventListener("pointermove", clearSuppress, false);
  sr.addEventListener("pointerup", clearSuppress, false);
  sr.addEventListener("pointercancel", clearSuppress, false);

  // ---- Keyboard navigation, Delete, and Ctrl+A sync ----
  /**
   * One page along an axis, as Excel turns it: the view goes on by the lines that show in full, so the line under the last
   * one comes to the edge, and the cursor goes the same number of lines and keeps its place on the screen.
   * `rows`: true for PageDown / PageUp, false for Alt+PageDown / Alt+PageUp. Resolves to `{ step, scroll }`.
   */
  function pageStep(rows, dir) {
    const rect = (i) => {
      const q = rows ? rowRect(i) : colRect(i);
      return rows ? { at: q.top, size: q.height } : { at: q.left, size: q.width };
    };
    const max = rows ? MAX_ROW : MAX_COL;
    const frozen = rows ? state.frozenH : state.frozenW;
    const first = rows ? state.frozenRows : state.frozenCols;
    const room = Math.max(0, rows ? state.viewH - state.headerH - frozen : state.viewW - state.headerW - frozen);
    const at = (rows ? state.scrollY : state.scrollX) + frozen;
    let top = rows ? rowAtPlaneY(at + 0.5) : colAtPlaneX(at + 0.5);
    if (rect(top).at < at - 0.5 && top < max) top++; // a line cut by the edge belongs to the page before
    let fit = 0;
    for (let used = 0; ; fit++) {
      used += rect(top + fit).size;
      if (used > room + 0.5 || top + fit >= max) break;
    }
    const step = dir * Math.max(1, fit);
    const to = Math.max(first, Math.min(max, top + step));
    return { step, scroll: Math.max(0, rect(to).at - frozen) };
  }

  function moveArrow(key, shift, sideways) {
    readAhead();
    const page = key === "PageDown" || key === "PageUp" ? pageStep(!sideways, key === "PageDown" ? 1 : -1) : null;
    const step = page ? (sideways ? [0, page.step] : [page.step, 0]) : key === "ArrowLeft" ? [0, -1] : key === "ArrowRight" ? [0, 1] : key === "ArrowUp" ? [-1, 0] : [1, 0];
    if (page) scrollTo(sideways ? page.scroll : state.scrollX, sideways ? state.scrollY : page.scroll);
    const cur = state.ranges[state.ranges.length - 1] || { r0: 0, c0: 0, r1: 0, c1: 0, kind: "cell" };
    if (shift) {
      const endR = cur.r0 === state.anchor.row ? cur.r1 : cur.r0;
      const endC = cur.c0 === state.anchor.col ? cur.c1 : cur.c0;
      const nr = Math.max(state.bandRow, Math.min(MAX_ROW, endR + step[0]));
      const nc = Math.max(state.bandCol, Math.min(MAX_COL, endC + step[1]));
      state.ranges[state.ranges.length - 1] = expandForMerges({
        r0: Math.min(state.anchor.row, nr),
        c0: Math.min(state.anchor.col, nc),
        r1: Math.max(state.anchor.row, nr),
        c1: Math.max(state.anchor.col, nc),
        kind: "cell",
      });
      revealCell(nr, nc);
    } else {
      const m = mergeAt(state.active.row, state.active.col);
      const baseR = step[0] > 0 ? m.r1 : step[0] < 0 ? m.r0 : state.active.row;
      const baseC = step[1] > 0 ? m.c1 : step[1] < 0 ? m.c0 : state.active.col;
      const nr = Math.max(state.bandRow, Math.min(MAX_ROW, baseR + step[0]));
      const nc = Math.max(state.bandCol, Math.min(MAX_COL, baseC + step[1]));
      state.active = { row: nr, col: nc };
      state.anchor = { row: nr, col: nc };
      state.ranges = [expandForMerges({ r0: nr, c0: nc, r1: nr, c1: nc, kind: "cell" })];
      state.anchors = [{ row: nr, col: nc }];
      revealCell(nr, nc);
    }
    schedulePaint();
    void syncSelectionToWorker();
  }

  /**
   * The grid's metrics with the scroll offset the last key asked for, while its frame is still on the way: a held arrow
   * repeats faster than frames land, and adding each reveal to the offset drawn last ran past the cell. A frame that shows
   * the offset, a wheel, or a quarter of a second (the sheet's end stopped it short) hands back to what is drawn.
   */
  function readAhead() {
    readGridMetrics();
    const g = state.goal;
    if (!g) return;
    if ((Math.abs(g.x - state.scrollX) <= 1 && Math.abs(g.y - state.scrollY) <= 1) || g.sheet !== state.sheet || g.zoom !== state.zoom || performance.now() - g.at > 250) state.goal = null;
    else [state.scrollX, state.scrollY] = [g.x, g.y];
  }

  function revealCell(row, col) {
    readAhead();
    const cr = colRect(col), rr = rowRect(row);
    const viewColsW = Math.max(0, state.viewW - state.headerW - state.frozenW);
    const viewRowsH = Math.max(0, state.viewH - state.headerH - state.frozenH);
    let dx = 0, dy = 0;
    if (col >= state.frozenCols) {
      const x = cr.left - state.frozenW;
      if (x < state.scrollX) dx = x - state.scrollX;
      else if (x + cr.width > state.scrollX + viewColsW) dx = Math.min(x, lineUp(x + cr.width - viewColsW, false)) - state.scrollX;
    }
    if (row >= state.frozenRows) {
      const y = rr.top - state.frozenH;
      if (y < state.scrollY) dy = y - state.scrollY;
      else if (y + rr.height > state.scrollY + viewRowsH) dy = Math.min(y, lineUp(y + rr.height - viewRowsH, true)) - state.scrollY;
    }
    scrollTo(state.scrollX + dx, state.scrollY + dy);
  }

  /** The next scroll offset at or past `offset` that starts a whole row (or column): a key never leaves a cut line at the frozen edge. */
  function lineUp(offset, rows) {
    const at = offset + (rows ? state.frozenH : state.frozenW);
    let i = rows ? rowAtPlaneY(at) : colAtPlaneX(at);
    const start = (k) => (rows ? rowRect(k).top : colRect(k).left);
    if (start(i) < at - 0.5) i++;
    return start(i) - (rows ? state.frozenH : state.frozenW);
  }

  /** Scroll the view to these sheet offsets; what is drawn follows with the engine's next frame. */
  function scrollTo(x, y) {
    const dx = Math.max(0, x) - state.scrollX, dy = Math.max(0, y) - state.scrollY;
    if (dx || dy) {
      state.scrollX += dx;
      state.scrollY += dy;
      state.goal = { x: state.scrollX, y: state.scrollY, sheet: state.sheet, zoom: state.zoom, at: performance.now() };
      const doc = el.document;
      if (doc) {
        doc.pushEvent({ kind: EK.Wheel, time_ms: performance.now(), x: state.headerW + 10, y: state.headerH + 10, dx, dy });
        void origElTick();
      }
    }
  }

  async function clearRanges(ranges) {
    try {
      await clearRangesNow(ranges);
    } catch (e) {
      // Delete over a PivotTable or locked cells: nothing changed; say why in Excel's words.
      if (!(e && (e.code === "pivot_cell_read_only" || e.code === "sheet_protected"))) throw e;
      await (await import("./xlsx-pivot.js")).showPivotRefusal(el, e);
    }
  }

  async function clearRangesNow(ranges) {
    const doc = el.document;
    if (!doc || el._readonly !== false || typeof doc.applyEdit !== "function") return;
    await state.syncPending;
    const sheet = state.sheet;
    let lastPatch = null;
    for (const rg of ranges) {
      const rows = rg.r1 - rg.r0 + 1, cols = rg.c1 - rg.c0 + 1;
      if (rows * cols <= CLEAR_CAP) {
        const empty = Array.from({ length: rows }, () => Array(cols).fill(""));
        lastPatch = await doc.applyEdit(JSON.stringify({ command: "setCellBlock", sheet, row: rg.r0, col: rg.c0, rows: empty }));
      } else {
        // Large/whole-col/whole-row selection: clear up to CLEAR_CAP non-null cells reported by host-selection
        const msg = await doc._request("sa", () => doc._worker.postMessage({ type: "sa", op: "host-selection", arg: `${sheet}\t${rangeRef(rg)}` }));
        const data = JSON.parse(msg.result || "{}");
        const vals = data.values || [];
        for (let dr = 0; dr < vals.length; dr++) {
          for (let dc = 0; dc < vals[dr].length; dc++) {
            if (vals[dr][dc] !== null) {
              lastPatch = await doc.applyEdit(JSON.stringify({ command: "setCellInput", sheet, row: rg.r0 + dr, col: rg.c0 + dc, text: "" }));
            }
          }
        }
        if (data.truncated) showToast("Cleared cells within the 10,000-cell viewport cap.");
      }
    }
    if (lastPatch && el._ch) {
      try { applyChromePatch(el._ch, JSON.parse(lastPatch)); } catch (error) { console.error("[nitro-xlsx] Failed to apply cleared-selection chrome:", error); }
    }
    updateNameBox();
    doc._nxPainted = 0;
    origElTick();
  }

  sr.addEventListener("keydown", (e) => {
    if (!el.document) return;
    // Page Up / Page Down right after the Enter that ends an edit turn the page: the editor still on the screen doesn't
    // take them, and the arrows pressed after them wait for their turn.
    if (state.leaving && !e.ctrlKey && !e.metaKey && (/^Page(Up|Down)$/.test(e.key) || (state.held && !e.altKey && /^Arrow/.test(e.key)))) {
      e.preventDefault();
      e.stopPropagation();
      suppressViewer = true;
      queueMicrotask(clearSuppress);
      return afterEdit(() => moveArrow(e.key, e.shiftKey, e.altKey));
    }
    if (isEditing() || ((e.ctrlKey || e.metaKey) && opening()) || editorArrow(e)) return;
    if (e.target && e.target.classList && e.target.classList.contains("q")) return;
    // Toolbar and chrome (formula bar, name box) own their keys (roving arrows, caret movement), and so does a slicer's list.
    if (e.composedPath().some((n) => n === el._ch || (n.classList && (n.classList.contains("nx") || n.classList.contains("xg-sl-list"))) || n.tagName === "BUTTON" || (n.dataset && n.dataset.nxUi !== undefined))) return;
    wrapDoc(el.document);
    // Ctrl+arrows, Ctrl+Home/End, and Ctrl+Z/Y (which go to what they change): the viewer moves the selection itself
    // (after this handler), so read it back.
    // A jump may scroll the view (to the first unfrozen cell, or the last used one): repaint once the engine's frame lands.
    if ((e.ctrlKey || e.metaKey) && !e.altKey && (e.key.startsWith("Arrow") || e.key === "Home" || e.key === "End" || /^[zy]$/i.test(e.key))) {
      setTimeout(() => void adoptEngineSelection(true).then(() => { state.awaitFrame = true; origElTick(); }).catch((error) => console.error("[nitro-xlsx] Failed to read the engine selection:", error)), 0);
    }
    // A selected chart or slicer (#1262) takes the arrow keys: each press nudges it one pixel (one undo step) and the cell cursor stays.
    if (!e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && el._readonly === false
      && (e.key === "ArrowLeft" || e.key === "ArrowRight" || e.key === "ArrowUp" || e.key === "ArrowDown")
      && sr.querySelector(".xg-obj-sel")) {
      e.preventDefault();
      e.stopPropagation();
      el.shellAction("cmd", `chart.nudge-${e.key.slice(5).toLowerCase()}`).catch((error) => el._emitError(error));
      return;
    }
    // Alt+PageDown / Alt+PageUp: one screen right or left.
    if (!e.ctrlKey && !e.metaKey && e.altKey && (e.key === "PageDown" || e.key === "PageUp")) {
      e.preventDefault();
      e.stopPropagation();
      suppressViewer = true;
      moveArrow(e.key, e.shiftKey, true);
      queueMicrotask(clearSuppress);
      return;
    }
    if (!e.ctrlKey && !e.metaKey && !e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight" || e.key === "ArrowUp" || e.key === "ArrowDown" || e.key === "PageUp" || e.key === "PageDown")) {
      e.preventDefault();
      e.stopPropagation();
      suppressViewer = true;
      moveArrow(e.key, e.shiftKey);
      queueMicrotask(clearSuppress);
      return;
    }
    if (!e.ctrlKey && !e.metaKey && !e.altKey && (e.key === "Delete" || e.key === "Backspace")) {
      if (el._readonly === false) {
        e.preventDefault();
        e.stopPropagation();
        // A selected chart or slicer (#606) takes the key: Delete removes it, not the cells under the outline.
        if (sr.querySelector(".xg-obj-sel")) {
          el.shellAction("cmd", "chart.delete").catch((error) => el._emitError(error));
        } else void clearRanges(state.ranges);
      }
      return;
    }
    if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && (e.key === "a" || e.key === "A")) {
      e.preventDefault();
      e.stopPropagation();
      const doc = el.document;
      if (!doc || !doc._worker) return;
      doc.pushEvent({
        kind: EK.Keyboard,
        time_ms: performance.now(),
        key_id: e.key === "A" ? 6 : 5,
        code_id: 0,
        type: 0,
        ctrlKey: !!e.ctrlKey,
        metaKey: !!e.metaKey,
        shiftKey: false,
        altKey: false,
      });
      doc._events && doc._events.flushNow && doc._events.flushNow();
      void engineUi().then((r) => {
        if (r.ui && r.ui.selection) {
          adoptSingleOrMultiRef(r.ui.selection, r.ui.active);
          schedulePaint();
        }
      }).catch((error) => console.error("[nitro-xlsx] Failed to read the select-all response:", error));
    }
  }, true);
  sr.addEventListener("wheel", () => { state.goal = null; }, { capture: true, passive: true });
  sr.addEventListener("keydown", clearSuppress, false);
  sr.addEventListener("cut", (e) => {
    if (state.ranges.length > 1 && !isEditing()) {
      e.preventDefault();
      e.stopPropagation();
      showToast("That command cannot be used on multiple selections.");
    }
  }, true);

  // ---- Multi-range shellAction commands (Bold, numFmt, Clear, Copy, Cut) ----
  const origShell = el.shellAction.bind(el);
  function alignedCopyCheck(ranges) {
    if (ranges.length <= 1) return "single";
    const sameRows = ranges.every((r) => r.r0 === ranges[0].r0 && r.r1 === ranges[0].r1);
    if (sameRows) return "rows";
    const sameCols = ranges.every((r) => r.c0 === ranges[0].c0 && r.c1 === ranges[0].c1);
    if (sameCols) return "cols";
    return null;
  }

  el.shellAction = async (op, arg = "") => {
    // A click into the formula bar begins the edit in the engine. Keys typed right after it are links of the same chain, so they
    // must come after the begin (they were sent first and the begin then reset the bar to the cell's content, losing them).
    if (op === "formula-focus") state.typed = "";
    if (op === "formula-focus") return ctrlObj.chain(() => origShell(op, arg));
    await state.syncPending;
    if (op === "cmd" && arg === "home.clear-contents") {
      await clearRanges(state.ranges);
      return { ui: null };
    }
    if ((op === "copy" || (op === "cmd" && arg === "home.copy")) && state.ranges.length > 1) {
      const align = alignedCopyCheck(state.ranges);
      if (!align) {
        showToast("That command cannot be used on multiple selections.");
        return { ui: null, c: null };
      }
      // Aligned multi-range copy: fetch TSV per range and combine cleanly
      const parts = [];
      for (const rg of state.ranges) {
        await origShell("select", rangeRef(rg));
        const r = await origShell("copy");
        parts.push((r && r.c) || "");
      }
      await origShell("select", rangeRef(state.ranges[state.ranges.length - 1]));
      const text = align === "rows"
        ? parts.map((p) => p.split("\n")).reduce((acc, rows) => acc.map((line, i) => line + "\t" + (rows[i] ?? "")))
            .join("\n")
        : parts.join("\n");
      void copyText(el, text); // copy only (a multi-range cut is refused above), so nothing is lost when it fails
      el.dispatchEvent(new CustomEvent("nitro-copy", { detail: text, bubbles: true }));
      updateNameBox();
      schedulePaint();
      return { ui: null, c: text };
    }
    if (op === "cmd" && arg === "home.cut" && state.ranges.length > 1) {
      showToast("That command cannot be used on multiple selections.");
      return { ui: null };
    }
    if (op === "cmd" && state.ranges.length > 1) {
      if (STRUCT_CMDS.has(arg)) {
        showToast("That command cannot be used on multiple selections.");
        return { ui: null };
      }
      // Borders apply to every range in ONE command (one undo step): the ranges ride on the id after "@".
      if (/^home\.borders?(?!-color|-line-style)(-|$)/.test(arg)) {
        const res = await origShell("cmd", arg + "@" + state.ranges.map(rangeRef).join(","));
        if (el.document) el.document._nxPainted = 0;
        origElTick();
        updateNameBox();
        schedulePaint();
        return res;
      }
      if (FORMAT_CMDS.has(arg) || arg.startsWith("format.number:") || arg.startsWith("home.orientation=")) {
        let lastRes = { ui: null };
        for (const rg of state.ranges) {
          await origShell("select", rangeRef(rg));
          lastRes = await origShell("cmd", arg);
        }
        await origShell("select", rangeRef(state.ranges[state.ranges.length - 1]));
        if (el.document) el.document._nxPainted = 0;
        origElTick();
        updateNameBox();
        schedulePaint();
        return lastRes;
      }
    }
    const res = await origShell(op, arg);
    if (op === "cmd" && el.document) {
      el.document._nxPainted = 0;
      origElTick();
    }
    // Select Row / Select Column, Undo and Redo move the engine's selection past this overlay.
    if (op === "cmd" && /^edit\.(select-(row|column)$|undo|redo)/.test(arg)) await adoptEngineSelection(true);
    if (op === "sheet" || op === "zoom-in" || op === "zoom-out" || op === "zoom-set") {
      state.colMap.clear();
      state.rowMap.clear();
      if (op === "sheet" && res && res.ui && res.ui.selection) adoptSingleOrMultiRef(res.ui.selection, res.ui.active);
      schedulePaint();
    }
    updateNameBox();
    return res;
  };

  // Observe `.dom` replacements (scroll, zoom, edit, sheet switch) to keep overlay glued
  const onFrame = () => {
    readGridMetrics();
    if (state.awaitFrame && !state.dragging && !suppressViewer) {
      state.awaitFrame = false;
      // Rust only paints the last range; keep the overlay for multi-range selections.
      if (state.ranges.length === 1) setLive(false);
    }
    // The cell editor is the engine's, and only the engine's shade goes under it.
    if (state.live && !state.dragging && state.ranges.length === 1 && gridEditorMounted()) setLive(false);
    paintOverlayNow();
  };
  const mo = new MutationObserver(onFrame);
  mo.observe(el._r, { childList: true });
  // A frame that repaints only the overlay keeps the grid nodes, so `.dom` sees no change: it says so itself.
  el._r.addEventListener("nx-frame", onFrame);

  // Observe `.chrome` patches so Name Box keeps normalized header/multi-range refs
  // Keys the viewer handles itself (Ctrl+Home, Ctrl+arrows, a commit that moves on, ...) change the engine's selection
  // without this overlay's state: take the engine's answer, or the Name Box would be rewritten with the old cell (#729).
  /**
   * The engine's UI snapshot. The engine takes the chrome it owes the page (the formula bar of the cell the selection moved
   * to) when it answers, and sends it once: a reply read for its selection alone dropped the bar's update for good. Every
   * snapshot read goes through here so its chrome reaches the page.
   */
  async function engineUi() {
    const doc = el.document;
    const msg = await doc._request("sa", () => doc._worker.postMessage({ type: "sa", op: "ui", arg: "" }));
    const reply = JSON.parse(msg.result || "{}");
    if (el._ch && (reply.h != null || reply.hf != null)) applyChromePatch(el._ch, reply);
    return reply;
  }
  let engineSyncs = 0;
  let forcedSync = 0; // the newest forced read: a plain read started later (and likely bailing on `live`) must not cancel it
  async function adoptEngineSelection(force) {
    const doc = el.document;
    if ((state.live && !force) || state.dragging || gridEditorMounted() || !doc || !doc._worker || !doc._request) return;
    const mine = ++engineSyncs;
    if (force) forcedSync = mine;
    const gen = state.localGen;
    await state.syncPending;
    if (doc._events && doc._events.flushNow) doc._events.flushNow();
    const reply = await engineUi();
    if ((force ? mine !== forcedSync : mine !== engineSyncs) || gen !== state.localGen || (state.live && !force) || state.dragging || gridEditorMounted()) return;
    const { selection: ref, active } = reply.ui || {};
    const next = parseSelectionString(ref);
    const at = active ? parseAddr(active) : null;
    const same = next.length === state.ranges.length && next.every((r, i) => ["r0", "c0", "r1", "c1"].every((k) => r[k] === state.ranges[i][k]))
      && (!at || (at.row === state.active.row && at.col === state.active.col));
    if (next.length && !same) {
      adoptSingleOrMultiRef(ref, active);
      schedulePaint(true);
    }
    updateNameBox();
  }
  // A press on a cell while editing commits the edit and selects that cell inside the engine, past this overlay:
  // once the editor is gone, take the engine's selection so the Name Box shows the cell the outline moved to.
  sr.addEventListener("pointerdown", () => {
    if (!isEditing() && !editorOpen()) return;
    let tries = 0;
    const settle = () => {
      if (gridEditorMounted() && tries++ < 40) {
        // The press went to the engine as a pointer event; nothing repaints the grid for it, so the editor it closed
        // would stay mounted. Send the queued press and take a frame to see whether the editor is really still open.
        const doc = el.document;
        if (doc && doc._events && doc._events.flushNow) doc._events.flushNow();
        if (doc) doc._nxPainted = 0;
        origElTick();
        return void setTimeout(settle, 50);
      }
      void adoptEngineSelection(true).catch((error) => console.error("[nitro-xlsx] Failed to read the engine selection:", error));
    };
    setTimeout(settle, 50);
  }, true);
  // The formula bar names the sheet it reads. When that changes by a command (an undo of an edit on another sheet, a
  // PivotTable put on a sheet of its own), this overlay's selection belongs to the sheet left behind.
  const barSheet = () => el._ch?.querySelector(".xfb")?.dataset.sheet;
  let onSheet = barSheet();
  const chMo = new MutationObserver(() => {
    const sheet = barSheet();
    const moved = sheet !== undefined && onSheet !== undefined && sheet !== onSheet;
    if (sheet !== undefined) onSheet = sheet;
    if (isEditing()) return;
    if (moved) {
      state.colMap.clear();
      state.rowMap.clear();
    }
    updateNameBox();
    void adoptEngineSelection(moved).catch((error) => console.error("[nitro-xlsx] Failed to read the engine selection:", error));
  });
  if (el._ch) chMo.observe(el._ch, { childList: true, subtree: true });

  /**
   * Right-click (#557): what is under the pointer, with the selection moved there first unless the target is already
   * inside it (Excel's rule). Resolves once the engine has the selection; null off the grid or while a cell is edited.
   * @returns {Promise<{area:"cell"|"row"|"col"|"corner",row:number,col:number}|null>}
   */
  async function contextTarget(clientX, clientY) {
    if (isEditing() || !el.document) return null;
    readGridMetrics();
    const h = hitTestClient(clientX, clientY);
    if (!h || h.vx < 0 || h.vy < 0 || h.vx > state.viewW || h.vy > state.viewH) return null;
    const { area, row, col } = h;
    const inside = state.ranges.some((rg) => {
      if (area === "corner") return rg.kind === "all";
      if (area === "col") return rg.r0 === 0 && rg.r1 === MAX_ROW && col >= rg.c0 && col <= rg.c1;
      if (area === "row") return rg.c0 === 0 && rg.c1 === MAX_COL && row >= rg.r0 && row <= rg.r1;
      return row >= rg.r0 && row <= rg.r1 && col >= rg.c0 && col <= rg.c1;
    });
    if (!inside) {
      let rg;
      let active = { row, col };
      let anchor = { row, col };
      if (area === "corner") {
        rg = { r0: 0, c0: 0, r1: MAX_ROW, c1: MAX_COL, kind: "all" };
        active = { row: 0, col: 0 };
        anchor = { row: 0, col: 0 };
      } else if (area === "col") {
        rg = { r0: 0, c0: col, r1: MAX_ROW, c1: col, kind: "col" };
        active = { row: rowAtPlaneY(state.scrollY + 1), col };
        anchor = { row: 0, col };
      } else if (area === "row") {
        rg = { r0: row, c0: 0, r1: row, c1: MAX_COL, kind: "row" };
        active = { row, col: colAtPlaneX(state.scrollX + 1) };
        anchor = { row, col: 0 };
      } else {
        rg = expandForMerges({ r0: row, c0: col, r1: row, c1: col, kind: "cell" });
      }
      state.ranges = [rg];
      state.active = active;
      state.anchor = anchor;
      state.anchors = [{ ...active }];
      schedulePaint();
      await syncSelectionToWorker();
    }
    return { area, row, col };
  }

  const ctrlObj = {
    getRangeRefs: () => state.ranges.map(rangeRef),
    contextTarget,
    /** Screen box of the active cell's outline (where Shift+F10 opens a menu), or null. */
    activeBox: () => {
      for (const sel of [".nx-sel-active", ".xg-active", ".xg-outline"]) {
        const a = sr.querySelector(sel);
        const r = a && a.getBoundingClientRect();
        if (r && r.width) return r;
      }
      return null;
    },
    /** Address of the active cell, a merged one's upper-left. It is right before the outline has moved there. */
    activeRef: () => {
      const { row, col } = state.active;
      const rg = expandForMerges({ r0: row, c0: col, r1: row, c1: col, kind: "cell" });
      return formatAddr(rg.r0, rg.c0);
    },
    /** Kind of the last range: cell | row | col | all. */
    kind: () => state.ranges[state.ranges.length - 1].kind,
    anchorOf: (idx) => {
      const a = state.anchors[idx];
      if (a) return formatAddr(a.row, a.col);
      const rg = state.ranges[idx];
      return rg ? formatAddr(rg.r0, rg.c0) : null;
    },
    sync: () => syncSelectionToWorker(),
    /** The Name Box shows the selection's address again (after an entry was taken or refused). */
    nameBox: updateNameBox,
    toast: showToast,
    /** A Name Box / Go To / host `goTo` moved the engine's selection (and maybe the sheet and scroll): follow it. */
    afterGoto: async (res) => {
      state.localGen++;
      state.colMap.clear();
      state.rowMap.clear();
      if (res && res.ui && res.ui.selection) adoptSingleOrMultiRef(res.ui.selection, res.ui.active);
      // Go To Special names the active cell (the first match), which is not the last range's corner.
      const first = res && res.active ? parseSingleRange(res.active) : null;
      if (first) {
        state.active = { row: first.r0, col: first.c0 };
        state.anchor = { ...state.active };
      }
      state.awaitFrame = true;
      schedulePaint();
      if (el.document) el.document._nxPainted = 0;
      origElTick();
      updateNameBox();
    },
    /**
     * Selects the single cell under a client point in the overlay and the engine, and resolves once the engine has it.
     * A double-click edit uses this instead of trusting the earlier press to have synced (a press that found the editor
     * still mounted, or an engine reply adopted after it, leaves the engine on another cell). False off the cells.
     */
    selectCellAt: async (clientX, clientY) => {
      readGridMetrics();
      const h = hitTestClient(clientX, clientY);
      if (window.__nxTraceOn) (window.__nxTrace ||= []).push({ k: "loader.selectCellAt.hit", t: Math.round(performance.now()), area: h && h.area, row: h && h.row, col: h && h.col, editing: gridEditorMounted() });
      if (!h || h.area !== "cell") return false;
      const at = cornerOf(h);
      const rg = expandForMerges({ r0: at.row, c0: at.col, r1: at.row, c1: at.col, kind: "cell" });
      state.active = { ...at };
      state.anchor = { ...at };
      state.ranges = [rg];
      state.anchors = [{ ...at }];
      schedulePaint();
      await syncSelectionToWorker();
      return true;
    },
    /** Resolves once every selection sync queued so far has reached the engine. */
    settled: () => state.syncPending,
    /** Resolves once the engine answered every key so far and the grid is drawn as that left it: its scroll and an open editor can be read. */
    drawn: async () => {
      const doc = el.document;
      await state.syncPending;
      while (state.opensInFlight || state.commitsInFlight) await new Promise((ok) => requestAnimationFrame(ok));
      await state.leaving;
      if (doc && doc === el.document) await doc.tick();
    },
    /**
     * Runs `fn` as the next link of the input chain, once every earlier press, key and sync has reached the engine. Every key
     * and shell action made after this call waits for `fn` to finish, so a Name Box go-to (whose engine call may be slow)
     * is heard by the engine before the input typed or clicked after it. `fn` must not wait on the chain itself.
     */
    chain: (fn) => {
      const link = state.syncPending.then(fn);
      state.syncPending = link.then(() => {}, () => {});
      return link;
    },
    opening,
    editorArrow,
    /** The cell under a client point as `{ row, col }` (clamped into the grid), or null off the cells. */
    cellAt: (clientX, clientY) => {
      if (!readGridMetrics()) return null;
      const h = hitTestClient(clientX, clientY);
      return h && h.area === "cell" ? { row: h.row, col: h.col } : null;
    },
    /** Client box `{ left, top, right, bottom }` of a range of cells as drawn now, or null before the grid is up. */
    rangeBox: (rg) => {
      if (!readGridMetrics()) return null;
      const root = el._r && el._r.querySelector(".xg-root");
      if (!root) return null;
      const gr = root.getBoundingClientRect();
      const { headerW: hw, headerH: hh, frozenW: fw, frozenH: fh, scrollX: sx, scrollY: sy } = state;
      const c0 = colRect(rg.c0), c1 = colRect(rg.c1), r0 = rowRect(rg.r0), r1 = rowRect(rg.r1);
      return {
        left: gr.left + hw + c0.left - (c0.left < fw ? 0 : sx),
        top: gr.top + hh + r0.top - (r0.top < fh ? 0 : sy),
        right: gr.left + hw + c1.left + c1.width - (c1.left < fw ? 0 : sx),
        bottom: gr.top + hh + r1.top + r1.height - (r1.top < fh ? 0 : sy),
      };
    },
    /**
     * The selected range when a client point lies on its border (3px either side), where Excel shows the move cursor
     * and a drag moves the cells; null for any other point, the fill handle, a multiple or whole-line selection.
     */
    borderAt: (clientX, clientY) => {
      if (el._readonly !== false || state.ranges.length !== 1 || state.ranges[0].kind !== "cell") return null;
      if (!readGridMetrics()) return null;
      const h = hitTestClient(clientX, clientY);
      if (!h || h.area !== "cell" || hitsFillHandle(h.vx, h.vy)) return null;
      const rg = state.ranges[0];
      const edge = 3;
      for (const q of quadrants()) {
        if (h.vx < q.x || h.vx > q.x + q.w || h.vy < q.y || h.vy > q.y + q.h) continue;
        const b = boxInQuad(rg, q);
        const x0 = q.x + b.x0, y0 = q.y + b.y0, x1 = q.x + b.x1, y1 = q.y + b.y1;
        const outer = h.vx >= x0 - edge && h.vx <= x1 + edge && h.vy >= y0 - edge && h.vy <= y1 + edge;
        const inner = h.vx > x0 + edge && h.vx < x1 - edge && h.vy > y0 + edge && h.vy < y1 - edge;
        if (outer && !inner) return { ...rg };
      }
      return null;
    },
    /** Repaints the overlay (the marks of a cut or copy, `el._nxCut` / `el._nxCopied`, changed). */
    repaint: () => schedulePaint(true),
    onDocAttach: () => {
      if (el.document && el.document !== state.lastDoc) {
        state.lastDoc = el.document;
        wrapDoc(el.document);
        state.ranges = [{ r0: 0, c0: 0, r1: 0, c1: 0, kind: "cell" }];
        state.active = { row: 0, col: 0 };
        state.anchor = { row: 0, col: 0 };
        state.anchors = [{ row: 0, col: 0 }];
        state.colMap.clear();
        state.rowMap.clear();
        state.merges = [];
        schedulePaint(true);
      }
    },
  };
  el._nxGridSel = ctrlObj;
  ctrlObj.onDocAttach();
}
