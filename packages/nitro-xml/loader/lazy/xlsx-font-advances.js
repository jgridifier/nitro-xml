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

export function attach(el) {
  if (el._nxFontAdvances) return;
  el._nxFontAdvances = 1;
  const send = async () => {
    try {
      const d = el.document; // none before a document is open: the load events send it then
      if (!d) return;
      // An element that is not rendered (display:none) has no layout to measure: the next load event tries again.
      const body = JSON.stringify(measure(el.shadowRoot));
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
