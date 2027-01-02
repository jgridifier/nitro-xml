// SPDX-License-Identifier: MIT
/**
 * Pptx text-box caret + selection (lazy; off the eager budget): hit-test within
 * `.pptxv-para` spans, blinking caret overlay, visible selection highlights (#561).
 *
 * Pptx shape text is a flat string with '\n' between paragraphs, U+000B for an `a:br` line break and U+FFFC for an
 * `a:fld` field (one code point whatever value the viewer paints in it, so a caret is never inside a field). The DOM maps it as
 * `[data-pptx-kind="text"] .pptxv-para > span` (normal inline flow, no print-line
 * wrappers). Char offsets are code-point counts in that flat string.
 *
 * Selection state is exposed on the element as `el._nxPptxSel = { anchorPos, caretPos, text }`
 * so s.js can assemble the getSelection() payload.
 */
const ROT = `url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' fill='none' stroke='%23000' stroke-width='1.6' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M13 8a5 5 0 1 1-1.6-3.7'/%3E%3Cpath d='M13.2 2v3.6H9.6'/%3E%3C/svg%3E") center/100% 100% no-repeat`;
// A press this close (screen px) to a shape's outline grabs the shape instead of placing a caret.
const BORDER_PX = 6;
const STYLE =
  ".nxpc{position:absolute;z-index:5;pointer-events:none;width:1.5px;margin-left:-.75px;background:#fff;mix-blend-mode:difference;" +
  "animation:nxpcb 1.06s steps(1) infinite;display:none}@keyframes nxpcb{50%{opacity:0}}" +
  ".nxph{position:absolute;z-index:4;pointer-events:none;top:0;left:0;width:100%;height:100%;overflow:hidden}" +
  ".nxph-r{position:absolute;background:var(--nx-canvas-text-sel,rgba(15,108,189,.3))}" +
  // Selection overlay (chrome over the slide): round handles whose grab area is
  // wider than the dot (--px is one screen pixel in slide pixels, set by the painter); circular-arrow rotate grip.
  // The outline's optional halo (office: white) sits outside the 1 px line, so a grey line stays visible on any slide fill.
  ".pptx-sel{outline:var(--px,1px) solid var(--nx-canvas-halo,transparent)}" +
  ".pptx-handle::after{content:'';position:absolute;border-radius:50%;inset:calc(var(--px,1px)*-5)}" +
  ".pptx-handle[data-handle=rot]::after{inset:calc(var(--px,1px)*-1)}" +
  ".pptx-handle[data-handle=rot]::before{content:'';position:absolute;inset:calc(var(--px,1px)*1.5);background:color-mix(in srgb,var(--nx-canvas-handle-border,#8a8a8a) 50%,#000);" +
  `-webkit-mask:${ROT};mask:${ROT}}` +
  ".pptx-handle:hover{background:color-mix(in srgb,var(--nx-canvas-select,#0f6cbd) 18%,var(--nx-canvas-handle-fill,#fff))!important;border-color:var(--nx-canvas-select,#0f6cbd)!important}" +
  ".pptx-handle:active{background:var(--nx-canvas-select,#0f6cbd)!important;border-color:var(--nx-canvas-select,#0f6cbd)!important}" +
  ".pptx-handle[data-handle=rot]:active::before{background:#fff}" +
  // Editable only: no native selection on empty-area drags; move over a shape, I-beam over text.
  ":host([readonly=false]) .dom{user-select:none;-webkit-user-select:none}" +
  ":host([readonly=false]) [data-pptx-element]{cursor:move}" +
  ":host([readonly=false]) .pptxv-text span{cursor:text}" +
  // The slide stage shows a frame while the text-input proxy holds keyboard focus (never after a click).
  // Focus ring (2 px, inset from the stage edge) while the text-input proxy holds keyboard focus. It is the selection colour,
  // not --nx-focus: that follows the app accent, which is PowerPoint's red-orange, and a red frame round the whole slide reads as
  // an error (#1214). The selection colour is at least 3:1 on the slide and the desk in every theme.
  ".v[data-nxkb]::after{content:'';position:absolute;inset:3px;z-index:7;pointer-events:none;border:2px solid var(--nx-canvas-select,#0f6cbd);border-radius:3px}";

import { keyQueue } from "./pptx-keys.js";
import { blankLineNear, blankLines, cellAcross, cellEl, cellParas, emptyCellCaret, eolOf, idOfCell, messenger, onBlankLine, refusal, splitCell } from "./pptx-cell.js";
import { attachCellRange } from "./pptx-cell-range.js";
import { frameOf } from "./frame-scope.js";

export function attach(el) {
  if (el._nxpc) return;
  const sr = el.shadowRoot;
  const v = sr && sr.querySelector(".v");
  const dom = sr && sr.querySelector(".dom");
  if (!v || !dom) return;
  el._nxpc = 1;
  import("./pptx-live.js").then((m) => m.attach(el)).catch((err) => el._emitError(err));
  const listeners = new AbortController();
  const listen = (target, type, fn, opts = {}) =>
    target.addEventListener(type, fn, { ...(typeof opts === "boolean" ? { capture: opts } : opts), signal: listeners.signal });
  const originalAction = el.shellAction;

  const st = document.createElement("style");
  st.textContent = STYLE;
  sr.appendChild(st);
  const bar = document.createElement("div");
  bar.className = "nxpc";
  bar.part = "pptx-caret";
  v.appendChild(bar);
  const hl = document.createElement("div");
  hl.className = "nxph";
  v.appendChild(hl);
  // A table cell is named `<table id>#<row>,<col>` wherever a text box is named by its id (see pptx-cell.js). A click puts the
  // caret in a cell and Tab selects the text of the next one, as PowerPoint does; `lastCell` is the one F2 goes back to.
  const note = messenger(sr, v);
  let lastCell = null;
  // Cells of the table selected as one range (a drag from one cell into another, or Shift+click in another cell): what Merge
  // Cells and the cell alignments act on. The caret stays in the cell the range started in.
  const cells = attachCellRange({ el, sr, v, dom, send: (arg) => origAction("pptx-cell-range", arg) });
  /** Whether the cells `a` and `b` (cell ids) are two cells of one table. */
  const twoCellsOfOneTable = (a, b) => {
    const x = a && splitCell(a);
    const y = b && splitCell(b);
    return !!x && !!y && x.table === y.table && a !== b;
  };

  // `:focus-visible` always matches a text field, even after a click, so keyboard modality is tracked by hand:
  // the last input before focus landed was a key (Tab) and not a pointer press.
  let byKey = false;
  listen(document, "keydown", () => (byKey = true), true);
  listen(document, "pointerdown", () => { byKey = false; v.removeAttribute("data-nxkb"); }, true);
  listen(v, "focusin", (e) => e.target.classList?.contains("nxp") && v.toggleAttribute("data-nxkb", byKey));
  listen(v, "focusout", () => v.removeAttribute("data-nxkb"));

  let caret = null; // { shapeId, offset } — code-point offset in shape flat text
  // PowerPoint's two states of a selected shape. EDIT: the caret is in its text, arrows move it and the outline
  // is dashed (a click on a glyph or in a text box's text, a double/triple-click, Shift+click, typing). SELECT:
  // solid outline, no caret, arrows nudge and Delete deletes the shape (a click on the border or a non-text area,
  // a shape without text, Esc from edit; #619). Esc again, or a click on the empty slide, selects nothing.
  let editing = false;
  // The viewer's input layer and the placement code ask this: true while keys act on text, false while a shape is selected.
  el._nxPptxEditing = () => editing;
  // Only text editing shows the caret: a selected shape nudges with the arrows, so a blinking caret would mislead.
  let textEntered = false; // the edit was entered on text (a glyph, typing, a selection), not by a press on an empty part of the box
  const setEditing = (on, byEmptyPress) => {
    if (!on) textEntered = false;
    else if (!byEmptyPress) textEntered = true;
    else if (!editing) textEntered = false;
    if (editing === !!on) return;
    editing = !!on;
    // The engine draws the outline (dashed in edit, solid in select), so it needs to know.
    if (el.readonly === false && el.document) setMode(editing ? "edit" : "select");
    place(true);
  };
  const setMode = (mode) => {
    el.shellAction("pptx-mode", mode).catch((err) => el._fail && el._fail(err));
  };
  el._nxPptxEdit = setEditing;
  let anchor = null; // { shapeId, offset } — null = collapsed
  let caretK = null; // [shapeId, offset] from last Rust response
  let anchorK = null;
  let held = false; // a pointer is down on the slide (Esc then cancels the drag, not the selection)
  let dragStarted = false; // true once pointermove fires during a drag
  let textDragActive = false; // true when drag started directly on text (suppresses shape move)
  let handleDrag = false; // true while a resize / rotate handle is held: the caret layer stays out of it
  let syncSeq = 0; // generation counter; stale syncModel responses are discarded
  let lastDownAt = 0;
  let lastDownX = 0;
  let lastDownY = 0;
  let clickCount = 0;

  // ---- DOM helpers ----

  const shapeOf = (node) => {
    const el = node.closest && node.closest('[data-pptx-kind="text"], [data-pptx-kind="shape"]');
    return el && dom.contains(el) ? el : null;
  };

  const parasOf = (shapeEl) => (shapeEl.localName === "td" ? cellParas(shapeEl) : Array.from(shapeEl.querySelectorAll(".pptxv-para")));

  /**
   * The text atoms of a paragraph in order: its spans (not the generated bullet markers) and its `a:br` line breaks,
   * which count as one code point (U+000B) like the engine's flat text, and its fields (U+FFFC, one code point each). A paragraph without text has only its
   * placeholder <br>, which is no break.
   */
  const spansOf = (paraEl) => {
    const out = [];
    let text = false;
    for (const n of paraEl.atomNodes || paraEl.querySelectorAll("span, br")) {
      // The empty line the painter draws after a trailing line break is no text, but it proves the paragraph has a break.
      if (n.hasAttribute("data-pptx-eol")) { text = true; continue; }
      const fld = n.getAttribute("data-pptx-field");
      if (fld !== null && n.firstChild && n.firstChild.nodeType === 3) {
        // A field: one code point (its first span; a continuation span is none), the painted text is only what is shown.
        out.push({
          field: true,
          real: n.firstChild,
          shown: n.firstChild.data,
          firstChild: { data: fld === "1" ? "\ufffc" : "", nodeType: 3 },
          hasAttribute: () => false,
          getBoundingClientRect: () => n.getBoundingClientRect(),
        });
        text = true;
      } else if (n.localName === "br") {
        out.push({ br: true, el: n, firstChild: { data: "\u000b", nodeType: 3 }, hasAttribute: () => false, getBoundingClientRect: () => n.getBoundingClientRect() });
      } else if (!n.hasAttribute("data-pptx-bullet-marker") && n.firstChild && n.firstChild.nodeType === 3) {
        out.push(n);
        text = true;
      }
    }
    return text ? out : [];
  };

  /** Count code points in UTF-16 string s up to utf16Off. */
  const cpCount = (s, utf16Off) => {
    let cps = 0;
    for (let i = 0; i < utf16Off && i < s.length; ) {
      const cp = s.codePointAt(i);
      i += cp > 0xffff ? 2 : 1;
      cps++;
    }
    return cps;
  };

  /** Convert code-point offset within para text to UTF-16 offset. */
  const cpToUtf16 = (s, cpOff) => {
    let u = 0;
    let cps = 0;
    for (; cps < cpOff && u < s.length; cps++) {
      const cp = s.codePointAt(u);
      u += cp > 0xffff ? 2 : 1;
    }
    return u;
  };

  /** Code-point length of a string. */
  const cpLen = (s) => {
    let n = 0;
    for (const _ of s) n++;
    return n;
  };

  /** Compute code-point offset within shape flat text given a DOM position. */
  const domToShapeOffset = (shapeEl, domNode, utf16Off) => {
    let off = 0;
    let paraIdx = 0;
    for (const para of parasOf(shapeEl)) {
      let paraOff = 0;
      for (const span of spansOf(para)) {
        const tn = span.firstChild;
        if (span.field && span.real === domNode) {
          // A press inside a field lands before it or after it, by which half it is in.
          return off + paraOff + (tn.data && utf16Off * 2 >= domNode.data.length ? 1 : 0);
        }
        if (tn === domNode) {
          return off + paraOff + cpCount(tn.data, utf16Off);
        }
        paraOff += cpLen(tn.data);
      }
      off += paraOff;
      paraIdx++;
      off += 1; // '\n' separator
    }
    return off;
  };

  /** Convert shape flat-text code-point offset to a DOM {node, utf16Off} position. */
  const shapeToDomPos = (shapeEl, offset) => {
    let rem = offset;
    for (const para of parasOf(shapeEl)) {
      for (const span of spansOf(para)) {
        const tn = span.firstChild;
        const n = cpLen(tn.data);
        if (span.br) { rem -= 1; continue; } // the caret after a line break is the next run's start
        if (span.field) {
          if (rem <= n) return { node: span.real, utf16Off: rem ? span.real.data.length : 0 };
          rem -= n;
          continue;
        }
        if (rem <= n) {
          return { node: tn, utf16Off: cpToUtf16(tn.data, rem) };
        }
        rem -= n;
      }
      // past newline
      if (rem === 0) {
        // position at end of last span of this para
        const spans = spansOf(para).filter((s) => !s.br);
        if (spans.length) {
          const tn = spans[spans.length - 1].real || spans[spans.length - 1].firstChild;
          return { node: tn, utf16Off: tn.data.length };
        }
      }
      rem -= 1; // consume '\n'
      if (rem < 0) rem = 0;
    }
    // After all text: end of last span
    const allSpans = (shapeEl.localName === "td" ? parasOf(shapeEl).flatMap((p) => spansOf(p).filter((s) => !s.br && !s.field).map((s) => s)) : Array.from(shapeEl.querySelectorAll(".pptxv-para span"))).filter(
      (s) => !s.hasAttribute("data-pptx-bullet-marker") && s.firstChild && s.firstChild.nodeType === 3
    );
    if (!allSpans.length) return null;
    const last = allSpans[allSpans.length - 1];
    const tn = last.firstChild;
    return { node: tn, utf16Off: tn.data.length };
  };

  /** Build the flat text of a shape from DOM spans. */
  const shapeTextOf = (shapeId) => {
    const shapeEl = shapeElOf(shapeId);
    if (!shapeEl) return "";
    let text = "";
    for (const para of parasOf(shapeEl)) {
      for (const span of spansOf(para)) text += span.firstChild.data;
      text += "\n";
    }
    return text.endsWith("\n") ? text.slice(0, -1) : text;
  };

  /** Hit-test a span at client x using character boundaries (like docx-caret.js boundaryRect). */
  const hitSpanAt = (spanEl, x) => {
    const tn = spanEl.firstChild;
    if (!tn || tn.nodeType !== 3) return null;
    const r = spanEl.getBoundingClientRect();
    if (r.width < 1) return null;
    const cps = Array.from(tn.data);
    for (let k = 0; k < cps.length; k++) {
      let leftX, rightX;
      try {
        const rng = document.createRange();
        const u0 = cpToUtf16(tn.data, k);
        rng.setStart(tn, u0);
        rng.setEnd(tn, u0 + cps[k].length);
        const b = rng.getBoundingClientRect();
        leftX = b.left;
        rightX = b.right;
      } catch (_) {
        leftX = r.left + (r.width * k) / cps.length;
        rightX = r.left + (r.width * (k + 1)) / cps.length;
      }
      const mid = (leftX + rightX) / 2;
      if (x <= mid) return k;
    }
    return cps.length;
  };

  /** A point on a table cell (the table is topmost there): the cell, and the offset nearest the point in its text. */
  const cellHitAt = (hits, x, y, press) => {
    const top = hits.find((h) => dom.contains(h) && h.closest && h.closest("[data-pptx-element]"));
    const table = top && top.closest('[data-pptx-kind="table"]');
    if (!table || top.closest("[data-pptx-element]") !== table) return null;
    // A press on the table's outer frame is a press on the table (it selects it, and a drag moves it), not in a cell.
    if (press) {
      const box = table.getBoundingClientRect();
      if (Math.min(x - box.left, box.right - x, y - box.top, box.bottom - y) < BORDER_PX) return null;
    }
    const td = hits.find((h) => h.localName === "td" && table.contains(h));
    const shapeId = td && idOfCell(td);
    if (!shapeId) return null;
    let best = null;
    let bd = Infinity;
    for (const para of parasOf(td)) {
      for (const span of spansOf(para)) {
        if (span.br || span.field) continue;
        const r = span.getBoundingClientRect();
        if (!r.height) continue;
        const dy = y < r.top ? r.top - y : y > r.bottom ? y - r.bottom : 0;
        const dx = x < r.left ? r.left - x : x > r.right ? x - r.right : 0;
        if (dy * 10000 + dx < bd) { bd = dy * 10000 + dx; best = span; }
      }
    }
    const blank = blankLineNear(blankLines(parasOf(td), spansOf), y);
    if (!best) return { shapeId, offset: blank ? blank.offset : 0, direct: false, cell: true };
    const r = best.getBoundingClientRect();
    if (onBlankLine(blank, r, y)) return { shapeId, offset: blank.offset, direct: false, cell: true };
    const ci = x <= r.left ? 0 : x >= r.right ? cpLen(best.firstChild.data) : hitSpanAt(best, x) ?? cpLen(best.firstChild.data);
    return { shapeId, offset: domToShapeOffset(td, best.firstChild, cpToUtf16(best.firstChild.data, ci)), direct: false, cell: true };
  };

  /** Hit-test at (x, y) using shadow-DOM-aware elementsFromPoint. */
  const hitAt = (x, y, press = false) => {
    // elementsFromPoint on the shadow root pierces shadow boundaries correctly.
    const hits = sr.elementsFromPoint(x, y);
    const cell = cellHitAt(hits, x, y, press);
    if (cell) return cell;
    // The shape painted topmost under the point takes it: text under a shape stacked above it (a card, a picture) is not hit.
    const topShape = hits.find((h) => dom.contains(h) && h.closest && h.closest("[data-pptx-element]"))?.closest("[data-pptx-element]");
    for (const el of hits) {
      if (!dom.contains(el)) continue;
      const actualSpan = el.tagName === "SPAN" && !el.hasAttribute("data-pptx-bullet-marker") &&
        el.firstChild && el.firstChild.nodeType === 3 ? el : null;
      if (!actualSpan) continue;
      const shapeEl = shapeOf(actualSpan);
      if (!shapeEl) continue;
      if (topShape && topShape !== shapeEl.closest("[data-pptx-element]")) continue;
      const shapeId = shapeEl.dataset.elementId;
      if (!shapeId) continue;
      const ci = hitSpanAt(actualSpan, x);
      if (ci === null) continue;
      const utf16Off = cpToUtf16(actualSpan.firstChild.data, ci);
      const off = domToShapeOffset(shapeEl, actualSpan.firstChild, utf16Off);
      return { shapeId, offset: off, direct: true };
    }
    // Fallback: find nearest span of that shape by Y distance, breaking ties on the same line by X distance.
    if (!topShape) return null;
    let best = null, bd = Infinity;
    for (const shapeEl of dom.querySelectorAll('[data-pptx-kind="text"], [data-pptx-kind="shape"]')) {
      if (shapeEl.closest("[data-pptx-element]") !== topShape) continue;
      for (const span of shapeEl.querySelectorAll('.pptxv-para span')) {
        if (span.hasAttribute("data-pptx-bullet-marker")) continue;
        const tn = span.firstChild;
        if (!tn || tn.nodeType !== 3) continue;
        const r = span.getBoundingClientRect();
        if (!r.height) continue;
        const dy = y < r.top ? r.top - y : y > r.bottom ? y - r.bottom : 0;
        const dx = x < r.left ? r.left - x : x > r.right ? x - r.right : 0;
        const d = dy * 10000 + dx;
        if (d < bd) { bd = d; best = { span, shapeEl }; }
      }
    }
    if (!best) return null;
    const { span, shapeEl } = best;
    // Beside the glyphs but inside the shape places the caret; a point on no shape (empty slide, the desk) is no text hit.
    if (!hits.some((h) => shapeEl.contains(h))) return null;
    const shapeId = shapeEl.dataset.elementId;
    if (!shapeId) return null;
    const r = span.getBoundingClientRect();
    const ci = x <= r.left ? 0 : x >= r.right ? cpLen(span.firstChild.data) : hitSpanAt(span, x) ?? cpLen(span.firstChild.data);
    const utf16Off = cpToUtf16(span.firstChild.data, ci);
    // On a line without text the caret goes there, not to the nearest line with some.
    const blank = blankLineNear(blankLines(parasOf(shapeEl), spansOf), y);
    const off = onBlankLine(blank, r, y) ? blank.offset : domToShapeOffset(shapeEl, span.firstChild, utf16Off);
    // In text the user is working in (entered on a glyph or by typing, not by a press on an empty part of the box), anywhere in a
    // paragraph's box (between its wrapped lines, after a short line) is a text press at the nearest character, so a drag from
    // there selects text and does not move the shape. Elsewhere in the frame, or after an empty press, it only selects the shape.
    const inPara = editing && textEntered && caret && caret.shapeId === shapeId && parasOf(shapeEl).some((p) => {
      const b = p.getBoundingClientRect();
      return x >= b.left && x <= b.right && y >= b.top && y <= b.bottom;
    });
    return { shapeId, offset: off, direct: !!inPara };
  };

  /** Find the shape element for a given shapeId. */
  const shapeElOf = (shapeId) =>
    splitCell(shapeId) ? cellEl(dom, shapeId) : dom.querySelector(`[data-element-id="${CSS.escape(shapeId)}"]`);

  /**
   * End on a soft-wrapped line puts the caret after the line's last character (its trailing space), which is also the
   * first offset of the next line. Which of the two lines it is drawn on is the caret's affinity: `upAt` names the
   * caret object that sits at the END of the line above its offset. Every other caret move (a click, typing, an arrow)
   * makes a new caret object, so the affinity ends with it. A caret with neither mark is taken at the end of the line
   * above (where the browser draws it); Home and Up/Down mark theirs `downAt`, on the line they put it on.
   */
  let upAt = null;
  let downAt = null;
  const isUp = () => !!caret && upAt === caret;
  const isDown = () => !!caret && downAt === caret;

  /**
   * The visual lines of a paragraph as painted, in paragraph code points: `a` is the first offset of the line, `end` the
   * offset End goes to (before the line break that ends it, else after its last character), `soft` that the line wraps
   * on into the next, whose `a` equals this `end`. A paragraph ending in a line break has the empty line after it as
   * its last line. Rows are told apart by where each glyph's box sits, not by text, so mixed sizes stay on one line.
   */
  const linesOf = (atoms, eol) => {
    const ext = []; // per code point { t, b }: the glyph box's top and bottom
    let prev = null;
    const push = (r) => {
      if (r && r.height > 0) prev = { t: r.top, b: r.bottom };
      ext.push(prev);
    };
    for (const a of atoms) {
      if (a.br || a.field) {
        if (a.firstChild.data) push(a.getBoundingClientRect()); // a field's continuation span holds no code point
        continue;
      }
      const tn = a.firstChild;
      let u = 0;
      for (const c of tn.data) {
        const rg = document.createRange();
        rg.setStart(tn, u);
        rg.setEnd(tn, u + c.length);
        push([...rg.getClientRects()].find((q) => q.height > 0));
        u += c.length;
      }
    }
    const first = ext.find((e) => e); // leading glyphs with no box (collapsed space) share the first measured line
    if (!first) return null; // nothing is laid out (hidden, detached): no lines to speak of
    const chars = [...atoms.map((a) => a.firstChild.data).join("")];
    const lines = [];
    ext.forEach((e0, i) => {
      const e = e0 || first;
      const cur = lines[lines.length - 1];
      if (cur && (e.t + e.b) / 2 <= cur.b) {
        cur.t = Math.min(cur.t, e.t);
        cur.b = Math.max(cur.b, e.b);
      } else {
        if (cur) cur.next = i;
        lines.push({ a: i, t: e.t, b: e.b, next: ext.length });
      }
    });
    for (const l of lines) {
      const brEnd = chars[l.next - 1] === "\u000b";
      l.end = brEnd ? l.next - 1 : l.next;
      l.soft = !brEnd && l.next < ext.length;
    }
    if (eol) lines.push({ a: ext.length, next: ext.length, end: ext.length, soft: false });
    return lines;
  };

  /**
   * Target for Home/End: the start / end of the visual line holding the caret (a paragraph bounds it), or of the whole
   * text with Ctrl. `up` says the new caret sits at the end of a line that wraps on (see `upAt`).
   */
  const homeEndOffset = (shapeId, offset, toEnd, wholeText) => {
    const cps = [...shapeTextOf(shapeId)];
    if (wholeText) return { off: toEnd ? cps.length : 0, up: false };
    const shapeEl = shapeElOf(shapeId);
    let base = 0;
    for (const para of shapeEl ? parasOf(shapeEl) : []) {
      const atoms = spansOf(para);
      const len = atoms.reduce((n, s) => n + cpLen(s.firstChild.data), 0);
      if (offset > base + len) { base += len + 1; continue; }
      if (!len) return { off: base, up: false }; // an empty paragraph
      const lines = linesOf(atoms, eolOf(para));
      if (!lines) break;
      const at = offset - base;
      // The first offset of a line is also the end of the one above it when that wraps on: the caret's affinity picks.
      const hits = lines.filter((l) => at >= l.a && at <= l.end);
      const line = (isDown() ? hits[hits.length - 1] : hits[0]) || lines[lines.length - 1];
      if (toEnd) return { off: base + line.end, up: line.soft };
      const above = lines[lines.indexOf(line) - 1];
      return { off: base + line.a, up: false, down: !!above && above.soft };
    }
    // Not painted (another slide, a detached shape): the paragraph bounds.
    let lo = offset;
    while (lo > 0 && cps[lo - 1] !== "\n") lo--;
    let hi = offset;
    while (hi < cps.length && cps[hi] !== "\n") hi++;
    return { off: toEnd ? hi : lo, up: false };
  };

  /** Caret rect at the START of the glyph at `offset`: where a caret that begins a wrapped line is drawn. */
  const downRect = (shapeEl, offset) => {
    let rem = offset;
    for (const para of parasOf(shapeEl)) {
      for (const a of spansOf(para)) {
        const n = cpLen(a.firstChild.data);
        if (rem < n) {
          if (a.br || a.field) return null;
          const u = cpToUtf16(a.firstChild.data, rem); // the glyph itself, even when it opens a run (a wrapped line often does)
          const rg = document.createRange();
          rg.setStart(a.firstChild, u);
          rg.setEnd(a.firstChild, u + (/[\ud800-\udbff]/.test(a.firstChild.data[u]) ? 2 : 1));
          const r = [...rg.getClientRects()].find((q) => q.height > 0);
          return r ? { x: r.left, top: r.top, h: r.height } : null;
        }
        rem -= n;
      }
      rem -= 1;
    }
    return null;
  };

  /** Caret rect at the END of the glyph before `offset`: where an End on a wrapped line draws the caret. */
  const upRect = (shapeEl, offset) => {
    const pos = offset > 0 && shapeToDomPos(shapeEl, offset);
    if (!pos || !pos.node || pos.node.nodeType !== 3 || !pos.utf16Off) return null;
    const lead = pos.utf16Off > 1 && /[\udc00-\udfff]/.test(pos.node.data[pos.utf16Off - 1]) ? 2 : 1;
    const rg = document.createRange();
    rg.setStart(pos.node, pos.utf16Off - lead);
    rg.setEnd(pos.node, pos.utf16Off);
    const r = [...rg.getClientRects()].filter((q) => q.height > 0).pop();
    return r ? { x: r.right, top: r.top, h: r.height } : null;
  };

  /** Sticky x of repeated Up/Down presses: valid while the caret still sits where the last line move put it. */
  let goal = null;
  /** After `lineOffset`: the sticky x of a press that found no line to go to in that direction, else null. */
  let offEdge = null;

  /**
   * Target offset for Up/Down: the offset on the previous/next visual line whose x is nearest the sticky goal x, read
   * from the same caret rects as the painted caret. The first line's Up goes to the start, the last line's Down to the end.
   * With `enterX` the caret comes from another cell: the offset nearest that x on the first line (`down`) or the last one.
   */
  const lineOffset = (shapeId, offset, down, enterX = null) => {
    offEdge = null;
    const shapeEl = shapeElOf(shapeId);
    if (!shapeEl) return offset;
    const paras = []; // { para, atoms, base, len }: the flat-text layout, no layout reads
    let n = 0;
    for (const para of parasOf(shapeEl)) {
      const atoms = spansOf(para);
      const len = atoms.reduce((a, s) => a + cpLen(s.firstChild.data), 0);
      paras.push({ para, atoms, base: n, len });
      n += len + 1;
    }
    n -= 1;
    const cache = new Map();
    /** Client x/top of the caret at offset k, or null when it has no rect. */
    const pt = (k) => {
      if (cache.has(k)) return cache.get(k);
      let r = null;
      const p = paras.find((q) => k <= q.base + q.len);
      if (p && !p.atoms.length) {
        // An empty paragraph holds the caret on its own line: its placeholder line box.
        const b = p.para.getBoundingClientRect();
        if (b.height > 0) r = { x: b.left, top: b.top };
      } else if (p && k === p.base + p.len && p.atoms[p.atoms.length - 1].br && eolOf(p.para)) {
        // After a trailing line break: the empty line the painter draws there.
        const b = eolOf(p.para).getBoundingClientRect();
        if (b.height > 0) r = { x: b.left, top: b.top };
      } else if (p) {
        let o = p.base;
        const br = p.atoms.find((a) => { const hit = a.br && o === k; o += cpLen(a.firstChild.data); return hit; });
        const b = br && br.el.getBoundingClientRect();
        if (b && b.height > 0) {
          // The caret before a line break ends its line.
          r = { x: b.left, top: b.top };
        } else {
          // The DOM position of k within this paragraph's atoms (as shapeToDomPos, without rescanning the whole body).
          let pos = null;
          let q = p.base;
          let last = null;
          for (const a of p.atoms) {
            const L = cpLen(a.firstChild.data);
            if (!a.br) {
              last = a;
              if (k <= q + L) {
                pos = a.field ? { node: a.real, utf16Off: k > q ? a.real.data.length : 0 } : { node: a.firstChild, utf16Off: cpToUtf16(a.firstChild.data, k - q) };
                break;
              }
            }
            q += L;
          }
          if (!pos && last) { const tn = last.real || last.firstChild; pos = { node: tn, utf16Off: tn.data.length }; }
          if (pos) {
            const rg = document.createRange();
            rg.setStart(pos.node, pos.utf16Off);
            rg.setEnd(pos.node, pos.utf16Off);
            const c = rg.getBoundingClientRect();
            if (c.height > 0) r = { x: c.left, top: c.top };
          }
        }
      }
      cache.set(k, r);
      return r;
    };
    const step = down ? 1 : -1;
    const same = (a, b) => Math.abs(a.top - b.top) < 2;
    /** Of the line holding offset `k` (its first one in the direction of the move), the offset nearest the goal x. */
    const across = (k) => {
      const line = pt(k);
      let best = k;
      for (; k >= 0 && k <= n && (!pt(k) || same(pt(k), line)); k += step) {
        if (pt(k) && Math.abs(pt(k).x - goal.x) < Math.abs(pt(best).x - goal.x)) best = k;
      }
      goal.offset = best;
      return best;
    };
    if (enterX !== null) {
      let k = down ? 0 : n;
      while (k >= 0 && k <= n && !pt(k)) k += step;
      if (k < 0 || k > n) return down ? 0 : n;
      goal = { shapeId, offset: k, x: enterX };
      return across(k);
    }
    // End on a wrapped line; and in a cell the start of a line below a wrap, or Up there would leave the cell.
    const onLine = caret && caret.offset === offset ? (isUp() ? upRect(shapeEl, offset) : isDown() && splitCell(shapeId) ? downRect(shapeEl, offset) : null) : null;
    const here = onLine ? { x: onLine.x, top: onLine.top } : pt(offset);
    if (!here) return down ? n : 0;
    // Only the lines next to the caret are measured: walk to the first offset on another line, then across that line.
    let k = offset + step;
    while (k >= 0 && k <= n && (!pt(k) || same(pt(k), here))) k += step;
    const sticky = goal && goal.shapeId === shapeId && goal.offset === offset;
    if (k < 0 || k > n) {
      offEdge = sticky ? goal.x : here.x;
      return k < 0 ? 0 : n;
    }
    if (!sticky) goal = { shapeId, offset, x: here.x };
    return across(k);
  };

  // ---- Caret placement ----

  /** The empty placeholder of `shapeId`, as the engine marks it in its overlay (prompt text, hidden while edited). */
  const phBoxOf = (shapeId) => sr.querySelector(`.pptx-ph-box[data-ph-for="${CSS.escape(shapeId)}"]`);

  /** Caret rect of an empty placeholder: where its prompt starts (where the first typed letter will land). */
  const promptCaretRect = (shapeId) => {
    const para = phBoxOf(shapeId)?.querySelector(".pptxv-para");
    const sp = para && para.querySelector("span");
    if (!sp) return null;
    const rg = document.createRange();
    rg.selectNodeContents(para);
    const line = rg.getBoundingClientRect();
    const h = sp.getBoundingClientRect();
    if (!h.height) return null;
    const a = getComputedStyle(para).textAlign;
    const x = a === "center" ? (line.left + line.right) / 2 : a === "right" || a === "end" ? line.right : line.left;
    return { x, top: h.top, h: h.height };
  };

  /** The empty placeholder under a press, when the press is on one (it has no glyph to hit). */
  const emptyPhAt = (e) => {
    for (const t of sr.elementsFromPoint(e.clientX, e.clientY)) {
      const shape = dom.contains(t) && t.closest && t.closest("[data-element-id]");
      if (shape) return phBoxOf(shape.dataset.elementId) ? shape.dataset.elementId : null;
    }
    return null;
  };

  /** The paragraph with no text the flat-text `offset` is in, or null (offsets at the end of a paragraph with text are not here). */
  const emptyParaAt = (shapeEl, offset) => {
    let rem = offset;
    for (const para of parasOf(shapeEl)) {
      const len = spansOf(para).reduce((n, s) => n + cpLen(s.firstChild.data), 0);
      if (rem <= len) return len === 0 ? para : null;
      rem -= len + 1;
    }
    return null;
  };

  /** Caret rect in an empty paragraph that shows its list marker (while its text is edited): just after the marker. */
  const markerCaret = (para) => {
    const block = para.nodes ? para.nodes[0] : para;
    const marker = block && block.querySelector && block.querySelector("[data-pptx-bullet-marker]");
    if (!marker) return null;
    const m = marker.getBoundingClientRect();
    const b = block.getBoundingClientRect();
    return { x: m.right + (parseFloat(getComputedStyle(marker).marginInlineEnd) || 0), top: b.top, h: b.height };
  };

  /** Convert shape flat-text offset to a {x, top, h} client rect for caret rendering. */
  const caretRect = () => {
    if (!caret) return null;
    const shapeEl = shapeElOf(caret.shapeId);
    if (!shapeEl) return null;
    const empty = emptyParaAt(shapeEl, caret.offset);
    const afterMarker = empty && markerCaret(empty);
    if (afterMarker) return afterMarker;
    // End on a wrapped line: drawn at the end of that line, though the offset is also the next line's start.
    const up = (isUp() && upRect(shapeEl, caret.offset)) || (isDown() && downRect(shapeEl, caret.offset));
    if (up) return up;
    // On a line without text (an empty paragraph, the line after a trailing break) there is no glyph to go by.
    const blank = blankLines(parasOf(shapeEl), spansOf).find((l) => l.offset === caret.offset);
    if (blank) {
      const b = blank.node.getBoundingClientRect();
      return b.height > 0 ? { x: b.left, top: b.top, h: b.height } : null;
    }
    const pos = shapeToDomPos(shapeEl, caret.offset);
    if (!pos) return shapeEl.localName === "td" ? emptyCellCaret(shapeEl) : promptCaretRect(caret.shapeId);
    try {
      const r = document.createRange();
      r.setStart(pos.node, pos.utf16Off);
      r.setEnd(pos.node, pos.utf16Off);
      // For a collapsed range, getBoundingClientRect may be 0-width
      const b = r.getBoundingClientRect();
      if (b.height > 0) return { x: b.left, top: b.top, h: b.height };
      // Fallback: use the span rect
      const span = pos.node.parentNode;
      if (span) {
        const sb = span.getBoundingClientRect();
        // Estimate x by character position
        const paraText = pos.node.data;
        const frac = pos.utf16Off / (paraText.length || 1);
        return { x: sb.left + sb.width * frac, top: sb.top, h: sb.height };
      }
    } catch (_) { /* best-effort: no measurable geometry (detached node, stale offset) means no caret rect; null is the caller's "unknown" */ }
    return null;
  };

  let placeTries = 0;
  const place = (fresh) => {
    // A multi-selection has no caret: its shapes show handles and nudge together.
    if (el.readonly || listeners.signal.aborted || !editing || sr.querySelectorAll(".pptx-sel")[1]) { bar.style.display = "none"; return; }
    // Hide caret bar during non-collapsed selection (#561 highlight clarity).
    if (anchor && caret && anchor.shapeId === caret.shapeId && anchor.offset !== caret.offset) {
      bar.style.display = "none";
      return;
    }
    if (fresh) placeTries = 0;
    const r = caretRect();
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
    const vr = v.getBoundingClientRect();
    const dr = dom.getBoundingClientRect();
    const visible = r.top + r.h > dr.top && r.top < dr.bottom && r.x >= dr.left && r.x <= dr.right;
    bar.style.display = visible ? "block" : "none";
    bar.style.left = r.x - vr.left + "px";
    bar.style.top = r.top - vr.top + "px";
    bar.style.height = r.h + "px";
    for (const a of bar.getAnimations()) { a.cancel(); a.play(); }
  };

  // ---- Highlight overlay ----

  const mergeLineRects = (rects) => {
    const out = [];
    for (const r of rects) {
      let merged = false;
      for (const g of out) {
        const vOverlap = Math.min(r.bottom, g.bottom) - Math.max(r.top, g.top);
        const minH = Math.min(r.bottom - r.top, g.bottom - g.top);
        if (vOverlap > minH * 0.4 && r.left <= g.right + 2 && g.left <= r.right + 2) {
          g.left = Math.min(g.left, r.left);
          g.top = Math.min(g.top, r.top);
          g.right = Math.max(g.right, r.right);
          g.bottom = Math.max(g.bottom, r.bottom);
          merged = true;
          break;
        }
      }
      if (!merged) out.push({ left: r.left, top: r.top, right: r.right, bottom: r.bottom });
    }
    return out;
  };

  const drawHighlights = () => {
    hl.textContent = "";
    if (!anchor || !caret) return;
    if (anchor.shapeId !== caret.shapeId) return; // cross-shape not supported
    if (anchor.offset === caret.offset) return;
    const shapeEl = shapeElOf(anchor.shapeId);
    if (!shapeEl) return;
    const from = anchor.offset < caret.offset ? anchor.offset : caret.offset;
    const to = anchor.offset < caret.offset ? caret.offset : anchor.offset;
    const vr = v.getBoundingClientRect();
    let off = 0;
    for (const para of parasOf(shapeEl)) {
      const rects = [];
      for (const span of spansOf(para)) {
        const tn = span.firstChild;
        const n = cpLen(tn.data);
        if (span.field) {
          if (n && off + n > from && off < to) {
            const rng = document.createRange();
            rng.selectNodeContents(span.real.parentNode);
            for (const r of rng.getClientRects()) if (r.width >= 0.5 && r.height >= 1) rects.push(r);
          }
        } else if (off + n > from && off < to) {
          const s0 = cpToUtf16(tn.data, Math.max(0, from - off));
          const s1 = cpToUtf16(tn.data, Math.min(n, to - off));
          if (s1 > s0) {
            try {
              const rng = document.createRange();
              rng.setStart(tn, s0);
              rng.setEnd(tn, s1);
              for (const r of rng.getClientRects()) {
                if (r.width >= 0.5 && r.height >= 1) rects.push(r);
              }
            } catch (_) { /* best-effort: a stale offset yields no rects for this run; the others still count */ }
          }
        }
        off += n;
      }
      off += 1; // '\n'
      rects.sort((a, b) => a.left - b.left);
      for (const m of mergeLineRects(rects)) {
        const d = document.createElement("div");
        d.className = "nxph-r";
        d.style.left = m.left - vr.left + "px";
        d.style.top = m.top - vr.top + "px";
        d.style.width = m.right - m.left + "px";
        d.style.height = m.bottom - m.top + "px";
        hl.appendChild(d);
      }
    }
  };

  // ---- Selection state ----

  const selText = () => {
    if (!anchor || !caret || anchor.shapeId !== caret.shapeId) return "";
    if (anchor.offset === caret.offset) return "";
    const shapeEl = shapeElOf(anchor.shapeId);
    if (!shapeEl) return "";
    const from = Math.min(anchor.offset, caret.offset);
    const to = Math.max(anchor.offset, caret.offset);
    const parts = [];
    let off = 0;
    for (const para of parasOf(shapeEl)) {
      const spans = spansOf(para);
      let pLen = 0;
      for (const s of spans) pLen += cpLen(s.firstChild.data);
      const pStart = off;
      const pEnd = off + pLen;
      off = pEnd + 1;
      if (pEnd < from || pStart > to) continue;
      if (pLen === 0) {
        if (from <= pStart && to > pStart) parts.push("");
        continue;
      }
      if ((pEnd === from && to > pEnd) || (pStart === to && from < pStart)) {
        parts.push("");
        continue;
      }
      let chunk = "";
      let sOff = pStart;
      for (const s of spans) {
        const t = s.firstChild.data;
        const n = cpLen(t);
        if (s.field) {
          if (n && sOff + n > from && sOff < to) chunk += s.shown;
        } else if (sOff + n > from && sOff < to) {
          chunk += t.slice(
            cpToUtf16(t, Math.max(0, from - sOff)),
            cpToUtf16(t, Math.min(n, to - sOff)),
          );
        }
        sOff += n;
      }
      parts.push(chunk);
    }
    return parts.join("\n");
  };

  /** The caret's, or the selection's, `[from, to]` offsets (code points) in its shape's text. */
  const selRange = () => {
    const a = anchor && anchor.shapeId === caret.shapeId ? anchor.offset : caret.offset;
    return [Math.min(a, caret.offset), Math.max(a, caret.offset)];
  };

  const selArg = () => {
    if (!anchor || !caret || anchor.shapeId !== caret.shapeId) return null;
    if (anchor.offset === caret.offset) return null;
    return `${anchor.shapeId}:${anchor.offset}:${caret.offset}`;
  };

  const updateSel = () => {
    if (!anchor || !caret || anchor.shapeId !== caret.shapeId ||
        anchor.offset === caret.offset) {
      el._nxPptxSel = null;
      return;
    }
    el._nxPptxSel = {
      anchorK,
      // Raw JS positions used by s.js (available immediately, no WASM round-trip needed)
      anchorPos: { shapeId: anchor.shapeId, offset: anchor.offset },
      caretPos: { shapeId: caret.shapeId, offset: caret.offset },
      text: selText(),
    };
  };

  const clearSel = () => {
    anchor = null; anchorK = null; el._nxPptxSel = null;
    drawHighlights();
  };

  // ---- Sync model ----

  // Caret syncs still waiting on the engine. A command that reads the selection (a paste) waits for them first, so a
  // late reply can neither change what the command sees nor move the caret after it.
  const syncs = new Set();
  const tracked = (p) => {
    syncs.add(p);
    const done = () => syncs.delete(p);
    p.then(done, done);
    return p;
  };
  el._nxPptxSynced = () => Promise.allSettled([...syncs]);

  const syncModel = (hit) => tracked(syncModelRun(hit));
  const syncModelRun = async (hit) => {
    // Generation counter: discard responses from stale (superseded) calls.
    const mySeq = ++syncSeq;
    const r = await el.shellAction("pptx-caret", `${hit.shapeId}:${hit.offset}`);
    if (syncSeq !== mySeq) return; // stale — a newer syncModel started
    if (r && r.k) {
      caretK = r.k;
      const [sid, off] = r.k;
      const same = caret && caret.shapeId === sid && caret.offset === off; // the engine confirms the offset asked for
      const [up, down] = [same && isUp(), same && isDown()];
      caret = { shapeId: sid, offset: off };
      if (up) upAt = caret;
      if (down) downAt = caret;
      updateSel();
      drawHighlights();
      place(true);
    }
  };

  const setFromK = (k) => {
    caretK = k || null;
    if (!k) { caret = null; drawHighlights(); place(true); return; }
    const [sid, off] = k;
    caret = { shapeId: sid, offset: off };
    updateSel();
    drawHighlights();
    place(true);
  };

  const editable = () => el.readonly === false && el.document;

  // ---- Table cells ----

  /** The first cell of the selected table, as a cell id, when the selection is tables only; else null. */
  const firstCellOfSelectedTable = () => {
    const sel = [...sr.querySelectorAll(".pptx-sel[data-for]")].map((n) => sr.querySelector(`[data-element-id="${CSS.escape(n.dataset.for)}"]`));
    if (!sel.length || !sel.every((n) => n && n.getAttribute("data-pptx-kind") === "table")) return null;
    const td = sel[0].querySelector("td[data-row-index]");
    return td && idOfCell(td);
  };

  /** The one selected shape that holds text (or can), as its id; null for several, a picture, a chart or a table. */
  const textShapeSelected = () => {
    const sel = sr.querySelectorAll(".pptx-sel[data-for]");
    const id = sel.length === 1 ? sel[0].dataset.for : null;
    return id && /^(text|shape)$/.test(shapeElOf(id)?.getAttribute("data-pptx-kind") || "") ? id : null;
  };

  /** Edit a cell, the caret at the end of its text. */
  const enterCell = async (id) => {
    lastCell = id;
    anchor = null; anchorK = null; el._nxPptxSel = null;
    caret = { shapeId: id, offset: cpLen(shapeTextOf(id)) };
    caretK = null;
    setEditing(true);
    place(true); drawHighlights();
    await syncModel(caret);
  };

  /** Tab / Shift+Tab: the engine picks the next cell (and adds a row after the last one); the text in it is selected. */
  const moveCell = async (back) => {
    if (cells.active) await cells.clear();
    const r = await el.shellAction("pptx-cell", back ? "prev" : "next");
    if (r && r.pe) { refusal(el, note, r.pe); return; }
    if (!r || !r.k) return;
    const [id, len] = r.k;
    lastCell = id;
    syncSeq++;
    anchor = len ? { shapeId: id, offset: 0 } : null;
    anchorK = len ? [id, 0] : null;
    caret = { shapeId: id, offset: len };
    caretK = r.k;
    setEditing(true);
    updateSel(); place(true); drawHighlights();
  };

  /**
   * What Tab (`back` false) or Shift+Tab does in a table cell with a collapsed caret at the start of a bulleted or numbered
   * paragraph that can still change level: `home.indent` or `home.outdent`. Null everywhere else (the key moves to another
   * cell). The painted paragraph block carries its list kind and level.
   */
  const listLevelCommand = (back) => {
    if (!editing || !caret || !splitCell(caret.shapeId)) return null;
    const [lo, hi] = selRange();
    if (lo !== hi) return null;
    const before = [...shapeTextOf(caret.shapeId)].slice(0, lo);
    if (before.length && before[before.length - 1] !== "\n") return null;
    const td = cellEl(dom, caret.shapeId);
    const block = td && cellParas(td)[before.filter((c) => c === "\n").length]?.nodes[0];
    if (!block || !block.getAttribute || block.getAttribute("data-pptx-list-kind") === null) return null;
    const level = Number(block.getAttribute("data-pptx-list-level"));
    if (back ? level === 0 : level >= 8) return null;
    return back ? "home.outdent" : "home.indent";
  };

  // ---- Pointer events ----

  listen(v, "pointerdown", (e) => {
    if (e.button !== 0 || !editable()) return;
    // A handle sits on top of the shape's text; its press belongs to the engine, never to a caret placement.
    handleDrag = !!(e.target.closest && e.target.closest(".pptx-handle"));
    if (handleDrag) return;
    held = true;
    // Wrap editorKey now so the selection-aware path is live before any
    // beforeinput/insertText event that follows a click (soft keyboard, IME).
    wrapDoc();
    preReplaceState = null;
    note.clear();
    const now = performance.now();
    if (now - lastDownAt < 500 && Math.hypot(e.clientX - lastDownX, e.clientY - lastDownY) <= 5) {
      clickCount++;
    } else {
      clickCount = 1;
    }
    // Format Painter armed: every click picks a paint target (the shape), so two quick paints are not a word select.
    if (el.hasAttribute("data-painter")) clickCount = 1;
    lastDownAt = now;
    lastDownX = e.clientX;
    lastDownY = e.clientY;
    const detail = e.detail || clickCount;

    // A press on the table's frame is on the table and not in a cell's text: no hit.
    const hit = hitAt(e.clientX, e.clientY, true);
    // Shift+click in another cell of the table the caret is in selects the cells between them as a range (the first one
    // stays the start, so a second Shift+click moves the far corner).
    if (hit && hit.cell && e.shiftKey && !e.ctrlKey && !e.metaKey && editing && caret && twoCellsOfOneTable(caret.shapeId, hit.shapeId)) {
      e.stopPropagation();
      e.preventDefault();
      el._nxpTa?.focus({ preventScroll: true });
      const start = splitCell(caret.shapeId);
      const to = splitCell(hit.shapeId);
      dragStarted = false;
      textDragActive = false;
      anchor = null; anchorK = null; el._nxPptxSel = null;
      void cells.set(start.table, cells.active ? cells.range.from : [start.row, start.col], [to.row, to.col]);
      drawHighlights(); updateSel(); place(true);
      return;
    }
    // Any other press ends a range of cells.
    if (cells.active) void cells.clear();
    // A click in an empty placeholder puts the caret at its start: its prompt goes and typing fills it in.
    const phId = !hit && !e.shiftKey && !e.ctrlKey && !e.metaKey && !el.hasAttribute("data-painter") ? emptyPhAt(e) : null;
    if (phId) {
      dragStarted = false;
      textDragActive = false;
      anchor = null;
      anchorK = null;
      el._nxPptxSel = null;
      caret = { shapeId: phId, offset: 0 };
      setEditing(true);
      v.setPointerCapture(e.pointerId);
      place(true);
      void syncModel(caret);
      return;
    }
    // Empty slide, a shape without text, or a Shift/Ctrl multi-select toggle: no caret, the engine selects.
    const extend = hit && e.shiftKey && editing && caret && caret.shapeId === hit.shapeId;
    if (!hit || ((e.shiftKey || e.ctrlKey || e.metaKey) && !extend)) {
      clearSel(); caret = null; caretK = null; setEditing(false); place(true);
      return;
    }

    dragStarted = false; // reset for this new click/drag sequence

    // A table cell takes the click like a text box takes it in its text (below): the caret goes to the click point and
    // the cell is edited; Shift+click, double and triple click and a drag select text inside the cell.
    if (hit.cell) lastCell = hit.shapeId;

    if (detail >= 3) {
      // Triple-click: select the paragraph under the pointer, with its paragraph mark (the '\n' that ends it) when a
      // paragraph follows, as PowerPoint does. Ctrl+A still selects the whole shape's text.
      e.preventDefault();
      const mySeq = ++syncSeq;
      const shapeEl = shapeElOf(hit.shapeId);
      if (!shapeEl) return;
      const flat = [...shapeTextOf(hit.shapeId)];
      const at = Math.min(hit.offset, flat.length);
      let paraStart = at;
      while (paraStart > 0 && flat[paraStart - 1] !== "\n") paraStart--;
      let paraEnd = at;
      while (paraEnd < flat.length && flat[paraEnd] !== "\n") paraEnd++;
      if (paraEnd < flat.length) paraEnd++; // the paragraph mark
      anchor = { shapeId: hit.shapeId, offset: paraStart };
      anchorK = null;
      caret = { shapeId: hit.shapeId, offset: paraEnd };
      caretK = null;
      setEditing(true); // triple-click selects text: arrows move the caret
      v.setPointerCapture(e.pointerId);
      updateSel(); place(true); drawHighlights();
      void tracked((async () => {
        const [ra, rc] = await Promise.all([
          el.shellAction("pptx-caret", `${hit.shapeId}:${paraStart}`),
          el.shellAction("pptx-caret", `${hit.shapeId}:${paraEnd}`),
        ]);
        if (syncSeq !== mySeq) return;
        anchorK = ra && ra.k;
        if (rc && rc.k) { caretK = rc.k; const [, o] = rc.k; caret = { shapeId: hit.shapeId, offset: o }; }
        updateSel(); drawHighlights();
      })());
      return;
    }

    if (detail === 2) {
      // Double-click: select word
      e.preventDefault();
      const mySeq = ++syncSeq;
      const shapeEl = shapeElOf(hit.shapeId);
      if (!shapeEl) return;
      const text = shapeTextOf(hit.shapeId);
      const cps = [...text];
      const pos = Math.min(hit.offset, cps.length);
      const isW = (ch) => /\w/.test(ch);
      let start = pos, end = pos;
      const inW = (pos < cps.length && isW(cps[pos])) || (pos > 0 && isW(cps[pos - 1]));
      if (inW) {
        start = pos > 0 && isW(cps[pos - 1]) ? pos - 1 : pos;
        while (start > 0 && isW(cps[start - 1])) start--;
        while (end < cps.length && isW(cps[end])) end++;
      }
      if (start === end && start < cps.length) end = start + 1;
      anchor = { shapeId: hit.shapeId, offset: start };
      anchorK = null;
      caret = { shapeId: hit.shapeId, offset: end };
      caretK = null;
      setEditing(true); // double-click selects a word: arrows move the caret
      v.setPointerCapture(e.pointerId);
      updateSel(); place(true); drawHighlights();
      void tracked((async () => {
        const [ra, rc] = await Promise.all([
          el.shellAction("pptx-caret", `${hit.shapeId}:${start}`),
          el.shellAction("pptx-caret", `${hit.shapeId}:${end}`),
        ]);
        if (syncSeq !== mySeq) return;
        anchorK = ra && ra.k;
        if (rc && rc.k) { caretK = rc.k; const [, o] = rc.k; caret = { shapeId: hit.shapeId, offset: o }; }
        updateSel(); drawHighlights();
      })());
      return;
    }

    if (e.shiftKey && caret && caret.shapeId === hit.shapeId) {
      // Shift+click: extend text selection without letting pptx_drag toggle-deselect the shape.
      e.stopPropagation();
      e.preventDefault();
      el._nxpTa?.focus({ preventScroll: true });
      if (!anchor) { anchor = { shapeId: caret.shapeId, offset: caret.offset }; anchorK = caretK; }
      caret = { shapeId: hit.shapeId, offset: hit.offset };
      setEditing(true); // Shift+click extends a text selection: arrows move the caret
      updateSel(); drawHighlights(); place(true);
      void syncModel(hit).then(() => { drawHighlights(); updateSel(); });
      return;
    }

    // Single click: a glyph, or the text area of a text box, edits (caret at the click); its border, a non-text
    // area or a press that goes on to drag only selects the shape.
    const shapeEl = shapeElOf(hit.shapeId);
    const box = shapeEl.getBoundingClientRect();
    const onBorder = Math.min(e.clientX - box.left, box.right - e.clientX, e.clientY - box.top, box.bottom - e.clientY) < BORDER_PX;
    const inText = parasOf(shapeEl).some((p) => {
      const r = p.getBoundingClientRect();
      return e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
    });
    // Format Painter armed: a press in a shape's text picks that text (the word under it, or the dragged range) as the paint
    // target, so the caret is placed like a click there; its border or a non-text area picks the whole shape. A press in a table cell
    // picks the word under it with the cell's own look, and a drag over cells picks those cells.
    const brush = el.hasAttribute("data-painter");
    const edit = brush ? !!hit.cell || (!onBorder && (!!hit.direct || inText)) : !!hit.direct || !!hit.cell || (!onBorder && (shapeEl.dataset.pptxKind === "text" || inText));
    textDragActive = !!hit.direct || !!hit.cell || (brush && edit); // a drag in a cell selects its text; the table moves by its frame
    anchor = { shapeId: hit.shapeId, offset: hit.offset };
    anchorK = null;
    el._nxPptxSel = null;
    caret = { shapeId: hit.shapeId, offset: hit.offset };
    setEditing(edit, !hit.direct && !hit.cell);
    v.setPointerCapture(e.pointerId);
    place(true);
    const clickSeq = syncSeq + 1;
    void syncModel(hit).then(() => {
      if (syncSeq !== clickSeq) return;
      // After model confirms, anchorK = caretK for accurate selection reporting.
      // Do NOT set anchor = caret: pointerup already cleared anchor for simple
      // clicks. Re-setting it here triggers selection-delete on the next typed
      // char (#561 typing fix). For drags, anchor is maintained by pointermove.
      anchorK = caretK;
    });
  }, true);

  listen(v, "pointermove", (e) => {
    if (handleDrag || !v.hasPointerCapture(e.pointerId) || !editable()) return;
    dragStarted = true; // a drag is in progress
    // A drag that began off a glyph moves or resizes the shape: leave the text position alone, and the caret
    // behind (the shape is just selected while it travels).
    if (!textDragActive) {
      if (editing && Math.hypot(e.clientX - lastDownX, e.clientY - lastDownY) > 4) setEditing(false);
      return;
    }
    e.stopPropagation();
    const hit = hitAt(e.clientX, e.clientY);
    // A drag from one cell into another cell of its table selects the cells between them as a range, and the text selection
    // in the first cell goes. Back in the first cell it is a text selection again.
    const dragCell = cells.active ? cells.range : anchor && splitCell(anchor.shapeId) && { table: splitCell(anchor.shapeId).table, from: [splitCell(anchor.shapeId).row, splitCell(anchor.shapeId).col] };
    if (dragCell && hit && hit.cell) {
      const to = splitCell(hit.shapeId);
      if (to.table === dragCell.table) {
        if (to.row === dragCell.from[0] && to.col === dragCell.from[1]) {
          if (cells.active) void cells.clear();
        } else {
          if (anchor) {
            caret = { shapeId: caret ? caret.shapeId : anchor.shapeId, offset: caret ? caret.offset : anchor.offset };
            anchor = null; anchorK = null; el._nxPptxSel = null;
          }
          void cells.set(dragCell.table, dragCell.from, [to.row, to.col]);
          drawHighlights(); updateSel(); place(true);
          return;
        }
      }
    }
    if (!hit || !anchor || hit.shapeId !== anchor.shapeId) return;
    caret = { shapeId: hit.shapeId, offset: hit.offset };
    place(true); drawHighlights(); updateSel();
    void syncModel(hit);
  }, true);

  listen(v, "pointercancel", () => { held = false; }, true);
  listen(v, "pointerup", (e) => {
    handleDrag = false;
    held = false;
    if (!v.hasPointerCapture(e.pointerId)) return;
    textDragActive = false;
    v.releasePointerCapture(e.pointerId);
    if (anchor && caret && anchor.shapeId === caret.shapeId && anchor.offset === caret.offset) {
      anchor = null; anchorK = null; el._nxPptxSel = null; drawHighlights();
    }
  }, true);

  // ---- Keyboard handling ----

  // Saved pre-replace state for single-step undo restoration (#561).
  let preReplaceState = null;

  // Word / paragraph targets come from the engine (UAX #29, shared with docx): code points in, code points out.
  const mac = /mac|iphone|ipad|ipod/i.test((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "");
  /** Ctrl (Option on macOS) held for a word / paragraph step. */
  const wordMod = (e) => !e.metaKey && (e.ctrlKey ? !e.altKey : mac && e.altKey);
  const wordTarget = async (c, k) => {
    const r = await el.shellAction("pptx-word-nav", JSON.stringify({ text: shapeTextOf(c.shapeId), at: c.offset, k }));
    return r && typeof r.o === "number" ? r.o : c.offset;
  };

  const wrapDoc = () => {
    const d = el.document;
    if (!d || d._nxpc) return;
    d._nxpc = 1;
    // AutoCorrect as you type: the engine corrects once it is told what to.
    // The first typed key waits for that (half a second at most), or the first word would go uncorrected.
    let ready = Promise.race([
      import("./pptx-autocorrect.js").then((m) => m.applyAutocorrect(el, origAction)).catch((e) => el._emitError(e)),
      new Promise((r) => setTimeout(r, 500)),
    ]);
    const orig = d.editorKey.bind(d);
    const inner = async (ev, mac) => {
      const hasSelection = anchor && caret && anchor.shapeId === caret.shapeId &&
        anchor.offset !== caret.offset;
      const refuse = (pe) => refusal(el, note, pe);
      // Any key but a modifier ends a range of cells (the caret is still in the cell the range started in).
      if (cells.active && !/^(Shift|Control|Alt|Meta|CapsLock)$/.test(ev.key)) void cells.clear();
      // A multi-character key is a run of plain characters the key queue folded together (pptx-keys.js).
      const isTyping = !ev.ctrlKey && !ev.metaKey && !ev.altKey && (ev.key.length === 1 || ev.run === true);
      if (isTyping && ready) {
        await ready;
        ready = null;
      }
      const isDelete = ev.key === "Backspace" || ev.key === "Delete";
      const isEnter = ev.key === "Enter";
      // Delete / Backspace on a selected shape (not text editing) remove the shape, as the ribbon Delete does.
      if (isDelete && !editing && !hasSelection && sr.querySelector(".pptx-sel")) {
        preReplaceState = null;
        try {
          await cmdAction("cmd", "home.delete");
        } catch (err) {
          el._fail && el._fail(err);
          return { handled: false };
        }
        return { handled: true };
      }
      // Typing into a shape enters text edit. With nothing selected there is no shape to type into: the keys do nothing
      // (the engine ignores them too), and no text edit starts on a shape the user never picked. A table selected as a
      // whole has no cell to type into either, so its keys do nothing until a cell is clicked, Tab'd to or F2'd.
      if ((isTyping || isDelete || isEnter) && (caret || (sr.querySelector(".pptx-sel") && !firstCellOfSelectedTable()))) {
        setEditing(true);
      }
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
          el._nxPptxSel = saved.pptxSel;
          updateSel();
          drawHighlights();
          place(true);
        }
        return r;
      }

      if (hasSelection && isTyping) {
        // Atomic replace: delete selection + insert char in one undo step (#561).
        const arg = selArg();
        if (arg) {
          preReplaceState = {
            anchor: anchor ? { ...anchor } : null,
            caret: caret ? { ...caret } : null,
            anchorK,
            caretK,
            pptxSel: el._nxPptxSel ? { ...el._nxPptxSel, anchorPos: el._nxPptxSel.anchorPos && { ...el._nxPptxSel.anchorPos }, caretPos: el._nxPptxSel.caretPos && { ...el._nxPptxSel.caretPos } } : null,
          };
          const cr = await el.shellAction("pptx-sel-replace", `${arg}:${ev.key.codePointAt(0)}`);
          // A refusal (a merged cell): nothing changed, the selection stays, the message says why.
          if (cr && cr.pe) { preReplaceState = null; refuse(cr.pe); return { handled: true }; }
          anchor = null; anchorK = null; el._nxPptxSel = null;
          drawHighlights();
          if (cr && cr.k) setFromK(cr.k);
          return { handled: true, k: cr && cr.k };
        }
      }

      // Ctrl+Backspace / Ctrl+Delete (Option on macOS): one undo step, through the same range delete as a selection.
      if (isDelete && !hasSelection && editing && caret && wordMod(ev)) {
        const to = await wordTarget(caret, ev.key === "Backspace" ? "dl" : "dr");
        const [lo, hi] = [Math.min(to, caret.offset), Math.max(to, caret.offset)];
        preReplaceState = null;
        if (lo === hi) return { handled: true };
        const dr = await el.shellAction("pptx-sel-delete", `${caret.shapeId}:${lo}:${hi}`);
        if (dr && dr.pe) { refuse(dr.pe); return { handled: true }; }
        if (dr && dr.k) setFromK(dr.k);
        return { handled: true, k: dr && dr.k };
      }
      if (hasSelection && (isDelete || isEnter)) {
        const arg = selArg();
        if (arg) {
          preReplaceState = isDelete ? {
            anchor: anchor ? { ...anchor } : null,
            caret: caret ? { ...caret } : null,
            anchorK,
            caretK,
            pptxSel: el._nxPptxSel ? { ...el._nxPptxSel, anchorPos: el._nxPptxSel.anchorPos && { ...el._nxPptxSel.anchorPos }, caretPos: el._nxPptxSel.caretPos && { ...el._nxPptxSel.caretPos } } : null,
          } : null;
          const dr = await el.shellAction("pptx-sel-delete", arg);
          if (dr && dr.pe) { preReplaceState = null; refuse(dr.pe); return { handled: true }; }
          anchor = null; anchorK = null; el._nxPptxSel = null;
          drawHighlights();
          if (dr && dr.k) setFromK(dr.k);
          if (isDelete) return { handled: true, k: dr && dr.k };
        }
      }
      if (!hasSelection && !isUndo && (isTyping || isDelete || isEnter)) {
        preReplaceState = null;
      }
      const r = await orig(ev, mac);
      if (r && r.pe) refuse(r.pe);
      if (r && r.handled) {
        if (r.k) setFromK(r.k);
        // Typed on a new slide with nothing selected: the engine put the text in its title, which is now being edited.
        if (isTyping && r.k && !editing) setEditing(true);
        // Clear selection on any handled non-typing key
        if (anchor) { anchor = null; anchorK = null; el._nxPptxSel = null; drawHighlights(); }
      }
      return r;
    };
    // Serialize keys: the selection-replace path awaits the worker before it clears the selection, so a
    // second keystroke arriving in that window used to replace the already-replaced text and drop characters.
    // The queue also folds characters (and arrow nudges) that pile up behind a slow commit into one send.
    const kq = keyQueue(el, inner, () => anchor && caret && anchor.shapeId === caret.shapeId && anchor.offset !== caret.offset,
      () => !editing && !!sr.querySelector(".pptx-sel"));
    el._nxPptxKeys = kq;
    d.editorKey = (ev, mac) => kq.key(ev, mac);
  };

  /** Where a paste goes: "shape:from:to" over a text selection, else "shape:offset" at the caret. */
  el._nxPptxAt = () => selArg() || (caret ? `${caret.shapeId}:${caret.offset}` : null);
  /** A paste landed: drop the selection and put the caret after the pasted text. */
  el._nxPptxAfterPaste = (k) => {
    preReplaceState = null;
    anchor = null; anchorK = null; el._nxPptxSel = null;
    drawHighlights();
    if (k) setFromK(k);
  };

  listen(v, "keydown", (e) => {
    if (!editable()) return;
    wrapDoc();
    // Alt+Left / Alt+Right rotate the selected shape (browser Back otherwise): the default is cancelled here, at once,
    // because the shortcut lookup that decides what the key does is asynchronous and the page would be gone by then.
    if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) e.preventDefault();
    // F4 does the last action again on what is selected now (the engine knows what that was).
    if (e.key === "F4" && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      e.stopImmediatePropagation();
      el.shellAction("cmd", "edit.repeat").then(() => el._tick(), (err) => el._fail && el._fail(err));
      return;
    }
    // New Slide joins the queue of typed keys at once: behind the asynchronous shortcut lookup, the characters typed next
    // went to the old slide.
    if ((mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) && !e.altKey && !e.shiftKey && !e.repeat && /^m$/i.test(e.key)) {
      e.preventDefault();
      e.stopImmediatePropagation();
      el.shellAction("cmd", "insert.slide").then(() => el._tick(), (err) => el._fail && el._fail(err));
      return;
    }
    // Ctrl+Enter: on to the next title or body placeholder with its text selected; after the last one, a new slide.
    if (e.key === "Enter" && (mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey) && !e.altKey && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      e.stopImmediatePropagation();
      const go = async () => {
        const r = await el.shellAction("pptx-tab", "placeholder"), id = r && r.id;
        if (id) await tracked(el._nxPptxSelectRange(id, 0, cpLen(shapeTextOf(id))));
        else await commandInOrder("insert.slide");
        el._tick();
      };
      (el._nxPptxKeys ? el._nxPptxKeys.order(go) : go()).catch((err) => el._fail && el._fail(err));
      return;
    }
    if (e.key === "Escape" && !held) {
      note.clear();
      if (editing && caret && splitCell(caret.shapeId)) {
        // Leave the cell: the table stays selected, with no cell picked (typing does nothing; F2 or a click picks one).
        lastCell = caret.shapeId;
        clearSel();
        caret = null; caretK = null;
        setEditing(false);
        place(true);
      } else if (editing) {
        // Edit -> select: the shape stays selected, solid outline, no caret.
        clearSel();
        setEditing(false);
      } else if (sr.querySelector(".pptx-sel")) {
        // Select -> none.
        clearSel(); caret = null; caretK = null;
        setMode("none");
        place(true);
      }
    }

    // F2 on a table: edit the cell last edited (the first one when none was), the caret at the end of its text.
    if (e.key === "F2" && !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && !e.isComposing && !(editing && caret && splitCell(caret.shapeId))) {
      const first = firstCellOfSelectedTable();
      const id = first && lastCell && splitCell(lastCell).table === splitCell(first).table && cellEl(dom, lastCell) ? lastCell : first;
      if (id) {
        e.preventDefault();
        e.stopImmediatePropagation();
        const go = () => tracked(enterCell(id));
        (el._nxPptxKeys ? el._nxPptxKeys.order(go) : go()).catch((err) => el._fail && el._fail(err));
        return;
      }
    }

    // F2 or Enter on one selected shape edits its text with all of it selected; F2 again goes back to the shape.
    const plainKey = !e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && !e.isComposing;
    if (plainKey && e.key === "F2" && editing && caret && !splitCell(caret.shapeId)) {
      e.preventDefault();
      e.stopImmediatePropagation();
      clearSel();
      setEditing(false);
      return;
    }
    if (plainKey && !editing && (e.key === "F2" || e.key === "Enter")) {
      const id = textShapeSelected();
      if (id) {
        e.preventDefault();
        e.stopImmediatePropagation();
        const go = () => tracked(el._nxPptxSelectRange(id, 0, cpLen(shapeTextOf(id))));
        (el._nxPptxKeys ? el._nxPptxKeys.order(go) : go()).catch((err) => el._fail && el._fail(err));
        return;
      }
    }

    // Tab and Shift+Tab in a table go to the next and the previous cell; Tab in the last cell adds a row. They never
    // leave the table. Like PowerPoint, with the caret at the start of a bulleted or numbered paragraph they change its
    // list level instead (a plain Tab never types a tab in a cell).
    if (e.key === "Tab" && !e.altKey && !e.ctrlKey && !e.metaKey && !e.isComposing && (firstCellOfSelectedTable() || (caret && splitCell(caret.shapeId) && editing))) {
      e.preventDefault();
      e.stopImmediatePropagation();
      // It waits for the keys already queued, and goes ahead of the ones typed since: they belong to the next cell.
      const go = async () => {
        const cmd = listLevelCommand(e.shiftKey);
        if (cmd) await commandInOrder(cmd);
        else await tracked(moveCell(e.shiftKey));
        el._tick();
      };
      (el._nxPptxKeys ? el._nxPptxKeys.order(go) : go()).catch((err) => el._fail && el._fail(err));
      return;
    }

    // Ctrl/Cmd+A while editing text selects all of that shape's text (typing then replaces it); with only a shape
    // selected it falls through to select-all-objects.
    if (editing && caret && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && (e.key === "a" || e.key === "A")) {
      e.preventDefault();
      e.stopImmediatePropagation();
      const selectAll = async () => {
        if (!caret) return;
        const shapeId = caret.shapeId;
        const total = cpLen(shapeTextOf(shapeId));
        const mySeq = ++syncSeq;
        anchor = { shapeId, offset: 0 };
        caret = { shapeId, offset: total };
        updateSel(); place(true); drawHighlights();
        const [ra, rc] = await Promise.all([
          el.shellAction("pptx-caret", `${shapeId}:0`),
          el.shellAction("pptx-caret", `${shapeId}:${total}`),
        ]);
        if (syncSeq !== mySeq) return;
        anchorK = ra && ra.k;
        if (rc && rc.k) { caretK = rc.k; const [, o] = rc.k; caret = { shapeId, offset: o }; }
        updateSel(); drawHighlights();
      };
      const go = el._nxPptxKeys ? el._nxPptxKeys.order(() => tracked(selectAll())) : tracked(selectAll());
      go.catch((err) => el._fail && el._fail(err));
      return;
    }

    // Tab / Shift+Tab with no text being edited (nothing selected, or a shape selected, also right after Esc) select the next /
    // previous shape of the slide in z-order, wrapping round, as PowerPoint does; the engine picks it (`pptx-tab`). A slide with
    // no shapes, or a selected table (its cells are #1211), leaves Tab alone. F6 still moves focus to the next region.
    if (e.key === "Tab" && !e.altKey && !e.ctrlKey && !e.metaKey && !e.isComposing && !(editing && caret) && sr.querySelector("[data-element-id]")) {
      const picked = [...sr.querySelectorAll(".pptx-sel[data-for]")].map((n) => sr.querySelector(`[data-element-id="${CSS.escape(n.dataset.for)}"]`));
      if (!(picked.length > 0 && picked.every((n) => n && n.getAttribute("data-pptx-kind") === "table"))) {
        e.preventDefault();
        e.stopImmediatePropagation();
        const cycle = async () => {
          const r = await el.shellAction("pptx-tab", e.shiftKey ? "prev" : "next");
          clearSel(); caret = null; caretK = null; setEditing(false); place(true);
          el._tick();
          if (r && r.tab && r.tab.name) (await import("./sr-live.js")).announce(el, r.tab.name);
        };
        (el._nxPptxKeys ? el._nxPptxKeys.order(cycle) : cycle()).catch((err) => el._fail && el._fail(err));
        return;
      }
    }

    // Tab / Shift+Tab and Alt+Shift+Right / Left demote and promote the paragraph, as PowerPoint does, through the
    // ribbon's Increase / Decrease List Level. Tab never leaves a text box that is being edited. (Tab in a table's cells
    // is handled above.)
    if (!e.isComposing && !e.ctrlKey && !e.metaKey) {
      const tab = e.key === "Tab" && !e.altKey;
      const alt = e.altKey && e.shiftKey && (e.key === "ArrowRight" || e.key === "ArrowLeft");
      const sel = [...sr.querySelectorAll(".pptx-sel[data-for]")].map((n) => sr.querySelector(`[data-element-id="${CSS.escape(n.dataset.for)}"]`));
      const table = sel.length > 0 && sel.every((n) => n && n.getAttribute("data-pptx-kind") === "table");
      if ((tab || alt) && ((editing && caret) || (tab && table))) {
        e.preventDefault();
        e.stopImmediatePropagation();
        if (editing && caret) {
          const back = tab ? e.shiftKey : e.key === "ArrowLeft";
          // Like PowerPoint, a plain Tab in the middle of a paragraph types a tab; at the start of a paragraph, or over
          // a selection that spans paragraphs, it demotes them. Shift+Tab and Alt+Shift+arrows always change level.
          // The decision waits for the keys already queued (an End just before Tab has not moved the caret yet), and what
          // it does goes ahead of the keys pressed since.
          const go = async () => {
            if (!caret) return;
            const [lo, hi] = selRange();
            let change = back || alt || lo === 0;
            // With only a caret the engine says whether a paragraph starts there: the slide may not show the empty bullet
            // Enter just made (yet, or at all for one at the end of the text), so its painted text can't.
            if (!change && lo === hi) change = !!(await origAction("pptx-caret", "")).ps;
            else if (!change) {
              const text = [...shapeTextOf(caret.shapeId)];
              change = text[lo - 1] === "\n" || text.slice(lo, hi).includes("\n");
            }
            if (change) await commandInOrder(back ? "home.outdent" : "home.indent");
            else {
              const ev = { key: lo === hi ? "text:\t" : "\t", run: lo === hi };
              await (el._nxPptxKeys ? el._nxPptxKeys.now(ev, mac) : el.document.editorKey(ev, mac));
            }
            el._tick();
          };
          (el._nxPptxKeys ? el._nxPptxKeys.order(go) : go()).catch((err) => el._fail && el._fail(err));
        }
        return;
      }
    }

    // Alt+Shift+Up / Down: the paragraphs the caret or the selection touches change places with the one above or below.
    if (e.altKey && e.shiftKey && !e.ctrlKey && !e.metaKey && !e.isComposing && (e.key === "ArrowUp" || e.key === "ArrowDown") && editing && caret) {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (splitCell(caret.shapeId)) return; // a cell keeps its paragraphs in order
      el.shellAction("cmd", e.key === "ArrowUp" ? "home.move-paragraph-up" : "home.move-paragraph-down").then(() => el._tick(), (err) => el._fail && el._fail(err));
      return;
    }

    // Handle caret navigation within a text box directly (pptx type_key treats
    // Arrow keys as slide navigation and ignores Home/End). Arrows move the caret
    // (Shift+Arrow extends the text selection) only while editing text; a single
    // click selects the shape, so there Arrow falls through to the wasm engine:
    // plain nudges, Shift+Arrow resizes, Alt+Left / Alt+Right rotate the shape.
    const word = wordMod(e) && e.key.startsWith("Arrow");
    if (!caret || e.metaKey || (e.altKey && !word)) return;
    const vert = e.key === "ArrowUp" || e.key === "ArrowDown"; // lines, or paragraphs with Ctrl
    const isArrow = e.key === "ArrowLeft" || e.key === "ArrowRight" || vert;
    const isHomeEnd = e.key === "Home" || e.key === "End";
    if (!isArrow && !isHomeEnd) return;
    if (isArrow && !editing) return;

    e.preventDefault();
    e.stopImmediatePropagation(); // prevent slide navigation via editorKey

    // Typed characters still on their way to the engine move the caret when they land: move after them.
    const move = async () => {
      if (!caret) return;
      const hasSel = anchor && anchor.shapeId === caret.shapeId && anchor.offset !== caret.offset;
      let newOff;
      let toCell = null; // Up / Down past the first or last line of a table cell: the cell above or below
      let newUp = false; // the new caret sits at the end of a wrapped line (see `upAt`)
      let newDown = false; // ... or at the start of the line below the wrap (`downAt`)
      if (word && isArrow) {
        newOff = await wordTarget(caret, vert ? (e.key === "ArrowUp" ? "pu" : "pd") : (e.key === "ArrowLeft" ? "wl" : "wr"));
      } else if (vert) {
        const down = e.key === "ArrowDown";
        newOff = lineOffset(caret.shapeId, caret.offset, down);
        toCell = offEdge !== null && !e.shiftKey && splitCell(caret.shapeId) ? cellAcross(dom, caret.shapeId, down) : null;
        if (toCell) newOff = lineOffset(toCell, 0, down, offEdge);
      } else if (isArrow) {
        if (hasSel && !e.shiftKey) {
          // Plain Left/Right collapses to the selection edge without moving further.
          const lo = Math.min(anchor.offset, caret.offset);
          const hi = Math.max(anchor.offset, caret.offset);
          newOff = e.key === "ArrowLeft" ? lo : hi;
        } else {
          const len = cpLen(shapeTextOf(caret.shapeId));
          newOff = Math.max(0, Math.min(len, caret.offset + (e.key === "ArrowRight" ? 1 : -1)));
        }
      } else {
        ({ off: newOff, up: newUp, down: newDown } = homeEndOffset(caret.shapeId, caret.offset, e.key === "End", e.ctrlKey));
      }
      if (vert && !word) newDown = true; // Up/Down put the caret on the line they went to
      newDown = !!newDown;
      // End twice on a wrapped line is the second press
      const sameSpot = !toCell && newOff === caret.offset && newUp === isUp() && newDown === isDown();

      if (e.shiftKey) {
        // Shift+nav: extend selection
        if (!anchor) { anchor = { shapeId: caret.shapeId, offset: caret.offset }; anchorK = caretK; }
        if (!sameSpot) {
          caret = { shapeId: caret.shapeId, offset: newOff };
          upAt = newUp ? caret : null;
          downAt = newDown ? caret : null;
          void syncModel(caret);
          updateSel(); drawHighlights(); place(true);
        }
      } else {
        // Plain nav: move caret, clear selection
        const hadSel = !!anchor;
        if (anchor) { anchor = null; anchorK = null; el._nxPptxSel = null; drawHighlights(); }
        if (!sameSpot || hadSel) {
          if (toCell) lastCell = toCell;
          caret = { shapeId: toCell || caret.shapeId, offset: newOff };
          upAt = newUp ? caret : null;
          downAt = newDown ? caret : null;
          void syncModel(caret);
          place(true);
        }
      }
    };
    const run = el._nxPptxKeys ? el._nxPptxKeys.order(move) : move();
    run.catch((err) => el._fail && el._fail(err));
  }, true);

  // A fresh, still empty Insert > Text Box is taken back out when the user clicks elsewhere.
  listen(v, "pointerup", () => {
    if (!el._nxFreshBox || !editable()) return;
    el.shellAction("pptx-discard-empty").then((r) => {
      if (!r || !r.k) el._nxFreshBox = false;
      if (r && r.d) { setEditing(false); caret = null; caretK = null; anchor = null; anchorK = null; place(true); }
    }, (err) => el._fail && el._fail(err));
  }, true);

  // ---- Observers ----

  // One pass per frame, however many DOM patches the paint made (it ran once per patch, ~11 times per keystroke).
  // The patch lands in a worker-message task, so this frame callback runs before the paint that shows it.
  let moRaf = 0;
  const settle = () => { moRaf = 0; updateSel(); place(true); drawHighlights(); };
  const mo = new MutationObserver(() => { moRaf ||= requestAnimationFrame(settle); });
  mo.observe(dom, { childList: true, subtree: true });
  listen(dom, "scroll", () => { place(true); drawHighlights(); }, { passive: true });
  const resize = typeof ResizeObserver !== "undefined" ? new ResizeObserver(() => { place(true); drawHighlights(); }) : null;
  resize?.observe(v);

  // ---- Focus ----

  let focusGen = 0;
  listen(v, "focusin", () => { focusGen++; place(true); });
  listen(v, "focusout", () => {
    const gen = ++focusGen;
    let left = 0;
    const step = () => {
      if (gen !== focusGen) return;
      const root = v.getRootNode();
      const cur = root && root.activeElement;
      const inside = cur && (cur === v || v.contains(cur));
      if (inside) { place(true); return; }
      if (left++ < 10) { requestAnimationFrame(step); return; }
      if (gen === focusGen) bar.style.display = "none";
    };
    requestAnimationFrame(step);
  });

  // ---- Shell action interception (undo selection restoration + caret sync) ----

  /** Put copied shape text on the system clipboard; a refusal is reported (the shapes still paste from the engine). */
  const clipOut = async (text) => {
    el.dispatchEvent(new CustomEvent("nitro-copy", { detail: text, bubbles: true }));
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
    } catch (err) {
      (await import("./clipboard-denied.js")).report(el, err);
    }
  };
  const origAction = el.shellAction.bind(el);
  /** Commands that format characters; the font boxes and colour pickers append `=<choice>`. */
  const CHARACTER_FORMATS = /^(home\.(bold|italic|underline|strikethrough|double-strike|small-caps|caps|subscript|superscript|font-name|font-size|font-color|grow-font|shrink-font|highlight|char-spacing|change-case|clear-format)|insert\.link)(=|$)/;
  /** Every format command: the selection the user made is still theirs afterwards. */
  // Commands that add an object, which is then what is selected.
  const INSERTS_OBJECT = /^insert\.(chart|smartart|wordart|equation|shape|picture|media)\b/;
  const KEEPS_SELECTION = /^insert\.link=|^edit\.repeat|^home\.move-paragraph|^home\.((bold|italic|underline|strikethrough|double-strike|small-caps|caps|subscript|superscript|font-name|font-size|font-color|grow-font|shrink-font|highlight|char-spacing|change-case|clear-format|format-paste)(=|@|$)|(indent|outdent|align-(left|center|right|justify)|bullets|numbering|line-spacing(=[\d.]+)?)(@|$))/;
  /** Commands that format the paragraphs the caret or selection touches (Line Spacing's pick carries its value: `=1.5`). */
  const PARAGRAPH_FORMATS = /^home\.(indent|outdent|align-(left|center|right|justify)|bullets(=[\w-]+|=\{.*\})?|numbering(=\w+|=\{.*\})?|line-spacing(=[\d.]+)?|paragraph(=[\w.:;-]+)?)$/;
  // The ribbon asks, as a Line Spacing menu opens, what the selection's paragraphs show: say where the selection is
  // (nothing when the shape itself is selected) and the engine answers with the chrome that holds the check mark.
  el._nxPptxRefreshSelectionState = async () => {
    await el._nxPptxSynced();
    const arg = editing && caret ? `${caret.shapeId}:${selRange().join(":")}` : "";
    await origAction("pptx-sel-state", arg);
  };
  const cmdAction = async (op, arg) => {
    if (op === "cmd" && editable() && arg === "edit.undo" && preReplaceState) {
      const saved = preReplaceState;
      preReplaceState = null;
      const r = await origAction(op, arg);
      anchor = saved.anchor;
      caret = saved.caret;
      anchorK = saved.anchorK;
      caretK = saved.caretK;
      el._nxPptxSel = saved.pptxSel;
      drawHighlights();
      place(true);
      if (caret) void origAction("pptx-caret", `${caret.shapeId}:${caret.offset}`);
      return r;
    }
    if (op === "cmd" && editable()) preReplaceState = null;
    // Ctrl+Y and F4 with an undone step are a redo, which moves the caret like any other.
    if (op === "cmd" && arg === "edit.repeat") {
      const redo = el._ch && el._ch.querySelector('[data-a="cmd"][data-g="edit.redo"]');
      if (redo && !redo.disabled && redo.getAttribute("aria-disabled") !== "true") arg = "edit.redo";
    }
    // Ctrl+K (#558) names no address: open Insert Hyperlink over the ribbon, which sends `insert.link=<address>`.
    const ribbon = op === "cmd" && arg === "insert.link" && editable() && frameOf(el);
    if (ribbon) {
      void import("./ribbon/spacing-dialog.js").then((d) => d.openSpacingDialog(ribbon, (id) => el.shellAction("cmd", id), null, "link", el._ch), (e) => el._emitError(e));
      return {};
    }
    // Paragraph commands (list level, alignment, bullets, numbering, line spacing) act on the paragraphs the caret or
    // selection touches, and only those; character formats act on the selected characters, or with only a caret on the
    // word the caret is inside, else on the next typed text (the engine decides). Say where they are. The shape selected
    // (not its text) names no range: the commands then act on the whole shape.
    const paragraphCmd = op === "cmd" && PARAGRAPH_FORMATS.test(arg);
    const characterCmd = op === "cmd" && CHARACTER_FORMATS.test(arg);
    // Format Painter copies from, and paints onto, the text range too (a word, a selection, a whole paragraph).
    const painterCmd = op === "cmd" && /^home\.(format-painter|format-copy|format-paste)$/.test(arg);
    const moves = op === "cmd" && /^(home\.move-paragraph-(up|down)|edit\.repeat)$/.test(arg);
    if (editing && caret && (paragraphCmd || characterCmd || painterCmd || moves)) {
      const [lo, hi] = selRange();
      arg = `${arg}@at:${lo}:${hi}`;
    }
    // A format keeps what is selected, as PowerPoint does: the same characters stay selected for the next command.
    const keptSelection = op === "cmd" && editing && caret && anchor && anchor.shapeId === caret.shapeId && anchor.offset !== caret.offset && KEEPS_SELECTION.test(arg)
      ? { anchor: { ...anchor }, anchorK, caret: { ...caret }, caretK }
      : null;
    // While text is edited, Cut / Copy / Paste act on the shape's text; otherwise on the shapes. Format Painter does
    // the same, and its `@at` range (above) says which text.
    const textClip = op === "cmd" && editing && /^home\.(cut|copy|paste|format-painter|format-copy|format-paste)(@at:\d+:\d+)?$/.test(arg);
    if (op === "cmd" && /^home\.(delete|cut|paste|duplicate)$/.test(arg)) setEditing(false);
    const r = await origAction(op, textClip ? arg + "@text" : arg);
    if (r && r.t != null) void clipOut(r.t); // shapes copied or cut: their text goes to the system clipboard
    // A command ends the range of cells (the engine dropped it already when the command edited the deck); a refused one,
    // and Align Top / Center / Bottom, leave it.
    if (op === "cmd" && cells.active && !(r && r.pe) && !/^tablelayout\.anchor-/.test(arg)) await cells.clear();
    if (r && r.pe && /^table_/.test(r.pe.code)) refusal(el, note, r.pe); // e.g. Bold on a table: not modelled, so refused
    if (keptSelection && editable()) {
      // Formatting changes no text, so the offsets still name the same characters.
      ({ anchor, anchorK, caret, caretK } = keptSelection);
      if (moves) {
        // A moved paragraph takes its selection along: the engine's caret says how far.
        const c = await origAction("pptx-caret", "");
        const by = c && c.k ? c.k[1] - caret.offset : 0;
        anchor.offset += by; caret.offset += by;
        if (by) anchorK = caretK = null;
      }
      updateSel(); drawHighlights(); place(true);
    } else if (op === "cmd" && INSERTS_OBJECT.test(arg) && !(r && r.pe) && editable()) {
      // The new object is the selection: text edited before the command is left, so Delete and the arrows act on the object.
      await el._nxPptxInserted(false);
    } else if (op === "cmd" && editable()) {
      anchor = null; anchorK = null; el._nxPptxSel = null;
      const c = await origAction("pptx-caret", "");
      setFromK(c && c.k);
    }
    return r;
  };
  // A command reads the caret and the selection the keys before it made (Home, Shift+End, typing): it waits for them.
  let inOrder = false; // a command sent from inside the key queue: it runs now, since the queue would wait for itself
  el.shellAction = (op, arg) => {
    if (op !== "cmd" || !el._nxPptxKeys) return cmdAction(op, arg);
    if (!inOrder) return el._nxPptxKeys.order(() => cmdAction(op, arg));
    inOrder = false;
    return cmdAction(op, arg);
  };
  /**
   * Run a command from inside the key queue, through the whole `shellAction` (the host's `nitro-command` too). A wrapper
   * that has to wait before it passes the command on gets the ordinary place in the queue, and is not waited for here.
   */
  const commandInOrder = (id) => {
    inOrder = true;
    const run = el.shellAction("cmd", id);
    const passedOn = !inOrder;
    inOrder = false;
    if (passedOn) return run;
    run.catch((err) => el._fail && el._fail(err));
    return undefined;
  };

  /**
   * A shape or text box was just inserted and is the selection (Insert > Shape / Text Box): older text selections go,
   * so the first typed letter cannot land in another shape, and a new text box takes the caret. A new table takes it in
   * its first cell, once the slide has drawn it.
   */
  el._nxPptxInserted = async (textBox) => {
    const mySeq = ++syncSeq;
    clearSel();
    caret = null;
    caretK = null;
    if (textBox === "table") {
      setEditing(false); place(true);
      for (const t0 = performance.now(); !firstCellOfSelectedTable() && performance.now() - t0 < 2000; ) await new Promise((ok) => requestAnimationFrame(ok));
      const cell = firstCellOfSelectedTable();
      if (cell && syncSeq === mySeq) await tracked(enterCell(cell));
      return;
    }
    if (!textBox) { setEditing(false); place(true); return; }
    const r = await origAction("pptx-caret", "@selected");
    if (syncSeq !== mySeq) return;
    setFromK(r && r.k);
    setEditing(true);
  };

  /** Select `[from, to)` (code points) of a shape's text, as if dragged: Find Next shows its match this way. */
  el._nxPptxSelectRange = async (shapeId, from, to) => {
    // A slide change draws on the next frames; wait for the shape rather than for a fixed time.
    for (const t0 = performance.now(); !shapeElOf(shapeId) && performance.now() - t0 < 5000; ) await new Promise((ok) => requestAnimationFrame(ok));
    if (!shapeElOf(shapeId)) throw new Error(`The slide has not drawn shape ${shapeId}.`);
    const mySeq = ++syncSeq;
    anchor = { shapeId, offset: from };
    anchorK = null;
    caret = { shapeId, offset: to };
    caretK = null;
    setEditing(true); // the found text is selected: typing replaces it, arrows move the caret
    updateSel(); place(true); drawHighlights();
    const [ra, rc] = await Promise.all([
      el.shellAction("pptx-caret", `${shapeId}:${from}`),
      el.shellAction("pptx-caret", `${shapeId}:${to}`),
    ]);
    if (syncSeq !== mySeq) return;
    anchorK = ra && ra.k;
    if (rc && rc.k) { caretK = rc.k; const [, o] = rc.k; caret = { shapeId, offset: o }; }
    updateSel(); drawHighlights();
  };

  // Spelling squiggles (#685) ride the editable surface; lazy, so no eager bytes.
  void import("./spell.js").then((m) => m.attach(el)).catch((e) => el._emitError && el._emitError(e));

  // ---- Detach ----

  el._detachPptxCaret = () => {
    el._detachSpell && el._detachSpell();
    listeners.abort(); mo.disconnect(); cancelAnimationFrame(moRaf); resize?.disconnect();
    st.remove(); bar.remove(); hl.remove(); note.remove();
    el.shellAction = originalAction;
    el._nxpc = 0; el._nxPptxSel = null; el._nxPptxSelectRange = null; el._nxPptxInserted = null;
    el._nxPptxAt = el._nxPptxAfterPaste = el._nxPptxSynced = null;
  };
}
