// SPDX-License-Identifier: MIT
// Row AutoFit counts the lines a wrapped cell paints, so the engine needs the advances of the font the grid really paints
// "Calibri" in. Its built-in table is Carlito's; a machine with neither Calibri nor Carlito paints a wider fallback face and
// the cell wraps onto more lines than that table predicts. This lays the painted stack out in the page (95 ASCII advances,
// regular and bold, in CSS px, for each size from 6 to 36 pt) and hands it to the engine; the engine refuses a malformed table and the refusal reaches the
// host as `nitro-error`.
const STACK = '"Calibri", "Carlito", "Segoe UI", Arial, sans-serif'; // what view/css_font_family.rs paints Calibri in

const MIN_PT = 6;
const MAX_PT = 36;

// Laid out in the page, not measured on a canvas: at small sizes a browser may round each glyph's advance to whole pixels
// (Firefox on Linux), which a canvas at a large size and a scaled table do not show, and the cell wraps by what the page does.
function measure(root) {
  const box = document.createElement('div');
  box.style.cssText = `position:absolute;visibility:hidden;white-space:pre;left:0;top:0;font-family:${STACK}`;
  const sizes = [];
  for (let pt = MIN_PT; pt <= MAX_PT; pt++) {
    const px = (pt * 4) / 3;
    const rows = [400, 700].map((weight) => {
      const line = document.createElement('div');
      line.style.cssText = `font-size:${px}px;font-weight:${weight}`;
      for (let i = 0; i < 95; i++) {
        // inline-block ends the run: a font may join neighbours (a "<=>" ligature gives the "=" no width of its own).
        const s = document.createElement('span');
        s.style.display = 'inline-block';
        s.textContent = String.fromCharCode(0x20 + i);
        line.append(s);
      }
      box.append(line);
      return line;
    });
    sizes.push({ px, rows });
  }
  root.append(box);
  try {
    return {
      sizes: sizes.map(({ px, rows }) => ({
        px,
        regular: [...rows[0].children].map((s) => s.getBoundingClientRect().width),
        bold: [...rows[1].children].map((s) => s.getBoundingClientRect().width),
      })),
    };
  } finally {
    box.remove();
  }
}

// Font events do not cover every change of the painted font: a face built from an ArrayBuffer is loaded before it joins
// `document.fonts` and fires none, and WebKit may fire `loadingdone` before the face is applied to layout, or not at all.
// So every printable character is also kept laid out in the painted stack, out of sight, and watched: its size changes once
// the page lays text out differently, whatever caused it. The nested shadow root keeps the text out of the grid's own.
function watchPainted(root, onResize) {
  const host = document.createElement('div');
  host.style.cssText = 'position:absolute;left:0;top:0;width:0;height:0;overflow:hidden;visibility:hidden';
  host.setAttribute('aria-hidden', 'true');
  const text = String.fromCharCode(...Array.from({ length: 95 }, (_, i) => 0x20 + i));
  const probes = [400, 700].map((weight) => {
    const probe = document.createElement('span');
    probe.style.cssText = `position:absolute;white-space:pre;font:${weight} 16px ${STACK};font-variant-ligatures:none`;
    probe.textContent = text;
    return probe;
  });
  host.attachShadow({ mode: 'open' }).append(...probes);
  root.append(host);
  const observer = new ResizeObserver(onResize);
  for (const probe of probes) observer.observe(probe);
  return () => {
    observer.disconnect();
    host.remove();
  };
}

// The painted font changes after the table was measured (a web face finishing its load or being added already loaded, the
// host's own font loading in load-fonts.js), so the table is measured again and sent when it differs from the last one this
// document was given. `el._nxFontAdvancesPasses` counts finished measure passes, `el._nxFontAdvancesSends` the tables
// handed to the engine, `el._nxFontAdvancesResizes` the probe's size reports, `el._nxFontAdvancesDiffered` says whether the
// last measured table was new and `el._nxFontAdvancesBusy` that a pass is running: the tests wait on and read them.
export function attach(el) {
  if (el._nxFontAdvancesOff) return;
  const listeners = new AbortController();
  const { signal } = listeners;
  let lastSent = null; // { doc, body } of the table the engine holds
  let frame = 0;
  let busy = false;
  let again = false;
  let wrappedDoc = null;
  let unwatch = null;
  const stop = () => {
    listeners.abort();
    unwatch?.();
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
    el._nxFontAdvancesOff = null;
  };
  const pass = async () => {
    try {
      const d = el.document; // none before a document is open: the load events send it then
      if (!d) return;
      // An element that is not rendered (display:none) has no layout to measure; the probe reports when it has one.
      if (!el.getClientRects().length) return;
      const body = JSON.stringify(measure(el.shadowRoot));
      // A new document may bring a new engine (worker), which has no table yet: the last-sent table is per document.
      el._nxFontAdvancesDiffered = !(lastSent && lastSent.doc === d && lastSent.body === body);
      if (!el._nxFontAdvancesDiffered) return;
      let reply;
      if (!d._worker || typeof d._request !== 'function') reply = await d.shellAction('host-font-advances', body);
      else reply = await d._request('sa', () => d._worker.postMessage({ type: 'sa', op: 'host-font-advances', arg: body }));
      lastSent = { doc: d, body }; // a refused or failed send is not remembered: the next event tries again
      el._nxFontAdvancesSends = (el._nxFontAdvancesSends || 0) + 1;
      // Rows AutoFit before the font arrived are shown at the height its lines need: paint them (#1316).
      // The grid the AutoFit painted is older than those heights, so the tick must not keep it.
      if (reply && (reply.refit || (typeof reply.result === 'string' && JSON.parse(reply.result).refit))) {
        d._nxPainted = 0;
        await d.tick();
      }
    } catch (err) {
      el._emitError(err);
    } finally {
      el._nxFontAdvancesPasses = (el._nxFontAdvancesPasses || 0) + 1;
    }
  };
  // One pass at a time; a request that arrives during a pass runs one more after it.
  const run = async () => {
    if (busy) {
      again = true;
      return;
    }
    busy = el._nxFontAdvancesBusy = true;
    try {
      do {
        again = false;
        await pass();
      } while (again);
    } finally {
      busy = el._nxFontAdvancesBusy = false;
    }
  };
  const onOpen = () => {
    const d = el.document;
    // Disconnecting the element disposes its document: that is when the page-level listeners go.
    if (d && d !== wrappedDoc && typeof d.dispose === 'function') {
      wrappedDoc = d;
      const dispose = d.dispose;
      d.dispose = function (...args) {
        if (!el.isConnected) stop();
        return dispose.apply(this, args);
      };
    }
    run();
  };
  // Several faces finishing in a burst fire several events; they share the one pass of the next frame.
  const onFontsChanged = () => {
    if (!el.isConnected) return stop();
    if (!frame)
      frame = requestAnimationFrame(() => {
        frame = 0;
        run();
      });
  };
  for (const ev of ['nitro-load', 'nitro-first-paint']) el.addEventListener(ev, onOpen, { signal });
  document.fonts?.addEventListener('loadingdone', onFontsChanged, { signal });
  document.addEventListener('nitro-host-fonts-loaded', onFontsChanged, { signal });
  if (typeof ResizeObserver !== 'undefined')
    unwatch = watchPainted(el.shadowRoot, () => {
      el._nxFontAdvancesResizes = (el._nxFontAdvancesResizes || 0) + 1;
      onFontsChanged();
    });
  el._nxFontAdvancesOff = stop;
  onOpen();
}
