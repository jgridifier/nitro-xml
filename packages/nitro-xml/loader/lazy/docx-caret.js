// SPDX-License-Identifier: MIT
/**
 * Docx caret + selection (lazy; off the eager budget): pointer hit-test, blinking caret overlay,
 * geometry-based keys (Up/Down/Home/End), and visible text-range selection (#561).
 *
 * Blocks carry `data-bid`; a paragraph split across pages has several blocks with the same id.
 * Rendered text can start with a list label the model does not have, so positions are exchanged
 * as (chars before, rendered total) and Rust subtracts the difference from the model length.
 *
 * Selection state is exposed on the element as `el._nxSel = { anchorK, text }` so s.js can
 * assemble the getSelection() payload without re-reading the DOM.
 */
import { announceCaret, NAV_KEYS } from "./sr-docx.js";
import { linesNear } from "./docx-pages.js";
import { copyOrCut } from "./clipboard-copy.js";
import { frameOf, isFrameBox } from "./frame-scope.js";
import { keyTurns } from "./key-turns.js";

const STYLE =
  ".nxc{position:absolute;z-index:5;pointer-events:none;width:1.5px;margin-left:-.75px;background:var(--nx-caret,#000);" +
  "animation:nxcb 1.06s steps(1) infinite;display:none}@keyframes nxcb{50%{opacity:0}}" +
  ".nxh{position:absolute;z-index:4;pointer-events:none;top:0;left:0;width:100%;height:100%;overflow:hidden}" +
  ".nxh-r{position:absolute;background:rgba(0,120,215,.35)}";

const CARET_KEYS = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End"];
/** The Home tab acts on the selected text or its paragraphs; the clipboard has its own path. */
const isHomeCmd = (id) => /^(home\.(?!cut$|copy$|paste(?:-text)?$|find$|replace$)|bold$|italic$|underline$|strike$|insert\.link=|tabledesign\.|tablelayout\.)/.test(id);
/** One that can take the selected paragraphs away or move them: the engine places the caret, and the selection goes. */
const isTableShape = (id) => /^tablelayout\.(merge|split|split-table|to-text|sort|delete-\w+|(row|col)-\w+)(=|$)/.test(id);

export function attach(el) {
  if (el._nxc) return;
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  const dom = sr && sr.querySelector(".dom");
  if (!v || !dom) return;
  el._nxc = 1;
  const listeners = new AbortController();
  const listen = (target, type, fn, opts = {}) => target.addEventListener(type, fn, { ...(typeof opts === 'boolean' ? {capture:opts} : opts), signal:listeners.signal });
  const originalAction = el.shellAction;

  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const bar = document.createElement("div");
  bar.className = "nxc";
  bar.part = "caret";
  v.appendChild(bar);
  const hl = document.createElement("div");
  hl.className = "nxh";
  v.appendChild(hl);

  let caret = null; // { bid, shown } shown = rendered chars before the caret in the block
  let anchor = null; // { bid, shown } - null = collapsed/no selection; same as caret = collapsed
  let caretK = null; // [bid, chars, model] from most recent Rust caret response
  let anchorK = null; // [bid, chars, model] when anchor was last synced
  let labelled = 0; // characters of the caret paragraph's list number, painted before its text
  let caretRuns = null; // [len0, ...] code-point run lengths for caretK paragraph
  let anchorRuns = null; // [len0, ...] code-point run lengths for anchorK paragraph
  let syncSeq = 0; // generation counter; stale async caret responses are discarded
  let lastDownAt = 0;
  let lastDownX = 0;
  let lastDownY = 0;
  let clickCount = 0;
  let lineStart = false;
  // The caret was put past the end of a wrapped line (End, a click in the margin): it stands after the space the line
  // breaks at, which is also where the next line starts, and is drawn at the end of its own line.
  let lineEnd = false;
  let goalX = null;
  let reveal = false;

  /** A tab is painted as an empty span as wide as it reaches, or as its leader (a contents line's dots). */
  const isTab = (s) => s.classList.contains("dve-print-leader") || (s.dataset.run !== undefined && !s.firstElementChild && !s.textContent);
  const spanText = (s) => (isTab(s) ? "\t" : s.firstChild && s.firstChild.nodeType === 3 ? s.firstChild.data : "");
  const cpLen = (s) => {
    let n = 0;
    for (const _ of s) n++;
    return n;
  };
  // Typing in headers and footers (docx-story.js, its own chunk). While one is open the caret stays in it.
  let story = null;
  const scope = () => story && story.root();
  /** Every text line (document-wide navigation) or, by default, only those on pages near the viewport. */
  const linesOf = (all) => {
    const own = scope();
    return own || all ? Array.from((own || dom).querySelectorAll(".dve-print-line")).filter((l) => l.closest("[data-bid]")) : linesNear(dom);
  };
  /** Blocks of one paragraph in document order. One pass over the blocks serves every lookup until the DOM changes. */
  let blockMap = null;
  const blocksOf = (bid) => {
    if (!blockMap) {
      blockMap = new Map();
      for (const b of dom.querySelectorAll("[data-bid]")) {
        const list = blockMap.get(b.dataset.bid);
        if (list) list.push(b);
        else blockMap.set(b.dataset.bid, [b]);
      }
    }
    return blockMap.get(bid) || [];
  };
  const spansOf = (line) => Array.from(line.children).filter((c) => c.tagName === "SPAN" && spanText(c));
  /**
   * Rendered spans of a paragraph in order, with cumulative char starts. A wrapped line's `data-trail` counts
   * the source spaces it breaks at, which are not painted: they are counted here so positions after a wrap
   * line up with the model (#1044). A position inside that gap reads as the end of the wrapped line. `data-brk` marks a
   * line that ends at a break typed into the text, which is a character of its own. `tail` is both, as text.
   */
  const shownIndex = (bid) => {
    let acc = 0;
    const list = [];
    for (const b of blocksOf(bid)) {
      for (const line of b.querySelectorAll(".dve-print-line")) {
        const before = list.length;
        for (const s of line.children) {
          if (s.tagName !== "SPAN") continue;
          const t = spanText(s);
          if (!t) continue;
          const n = cpLen(t);
          list.push({ s, start: acc, n });
          acc += n;
        }
        // An empty line after a break: the caret can stand on it.
        if (acc && list.length === before) list.push({ s: line, start: acc, n: 0 });
        const tail = " ".repeat(Number(line.dataset.trail) || 0) + (line.dataset.brk === undefined ? "" : "\n");
        if (tail && list.length) list[list.length - 1].tail = tail;
        acc += tail.length;
      }
    }
    return { list, total: acc };
  };
  /** The box of a tab: as wide as it reaches and as tall as the text beside it (its own span is empty). */
  const tabRect = (span) => {
    const { left, right } = span.getBoundingClientRect();
    let by = span.previousElementSibling;
    while (by && (by.tagName !== "SPAN" || isTab(by) || !spanText(by))) by = by.previousElementSibling;
    if (!by) for (by = span.nextElementSibling; by && (by.tagName !== "SPAN" || isTab(by) || !spanText(by)); ) by = by.nextElementSibling;
    const { top, bottom } = (by || span.parentNode).getBoundingClientRect();
    return { left, right, top, bottom };
  };
  /** Client rect of the boundary before code point `ci` of a span (after the last one when ci == n). */
  const boundaryRect = (span, ci) => {
    if (isTab(span)) {
      const b = tabRect(span);
      return { x: ci ? b.right : b.left, top: b.top, h: b.bottom - b.top };
    }
    const node = span.firstChild;
    if (span.classList.contains("dve-print-line")) {
      const b = span.getBoundingClientRect();
      return { x: b.left, top: b.top, h: b.height };
    }
    const cps = Array.from(node.data);
    let u = 0;
    for (let i = 0; i < Math.min(ci, cps.length); i++) u += cps[i].length;
    const r = document.createRange();
    if (ci < cps.length) {
      r.setStart(node, u);
      r.setEnd(node, u + cps[ci].length);
      const b = r.getBoundingClientRect();
      return { x: b.left, top: b.top, h: b.height };
    }
    r.setStart(node, Math.max(0, u - (cps[cps.length - 1] || "").length));
    r.setEnd(node, u);
    const b = r.getBoundingClientRect();
    return { x: b.right, top: b.top, h: b.height };
  };

  let ruler = null;
  /** The width on screen of a space in the span's font; `h` is the height its text is drawn at (the page can be zoomed). */
  const spaceWidth = (span, h) => {
    const cs = getComputedStyle(span);
    ruler ||= document.createElement("canvas").getContext("2d");
    ruler.font = `${cs.fontStyle} ${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
    return ruler.measureText(" ").width * (h / span.offsetHeight || 1);
  };

  /** Ordered unique block ids currently in the DOM. */
  const domBids = () => {
    const bids = [];
    const seen = new Set();
    for (const node of (scope() || dom).querySelectorAll("[data-bid]")) {
      const id = node.dataset.bid;
      if (!seen.has(id)) { seen.add(id); bids.push(id); }
    }
    return bids;
  };

  /** Compare two (bid, shown) positions by DOM order. Returns negative/0/positive. */
  const posCompare = (a, b) => {
    if (a.bid === b.bid) return a.shown - b.shown;
    const bids = domBids();
    return bids.indexOf(a.bid) - bids.indexOf(b.bid);
  };

  /** Convert code-point offset in s to UTF-16 offset. */
  const cpToUtf16 = (s, cpOff) => {
    let u = 0;
    for (let cps = 0; cps < cpOff && u < s.length; cps++) {
      const cp = s.codePointAt(u);
      u += cp > 0xffff ? 2 : 1;
    }
    return u;
  };

  /** Extract selected text across paragraphs using DOM order (paragraphs joined by '\n'). */
  const selText = () => {
    if (!anchor || !caret) return "";
    if (anchor.bid === caret.bid && anchor.shown === caret.shown) return "";
    const cmp = posCompare(anchor, caret);
    const [from, to] = cmp <= 0 ? [anchor, caret] : [caret, anchor];
    const bids = domBids();
    const i0 = bids.indexOf(from.bid);
    const i1 = bids.indexOf(to.bid);
    if (i0 < 0 || i1 < 0) return "";
    const parts = [];
    for (let i = i0; i <= i1; i++) {
      const bid = bids[i];
      const { list, total } = shownIndex(bid);
      const pStart = bid === from.bid ? from.shown : 0;
      const pEnd = bid === to.bid ? to.shown : total;
      let chunk = "";
      for (const e of list) {
        const t = spanText(e.s) + (e.tail || "");
        const s0 = cpToUtf16(t, Math.max(0, pStart - e.start));
        const s1 = cpToUtf16(t, Math.max(0, pEnd - e.start));
        chunk += t.slice(s0, s1);
      }
      parts.push(chunk);
    }
    return parts.join("\n");
  };

  /** Update el._nxSel for s.js. */
  const updateSel = () => {
    if (!anchor || !caret || (anchor.bid === caret.bid && anchor.shown === caret.shown)) {
      el._nxSel = null;
      return;
    }
    el._nxSel = { anchorK, caretK, anchorRuns, caretRuns, text: selText() };
  };

  /** Build the sel-delete arg string "bid1:shown1:total1:bid2:shown2:total2". */
  const selArg = () => {
    if (!anchor || !caret) return null;
    if (anchor.bid === caret.bid && anchor.shown === caret.shown) return null;
    const { total: at } = shownIndex(anchor.bid);
    const { total: ct } = shownIndex(caret.bid);
    return `${anchor.bid}:${anchor.shown}:${at}:${caret.bid}:${caret.shown}:${ct}`;
  };

  /** What a new comment anchors to: the selection, else the caret (the engine takes the word there). */
  el._nxSelectionArg = () => {
    const sa = selArg();
    if (sa) return { selection: sa };
    if (!caret) return null;
    return { caret: `${caret.bid}:${caret.shown}:${shownIndex(caret.bid).total}` };
  };

  /** Select from the start of rendered span `first` to the end of span `last` (comment ranges). */
  el._nxSelectSpans = async (first, last) => {
    const pos = (span, atEnd) => {
      const bid = span.closest("[data-bid]").dataset.bid;
      const { list, total } = shownIndex(bid);
      const e = list.find((x) => x.s === span);
      return { bid, shown: e ? (atEnd ? e.start + e.n : e.start) : 0, total, lineStart: false };
    };
    const a = pos(first, false);
    const c = pos(last, true);
    const ra = await el.shellAction("docx-caret", `${a.bid}:${a.shown}:${a.total}`);
    anchor = { bid: a.bid, shown: a.shown };
    anchorK = (ra && ra.k) || null;
    anchorRuns = (ra && ra.runs) || null;
    await commit(c);
    updateSel();
    drawHighlights();
  };

  /** After a repaint that can have put a list number before the text or taken it away: put the selection's ends back. */
  const rehold = () => {
    for (const p of [anchor, caret]) {
      const total = p && p.after !== undefined ? shownIndex(p.bid).total : 0;
      if (total) p.shown = Math.max(0, total - p.after);
    }
  };

  /** Clear selection, keeping just the caret. */
  const clearSel = () => {
    anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
    drawHighlights();
  };

  /** Merge text-node rects on the same visual line so multi-span lines get one even highlight. */
  const mergeLineRects = (rects) => {
    const sorted = [...rects].sort((a, b) => a.left - b.left);
    const merged = [];
    for (const r of sorted) {
      const last = merged[merged.length - 1];
      if (last && r.left <= last.right + 2 && last.left <= r.right + 2) {
        last.left = Math.min(last.left, r.left);
        last.top = Math.min(last.top, r.top);
        last.right = Math.max(last.right, r.right);
        last.bottom = Math.max(last.bottom, r.bottom);
      } else {
        merged.push({ left: r.left, top: r.top, right: r.right, bottom: r.bottom });
      }
    }
    return merged;
  };

  /** Draw one even highlight rect per visual line between anchor and caret. */
  const drawHighlights = () => {
    hl.textContent = "";
    if (!anchor || !caret) return;
    if (anchor.bid === caret.bid && anchor.shown === caret.shown) return;
    const cmp = posCompare(anchor, caret);
    const [from, to] = cmp <= 0 ? [anchor, caret] : [caret, anchor];
    const bids = domBids();
    const i0 = bids.indexOf(from.bid);
    const i1 = bids.indexOf(to.bid);
    if (i0 < 0 || i1 < 0) return;
    const vr = v.getBoundingClientRect();
    for (let i = i0; i <= i1; i++) {
      const bid = bids[i];
      const { list, total } = shownIndex(bid);
      const pStart = bid === from.bid ? from.shown : 0;
      const pEnd = bid === to.bid ? to.shown : total;
      if (pStart >= pEnd) continue;
      // Group overlapping text-node rects per .dve-print-line to avoid duplicate/overlapping boxes.
      const byLine = new Map();
      for (const e of list) {
        if (e.start + e.n <= pStart || e.start >= pEnd) continue;
        const lineEl = e.s.parentNode;
        let arr = byLine.get(lineEl);
        if (!arr) { arr = []; byLine.set(lineEl, arr); }
        if (isTab(e.s)) {
          arr.push(tabRect(e.s));
          continue;
        }
        const tn = e.s.firstChild;
        if (!tn || tn.nodeType !== 3) continue;
        const s0 = cpToUtf16(tn.data, Math.max(0, pStart - e.start));
        const s1 = cpToUtf16(tn.data, Math.min(e.n, pEnd - e.start));
        // setEnd throws only for an offset past the node (a stale index against a text node mid-repaint): skip it.
        if (s1 <= s0 || s1 > tn.data.length) continue;
        const rng = document.createRange();
        rng.setStart(tn, s0);
        rng.setEnd(tn, s1);
        for (const r of rng.getClientRects()) {
          if (r.width >= 0.5 && r.height >= 1) arr.push(r);
        }
      }
      for (const rects of byLine.values()) {
        for (const m of mergeLineRects(rects)) {
          const d = document.createElement("div");
          d.className = "nxh-r";
          d.style.left = m.left - vr.left + "px";
          d.style.top = m.top - vr.top + "px";
          d.style.width = m.right - m.left + "px";
          d.style.height = m.bottom - m.top + "px";
          hl.appendChild(d);
        }
      }
    }
  };

  /** Hit-test inside one line at client x -> { bid, shown, lineStart, x }. */
  const hitLine = (line, x) => {
    const block = line.closest("[data-bid]");
    const bid = block.dataset.bid;
    const { list, total } = shownIndex(bid);
    const mine = new Set(spansOf(line));
    const first = list.findIndex((e) => mine.has(e.s));
    if (first < 0) {
      const own = list.find((e) => e.s === line);
      if (own) return { bid, shown: own.start, total, lineStart: false };
      const before = list.length ? list[list.length - 1].start + list[list.length - 1].n : 0;
      return { bid, shown: before, total, lineStart: false };
    }
    const entries = list.filter((e) => mine.has(e.s));
    let pick = null;
    let ci = 0;
    for (const e of entries) {
      const r = e.s.getBoundingClientRect();
      if (x < r.left) {
        pick = e;
        ci = 0;
        break;
      }
      if (x <= r.right) {
        pick = e;
        ci = e.n;
        const cps = Array.from(spanText(e.s));
        for (let k = 0; k < cps.length; k++) {
          const b = boundaryRect(e.s, k);
          const nb = k + 1 < cps.length ? boundaryRect(e.s, k + 1).x : r.right;
          const w = nb - b.x;
          if (x < b.x + w / 2) {
            ci = k;
            break;
          }
        }
        break;
      }
    }
    let trail = 0;
    if (!pick) {
      pick = entries[entries.length - 1];
      ci = pick.n;
      // Past the end of a wrapped line (End, or a click in the margin): after the space it breaks at, as in Word.
      trail = Number(line.dataset.trail) || 0;
    }
    const shown = pick.start + ci + trail;
    return { bid, shown, total, lineStart: pick === entries[0] && ci === 0 && first > 0, lineEnd: trail > 0 };
  };

  const lineAt = (x, y) => {
    for (const n of sr.elementsFromPoint(x, y)) {
      const l = n.closest && n.closest(".dve-print-line");
      if (l && l.closest("[data-bid]") && (scope() || dom).contains(l)) return l;
    }
    let best = null;
    let bd = Infinity;
    for (const l of linesOf()) {
      const r = l.getBoundingClientRect();
      if (!r.height) continue;
      // Vertical distance first; lines side by side (table cells) then go by horizontal distance.
      const dy = y < r.top ? r.top - y : y > r.bottom ? y - r.bottom : 0;
      const dx = x < r.left ? r.left - x : x > r.right ? x - r.right : 0;
      const d = dy * 1000 + dx;
      if (d < bd) { bd = d; best = l; }
    }
    return best;
  };

  /**
   * The line above (dir -1) or below (+1) line `idx` by position, not document order: the nearest row
   * of lines clear of this one, and in that row the line closest to `x`. Cells side by side share a row,
   * so Up/Down stay in the column instead of stepping into the neighbouring cell.
   */
  const lineBeside = (lines, idx, x, dir) => {
    const cur = lines[idx].getBoundingClientRect();
    const slack = Math.max(1, cur.height / 4);
    let rowEdge = null;
    const cands = [];
    for (let i = 0; i < lines.length; i++) {
      if (i === idx) continue;
      const b = lines[i].getBoundingClientRect();
      if (!b.height) continue;
      const gap = dir < 0 ? cur.top + slack - b.bottom : b.top - (cur.bottom - slack);
      if (gap < 0) continue;
      const edge = dir < 0 ? b.bottom : b.top;
      if (rowEdge === null || (dir < 0 ? edge > rowEdge : edge < rowEdge)) rowEdge = edge;
      cands.push({ l: lines[i], b, edge });
    }
    if (rowEdge === null) return lines[idx];
    let best = null;
    let bd = Infinity;
    for (const c of cands) {
      if (Math.abs(c.edge - rowEdge) > slack * 2) continue;
      const dx = x < c.b.left ? c.b.left - x : x > c.b.right ? x - c.b.right : 0;
      if (dx < bd) { bd = dx; best = c.l; }
    }
    return best || lines[idx];
  };

  /** Tell the ribbon whether the caret sits in a table (it shows the Table Layout tab while it does). */
  let inTable = false;
  const tableContext = () => {
    const block = caret && blocksOf(caret.bid)[0];
    const now = !!(block && block.closest(".dve-print-table"));
    if (now === inTable) return;
    inTable = now;
    el._nxInTable = now;
    el.dispatchEvent(new CustomEvent("nitro-table-context", { detail: { inTable: now } }));
  };

  const rectOf = () => {
    if (!caret) return null;
    const { list, total } = shownIndex(caret.bid);
    if (!list.length) {
      const b = blocksOf(caret.bid)[0];
      const l = b && b.querySelector(".dve-print-line");
      if (!l) return null;
      const r = l.getBoundingClientRect();
      return { x: r.left, top: r.top, h: r.height };
    }
    const t = Math.min(caret.shown, total);
    let k = list.findIndex((e) => t <= e.start + e.n);
    if (k < 0) k = list.length - 1;
    let e = list[k];
    // In the unpainted space a line wraps at: past the end of that line, no further than its box, as Word draws it; or
    // the next line's start after Home.
    if (k > 0 && (t < e.start || (lineEnd && t === e.start && e.start > list[k - 1].start + list[k - 1].n))) {
      if (lineStart) return boundaryRect(e.s, 0);
      const prev = list[k - 1];
      const r = boundaryRect(prev.s, prev.n);
      const x = r.x + (t - prev.start - prev.n) * spaceWidth(prev.s, r.h);
      return { ...r, x: Math.max(r.x, Math.min(x, prev.s.parentNode.getBoundingClientRect().right)) };
    }
    const next = list[k + 1];
    // Before the first letter of a list item: at the text, not against its number.
    if (t === labelled && t === e.start + e.n && next && next.s.parentNode === e.s.parentNode) return boundaryRect(next.s, 0);
    if (lineStart && next && t === e.start + e.n && next.s.parentNode !== e.s.parentNode) e = next;
    return boundaryRect(e.s, Math.max(0, Math.min(e.n, t - e.start)));
  };

  /** Whether focus is in the viewer (or on the custom element hosting its shadow root). */
  const focusInside = () => {
    const root = v.getRootNode();
    const cur = root && root.activeElement;
    if (cur && (cur === v || v.contains(cur))) return true;
    // A control of the element's own Office frame has it, not the document.
    if (isFrameBox(cur)) return false;
    const host = root && root.host;
    return !!(host && document.activeElement === host);
  };

  const scrollToCaret = (r) => {
    const d = dom.getBoundingClientRect();
    const pad = 24;
    if (r.top < d.top + pad) dom.scrollTop -= d.top + pad - r.top;
    else if (r.top + r.h > d.bottom - pad) dom.scrollTop += r.top + r.h - (d.bottom - pad);
  };

  let placeTries = 0;
  const place = (fresh) => {
    if (el.readonly || listeners.signal.aborted) { bar.style.display = "none"; return; }
    // The caret shows only while the document has focus (#1071): loading or embedding draws none until the user
    // clicks in or tabs to it, and a re-layout while focus is elsewhere does not bring it back. focusin re-places it.
    if (!focusInside() || el._nxPicked) { bar.style.display = "none"; return; }
    // Hide caret bar during non-collapsed selection (#561 highlight clarity).
    if (anchor && caret && (anchor.bid !== caret.bid || anchor.shown !== caret.shown)) {
      bar.style.display = "none";
      if (reveal) {
        const r = rectOf();
        if (r && r.h) { reveal = false; scrollToCaret(r); }
      }
      return;
    }
    if (fresh) placeTries = 0;
    tableContext();
    // No caret: nothing to measure. Reading the scroller's rect would force a layout of the whole document.
    if (!caret) { bar.style.display = "none"; return; }
    const r = rectOf();
    const d = dom.getBoundingClientRect();
    if (!r || !r.h) {
      if (caret && placeTries < 40) {
        placeTries++;
        requestAnimationFrame(() => place(false));
        return;
      }
      bar.style.display = "none";
      return;
    }
    placeTries = 0;
    if (reveal) {
      reveal = false;
      scrollToCaret(r);
      return place(false);
    }
    const vr = v.getBoundingClientRect();
    const visible = r.top + r.h > d.top && r.top < d.bottom && r.x >= d.left && r.x <= d.right;
    bar.style.display = visible ? "block" : "none";
    bar.style.left = r.x - vr.left + "px";
    bar.style.top = r.top - vr.top + "px";
    bar.style.height = r.h + "px";
    for (const a of bar.getAnimations()) { a.cancel(); a.play(); }
  };

  /** The line the caret is on and its offset in it (code points), for the screen-reader speech. */
  const caretLine = () => {
    const { list } = shownIndex(caret.bid);
    if (!list.length) return { line: "", offset: 0 };
    const hit = list.find((e) => caret.shown < e.start + e.n) || list[list.length - 1];
    const own = spansOf(hit.s.parentElement);
    let line = "";
    let offset = 0;
    for (const s of own) {
      if (s === hit.s) offset = cpLen(line) + Math.max(0, Math.min(hit.n, caret.shown - hit.start));
      line += spanText(s);
    }
    return { line, offset };
  };
  /**
   * Navigation keys pressed and not yet answered. Keys are pipelined to the engine, so each caret reply
   * speaks for the oldest unanswered key; a key the engine never answers expires.
   */
  const moves = [];
  listen(
    v,
    "keydown",
    (e) => {
      if (NAV_KEYS.has(e.key)) moves.push({ key: e.key, ctrl: e.ctrlKey || e.metaKey, alt: e.altKey, at: performance.now() });
    },
    true,
  );
  const speakCaret = () => {
    while (moves.length && performance.now() - moves[0].at > 2000) moves.shift();
    const move = moves.shift();
    if (move && caret) announceCaret(el, move, caretLine(), selText());
  };

  let placed = null; // the caret as setFromK last put it, until something else moves it
  const setFromK = (k, keepGoal, runs) => {
    caretK = k || null;
    if (runs !== undefined) caretRuns = runs || null;
    else if (!k || (caret && caret.bid !== k[0])) caretRuns = null;
    if (!keepGoal) goalX = null;
    if (!k) {
      caret = null;
      drawHighlights();
      return place(true);
    }
    const [bid, chars, model] = k;
    const { total } = shownIndex(bid);
    labelled = Math.max(0, total - model);
    const shown = labelled + chars;
    if (caret && caret.bid !== bid) lineStart = lineEnd = false;
    caret = { bid, shown };
    placed = caret;
    updateSel();
    drawHighlights();
    place(true);
    speakCaret();
  };
  /** The page changed under a caret the engine placed: a list number before it can have grown, or the text be new. */
  const reindex = () => {
    if (!caret || caret !== placed || !caretK || caretK[0] !== caret.bid) return;
    const { total } = shownIndex(caret.bid);
    if (!total) return;
    labelled = Math.max(0, total - caretK[2]);
    caret.shown = labelled + caretK[1];
  };

  const syncModel = async (hit) => {
    const mySeq = ++syncSeq;
    const r = await el.shellAction("docx-caret", `${hit.bid}:${hit.shown}:${hit.total}`);
    const k = r && r.k;
    if (syncSeq === mySeq) setFromK(k, true, r && r.runs);
    return r;
  };

  /** Move the caret to a hit result: optimistic overlay first, then the model. */
  const commit = (hit) => {
    caret = { bid: hit.bid, shown: hit.shown };
    lineStart = hit.lineStart;
    lineEnd = !!hit.lineEnd;
    place(true);
    return syncModel(hit);
  };

  /**
   * A right-click at a viewport point, as Word takes it: on the selection it keeps it, elsewhere the caret goes there.
   * A picture is picked. Resolves once the engine has it; false where there is nothing to act on (the desk beside the page).
   */
  el._nxCaretAt = async (x, y, e) => {
    if (e.composedPath().some((n) => n.classList?.contains("nxpic"))) return true;
    const pick = pictures && pictures.press(e);
    if (pick) return pick.then(() => !!el._nxPicked);
    // While a header or footer is open the text behind it takes no press.
    if (scope() && !e.composedPath().includes(scope())) return false;
    for (const n of hl.children) {
      const r = n.getBoundingClientRect();
      if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) return true;
    }
    const d = dom.getBoundingClientRect();
    if (x - d.left > dom.clientWidth || y - d.top > dom.clientHeight) return false;
    const line = lineAt(x, y);
    if (!line) return false;
    goalX = null;
    reveal = false;
    anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
    drawHighlights();
    await commit(hitLine(line, x));
    return true;
  };

  /** Select the word around the given hit position. */
  const selectWord = async (hit) => {
    const { list, total } = shownIndex(hit.bid);
    const text = list.map((e) => spanText(e.s) + (e.tail || "")).join("");
    const pos = Math.min(hit.shown, Array.from(text).length);
    // The engine's word rules (UAX #29, the same list Ctrl+Arrow walks), trailing spaces left out.
    const { w: [start, end] } = await el.shellAction("docx-word-at", JSON.stringify({ text, at: pos }));
    return selectSpan(hit.bid, start, end, total);
  };

  /** Select code points [start, end) of one paragraph: optimistic overlay first, then the model. */
  const selectSpan = (bid, start, end, total) => selectFrom({ bid, shown: start, total }, { bid, shown: end, total });

  /** Ctrl+A: the whole document, or the whole header or footer that is open. */
  const selectAll = async () => {
    const bids = domBids().filter((bid) => blocksOf(bid)[0].querySelector(".dve-print-line"));
    if (!bids.length) return;
    const [first, last] = [bids[0], bids[bids.length - 1]].map((bid) => ({ bid, total: shownIndex(bid).total }));
    goalX = null;
    reveal = false;
    await selectFrom({ ...first, shown: 0 }, { ...last, shown: last.total });
  };

  const selectFrom = async (from, to) => {
    const mySeq = ++syncSeq;
    anchor = { bid: from.bid, shown: from.shown };
    anchorK = null;
    anchorRuns = null;
    caret = { bid: to.bid, shown: to.shown };
    caretK = null;
    caretRuns = null;
    lineStart = lineEnd = false;
    updateSel();
    place(true);
    drawHighlights();
    const [ra, rc] = await Promise.all([
      el.shellAction("docx-caret", `${from.bid}:${from.shown}:${from.total}`),
      el.shellAction("docx-caret", `${to.bid}:${to.shown}:${to.total}`),
    ]);
    if (syncSeq !== mySeq) return;
    anchorK = ra && ra.k;
    anchorRuns = (ra && ra.runs) || null;
    if (ra && ra.k) {
      const [bid, chars, model] = ra.k;
      const { total: t } = shownIndex(bid);
      anchor = { bid, shown: Math.max(0, t - model) + chars };
    }
    if (rc && rc.k) {
      caretK = rc.k;
      caretRuns = (rc && rc.runs) || null;
      const [bid, chars, model] = rc.k;
      const { total: t } = shownIndex(bid);
      caret = { bid, shown: Math.max(0, t - model) + chars };
    }
    updateSel();
    drawHighlights();
    place(true);
  };

  const editable = () => el.readonly === false && el.document;

  // Pictures: picking, resizing and moving them (docx-picture.js, its own chunk).
  let pictures = null;
  void import("./docx-picture.js").then((m) => {
    if (listeners.signal.aborted) return;
    pictures = m.attachPictures(el, { v, dom, blocksOf, hideCaret: () => (bar.style.display = "none"), signal: listeners.signal });
  }).catch((e) => el._emitError && el._emitError(e));

  void import("./docx-story.js").then((m) => {
    if (listeners.signal.aborted) return;
    story = m.attachStory(el, {
      v,
      dom,
      caretTo: (k) => (clearSel(), (reveal = true), setFromK(k, false)),
      caretAt: async (x, y) => {
        // The page is painted a frame or two after the header opened.
        for (let i = 0; i < 40 && story.isOpen() && !scope(); i++) await new Promise((r) => requestAnimationFrame(r));
        const line = lineAt(x, y);
        if (!line) return;
        clearSel();
        reveal = false;
        await commit(hitLine(line, x));
      },
      signal: listeners.signal,
    });
    story.sync();
  }).catch((e) => el._emitError && el._emitError(e));

  listen(v,
    "pointerdown",
    (e) => {
      if (e.button !== 0 || !editable()) return;
      if (e.composedPath().some((n) => n.classList?.contains("nxpic"))) return;
      wrapDoc();
      preReplaceState = null;
      const now = performance.now();
      if (now - lastDownAt < 500 && Math.hypot(e.clientX - lastDownX, e.clientY - lastDownY) <= 5) {
        clickCount++;
      } else {
        clickCount = 1;
      }
      lastDownAt = now;
      lastDownX = e.clientX;
      lastDownY = e.clientY;
      const detail = e.detail || clickCount;
      // While a header or footer is open the text behind it, pictures included, takes no press.
      const inPage = e.clientX - dom.getBoundingClientRect().left <= dom.clientWidth;
      if (inPage && story && story.press(e, detail)) return;
      if (pictures && pictures.press(e)) return;

      if (el.document) el.document._nxCaretK = null;
      const d = dom.getBoundingClientRect();
      if (e.clientX - d.left > dom.clientWidth || e.clientY - d.top > dom.clientHeight) return;
      const line = lineAt(e.clientX, e.clientY);
      if (!line) return;
      goalX = null;
      reveal = false;

      const hit = hitLine(line, e.clientX);

      if (detail >= 3) {
        // Triple-click: select entire paragraph
        e.preventDefault();
        const mySeq = ++syncSeq;
        const { total } = shownIndex(hit.bid);
        anchor = { bid: hit.bid, shown: 0 };
        anchorK = null;
        anchorRuns = null;
        caret = { bid: hit.bid, shown: total };
        caretK = null;
        caretRuns = null;
        lineStart = lineEnd = false;
        updateSel();
        place(true);
        drawHighlights();
        v.setPointerCapture(e.pointerId);
        void (async () => {
          const [ra, rc] = await Promise.all([
            el.shellAction("docx-caret", `${hit.bid}:0:${total}`),
            el.shellAction("docx-caret", `${hit.bid}:${total}:${total}`),
          ]);
          if (syncSeq !== mySeq) return;
          anchorK = ra && ra.k;
          anchorRuns = (ra && ra.runs) || null;
          if (rc && rc.k) { caretK = rc.k; caretRuns = (rc && rc.runs) || null; }
          updateSel();
          drawHighlights();
        })();
        return;
      }

      if (detail === 2) {
        // Double-click: select word
        e.preventDefault();
        v.setPointerCapture(e.pointerId);
        void selectWord(hit);
        return;
      }

      if (e.shiftKey && caret) {
        // Shift+click: extend selection, keep existing anchor (or pin at current caret)
        if (!anchor) { anchor = { bid: caret.bid, shown: caret.shown }; anchorK = caretK; anchorRuns = caretRuns; }
        caret = { bid: hit.bid, shown: hit.shown };
        updateSel(); drawHighlights(); place(true);
        void commit(hit).then(() => { drawHighlights(); updateSel(); });
        return;
      }

      // Single click: set anchor optimistically, then commit caret
      const myAnchor = { bid: hit.bid, shown: hit.shown };
      anchor = myAnchor;
      anchorK = null;
      anchorRuns = null;
      el._nxSel = null;
      v.setPointerCapture(e.pointerId);
      void commit(hit).then((r) => {
        if (anchor === myAnchor && r && r.k) {
          anchorK = r.k;
          anchorRuns = r.runs || null;
          updateSel();
        }
      });
    },
    true,
  );

  listen(v,
    "pointermove",
    (e) => {
      if (!v.hasPointerCapture(e.pointerId)) return;
      if (!editable()) return;
      const line = lineAt(e.clientX, e.clientY);
      if (!line) return;
      const hit = hitLine(line, e.clientX);
      if (!anchor) return;
      // Update caret (focus) while keeping anchor
      caret = { bid: hit.bid, shown: hit.shown };
      lineStart = hit.lineStart;
      lineEnd = !!hit.lineEnd;
      place(true);
      drawHighlights();
      updateSel();
      void syncModel(hit);
    },
    true,
  );

  listen(v,
    "pointerup",
    (e) => {
      if (!v.hasPointerCapture(e.pointerId)) return;
      v.releasePointerCapture(e.pointerId);
      // Simple click (no drag): anchor === caret, clear selection
      if (anchor && caret && anchor.bid === caret.bid && anchor.shown === caret.shown) {
        anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
        drawHighlights();
      }
    },
    true,
  );

  // Keys wait while something they must follow is under way: a selection replace or delete, which awaits the engine before
  // it clears the selection (text replayed by the input proxy arrives as a burst of calls, and must not replace it again),
  // or a caret move that itself waits for the keys before it (below).
  const turns = keyTurns();
  /** Run `work` (a paste) in its turn: after what the keys before it wait for, and with the keys after it waiting. */
  el._nxInTurn = async (work) => {
    const turn = turns.next();
    const release = turns.hold(turn);
    try {
      for (let wait; (wait = turns.ahead(turn)); ) await wait;
      return await work();
    } finally {
      release();
    }
  };
  // Keys sent and not yet answered. Home, End, Up and Down read the painted lines, so they wait for the paint of the keys
  // before them: Home right after Enter went to the line the caret had just left, and the next letter with it (#1044).
  let keysOut = 0;
  let lastKey = Promise.resolve();
  const afterKeys = (work) => {
    keysOut++;
    const done = () => void keysOut--;
    lastKey = work.then(done, done);
  };

  let restoreKey;
  // Saved pre-replace state for single-step undo restoration (#561).
  let preReplaceState = null;
  const wrapDoc = () => {
    const d = el.document;
    if (!d || d._nxc) return;
    d._nxc = 1;
    const orig = d.editorKey.bind(d);
    restoreKey = () => { d.editorKey = orig; d._nxc = 0; d._nxReCaret = null; };
    d._nxCaretK = null;
    d._nxCaretTries = 0;
    d._nxReCaret = () => {
      const k = d._nxCaretK;
      if (!k) return;
      if (anchor && caret && (anchor.bid !== caret.bid || anchor.shown !== caret.shown)) {
        d._nxCaretK = null;
        bar.style.display = "none";
        return;
      }
      setFromK(k, false);
      if (bar.style.display === "block") {
        d._nxCaretK = null;
        return;
      }
      if (d._nxCaretTries < 8) {
        d._nxCaretTries++;
        requestAnimationFrame(() => d._nxReCaret());
      }
    };
    d.editorKey = (ev, mac) => {
      const turn = turns.next();
      const sent = sendKey(ev, mac, turn);
      afterKeys(sent);
      // A letter typed right after Shift+Home or Shift+arrow replaces what it selects, once the engine has said what.
      if (ev.shiftKey && CARET_KEYS.includes(ev.key)) {
        const release = turns.hold(turn);
        sent.then(release, release);
      }
      return sent;
    };
    const sendKey = async (ev, mac, turn) => {
      for (let wait; (wait = turns.ahead(turn)); ) await wait;
      const hasSelection = anchor && caret && (anchor.bid !== caret.bid || anchor.shown !== caret.shown);
      const isShiftArrow = ev.shiftKey && CARET_KEYS.includes(ev.key);
      const isNavKey = !ev.shiftKey && CARET_KEYS.includes(ev.key);
      const isTyping = !ev.ctrlKey && !ev.metaKey && !ev.altKey && ev.key.length === 1;
      const isDelete = ev.key === "Backspace" || ev.key === "Delete";
      const isEnter = ev.key === "Enter";
      const isUndo = !ev.shiftKey && (ev.ctrlKey || ev.metaKey) && (ev.key === "z" || ev.key === "Z");

      // Undo: restore pre-replace selection state if available (#561).
      if (isUndo && preReplaceState) {
        const saved = preReplaceState;
        preReplaceState = null;
        const r = await orig(ev, mac);
        if (r && r.handled) {
          anchor = saved.anchor;
          caret = saved.caret;
          anchorK = saved.anchorK;
          caretK = saved.caretK;
          anchorRuns = saved.anchorRuns;
          caretRuns = saved.caretRuns;
          el._nxSel = saved.nxSel;
          updateSel();
          drawHighlights();
          place(true);
        }
        return r;
      }

      // Atomic typing replace: delete selection + insert char in one undo step (#561).
      if (hasSelection && isTyping) {
        const arg = selArg();
        if (arg) {
          preReplaceState = {
            anchor: anchor ? { ...anchor } : null,
            caret: caret ? { ...caret } : null,
            anchorK,
            caretK,
            anchorRuns,
            caretRuns,
            nxSel: el._nxSel ? { ...el._nxSel } : null,
          };
          const release = turns.hold(turn);
          let cr;
          try {
            cr = await el.shellAction("docx-sel-replace", `${arg}:${ev.key.codePointAt(0)}`);
            anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
            drawHighlights();
            if (cr && cr.k) { caretK = cr.k; setFromK(cr.k, false); }
          } finally {
            release();
          }
          return { handled: true, k: cr && cr.k };
        }
      }

      // Selection replace for delete/enter: delete selection before typing/deleting
      if (hasSelection && (isDelete || isEnter)) {
        const arg = selArg();
        if (arg) {
          preReplaceState = isDelete ? {
            anchor: anchor ? { ...anchor } : null,
            caret: caret ? { ...caret } : null,
            anchorK,
            caretK,
            anchorRuns,
            caretRuns,
            nxSel: el._nxSel ? { ...el._nxSel } : null,
          } : null;
          const release = turns.hold(turn);
          let dr;
          try {
            dr = await el.shellAction("docx-sel-delete", arg);
            anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
            drawHighlights();
            if (dr && dr.k) { caretK = dr.k; setFromK(dr.k, false); }
          } finally {
            release();
          }
          if (isDelete) return { handled: true, k: dr && dr.k };
          // For enter: fall through so Enter creates a paragraph break at the new caret
        }
      }

      // Any non-replace, non-undo key clears saved pre-replace undo state.
      if (!hasSelection && !isUndo && (isTyping || isDelete || isEnter)) {
        preReplaceState = null;
      }

      // Plain nav: clear selection; Shift+nav: set anchor before move
      if (isNavKey && anchor) {
        anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null; drawHighlights();
      } else if (isShiftArrow && caret && !anchor) {
        anchor = { bid: caret.bid, shown: caret.shown };
        anchorK = caretK;
        anchorRuns = caretRuns;
      }

      const r = await orig(ev, mac);
      if (r && r.handled) {
        reveal = true;
        if (!isShiftArrow) goalX = null;
        lineStart = lineEnd = false;
        caretK = r.k || null;
        d._nxCaretK = r.k || null;
        d._nxCaretTries = 0;
        setFromK(r.k, isShiftArrow && (ev.key === "ArrowUp" || ev.key === "ArrowDown"));
        if (bar.style.display === "block") d._nxCaretK = null;
        // Tab into a table cell selects the cell's content: `a` is the start, the caret the end.
        if (ev.key === "Tab") {
          const a = r.a;
          if (a) {
            const { total } = shownIndex(a[0]);
            anchor = { bid: a[0], shown: Math.max(0, total - a[2]) + a[1] };
            anchorK = a;
            anchorRuns = null;
          } else {
            anchor = null; anchorK = null; anchorRuns = null;
          }
          updateSel();
          drawHighlights();
          place(true);
        }
      }
      return r;
    };
  };

  /**
   * Resolves once the caret's paragraph is on the page with all its text (a layout can come a few frames after its edit):
   * End over a line still missing its last letter would stop before it. `unpainted` is a paragraph with text the page
   * never shows, not waited for twice.
   */
  let unpainted = null;
  const paintDue = () => caret && caretK && caretK[0] === caret.bid && caret.bid !== unpainted && shownIndex(caret.bid).total < caretK[2];
  const caretPainted = async () => {
    for (let i = 0; i < 30 && (!rectOf() || paintDue()); i++) await new Promise((r) => requestAnimationFrame(r));
    if (paintDue()) unpainted = caret.bid;
  };

  /**
   * Up, Down, Home and End (with Ctrl, the document's) over the painted lines; `extend` (Shift) selects to there.
   * False when no caret is painted.
   */
  const moveCaret = (key, cmd, extend) => {
    const lines = linesOf(cmd && (key === "Home" || key === "End"));
    const r = rectOf();
    if (!r || !lines.length) return false;
    const cy = r.top + r.h / 2;
    const atCy = (l) => {
      const b = l.getBoundingClientRect();
      return cy >= b.top && cy <= b.bottom;
    };
    // Side-by-side cells share a y: the caret's own paragraph decides which line is current.
    let idx = lines.findIndex((l) => atCy(l) && l.closest("[data-bid]").dataset.bid === caret.bid);
    if (idx < 0) idx = lines.findIndex(atCy);
    if (idx < 0) idx = 0;
    let target;
    let x = goalX == null ? r.x : goalX;
    if (key === "ArrowUp") target = lineBeside(lines, idx, x, -1);
    else if (key === "ArrowDown") target = lineBeside(lines, idx, x, 1);
    else if (cmd) {
      target = key === "Home" ? lines[0] : lines[lines.length - 1];
      x = key === "Home" ? -Infinity : Infinity;
    } else {
      target = lines[idx];
      x = key === "Home" ? -Infinity : Infinity;
    }
    const vertical = key === "ArrowUp" || key === "ArrowDown";
    reveal = true;
    // Shift keeps the selection's start, or starts one at the caret; a plain key clears it.
    if (extend) {
      if (!anchor) { anchor = { bid: caret.bid, shown: caret.shown }; anchorK = caretK; anchorRuns = caretRuns; }
    } else if (anchor) { anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null; drawHighlights(); }
    const hit = hitLine(target, x);
    void commit(hit).then(() => {
      goalX = vertical ? x : null;
    });
    if (extend) { updateSel(); drawHighlights(); }
    if (vertical) goalX = x;
    return true;
  };

  listen(v,
    "keydown",
    (e) => {
      if (!editable()) return;
      wrapDoc();
      const cmd = e.ctrlKey || e.metaKey;
      if (cmd && !e.shiftKey && !e.altKey && (e.key === "a" || e.key === "A")) {
        e.preventDefault();
        e.stopPropagation();
        const release = turns.hold(turns.next());
        const ready = keysOut || paintDue() ? lastKey.then(caretPainted) : null;
        afterKeys(
          (ready ? ready.then(selectAll) : selectAll())
            .catch((x) => el._emitError && el._emitError(x))
            .then(release),
        );
        return;
      }
      const nav = ["ArrowUp", "ArrowDown", "Home", "End"].includes(e.key);
      if (!nav || e.altKey || !caret) return;
      if (cmd && (e.key === "ArrowUp" || e.key === "ArrowDown")) return;
      const { key, shiftKey } = e;
      const wait = keysOut || paintDue();
      // With no painted caret to start from, the engine moves its own.
      if (!wait && !moveCaret(key, cmd, shiftKey)) return;
      e.preventDefault();
      e.stopPropagation();
      if (!wait) return;
      const release = turns.hold(turns.next());
      afterKeys(
        lastKey
          .then(caretPainted)
          .then(() => moveCaret(key, cmd, shiftKey))
          .catch((x) => el._emitError && el._emitError(x))
          .then(release),
      );
    },
    true,
  );

  // A frame that only appends pages (progressive load) cannot move the caret or a selection above them.
  const appendOnly = (records) =>
    records.every((r) => r.type === "childList" && !r.removedNodes.length &&
      Array.prototype.every.call(r.addedNodes, (n) => n.classList && n.classList.contains("dve-print-page")));
  const mo = new MutationObserver((records) => {
    blockMap = null;
    if (appendOnly(records)) return;
    if (anchor) rehold();
    else reindex();
    updateSel(); place(true); drawHighlights();
    story?.place();
    if (el._nxPicked) pictures.painted();
  });
  mo.observe(dom, { childList: true, subtree: true });
  listen(dom, "scroll", () => { place(true); drawHighlights(); }, { passive: true });
  const resize = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => { place(true); drawHighlights(); pictures?.place(); story?.place(); }) : null;
  resize?.observe(v);

  let focusGen = 0;
  listen(v, "focusin", () => { focusGen++; place(true); });
  listen(v, "focusout", () => {
    const gen = ++focusGen;
    let left = 0;
    const step = () => {
      if (gen !== focusGen) return;
      if (focusInside()) { place(true); return; }
      if (left++ < 10) { requestAnimationFrame(step); return; }
      if (gen === focusGen && !focusInside()) {
        bar.style.display = "none";
        // Preserve highlight while focus is outside the viewer
      }
    };
    requestAnimationFrame(step);
  });

  const origAction = el.shellAction.bind(el);
  el.shellAction = async (op, arg) => {
    // New Comment (Review tab, Ctrl+Alt+M) opens a draft card in the comments pane.
    if (op === "cmd" && arg === "review.new-comment" && editable()) {
      try {
        await (await import("./docx-comments.js")).newComment(el);
      } catch (e) {
        el._emitError && el._emitError(e);
      }
      return {};
    }
    if (op === "cmd" && editable() && arg === "edit.undo" && preReplaceState) {
      const saved = preReplaceState;
      preReplaceState = null;
      const r = await origAction(op, arg);
      anchor = saved.anchor;
      caret = saved.caret;
      anchorK = saved.anchorK;
      caretK = saved.caretK;
      anchorRuns = saved.anchorRuns;
      caretRuns = saved.caretRuns;
      el._nxSel = saved.nxSel;
      drawHighlights();
      place(true);
      if (caret) {
        const { total } = shownIndex(caret.bid);
        void origAction("docx-caret", `${caret.bid}:${caret.shown}:${total}`);
      }
      return r;
    }
    // Copy / Cut act on the selected text, not the caret paragraph (#523).
    const clipId = op === "copy" ? "copy" : op === "cmd" ? arg : "";
    const isCopy = clipId === "copy" || clipId === "home.copy";
    const isCut = (clipId === "cut" || clipId === "home.cut") && editable();
    if (isCopy || isCut) {
      const text = selText();
      if (text) {
        // The same text with its look, asked for before Cut takes it away: a paste here uses it as it is, other programs get HTML.
        const copy = { text, d: el._d, rich: editable() ? origAction("docx-copy", selArg()).then((r) => (r && r.rich) || null) : Promise.resolve(null) };
        el._nxWordCopy = copy;
        const html = copy.rich.then(async (rich) => rich && (await import("./docx-clip.js")).toHtml(rich)).catch((e) => el._emitError(e));
        await copyOrCut(el, text, isCut && (async () => {
          const sa = selArg();
          const dr = sa && (await origAction("docx-sel-delete", sa));
          anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
          drawHighlights();
          if (dr && dr.k) { caretK = dr.k; setFromK(dr.k, false); }
        }), html);
        return { c: text };
      }
    }
    if (op === "cmd" && arg === "home.select-all" && editable()) {
      await selectAll();
      return {};
    }
    if (op === "docx-story") {
      preReplaceState = null;
      const r = await origAction(op, arg);
      story?.answered(r);
      return r;
    }
    if (op === "cmd" && editable()) preReplaceState = null;
    // Ctrl+K names no address: the Link dialog opens over the ribbon and sends `insert.link=<address>`.
    const frame = op === "cmd" && arg === "insert.link" && editable() && frameOf(el);
    if (frame) {
      void import("./ribbon/word-dialogs.js").then((d) => d.openWordDialog("link", frame, (id) => el.shellAction("cmd", id), { focus: () => (el._v || el).focus({ preventScroll: true }) }, el._ch, el), (e) => el._emitError(e));
      return {};
    }
    // A Home command goes to the selected characters, or to every paragraph the selection touches, and the selection
    // stays (#523, #928).
    if (op === "cmd" && editable() && isHomeCmd(arg)) {
      const sa = selArg();
      if (sa) {
        const ends = [anchor, caret];
        // A list's number is painted before the text: the ends are held by what follows them.
        for (const p of ends) p.after = shownIndex(p.bid).total - p.shown;
        const fr = await origAction("docx-sel-format", `${arg}|${sa}`);
        if (fr && fr.k && isTableShape(arg)) {
          clearSel();
          const c = await origAction("docx-caret", "");
          setFromK(c && c.k, false, c && c.runs);
          return fr;
        }
        if (fr && fr.k) { rehold(); drawHighlights(); return fr; }
      }
    }
    const seq = syncSeq;
    const r = await origAction(op, arg);
    // The answer of a command is where the caret was then: a click or a key since (while the page loads, say) is newer.
    if (op === "cmd" && editable() && seq === syncSeq) {
      anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
      const c = await origAction("docx-caret", "");
      // Undo and Redo show what they changed, and an insert what went in, wherever the page was scrolled to.
      if (/^edit\.(undo|redo)|^insert\.(?!header|footer|page-number)/.test(arg)) reveal = true;
      if (seq === syncSeq) setFromK(c && c.k, false, c && c.runs);
    }
    if (op === "cmd" && editable()) story?.sync();
    return r;
  };

  // Spelling squiggles (#685) ride the editable surface; lazy, so no eager bytes.
  void import("./spell.js").then((m) => m.attach(el)).catch((e) => el._emitError && el._emitError(e));

  /** Review Previous / Next (#628) and Find (#1457): select characters `start`..`end` of a paragraph of `chars` characters
   *  and bring them into view. The painted line can also hold a list number, which the paragraph's own text does not
   *  count. False when the paragraph is not painted. */
  el._nxSelectRange = async (bid, start, end, chars) => {
    const { total } = shownIndex(bid);
    if (!total) return false;
    const label = Math.max(0, total - chars);
    const from = Math.min(label + start, total);
    await selectSpan(bid, from, Math.min(Math.max(label + end, from + 1), total), total);
    const r = rectOf();
    const d = dom.getBoundingClientRect();
    if (r && r.h && (r.top < d.top || r.top + r.h > d.bottom)) dom.scrollTop += r.top - d.top - dom.clientHeight / 3;
    return true;
  };

  /** A paste or a Replace landed: drop the selection and put the caret after the new text. */
  el._nxAfterPaste = (k) => {
    preReplaceState = null;
    anchor = null; anchorK = null; anchorRuns = null; el._nxSel = null;
    reveal = true;
    goalX = null;
    lineStart = lineEnd = false;
    const d = el.document;
    caretK = k || null;
    if (d) { d._nxCaretK = caretK; d._nxCaretTries = 0; }
    setFromK(k, false);
    if (d && bar.style.display === "block") d._nxCaretK = null;
  };

  el._detachCaret = () => {
    listeners.abort(); mo.disconnect(); resize?.disconnect(); restoreKey?.();
    el._detachSpell && el._detachSpell();
    st.remove(); bar.remove(); hl.remove(); el.shellAction = originalAction; el._nxc = 0;
    el._nxSelectRange = null; el._nxAfterPaste = null; el._nxInTurn = null; el._nxWordCopy = null; el._nxCaretAt = null;
    el._nxSel = null;
  };
}
