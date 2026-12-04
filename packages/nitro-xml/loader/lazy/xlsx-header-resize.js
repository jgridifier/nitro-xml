// SPDX-License-Identifier: MIT
// Hover-resize cursor, drag-to-resize, and double-click AutoFit (column: widest value; row: default height) for xlsx column/row headers.
// Column widths are in Excel character units; row heights are in points.
// Inverse formulas match rs/crates/nitro-xml-xlsx/src/view/units.rs.

const MDW = 7; // DEFAULT_MAX_DIGIT_WIDTH
const HIT_PX = 4; // px from border to show resize cursor
const MIN_COL_PX = 2;
const MIN_ROW_PX = 2;
const POINTER_KIND = 2; // EventKind.Pointer from events.js

function pixelsToCharWidth(px) {
  return Math.ceil(Math.max(0, px) * 256 / MDW) / 256;
}

function pixelsToPoints(px) {
  return Math.round(Math.max(0, px) * 0.75 * 100) / 100;
}

const DEFAULT_ROW_PT = 15;
const CELL_PAD_PX = 8;
const AUTOFIT_MAX_CHARS = 255;

function colName(i) {
  let n = i + 1, out = '';
  while (n > 0) { const r = (n - 1) % 26; out = String.fromCharCode(65 + r) + out; n = Math.floor((n - 1) / 26); }
  return out;
}

// Width (Excel character units) that fits the widest value of a column; null width = default for empty columns.
async function autoFitWidth(el, sheet, col) {
  const label = colName(col);
  const res = await el.document.shellAction('host-selection', `${sheet}\t${label}:${label}`);
  const cell = el.shadowRoot.querySelector('.xg-c');
  const cs = cell ? getComputedStyle(cell) : null;
  const zoom = ((el.document._position && el.document._position.zoom) || 100) / 100;
  const px = cs ? parseFloat(cs.fontSize) / zoom : 14.67;
  const ctx = document.createElement('canvas').getContext('2d');
  ctx.font = `${px}px ${cs ? cs.fontFamily : 'sans-serif'}`;
  let max = 0;
  for (const row of (res && res.values) || []) {
    const v = row && row[0];
    if (v === null || v === undefined || v === '') continue;
    max = Math.max(max, ctx.measureText(String(v)).width);
  }
  if (max === 0) return null;
  return Math.min(AUTOFIT_MAX_CHARS, pixelsToCharWidth(Math.ceil(max) + CELL_PAD_PX));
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

function activeSheet(el) {
  return el.document?._position?.sheet ?? 0;
}

export function attach(el) {
  const sr = el.shadowRoot;
  if (!sr) return;

  let hover = null;  // { kind, index, edgePx } | null
  let drag = null;   // drag state | null
  let origPush = null;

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
    dropEl(d.guide);
    dropEl(d.tip);
    restorePtr();
    v.style.cursor = hover ? (hover.kind === 'col' ? 'col-resize' : 'row-resize') : '';
    try { v.releasePointerCapture(d.pointerId); } catch {}
  }

  const v = sr.querySelector('.v');
  if (!v) return;

  v.addEventListener('pointermove', (e) => {
    if (drag) {
      e.stopPropagation();
      const delta = drag.kind === 'col' ? e.clientX - drag.startClient : e.clientY - drag.startClient;
      const newPx = Math.max(drag.kind === 'col' ? MIN_COL_PX : MIN_ROW_PX, drag.startPx + delta);
      drag.curPx = newPx;
      if (drag.guide) {
        if (drag.kind === 'col') drag.guide.style.left = e.clientX + 'px';
        else drag.guide.style.top = e.clientY + 'px';
      }
      if (drag.tip) {
        const lbl = drag.kind === 'col' ? colLabel(newPx) : rowLabel(newPx);
        drag.tip.textContent = lbl;
        if (drag.kind === 'col') drag.tip.style.left = (e.clientX + 8) + 'px';
        else drag.tip.style.top = (e.clientY + 4) + 'px';
      }
      return;
    }

    const hit = colBorderHit(sr, e.clientX, e.clientY)
      || rowBorderHit(sr, e.clientX, e.clientY);
    if (hit) {
      hover = hit;
      v.style.cursor = hit.kind === 'col' ? 'col-resize' : 'row-resize';
    } else {
      hover = null;
      v.style.cursor = '';
    }
  }, { capture: true });

  // Re-test at the event's own coordinates: a stale hover must never swallow a press on a cell.
  const hitAt = (e) => colBorderHit(sr, e.clientX, e.clientY) || rowBorderHit(sr, e.clientX, e.clientY);

  v.addEventListener('pointerdown', (e) => {
    hover = hitAt(e);
    if (!hover || e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    suppressPtr();
    v.focus({ preventScroll: true });
    const startPx = initialSizePx(sr, hover);
    const isCol = hover.kind === 'col';
    const startClient = isCol ? e.clientX : e.clientY;
    const guide = makeGuide(isCol, startClient);
    const tip = makeTip(isCol, startClient, isCol ? colLabel(startPx) : rowLabel(startPx));
    drag = {
      kind: hover.kind,
      index: hover.index,
      startClient,
      startPx,
      curPx: startPx,
      guide,
      tip,
      pointerId: e.pointerId,
    };
    try { v.setPointerCapture(e.pointerId); } catch {}
  }, { capture: true });

  v.addEventListener('pointerup', async (e) => {
    if (!drag) return;
    e.stopPropagation();
    const d = drag;
    endDrag(v);
    if (!el.document) return;
    const sheet = activeSheet(el);
    const px = Math.round(d.curPx);
    if (d.kind === 'col') {
      const width = pixelsToCharWidth(px);
      await el.document.applyEdit(JSON.stringify({ command: 'setColumnWidth', sheet, cols: [d.index], width }));
    } else {
      const height = pixelsToPoints(px);
      await el.document.applyEdit(JSON.stringify({ command: 'setRowHeight', sheet, rows: [d.index], height }));
    }
    el._tick?.();
    el.dispatchEvent(new Event('pointerup')); // our capture-phase stopPropagation hides it from the dirty trackers
  }, { capture: true });

  v.addEventListener('pointercancel', (e) => {
    if (drag) { e.stopPropagation(); endDrag(v); }
  }, { capture: true });

  v.addEventListener('keydown', (e) => {
    if (drag && e.key === 'Escape') { e.stopPropagation(); endDrag(v); }
  }, { capture: true });

  v.addEventListener('dblclick', async (e) => {
    hover = hitAt(e);
    if (!hover || e.button !== 0) return;
    e.stopPropagation();
    e.preventDefault();
    if (!el.document) return;
    const sheet = activeSheet(el);
    if (hover.kind === 'col') {
      const width = await autoFitWidth(el, sheet, hover.index);
      await el.document.applyEdit(JSON.stringify({ command: 'setColumnWidth', sheet, cols: [hover.index], width }));
    } else {
      // Rows hold single-line text, so AutoFit is the default row height (15pt).
      await el.document.applyEdit(JSON.stringify({ command: 'setRowHeight', sheet, rows: [hover.index], height: DEFAULT_ROW_PT }));
    }
    el._tick?.();
    el.dispatchEvent(new Event('pointerup')); // our capture-phase stopPropagation hides it from the dirty trackers
  }, { capture: true });
}
