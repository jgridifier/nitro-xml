// SPDX-License-Identifier: MIT
// Row AutoFit counts the lines a wrapped cell paints, so the engine needs the advances of the font the grid really paints
// "Calibri" in. Its built-in table is Carlito's; a machine with neither Calibri nor Carlito paints a wider fallback face and
// the cell wraps onto more lines than that table predicts. This measures the painted stack once (canvas, 95 ASCII advances,
// regular and bold, in 1/2048 em) and hands it to the engine; the engine refuses a malformed table and the refusal reaches the
// host as `nitro-error`.
const STACK = '"Calibri", "Carlito", "Segoe UI", Arial, sans-serif'; // what view/css_font_family.rs paints Calibri in
const EM = 2048;

function measure() {
  const ctx = document.createElement('canvas').getContext('2d');
  if (!ctx) throw Object.assign(new Error('Cannot measure the grid font: no 2D canvas'), { code: 'measure_failed' });
  const row = (weight) => {
    ctx.font = `${weight}${EM}px ${STACK}`;
    return Array.from({ length: 95 }, (_, i) => Math.round(ctx.measureText(String.fromCharCode(0x20 + i)).width));
  };
  return { regular: row(''), bold: row('bold ') };
}

export function attach(el) {
  if (el._nxFontAdvances) return;
  el._nxFontAdvances = 1;
  const send = async () => {
    try {
      const d = el.document; // none before a document is open: the load events send it then
      if (!d) return;
      const body = JSON.stringify(measure());
      if (!d._worker || typeof d._request !== 'function') await d.shellAction('host-font-advances', body);
      else await d._request('sa', () => d._worker.postMessage({ type: 'sa', op: 'host-font-advances', arg: body }));
    } catch (err) {
      el._emitError(err);
    }
  };
  // A new document may bring a new engine (worker), so the table is sent again after every load.
  for (const ev of ['nitro-load', 'nitro-first-paint']) el.addEventListener(ev, send);
  send();
}
