// SPDX-License-Identifier: MIT
// Excel's mode indicator at the left of the status bar: Ready, Enter (typing replaced the cell), Edit (F2, a double click,
// the formula bar) and Point (a formula whose caret sits on the reference a click or arrow just inserted). The engine states
// the mode on the formula bar (`.xfb[data-mode]`, from the cell editor); this only mirrors it, writing the text when the mode
// changes so the polite live region announces a change and nothing else.

const MODES = new Set(['Ready', 'Enter', 'Edit', 'Point']);
const SYNC_EVENTS = ['nx-chrome', 'nitro-load', 'nitro-parse-complete', 'nitro-first-paint'];

export function mountStatusMode(el, span, getChrome, signal) {
  if (!span || signal?.aborted) return;
  let watched = null;
  let refused = '';
  const mo = new MutationObserver(sync);

  function sync() {
    const chrome = getChrome();
    if (chrome && chrome !== watched) {
      mo.disconnect();
      watched = chrome;
      mo.observe(chrome, { childList: true, subtree: true, attributes: true, attributeFilter: ['data-mode'] });
    }
    const bar = chrome ? chrome.querySelector('.xfb') : null;
    // No formula bar (not mounted yet, or a read-only document): nothing is being edited.
    const mode = bar ? bar.dataset.mode : 'Ready';
    if (!MODES.has(mode)) {
      // An engine that names no mode (or a new one) is a bug to report once, not a state to paper over.
      if (refused !== String(mode)) {
        refused = String(mode);
        el._emitError(Object.assign(new Error(`The status bar cannot show the editing mode "${mode}"`), { code: 'status_mode' }));
      }
      return;
    }
    if (span.textContent !== mode) span.textContent = mode;
  }

  for (const ev of SYNC_EVENTS) el.addEventListener(ev, sync, { signal });
  signal?.addEventListener('abort', () => mo.disconnect());
  sync();
}
