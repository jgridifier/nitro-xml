// SPDX-License-Identifier: MIT
// Selection stats in the Excel status bar — issue #540. Right-click on the status bar opens Excel's "Customize Status
// Bar" tick list for the six aggregates (#1197); the choice is kept in localStorage (Excel's defaults: Average,
// Count, Sum), and every storage read and write is guarded so a blocked or full store falls back to the defaults.

/** Excel's order in the status bar and in the Customize Status Bar list. `short` is what the bar prints. */
const AGGREGATES = [
  { id: 'average', label: 'Average', short: 'Average' },
  { id: 'count', label: 'Count', short: 'Count' },
  { id: 'numerical-count', label: 'Numerical Count', short: 'Numerical Count' },
  { id: 'minimum', label: 'Minimum', short: 'Min' },
  { id: 'maximum', label: 'Maximum', short: 'Max' },
  { id: 'sum', label: 'Sum', short: 'Sum' },
];
const DEFAULT_ON = ['average', 'count', 'sum'];
const STORAGE_KEY = 'nitro-xml:xlsx-status-aggregates';

function loadEnabled() {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw === null) return new Set(DEFAULT_ON);
    const list = JSON.parse(raw);
    if (!Array.isArray(list)) throw new TypeError('stored status-bar choice is not a list');
    return new Set(list.filter((id) => AGGREGATES.some((a) => a.id === id)));
  } catch (err) {
    console.warn('xlsx-status-sum: could not read the saved status-bar choice; using the defaults', err);
    return new Set(DEFAULT_ON);
  }
}

function saveEnabled(enabled) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(AGGREGATES.filter((a) => enabled.has(a.id)).map((a) => a.id)));
  } catch (err) {
    console.warn('xlsx-status-sum: could not save the status-bar choice; it lasts until the page closes', err);
  }
}

export function mountSelStats(el, span, getChrome) {
  if (!span) return;
  let timer = 0;
  let lastKey = '';
  let watched = null;
  let edits = 0; // bumped by every edit event, so a changed cell under an unchanged selection is read again
  let reads = 0; // the newest read; an older one that finishes late is dropped
  for (const ev of ['nitro-edit', 'nitro-change']) el.addEventListener(ev, () => { edits++; schedule(); });
  let stats = null; // the last selection's numbers, or null when the bar shows nothing
  const enabled = loadEnabled();

  function render() {
    const parts = stats ? AGGREGATES.filter((a) => enabled.has(a.id) && a.id in stats.values).map((a) => `${a.short}: ${stats.values[a.id]}`) : [];
    span.textContent = parts.join('  ');
    span.hidden = parts.length === 0;
  }

  async function customize(e) {
    e.preventDefault();
    const { openMenu } = await import('./ctxmenu.js');
    openMenu({
      root: el.shadowRoot, // where the cell menu is drawn; the status bar itself may sit outside it
      x: e.clientX,
      y: e.clientY,
      label: 'Customize Status Bar',
      items: AGGREGATES.map((a) => ({
        label: a.label,
        id: `status-${a.id}`,
        checked: enabled.has(a.id),
        // Excel keeps the list open while aggregates are ticked, until a click outside or Escape.
        stay: true,
        run: () => {
          if (!enabled.delete(a.id)) enabled.add(a.id);
          saveEnabled(enabled);
          render();
        },
      })),
      onError: (err) => el._emitError(err),
    });
  }
  const bar = span.closest('.sb') || span;
  bar.addEventListener('contextmenu', (e) => {
    if (el.getAttribute('contextmenu') === 'browser') return;
    customize(e).catch((err) => el._emitError(err));
  });

  async function update() {
    const ch = getChrome();
    if (!ch) { stats = null; render(); return; }
    const nameEl = ch.querySelector('.xfb-name');
    // The box may show a defined name; the selection's address rides in data-sel (the loader's writes) or data-addr (Rust's).
    const ref = nameEl ? (nameEl.dataset.sel || nameEl.dataset.addr || nameEl.value).trim() : '';
    const tabBtn = ch.querySelector('.t button[aria-current=true]');
    const sheet = tabBtn ? (tabBtn.dataset.g | 0) : 0;
    const n = cellCount(ref);
    // The numbers depend on the cells as well as the address: an edit that leaves the selection where it is (a paste,
    // an undo, a host edit) bumps `edits`, so the same address is read again.
    const key = `${sheet}\0${ref}\0${edits}`;
    if (key === lastKey) return;
    lastKey = key;
    // Only the newest read may draw: a slower read of an older selection must not overwrite it.
    const mine = ++reads;

    if (n < 2 || n > 100000) { stats = null; render(); return; }

    const doc = el._d;
    if (!doc) { stats = null; render(); return; }

    let tsv = '';
    try {
      if (doc.handle) {
        tsv = doc.handle.cellText(sheet, ref);
      } else if (doc._request && doc._worker) {
        const msg = await doc._request('cell-text', () =>
          doc._worker.postMessage({ type: 'cell-text', sheet, range: ref })
        );
        tsv = (msg && msg.result) || '';
      } else {
        stats = null;
        render();
        return;
      }
    } catch (err) {
      console.error(`xlsx-status-sum: cell-text failed for ${sheet}!${ref}`, err);
      lastKey = ''; // read again on the next poll instead of staying blank
      if (mine === reads) { stats = null; render(); }
      return;
    }
    if (mine !== reads) return;

    // Count is Excel's: every non-empty cell. The numeric aggregates need at least one number.
    const cells = tsv.split(/[\t\n]/).filter(s => s);
    let sum = 0, min = Infinity, max = -Infinity;
    const nums = [];
    for (const c of cells) {
      const v = parseVal(c);
      if (v !== null) { sum += v; nums.push(v); if (v < min) min = v; if (v > max) max = v; }
    }
    // Excel shows nothing unless at least two cells in the selection are non-empty.
    if (cells.length < 2) { stats = null; render(); return; }
    const values = {};
    values.count = String(cells.length);
    if (nums.length) {
      values.average = fmt(sum / nums.length);
      values['numerical-count'] = String(nums.length);
      values.minimum = fmt(min);
      values.maximum = fmt(max);
      values.sum = fmt(sum);
    }
    stats = { values };
    render();
  }

  function schedule() { clearTimeout(timer); timer = setTimeout(update, 60); }

  const mo = new MutationObserver(schedule);

  function connect() {
    const c = getChrome();
    if (c && c !== watched) {
      if (watched) mo.disconnect();
      watched = c;
      mo.observe(c, { childList: true, subtree: true, characterData: true });
      c.addEventListener('nx-name-box', schedule);
    }
    if (c) schedule();
  }

  setInterval(connect, 400);
  connect();
}

function cellCount(ref) {
  const i = ref.indexOf(':');
  if (i < 0) return ref ? 1 : 0;
  const p = parseRef(ref.slice(0, i));
  const q = parseRef(ref.slice(i + 1));
  if (!p || !q) return 0;
  return (Math.abs(q.r - p.r) + 1) * (Math.abs(q.c - p.c) + 1);
}

function parseRef(s) {
  const m = /^([A-Z]+)(\d+)$/i.exec(s.trim());
  if (!m) return null;
  let c = 0;
  const col = m[1].toUpperCase();
  for (let i = 0; i < col.length; i++) c = c * 26 + col.charCodeAt(i) - 64;
  return { r: +m[2] - 1, c: c - 1 };
}

function parseVal(t) {
  t = t.trim();
  if (!t) return null;
  const n = +t;
  if (!isNaN(n)) return n;
  const f = parseFloat(t.replace(/,/g, '').replace(/^[^\d\-.]+/, ''));
  return isNaN(f) ? null : f;
}

function fmt(n) {
  return isFinite(n) ? String(parseFloat(n.toPrecision(10))) : String(n);
}
