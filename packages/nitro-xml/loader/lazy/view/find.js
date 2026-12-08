// SPDX-License-Identifier: MIT
// Find for mode="view": a live "3 of 17" count, step with Enter / Shift+Enter, a soft highlight on every
// visible match and a stronger one on the current match. Matching ignores case and diacritics.
//   docx: the laid-out pages are searched in the DOM; the current match is scrolled to the centre.
//   xlsx: the engine's find lists display-value hits across every sheet; stepping switches sheet and selects the cell.
//   pptx: the engine's find lists slide-text hits; stepping goes to that slide and outlines the shape.
// Highlights use the CSS Custom Highlight API (no DOM is touched): `::highlight(nx-find[-cur])` in style.js.

const HL = typeof CSS !== "undefined" && !!CSS.highlights && typeof Highlight !== "undefined";
const KIND = { docx: ".dve-print-line", xlsx: ".xg-cells .xg-t", pptx: ".pptxv-para" };

/** Fold to lower case without accents; returns the folded text and, per folded unit, its offset in `s`. */
export function foldMap(s) {
  let f = "";
  const m = [];
  for (let i = 0; i < s.length; ) {
    const ch = String.fromCodePoint(s.codePointAt(i));
    const g = ch.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replace(/\s/g, " ");
    for (let k = 0; k < g.length; k++) m.push(i);
    f += g;
    i += ch.length;
  }
  m.push(s.length);
  return [f, m];
}
export const fold = (s) => foldMap(s)[0];

const colName = (c) => {
  let s = "";
  for (c++; c > 0; c = ((c - 1) / 26) | 0) s = String.fromCharCode(65 + ((c - 1) % 26)) + s;
  return s;
};
/** A Range whose text was replaced by a redraw collapses into its parent. */
const lost = (r) => r.collapsed || r.startContainer.nodeType !== 3 || !r.startContainer.isConnected;
const spot = (nodes, p, end) => {
  for (const [n, o] of nodes) if (end ? p > o && p <= o + n.data.length : p >= o && p < o + n.data.length) return [n, p - o];
};

/** Every occurrence of the folded `needle` in `unit`'s text, as live Ranges. */
function rangesIn(unit, needle) {
  const nodes = [];
  let text = "";
  const w = document.createTreeWalker(unit, NodeFilter.SHOW_TEXT);
  for (let n; (n = w.nextNode()); ) {
    nodes.push([n, text.length]);
    text += n.data;
  }
  if (!text) return [];
  const [f, m] = foldMap(text);
  const out = [];
  for (let i = f.indexOf(needle); i >= 0; i = f.indexOf(needle, i + needle.length)) {
    const a = spot(nodes, m[i], false);
    const b = spot(nodes, m[i + needle.length], true);
    if (!a || !b) continue;
    const r = new Range();
    r.setStart(a[0], a[1]);
    r.setEnd(b[0], b[1]);
    out.push(r);
  }
  return out;
}

/**
 * @param host  the shell element
 * @param fmt   "docx" | "xlsx" | "pptx"
 * @param io    { sa(op,arg), tabs(), go(g), report(e), changed(), selected() }
 */
export function createFind(host, fmt, io) {
  const unitSel = KIND[fmt];
  let needle = "";
  let items = []; // docx: {r: Range}; xlsx / pptx: the engine's {sheet,row,col}
  let idx = -1;
  let eng = 0; // the engine's own find index (xlsx steps it to scroll)
  let fresh = false; // xlsx: the engine has not navigated to the first match yet
  let seq = 0;
  let mo = null;
  let raf = 0;
  let shape = null;
  let tail = Promise.resolve(); // queries and steps run one after another: each one drives the engine
  // A failed job rejects to its own caller (run/step, reported by the view's runFind/stepFind); the catch here only keeps the chain alive.
  const queue = (fn) => (tail = tail.catch(() => { /* already reported by the failed job's caller */ }).then(fn));
  let want = 0; // docx: the page may still be laying out after a step; until this timer fires, a redraw re-centres
  let built = 0; // docx: the laid-out lines the match list was built from

  const root = () => host._r;
  const units = () => (root() ? [...root().querySelectorAll(unitSel)] : []);
  const unitRanges = (list) => list.flatMap((u) => rangesIn(u, needle));

  function clearMarks() {
    if (HL) {
      CSS.highlights.delete("nx-find");
      CSS.highlights.delete("nx-find-cur");
    }
    shape && shape.removeAttribute("data-nx-find");
    shape = null;
  }

  /** The Range of the current match, when it is on screen. */
  function currentRange() {
    const m = items[idx];
    if (!m) return null;
    if (fmt === "docx") return m.r;
    if (fmt === "xlsx") {
      const u = root().querySelector(`[data-testid="cell-${colName(m.col)}${m.row + 1}"] .xg-t`);
      return u ? rangesIn(u, needle)[0] || null : null;
    }
    const at = io.tabs().findIndex((t) => t.cur);
    const box = root().querySelector('[aria-roledescription="slide"]');
    const el = at === m.sheet && box && [...box.children][m.row];
    if (!el) return null;
    if (shape !== el) {
      shape && shape.removeAttribute("data-nx-find");
      el.setAttribute("data-nx-find", "");
      shape = el;
    }
    const k = items.slice(0, idx).filter((x) => x.sheet === m.sheet && x.row === m.row).length;
    return rangesIn(el, needle)[k] || null;
  }

  function paint() {
    raf = 0;
    if (!needle) return;
    const all = fmt === "docx" ? items.map((x) => x.r) : unitRanges(units());
    const cur = currentRange();
    if (!HL) return;
    CSS.highlights.set("nx-find", new Highlight(...all));
    if (!cur) return void CSS.highlights.delete("nx-find-cur");
    const h = new Highlight(cur);
    h.priority = 1; // above the soft highlight where they overlap
    CSS.highlights.set("nx-find-cur", h);
  }
  const schedule = () => raf || (raf = requestAnimationFrame(paint));

  /** docx: scroll the current match to the middle of the pane. */
  function centre() {
    const r = items[idx] && items[idx].r;
    if (!r || lost(r)) return;
    const a = r.getBoundingClientRect();
    const b = root().getBoundingClientRect();
    root().scrollBy({ top: a.top + a.height / 2 - (b.top + b.height / 2), left: a.right < b.left || a.left > b.right ? a.left + a.width / 2 - (b.left + b.width / 2) : 0, behavior: "instant" });
  }

  /** Bring the engine's find index to `to` (shortest way round); each step scrolls and switches sheet. */
  async function engineTo(to) {
    const n = items.length;
    const fwd = (to - eng + n) % n;
    if (fresh && fwd === 0) {
      // The engine only navigates on a step: step off and back so the first match is shown too.
      await io.sa("find-next");
      if (n > 1) await io.sa("find-prev");
    } else for (let k = fwd <= n - fwd ? fwd : n - fwd; k > 0; k--) await io.sa(fwd <= n - fwd ? "find-next" : "find-prev");
    eng = to;
    fresh = false;
  }

  async function reveal() {
    const m = items[idx];
    if (!m) return;
    const my = seq;
    if (fmt === "docx") {
      centre();
      clearTimeout(want);
      want = setTimeout(() => (want = 0), 800);
    }
    else if (fmt === "xlsx") {
      await engineTo(idx);
      if (my !== seq) return;
      await io.sa("select", `${colName(m.col)}${m.row + 1}`);
      io.selected();
    } else if (io.tabs().findIndex((t) => t.cur) !== m.sheet) await io.go(m.sheet);
    if (my === seq) schedule();
  }

  function count() {
    io.changed(items.length ? `${idx + 1} of ${items.length}` : needle ? "No results" : "", items.length);
  }

  /** Run a query (the caller debounces). An empty query clears everything. */
  const run = (q) => {
    const my = ++seq; // a newer query cancels the ones still waiting
    return queue(() => my === seq && search(q, my));
  };
  async function search(q, my) {
    needle = fold(q.trim());
    clearMarks();
    items = [];
    idx = -1;
    if (!needle) return count();
    if (fmt === "docx") {
      // The engine completes the document body for its own search; the laid-out pages then hold all of the text.
      await io.sa("find-query", q);
      // The engine completes a truncated body on this query but does not lay it out: only a frame does (find-query
      // draws none), so the lines are counted after one. Without it the count stayed on the first page's lines.
      await io.repaint();
      if (my !== seq) return;
      items = unitRanges(units()).map((r) => ({ r }));
      built = units().length;
    } else {
      await io.sa("find-query", q);
      const r = await host.shellAction("ui");
      if (my !== seq) return;
      items = (r && r.ui && r.ui.find && r.ui.find.matches) || [];
      eng = 0;
      fresh = true;
    }
    idx = items.length ? 0 : -1;
    count();
    // docx: the highlights are drawn in the same task as the count. A frame later is too late: the count is text
    // that a reader (or a check) sees at once, and the marks would still be missing then.
    if (fmt === "docx") paint();
    watch();
    await reveal();
  }

  const step = (d) =>
    queue(async () => {
      if (!items.length) return;
      idx = (idx + d + items.length) % items.length;
      count();
      await reveal();
    });

  /** Repaint when the document redraws (scroll, zoom, slide change); docx also re-finds the text it lost. */
  function watch() {
    if (mo || !root()) return;
    mo = new MutationObserver(() => {
      // Re-count when a match's line was redrawn, or when lines were added (a late layout pass). The marks follow
      // a re-count in the same task, against the new lines; other redraws repaint on the next frame.
      if (fmt === "docx" && (items.some((x) => lost(x.r)) || units().length !== built)) {
        const at = idx;
        items = unitRanges(units()).map((r) => ({ r }));
        built = units().length;
        idx = Math.min(at, items.length - 1);
        count();
        want && centre();
        paint();
        return;
      }
      schedule();
    });
    mo.observe(root(), { childList: true, subtree: true, characterData: true });
  }

  function clear() {
    seq++;
    needle = "";
    items = [];
    idx = -1;
    mo && mo.disconnect();
    mo = null;
    clearTimeout(want);
    want = 0;
    raf && cancelAnimationFrame(raf);
    raf = 0;
    clearMarks();
    count();
  }

  return { run, step, clear, get total() { return items.length; } };
}
