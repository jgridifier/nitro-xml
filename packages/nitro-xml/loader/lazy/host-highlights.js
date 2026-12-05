// SPDX-License-Identifier: MIT
// Host highlights API (#620, phase 1: xlsx + format-agnostic surface).
// Lazy chunk: loaded on first highlight call so the eager loader budget stays unchanged.

const UNSUPPORTED_REASON = "not supported yet (phase 2, #620)";
const MAX_ROW = 1_048_575;
const MAX_COL = 16_383;

const STYLE =
  ".xg-overlay{position:absolute;left:0;top:0;pointer-events:none;z-index:3}" +
  ".xg-hl-layer{position:absolute;left:0;top:0;pointer-events:none}" +
  ".xg-hl{position:absolute;box-sizing:border-box;border:2px solid var(--nx-hl-color,var(--nx-highlight,#d97706));" +
  "background:color-mix(in srgb,var(--nx-hl-color,var(--nx-highlight,#d97706)) 16%,transparent);pointer-events:auto;cursor:pointer}" +
  ".xg-hl-badge{position:absolute;left:-2px;bottom:100%;max-width:160px;padding:0 5px;height:16px;" +
  'font:600 11px/16px var(--nx-font-sans,"Segoe UI",system-ui,sans-serif);color:#fff;' +
  "background:var(--nx-hl-color,var(--nx-highlight,#d97706));white-space:nowrap;overflow:hidden;" +
  "text-overflow:ellipsis;border-radius:2px 2px 2px 0;pointer-events:auto}" +
  '.xg-hl[data-badge="inside"] .xg-hl-badge{bottom:auto;top:0;left:0;border-radius:0 0 2px 0}';

function hostAction(el, op, arg = "") {
  const d = el.document;
  if (!d) return Promise.resolve({});
  if (!d._worker || typeof d._request !== "function") return Promise.resolve(d.shellAction(op, arg));
  d._events && d._events.flushNow && d._events.flushNow();
  return d
    ._request("sa", () => d._worker.postMessage({ type: "sa", op, arg: String(arg) }))
    .then((m) => JSON.parse(m.result || "{}"));
}

function getState(el) {
  if (!el._hlS) {
    el._hlS = {
      entries: [],
      boxes: [],
      bound: false,
      down: null,
      activeSheetIndex: 0,
      cacheKey: "",
      cols: new Map(),
      rows: new Map(),
    };
  }
  if (el._hl === null && el._hlS.entries.length) {
    el._hlS.entries = [];
    el._hlS.boxes = [];
  }
  return el._hlS;
}

function syncPublic(el, state) {
  el._hl = state.entries.map((e) => e.pub);
}

/** Parse column letters A..XFD -> 0..16383, or -1 if invalid. */
function colIndex(label) {
  if (!label || label.length > 3 || !/^[A-Za-z]+$/.test(label)) return -1;
  let col = 0;
  for (const ch of label.toUpperCase()) col = col * 26 + ch.charCodeAt(0) - 64;
  col -= 1;
  return col >= 0 && col <= MAX_COL ? col : -1;
}

/** Parse A1 / $A$1 -> { row, col } (0-based), or null. */
function parseCell(ref) {
  const m = /^\$?([A-Za-z]{1,3})\$?(\d{1,7})$/.exec(String(ref || "").trim());
  if (!m) return null;
  const col = colIndex(m[1]);
  const row = Number(m[2]) - 1;
  if (col < 0 || !Number.isInteger(row) || row < 0 || row > MAX_ROW) return null;
  return { row, col };
}

/** Split optional Sheet! / 'Sheet Name'! prefix from an A1/A1:B2 range string. */
export function splitSheetRange(raw) {
  const s = String(raw || "").trim();
  if (!s) return null;
  if (s.startsWith("'")) {
    let i = 1;
    let name = "";
    while (i < s.length) {
      if (s[i] === "'") {
        if (s[i + 1] === "'") {
          name += "'";
          i += 2;
          continue;
        }
        break;
      }
      name += s[i++];
    }
    if (i >= s.length || s[i] !== "'" || s[i + 1] !== "!") return null;
    const cellRef = s.slice(i + 2).trim();
    if (!name || !cellRef || cellRef.includes("!")) return null;
    return { sheetName: name, cellRef, hasExplicitSheet: true };
  }
  const bang = s.indexOf("!");
  if (bang >= 0) {
    const sheetName = s.slice(0, bang).trim();
    const cellRef = s.slice(bang + 1).trim();
    if (!sheetName || !cellRef || cellRef.includes("!")) return null;
    return { sheetName, cellRef, hasExplicitSheet: true };
  }
  return { sheetName: null, cellRef: s, hasExplicitSheet: false };
}

/** Parse "B11:B20" or "Sheet2!E14:G14" against workbook tabs. */
export function parseHighlightAddress(raw, tabs, activeTab) {
  if (typeof raw !== "string" || !raw.trim()) return { ok: false, reason: "invalid range" };
  const split = splitSheetRange(raw);
  if (!split) return { ok: false, reason: "invalid range" };

  let tab = null;
  if (split.hasExplicitSheet) {
    tab = tabs.find((t) => t.name === split.sheetName) || null;
    if (!tab) return { ok: false, reason: `unknown sheet: ${split.sheetName}` };
  } else {
    tab = activeTab || tabs[0] || null;
    if (!tab) return { ok: false, reason: "no active sheet" };
  }

  const parts = split.cellRef.split(":");
  if (parts.length > 2) return { ok: false, reason: "invalid range" };
  const p = parseCell(parts[0]);
  const q = parts.length === 1 ? p : parseCell(parts[1]);
  if (!p || !q) return { ok: false, reason: "invalid range" };

  return {
    ok: true,
    sheetIndex: tab.index,
    sheetName: tab.name,
    hasExplicitSheet: split.hasExplicitSheet,
    r0: Math.min(p.row, q.row),
    c0: Math.min(p.col, q.col),
    r1: Math.max(p.row, q.row),
    c1: Math.max(p.col, q.col),
  };
}

function dropUnsupported(list) {
  const items = Array.isArray(list) ? list : [];
  return {
    applied: [],
    dropped: items.map((item, i) => ({
      id: typeof item?.id === "string" ? item.id : String(item?.id ?? i),
      reason: UNSUPPORTED_REASON,
    })),
  };
}

function validateItem(item, index, tabs, activeTab) {
  const id = typeof item?.id === "string" ? item.id : "";
  if (!id) {
    return { ok: false, id: String(item?.id ?? index), reason: "missing id" };
  }
  const parsed = parseHighlightAddress(item.range, tabs, activeTab);
  if (!parsed.ok) {
    return { ok: false, id, reason: parsed.reason };
  }
  let color;
  if (item.color !== undefined && item.color !== null && item.color !== "") {
    if (typeof item.color !== "string" || /[;{}]/.test(item.color)) {
      return { ok: false, id, reason: "invalid color" };
    }
    color = item.color;
  }
  let label;
  if (item.label !== undefined && item.label !== null && String(item.label) !== "") {
    label = String(item.label);
  }
  const range = String(item.range).trim();
  const pub = { id, range };
  if (color !== undefined) pub.color = color;
  if (label !== undefined) pub.label = label;
  return {
    ok: true,
    entry: {
      id,
      range,
      color,
      label,
      sheetName: parsed.sheetName,
      sheetIndex: parsed.sheetIndex,
      hasExplicitSheet: parsed.hasExplicitSheet,
      r0: parsed.r0,
      c0: parsed.c0,
      r1: parsed.r1,
      c1: parsed.c1,
      pub,
    },
  };
}

function ensureStyle(el) {
  const sr = el.shadowRoot;
  if (!sr) return;
  if (!sr.querySelector("style[data-nitro-highlights]")) {
    const st = document.createElement("style");
    st.dataset.nitroHighlights = "";
    st.textContent = STYLE;
    sr.appendChild(st);
  }
}

function bindClick(el, state) {
  if (state.bound) return;
  const v = el._v || el.shadowRoot?.querySelector(".v");
  if (!v) return;
  state.bound = true;
  v.addEventListener("pointerdown", (e) => {
    state.down = { x: e.clientX, y: e.clientY, button: e.button };
  });
  v.addEventListener("click", (e) => {
    const down = state.down;
    state.down = null;
    if (!state.entries.length || !state.boxes.length) return;
    if (down && (down.button !== 0 || Math.hypot(e.clientX - down.x, e.clientY - down.y) > 5)) return;
    const x = e.clientX;
    const y = e.clientY;
    for (let i = state.boxes.length - 1; i >= 0; i--) {
      const b = state.boxes[i];
      if (!b.boxEl.isConnected || !b.qEl.isConnected) continue;
      const br = b.boxEl.getBoundingClientRect();
      const qr = b.qEl.getBoundingClientRect();
      const left = Math.max(br.left, qr.left);
      const top = Math.max(br.top, qr.top);
      const right = Math.min(br.right, qr.right);
      const bottom = Math.min(br.bottom, qr.bottom);
      if (x >= left && x <= right && y >= top && y <= bottom) {
        el.dispatchEvent(
          new CustomEvent("nitro-highlight-click", {
            detail: { id: b.id, range: b.range },
            bubbles: true,
            composed: true,
          }),
        );
        break;
      }
    }
  });
}

function parsePlaneTranslate(plane) {
  const t = plane?.style?.transform;
  if (!t) return null;
  const m = /translate3d\(\s*(-?[\d.]+)px,\s*(-?[\d.]+)px/.exec(t);
  if (!m) return null;
  return { ox: -Number(m[1]), oy: -Number(m[2]) };
}

function readAxisGeometry(root, zoom, state, sheetIndex) {
  const defaultColW = Math.max(1, Math.round((64 * zoom) / 100));
  const defaultRowH = Math.max(1, Math.round((20 * zoom) / 100));
  const cacheKey = `${sheetIndex}:${zoom}`;
  if (state.cacheKey !== cacheKey) {
    state.cacheKey = cacheKey;
    state.cols.clear();
    state.rows.clear();
  }

  const colMap = new Map();
  let minCol = null;
  let maxCol = null;
  const hdrCol = root.querySelector(".xg-hdr-col");
  if (hdrCol) {
    for (let node = hdrCol.firstElementChild; node; node = node.nextElementSibling) {
      const idx = Number(node.dataset.index);
      if (!Number.isInteger(idx)) continue;
      const left = parseFloat(node.style.left) || 0;
      const width = parseFloat(node.style.width);
      const item = { left, width: Number.isFinite(width) ? width : defaultColW };
      colMap.set(idx, item);
      state.cols.set(idx, item);
      if (minCol === null || idx < minCol) minCol = idx;
      if (maxCol === null || idx > maxCol) maxCol = idx;
    }
  }

  const rowMap = new Map();
  let minRow = null;
  let maxRow = null;
  const hdrRow = root.querySelector(".xg-hdr-row");
  if (hdrRow) {
    for (let node = hdrRow.firstElementChild; node; node = node.nextElementSibling) {
      const idx = Number(node.dataset.index);
      if (!Number.isInteger(idx)) continue;
      const top = parseFloat(node.style.top) || 0;
      const height = parseFloat(node.style.height);
      const item = { top, height: Number.isFinite(height) ? height : defaultRowH };
      rowMap.set(idx, item);
      state.rows.set(idx, item);
      if (minRow === null || idx < minRow) minRow = idx;
      if (maxRow === null || idx > maxRow) maxRow = idx;
    }
  }

  const qTop = root.querySelector(".xg-q-top");
  const frozenH = qTop ? parseFloat(qTop.style.height) || 0 : 0;

  const colStart = (c) => {
    const cur = colMap.get(c) || state.cols.get(c);
    if (cur) return cur.left;
    if (minCol !== null && c < minCol) {
      return Math.max(0, colMap.get(minCol).left - (minCol - c) * defaultColW);
    }
    if (maxCol !== null && c > maxCol) {
      const last = colMap.get(maxCol);
      return last.left + last.width + (c - maxCol - 1) * defaultColW;
    }
    return c * defaultColW;
  };
  const colEnd = (c) => {
    const cur = colMap.get(c) || state.cols.get(c);
    if (cur) return cur.left + cur.width;
    const next = colMap.get(c + 1) || state.cols.get(c + 1);
    if (next) return next.left;
    if (minCol !== null && c < minCol) {
      return Math.max(0, colMap.get(minCol).left - (minCol - c - 1) * defaultColW);
    }
    if (maxCol !== null && c > maxCol) {
      const last = colMap.get(maxCol);
      return last.left + last.width + (c - maxCol) * defaultColW;
    }
    return (c + 1) * defaultColW;
  };
  const rowStart = (r) => {
    const cur = rowMap.get(r) || state.rows.get(r);
    if (cur) return cur.top;
    if (frozenH > 0 && r * defaultRowH < frozenH) {
      return r * defaultRowH;
    }
    if (minRow !== null && r < minRow) {
      return Math.max(0, rowMap.get(minRow).top - (minRow - r) * defaultRowH);
    }
    if (maxRow !== null && r > maxRow) {
      const last = rowMap.get(maxRow);
      return last.top + last.height + (r - maxRow - 1) * defaultRowH;
    }
    return r * defaultRowH;
  };
  const rowEnd = (r) => {
    const cur = rowMap.get(r) || state.rows.get(r);
    if (cur) return cur.top + cur.height;
    const next = rowMap.get(r + 1) || state.rows.get(r + 1);
    if (next) return next.top;
    if (frozenH > 0 && r === 0 && frozenH <= defaultRowH * 1.5) {
      return frozenH;
    }
    if (frozenH > 0 && (r + 1) * defaultRowH <= frozenH) {
      return (r + 1) * defaultRowH;
    }
    if (minRow !== null && r < minRow) {
      return Math.max(0, rowMap.get(minRow).top - (minRow - r - 1) * defaultRowH);
    }
    if (maxRow !== null && r > maxRow) {
      const last = rowMap.get(maxRow);
      return last.top + last.height + (r - maxRow) * defaultRowH;
    }
    return (r + 1) * defaultRowH;
  };

  return { colStart, colEnd, rowStart, rowEnd, defaultColW, defaultRowH, frozenH };
}

export function paintHighlights(el) {
  if (!el || el.localName !== "nitro-xlsx") return;
  const state = getState(el);
  const sr = el.shadowRoot;
  if (!sr) return;
  ensureStyle(el);
  const root = sr.querySelector(".xg-root");
  if (!root) {
    state.boxes = [];
    return;
  }

  for (const old of root.querySelectorAll(".xg-hl-layer")) old.remove();
  state.boxes = [];
  if (!state.entries.length) return;

  const pos = el.document?._position;
  const activeSheet = pos && typeof pos.sheet === "number" ? pos.sheet : state.activeSheetIndex;
  state.activeSheetIndex = activeSheet;
  const activeEntries = state.entries.filter((e) => e.sheetIndex === activeSheet);
  if (!activeEntries.length) return;

  const zoom = (pos && Number.isFinite(pos.zoom) ? pos.zoom : 100) || 100;
  const scrollLeft = (pos && Number.isFinite(pos.scrollLeft) ? pos.scrollLeft : 0) || 0;
  const scrollTop = (pos && Number.isFinite(pos.scrollTop) ? pos.scrollTop : 0) || 0;
  const axis = readAxisGeometry(root, zoom, state, activeSheet);

  const items = activeEntries.map((entry) => {
    const x0 = axis.colStart(entry.c0);
    const x1 = axis.colEnd(entry.c1);
    const y0 = axis.rowStart(entry.r0);
    const y1 = axis.rowEnd(entry.r1);
    return {
      entry,
      left: x0 - 1,
      top: y0 - 1,
      width: Math.max(1, x1 - x0 + 1),
      height: Math.max(1, y1 - y0 + 1),
    };
  });

  const qMain = root.querySelector(".xg-q-main");
  const qTop = root.querySelector(".xg-q-top");
  const freezeV = root.querySelector(".xg-freeze-v");
  const headerW = qMain ? parseFloat(qMain.style.left) || 0 : 0;
  const frozenW = freezeV ? Math.max(0, (parseFloat(freezeV.style.left) || 0) + 1 - headerW) : 0;

  const quadrants = [];
  if (qMain) {
    const plane = qMain.querySelector(".xg-plane");
    const tr = parsePlaneTranslate(plane);
    quadrants.push({
      qEl: qMain,
      overlay: qMain.querySelector(".xg-overlay"),
      ox: tr ? tr.ox : frozenW + scrollLeft,
      oy: tr ? tr.oy : axis.frozenH + scrollTop,
      w: parseFloat(qMain.style.width) || qMain.clientWidth || 0,
      h: parseFloat(qMain.style.height) || qMain.clientHeight || 0,
    });
  }
  if (qTop) {
    const plane = qTop.querySelector(".xg-plane");
    const tr = parsePlaneTranslate(plane);
    quadrants.push({
      qEl: qTop,
      overlay: qTop.querySelector(".xg-overlay"),
      ox: tr ? tr.ox : scrollLeft,
      oy: tr ? tr.oy : 0,
      w: parseFloat(qTop.style.width) || qTop.clientWidth || 0,
      h: parseFloat(qTop.style.height) || qTop.clientHeight || 0,
    });
  }

  for (const q of quadrants) {
    if (!q.overlay || q.w <= 0 || q.h <= 0) continue;
    const frag = document.createDocumentFragment();
    let count = 0;
    for (const it of items) {
      if (
        it.left + it.width <= q.ox ||
        it.left >= q.ox + q.w ||
        it.top + it.height <= q.oy ||
        it.top >= q.oy + q.h
      ) {
        continue;
      }
      const box = document.createElement("div");
      box.className = "xg-hl";
      box.dataset.hlId = it.entry.id;
      box.dataset.hlRange = it.entry.range;
      box.style.left = it.left + "px";
      box.style.top = it.top + "px";
      box.style.width = it.width + "px";
      box.style.height = it.height + "px";
      if (it.entry.color) box.style.setProperty("--nx-hl-color", it.entry.color);
      if (it.entry.label !== undefined) {
        if (it.top - q.oy < 16) box.dataset.badge = "inside";
        const badge = document.createElement("span");
        badge.className = "xg-hl-badge";
        badge.textContent = it.entry.label;
        box.appendChild(badge);
      }
      frag.appendChild(box);
      state.boxes.push({ id: it.entry.id, range: it.entry.range, boxEl: box, qEl: q.qEl });
      count++;
    }
    if (count > 0) {
      const layer = document.createElement("div");
      layer.className = "xg-hl-layer";
      layer.appendChild(frag);
      q.overlay.prepend(layer);
    }
  }
}

async function applyList(el, list, replace) {
  if (el.localName !== "nitro-xlsx") return dropUnsupported(list);
  const items = Array.isArray(list) ? list : [];
  if (!el.document) {
    return {
      applied: [],
      dropped: items.map((item, i) => ({
        id: typeof item?.id === "string" ? item.id : String(item?.id ?? i),
        reason: "no document",
      })),
    };
  }
  const r = await hostAction(el, "ui");
  const ui = (r && r.ui) || {};
  const tabs = ui.tabs || [];
  const activeTab = tabs.find((t) => t.active) || tabs[0] || null;
  const state = getState(el);
  if (activeTab) state.activeSheetIndex = activeTab.index;

  const applied = [];
  const dropped = [];
  const nextEntries = replace ? [] : state.entries.slice();
  const byId = new Map();
  nextEntries.forEach((e, idx) => byId.set(e.id, idx));

  for (let i = 0; i < items.length; i++) {
    const res = validateItem(items[i], i, tabs, activeTab);
    if (!res.ok) {
      dropped.push({ id: res.id, reason: res.reason });
      continue;
    }
    const e = res.entry;
    if (byId.has(e.id)) {
      nextEntries[byId.get(e.id)] = e;
    } else {
      byId.set(e.id, nextEntries.length);
      nextEntries.push(e);
    }
    applied.push(e.id);
  }

  state.entries = nextEntries;
  syncPublic(el, state);
  el.document._hlPaint = () => paintHighlights(el);
  bindClick(el, state);
  paintHighlights(el);
  return { applied, dropped };
}

export async function setHighlights(el, list) {
  return applyList(el, list, true);
}

export async function addHighlights(el, list) {
  return applyList(el, list, false);
}

export async function removeHighlight(el, id) {
  if (el.localName !== "nitro-xlsx") return false;
  const state = getState(el);
  const idx = state.entries.findIndex((e) => e.id === id);
  if (idx < 0) return false;
  state.entries.splice(idx, 1);
  syncPublic(el, state);
  paintHighlights(el);
  return true;
}

export async function clearHighlights(el) {
  if (el.localName !== "nitro-xlsx") return;
  const state = getState(el);
  state.entries = [];
  state.boxes = [];
  syncPublic(el, state);
  paintHighlights(el);
}

export async function revealHighlight(el, id) {
  if (el.localName !== "nitro-xlsx" || !el.document) return false;
  const state = getState(el);
  const entry = state.entries.find((e) => e.id === id);
  if (!entry) return false;

  const pos = el.getPosition();
  if (pos.sheet !== entry.sheetIndex) {
    await el.setPosition({ sheet: entry.sheetIndex });
  }

  for (let attempt = 0; attempt < 3; attempt++) {
    const root = el.shadowRoot?.querySelector(".xg-root");
    if (!root) break;
    const cur = el.getPosition();
    const zoom = (cur.zoom || 100);
    const axis = readAxisGeometry(root, zoom, state, entry.sheetIndex);
    const qMain = root.querySelector(".xg-q-main");
    const freezeV = root.querySelector(".xg-freeze-v");
    const headerW = qMain ? parseFloat(qMain.style.left) || 0 : 0;
    const frozenW = freezeV ? Math.max(0, (parseFloat(freezeV.style.left) || 0) + 1 - headerW) : 0;
    const cellsW = qMain ? parseFloat(qMain.style.width) || qMain.clientWidth || 0 : 0;
    const mainH = qMain ? parseFloat(qMain.style.height) || qMain.clientHeight || 0 : 0;
    const viewW = Math.max(1, cellsW - frozenW);
    const viewH = Math.max(1, mainH);

    let nextLeft = Math.max(0, cur.scrollLeft || 0);
    let nextTop = Math.max(0, cur.scrollTop || 0);

    const x0 = axis.colStart(entry.c0);
    const x1 = axis.colEnd(entry.c1);
    if (x0 >= frozenW) {
      const rx = x0 - frozenW;
      const rw = Math.min(x1 - x0, viewW);
      if (rx < nextLeft) nextLeft = rx;
      else if (rx + rw > nextLeft + viewW) nextLeft = Math.max(0, Math.min(rx, rx + rw - viewW));
    }

    const y0 = axis.rowStart(entry.r0);
    const y1 = axis.rowEnd(entry.r1);
    if (y0 >= axis.frozenH) {
      const ry = y0 - axis.frozenH;
      const rh = Math.min(y1 - y0, viewH);
      if (ry < nextTop) nextTop = ry;
      else if (ry + rh > nextTop + viewH) nextTop = Math.max(0, Math.min(ry, ry + rh - viewH));
    }

    if (Math.round(nextLeft) === Math.round(cur.scrollLeft || 0) && Math.round(nextTop) === Math.round(cur.scrollTop || 0)) {
      break;
    }
    await el.setPosition({ scrollLeft: Math.round(nextLeft), scrollTop: Math.round(nextTop) });
  }

  paintHighlights(el);
  return true;
}

export async function onReload(el) {
  if (el.localName !== "nitro-xlsx" || !el.document) return;
  const state = getState(el);
  if (!state.entries.length) return;
  const r = await hostAction(el, "ui");
  const ui = (r && r.ui) || {};
  const tabs = ui.tabs || [];
  const kept = [];
  for (const e of state.entries) {
    const tab = tabs.find((t) => t.name === e.sheetName) || (!e.hasExplicitSheet ? tabs.find((t) => t.index === e.sheetIndex) : null);
    if (!tab) continue;
    kept.push({
      ...e,
      sheetIndex: tab.index,
      sheetName: tab.name,
    });
  }
  state.entries = kept;
  state.cols.clear();
  state.rows.clear();
  syncPublic(el, state);
  el.document._hlPaint = () => paintHighlights(el);
  bindClick(el, state);
  paintHighlights(el);
}
