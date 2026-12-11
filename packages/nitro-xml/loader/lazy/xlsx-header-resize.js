// SPDX-License-Identifier: MIT
// Hover-resize cursor, drag-to-resize (to 0 hides), multi-select resize, and double-click AutoFit (column: widest
// displayed text; row: the height its content needs, fitted by the engine) for xlsx column/row headers. Attached for editable documents only.
// Column widths are in Excel character units; row heights are in points.
// Inverse formulas match rs/crates/nitro-xml-xlsx/src/view/units.rs.

import { markEdited } from "./ribbon/dirty.js";

const MDW = 7; // DEFAULT_MAX_DIGIT_WIDTH
const HIT_PX = 4; // px from border to show resize cursor
const MIN_PX = 0; // dragging to 0 hides the column/row, as in Excel
const POINTER_KIND = 2; // EventKind.Pointer from events.js
const DBL_MS = 500; // two presses on the same border within this are a double-click

function pixelsToCharWidth(px) {
  return Math.ceil(Math.max(0, px) * 256 / MDW) / 256;
}

function pixelsToPoints(px) {
  return Math.round(Math.max(0, px) * 0.75 * 100) / 100;
}

const CELL_PAD_PX = 8;
const AUTOFIT_MAX_CHARS = 255;

function hostRead(el, op, arg) {
  const d = el.document;
  if (!d._worker || typeof d._request !== 'function') return d.shellAction(op, arg);
  d._events?.flushNow?.();
  return d._request('sa', () => d._worker.postMessage({ type: 'sa', op, arg: String(arg) })).then((m) => JSON.parse(m.result || '{}'));
}

function textMeasurer(el) {
  const cell = el.shadowRoot.querySelector('.xg-c');
  const cs = cell ? getComputedStyle(cell) : null;
  const zoom = ((el.document._position && el.document._position.zoom) || 100) / 100;
  const px = cs ? parseFloat(cs.fontSize) / zoom : 14.67;
  const ctx = document.createElement('canvas').getContext('2d');
  ctx.font = `${px}px ${cs ? cs.fontFamily : 'sans-serif'}`;
  return (t) => ctx.measureText(t).width;
}

// Width (Excel character units) that fits the widest displayed text of a column; null = default (empty column).
async function autoFitWidth(el, sheet, col, measure) {
  const res = await hostRead(el, 'host-column-text', `${sheet}\t${col}`);
  let max = 0;
  for (const t of res.texts || []) for (const line of String(t).split('\n')) max = Math.max(max, measure(line));
  if (max === 0) {
    // A column that holds text must measure to a width; only a truly empty column fits to the default.
    if ((res.texts || []).some((t) => String(t).trim() !== '')) {
      throw Object.assign(new Error(`AutoFit could not measure the text in column ${col + 1}`), { code: 'measure_failed' });
    }
    return null;
  }
  return Math.min(AUTOFIT_MAX_CHARS, pixelsToCharWidth(Math.ceil(max) + CELL_PAD_PX));
}

function colIndex(label) {
  let n = 0;
  for (const ch of label.toUpperCase()) n = n * 26 + ch.charCodeAt(0) - 64;
  return n - 1;
}

// Excel resizes every selected whole column/row when the dragged one is part of the selection.
function targetLines(el, kind, index) {
  const refs = el._nxGridSel ? el._nxGridSel.getRangeRefs() : [];
  const re = kind === 'col' ? /^([A-Za-z]+):([A-Za-z]+)$/ : /^(\d+):(\d+)$/;
  const out = new Set();
  let inside = false;
  for (const ref of refs) {
    const m = re.exec(ref);
    if (!m) continue;
    const a = kind === 'col' ? colIndex(m[1]) : +m[1] - 1;
    const b = kind === 'col' ? colIndex(m[2]) : +m[2] - 1;
    const lo = Math.min(a, b), hi = Math.max(a, b);
    if (index >= lo && index <= hi) inside = true;
    for (let i = lo; i <= hi; i++) out.add(i);
  }
  return inside ? [...out].sort((x, y) => x - y) : [index];
}

function colBorderHit(shadowRoot, cx, cy) {
  const hbox = shadowRoot.querySelector('.xg-hbox-col');
  if (!hbox) return null;
  const hboxR = hbox.getBoundingClientRect();
  if (cy < hboxR.top || cy > hboxR.bottom) return null;
  for (const hd of shadowRoot.querySelectorAll('.xg-hdr-col .xg-hd')) {
    const r = hd.getBoundingClientRect();
    if (Math.abs(cx - r.right) <= HIT_PX) {
      return { kind: 'col', index: parseInt(hd.dataset.index, 10), edgePx: r.right };
    }
  }
  return null;
}

function rowBorderHit(shadowRoot, cx, cy) {
  const hbox = shadowRoot.querySelector('.xg-hbox-row');
  if (!hbox) return null;
  const hboxR = hbox.getBoundingClientRect();
  if (cx < hboxR.left || cx > hboxR.right) return null;
  for (const hd of shadowRoot.querySelectorAll('.xg-hdr-row .xg-hd')) {
    const r = hd.getBoundingClientRect();
    if (Math.abs(cy - r.bottom) <= HIT_PX) {
      return { kind: 'row', index: parseInt(hd.dataset.index, 10), edgePx: r.bottom };
    }
  }
  return null;
}

function initialSizePx(shadowRoot, hit) {
  const sel = hit.kind === 'col'
    ? `.xg-hdr-col .xg-hd[data-index="${hit.index}"]`
    : `.xg-hdr-row .xg-hd[data-index="${hit.index}"]`;
  const hd = shadowRoot.querySelector(sel);
  if (!hd) return hit.kind === 'col' ? 64 : 20;
  const r = hd.getBoundingClientRect();
  return hit.kind === 'col' ? r.width : r.height;
}

function makeGuide(isCol, clientPos) {
  const g = document.createElement('div');
  g.setAttribute('data-nitro-resize-guide', '');
  g.style.cssText = isCol
    ? `position:fixed;top:0;bottom:0;left:${clientPos}px;width:1px;background:rgba(66,133,244,.8);pointer-events:none;z-index:2147483647`
    : `position:fixed;left:0;right:0;top:${clientPos}px;height:1px;background:rgba(66,133,244,.8);pointer-events:none;z-index:2147483647`;
  document.body.appendChild(g);
  return g;
}

function makeTip(isCol, clientPos, text) {
  const t = document.createElement('div');
  t.setAttribute('data-nitro-resize-tip', '');
  t.style.cssText = isCol
    ? `position:fixed;left:${clientPos + 8}px;top:4px;background:#333;color:#fff;font:11px/1.6 system-ui,sans-serif;padding:1px 6px;border-radius:3px;pointer-events:none;z-index:2147483647;white-space:nowrap`
    : `position:fixed;left:4px;top:${clientPos + 4}px;background:#333;color:#fff;font:11px/1.6 system-ui,sans-serif;padding:1px 6px;border-radius:3px;pointer-events:none;z-index:2147483647;white-space:nowrap`;
  t.textContent = text;
  document.body.appendChild(t);
  return t;
}

function dropEl(el) { el?.parentNode?.removeChild(el); }

function colLabel(px) {
  const w = pixelsToCharWidth(Math.round(px));
  return `Width: ${w.toFixed(2)} (${Math.round(px)}px)`;
}

function rowLabel(px) {
  const pt = pixelsToPoints(Math.round(px));
  return `Height: ${pt.toFixed(2)}pt (${Math.round(px)}px)`;
}

// The grid paints sheet pixels times the zoom; the pointer and the painted header are in screen px, the file in sheet px.
function zoomFactor(el) {
  const z = el.document?._position?.zoom;
  return z > 0 ? z / 100 : 1;
}

function activeSheet(el) {
  return el.document?._position?.sheet ?? 0;
}

export function attach(el) {
  const sr = el.shadowRoot;
  if (!sr) return;

  let hover = null;  // { kind, index, edgePx } | null
  let drag = null;   // drag state | null
  let origPush = null;
  let lastPress = null; // the previous border press, to recognise a double-click without the browser's dblclick
  let autoFitAt = -Infinity; // when a press pair last ran AutoFit, so the native dblclick that follows is not a second run

  function suppressPtr() {
    if (!el.document || origPush) return;
    const real = el.document.pushEvent.bind(el.document);
    origPush = real;
    el.document.pushEvent = (ev) => { if ((ev.kind | 0) !== POINTER_KIND) real(ev); };
  }

  function restorePtr() {
    if (origPush && el.document) el.document.pushEvent = origPush;
    origPush = null;
  }

  function endDrag(v) {
    if (!drag) return;
    const d = drag;
    drag = null;
    if (hover) hover.lines = null; // the press reselected: re-snapshot on the next hover
    dropEl(d.guide);
    dropEl(d.tip);
    restorePtr();
    v.style.cursor = hover ? (hover.kind === 'col' ? 'col-resize' : 'row-resize') : '';
    if (v.hasPointerCapture(d.pointerId)) v.releasePointerCapture(d.pointerId);
  }

  const v = sr.querySelector('.v');
  if (!v) return;
  // Opening a second document attaches again to the same surface: one set of handlers, or a double-click fits twice (two undo steps).
  if (v._headerResizeBound) return;
  v._headerResizeBound = true;

  v.addEventListener('pointermove', (e) => {
    if (drag) {
      e.stopPropagation();
      const delta = drag.kind === 'col' ? e.clientX - drag.startClient : e.clientY - drag.startClient;
      const newPx = Math.max(MIN_PX, drag.startPx + delta);
      drag.curPx = newPx;
      if (drag.guide) {
        if (drag.kind === 'col') drag.guide.style.left = e.clientX + 'px';
        else drag.guide.style.top = e.clientY + 'px';
      }
      if (drag.tip) {
        const sheetPx = newPx / drag.zoom;
        const lbl = drag.kind === 'col' ? colLabel(sheetPx) : rowLabel(sheetPx);
        drag.tip.textContent = lbl;
        if (drag.kind === 'col') drag.tip.style.left = (e.clientX + 8) + 'px';
        else drag.tip.style.top = (e.clientY + 4) + 'px';
      }
      return;
    }

    const hit = colBorderHit(sr, e.clientX, e.clientY)
      || rowBorderHit(sr, e.clientX, e.clientY);
    if (hit) {
      // Snapshot the lines to resize while hovering: the selection layer reselects on the press itself.
      if (!hover || hover.kind !== hit.kind || hover.index !== hit.index || !hover.lines) hit.lines = targetLines(el, hit.kind, hit.index);
      else hit.lines = hover.lines;
      hover = hit;
      v.style.cursor = hit.kind === 'col' ? 'col-resize' : 'row-resize';
    } else {
      hover = null;
      v.style.cursor = '';
    }
  }, { capture: true });

  // Re-test at the event's own coordinates: a stale hover must never swallow a press on a cell.
  const hitAt = (e) => colBorderHit(sr, e.clientX, e.clientY) || rowBorderHit(sr, e.clientX, e.clientY);

  // The border under the event, keeping the lines snapshotted while hovering it.
  const pressHit = (e) => {
    const hit = hitAt(e);
    if (hit && hover && hover.lines && hover.kind === hit.kind && hover.index === hit.index) hit.lines = hover.lines;
    return hit;
  };

  v.addEventListener('pointerdown', (e) => {
    hover = pressHit(e);
    if (!hover || e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    suppressPtr();
    v.focus({ preventScroll: true });
    const startPx = initialSizePx(sr, hover);
    const isCol = hover.kind === 'col';
    const second = !!lastPress && lastPress.kind === hover.kind && lastPress.index === hover.index
      && e.timeStamp - lastPress.t <= DBL_MS && Math.abs(e.clientX - lastPress.x) <= HIT_PX && Math.abs(e.clientY - lastPress.y) <= HIT_PX;
    const lines = (second && lastPress.lines) || hover.lines || targetLines(el, hover.kind, hover.index);
    lastPress = second ? null : { kind: hover.kind, index: hover.index, t: e.timeStamp, x: e.clientX, y: e.clientY, lines };
    const startClient = isCol ? e.clientX : e.clientY;
    const guide = makeGuide(isCol, startClient);
    const zoom = zoomFactor(el);
    const tip = makeTip(isCol, startClient, isCol ? colLabel(startPx / zoom) : rowLabel(startPx / zoom));
    drag = {
      kind: hover.kind,
      index: hover.index,
      lines,
      second,
      startClient,
      startPx,
      zoom,
      curPx: startPx,
      guide,
      tip,
      pointerId: e.pointerId,
    };
    v.setPointerCapture(e.pointerId);
  }, { capture: true });

  async function commit(cmd) {
    if (!el.document) return;
    try {
      await el.document.applyEdit(JSON.stringify(cmd));
    } catch (err) {
      el._emitError(err);
      return;
    }
    el._tick?.();
    markEdited(el); // the host's and the frame's dirty trackers re-compare the workbook
  }

  v.addEventListener('pointerup', async (e) => {
    if (!drag) return;
    e.stopPropagation();
    const d = drag;
    endDrag(v);
    const px = Math.round(d.curPx / d.zoom); // sheet px: the file does not know the zoom
    if (px === Math.round(d.startPx / d.zoom)) {
      // A plain press is not an edit; the second press of a double-click is AutoFit. The browser's own dblclick is
      // not relied on: it is not dispatched when the header under the press is re-rendered between press and release.
      if (d.second) {
        autoFitAt = e.timeStamp;
        await autoFit(d.kind, d.lines);
      }
      return;
    }
    const sheet = activeSheet(el);
    const lines = d.lines;
    if (d.kind === 'col') await commit({ command: 'setColumnWidth', sheet, cols: lines, width: pixelsToCharWidth(px) });
    else await commit({ command: 'setRowHeight', sheet, rows: lines, height: pixelsToPoints(px) });
  }, { capture: true });

  v.addEventListener('pointercancel', (e) => {
    if (drag) { e.stopPropagation(); endDrag(v); }
  }, { capture: true });

  v.addEventListener('keydown', (e) => {
    if (drag && e.key === 'Escape') { e.stopPropagation(); endDrag(v); }
  }, { capture: true });

  async function autoFit(kind, lines) {
    if (!el.document) return;
    const sheet = activeSheet(el);
    if (kind === 'col') {
      let widths;
      try {
        const measure = textMeasurer(el);
        widths = await Promise.all(lines.map((c) => autoFitWidth(el, sheet, c, measure)));
      } catch (err) {
        el._emitError(err);
        return;
      }
      await commit({ command: 'setColumnWidth', sheet, cols: lines, widths });
    } else {
      // The engine fits each row to its tallest font and wrapped text (merged cells ignored) and makes it automatic again.
      await commit({ command: 'autoFitRowHeight', sheet, rows: lines });
    }
    if (hover) hover.lines = null;
  }

  v.addEventListener('dblclick', async (e) => {
    hover = pressHit(e);
    if (!hover || e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    if (e.timeStamp - autoFitAt <= DBL_MS) return; // the press pair already ran AutoFit
    await autoFit(hover.kind, hover.lines || targetLines(el, hover.kind, hover.index));
  }, { capture: true });

  // Home > Cells > Format > AutoFit Row Height / AutoFit Column Width (xlsx-home-cells.js) fit the selection's lines the same way.
  el._nxHeaderAutoFit = autoFit;
}
