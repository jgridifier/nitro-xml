// SPDX-License-Identifier: MIT
// getSelection() (#561), getContent() and getRange() (#630). Lazy chunk: off the first-load budget.
// - xlsx: range from the shell UI, typed cell values from the engine ("host-selection").
// - docx: caret or text range; pptx: clicked shape (collapsed) or text range in a text box.
//   Text-range selection uses el._nxSel set by docx-caret.js / pptx-caret.js.
// Host reads go straight to the worker like host-position: they never paint, edit or unlock
// editor chrome, so getSelection() cannot mark the document dirty.
import { rangeOf } from "./input-proxy.js";

const VALUES_CAP = 10000;

function hostAction(el, op, arg = "") {
  const d = el.document;
  if (!d) return Promise.resolve({});
  if (!d._worker || typeof d._request !== "function") return Promise.resolve(d.shellAction(op, arg));
  d._events && d._events.flushNow && d._events.flushNow();
  return d
    ._request("sa", () => d._worker.postMessage({ type: "sa", op, arg: String(arg) }))
    .then((m) => JSON.parse(m.result || "{}"));
}

async function xlsxSel(el, withValues = true) {
  const r = await el.shellAction("ui");
  const ui = (r && r.ui) || {};
  const tab = (ui.tabs || []).find((t) => t.active) || (ui.tabs || [])[0] || null;
  const sheetIndex = tab ? tab.index : 0;
  const selCtrl = el._nxGridSel;
  const refs = selCtrl ? selCtrl.getRangeRefs() : (ui.selection ? ui.selection.split(",").filter(Boolean) : []);
  const rangeStr = refs.length ? refs.join(",") : null;
  const ranges = [];
  for (let i = 0; i < refs.length; i++) {
    const ref = refs[i];
    const rg = rangeOf(ref);
    const anchor = (selCtrl && selCtrl.anchorOf(i)) || ref.split(":")[0];
    const count = rg ? (rg.r1 - rg.r0 + 1) * (rg.c1 - rg.c0 + 1) : 0;
    let values = [];
    let truncated = count > VALUES_CAP;
    if (withValues && (rg || /^[A-Za-z]+:[A-Za-z]+$|^\d+:\d+$/.test(ref))) {
      const v = await hostAction(el, "host-selection", `${sheetIndex}\t${ref}`);
      values = v.values || [];
      truncated = !!v.truncated;
    }
    ranges.push({ range: ref, anchor, values, truncated });
  }
  const first = ranges[0] || null;
  return {
    format: "xlsx",
    sheet: tab ? tab.name : "",
    sheetIndex,
    range: rangeStr,
    anchor: first ? first.anchor : null,
    values: first ? first.values : [],
    truncated: ranges.some((x) => x.truncated),
    ranges,
  };
}

/** Map a paragraph code-point offset to `{ run, offset }` (run-local code points).
 *  At a run boundary, range starts attach to the following run; range ends and
 *  collapsed carets attach to the preceding run. */
export function charOffsetToRunPos(charOff, runLens, isRangeStart = false) {
  if (!Array.isArray(runLens) || !runLens.length) {
    throw nitroError("selection_unmapped", "getSelection: run lengths missing or empty; cannot map offset to a run index");
  }
  let lastNonEmpty = -1;
  for (let i = 0; i < runLens.length; i++) {
    if ((runLens[i] || 0) > 0) lastNonEmpty = i;
  }
  if (lastNonEmpty < 0 || (!isRangeStart && charOff <= 0)) {
    return { run: 0, offset: 0 };
  }
  let acc = 0;
  for (let i = 0; i < runLens.length; i++) {
    const len = runLens[i] || 0;
    if (len > 0) {
      if (isRangeStart ? charOff < acc + len : charOff <= acc + len) {
        return { run: i, offset: Math.max(0, charOff - acc) };
      }
      acc += len;
    }
  }
  return { run: lastNonEmpty, offset: runLens[lastNonEmpty] || 0 };
}

/** Map a flat pptx shape code-point offset (paragraphs joined by '\n') to
 *  `{ paragraph, run, offset }`. */
export function shapeOffsetToParaRunPos(offset, paragraphs, isRangeStart = false) {
  if (!Array.isArray(paragraphs) || !paragraphs.length) {
    throw nitroError("selection_unmapped", "getSelection: shape paragraph run lengths missing; cannot map offset to a run index");
  }
  let acc = 0;
  for (let pi = 0; pi < paragraphs.length; pi++) {
    const runs = paragraphs[pi] || [];
    let pLen = 0;
    for (const n of runs) pLen += n || 0;
    if (offset <= acc + pLen) {
      // An empty paragraph (Enter pressed twice) has no run to count: the caret sits at the start of its first.
      if (!runs.length) return { paragraph: pi, run: 0, offset: 0 };
      const { run, offset: rOff } = charOffsetToRunPos(
        Math.max(0, offset - acc),
        runs,
        isRangeStart,
      );
      return { paragraph: pi, run, offset: rOff };
    }
    acc += pLen + 1; // '\n' separator between paragraphs
  }
  throw nitroError("selection_unmapped", `getSelection: shape offset ${offset} is out of range for the paragraph run lengths`);
}

async function docxSel(el) {
  const [cr, ur] = await Promise.all([
    hostAction(el, "docx-caret", ""),
    el.shellAction("ui"),
  ]);
  const k = cr && cr.k;
  const ui = (ur && ur.ui) || {};
  const tabs = ui.tabs || [];
  const tab = tabs.find((t) => t.active) || tabs[0] || null;
  const page = tab ? tab.index : 0;
  if (!k) return { format: "docx", text: "", page, start: null, end: null, collapsed: true };
  const [bid, chars] = k;
  const sr = el.shadowRoot;
  const dom = sr && sr.querySelector(".dom");
  const bidToIdx = (b) => {
    if (!dom) return 0;
    const seen = new Set();
    const uniq = [];
    for (const node of dom.querySelectorAll("[data-bid]")) {
      if (!seen.has(node.dataset.bid)) { seen.add(node.dataset.bid); uniq.push(node.dataset.bid); }
    }
    const idx = uniq.indexOf(String(b));
    return idx >= 0 ? idx : 0;
  };
  const caretParaIdx = bidToIdx(bid);
  const caretRO = charOffsetToRunPos(chars, cr.runs, false);
  const caretPos = { paragraph: caretParaIdx, ...caretRO };

  // Non-collapsed selection set by docx-caret.js
  const selState = el._nxSel;
  if (selState && selState.anchorK) {
    const [abid, achars] = selState.anchorK;
    const anchorParaIdx = bidToIdx(abid);
    // Prefer caretK from selState over WASM caret (accurate for undo-restored selections).
    const ck = selState.caretK || k;
    const [cbid, cchars] = ck;
    const selCaretParaIdx = bidToIdx(cbid);
    const collapsed = anchorParaIdx === selCaretParaIdx && achars === cchars;
    if (!collapsed) {
      let aRuns = selState.anchorRuns || (abid === bid ? cr.runs : null);
      let cRuns = selState.caretRuns || (cbid === bid ? cr.runs : null);
      if (!aRuns) aRuns = (await hostAction(el, "host-selection", abid)).runs || null;
      if (!cRuns) {
        cRuns = cbid === abid ? aRuns : ((await hostAction(el, "host-selection", cbid)).runs || null);
      }
      const isForward = selCaretParaIdx > anchorParaIdx ||
        (selCaretParaIdx === anchorParaIdx && achars <= cchars);
      const startPara = isForward ? anchorParaIdx : selCaretParaIdx;
      const startChars = isForward ? achars : cchars;
      const startRuns = isForward ? aRuns : cRuns;
      const endPara = isForward ? selCaretParaIdx : anchorParaIdx;
      const endChars = isForward ? cchars : achars;
      const endRuns = isForward ? cRuns : aRuns;
      const start = { paragraph: startPara, ...charOffsetToRunPos(startChars, startRuns, true) };
      const end = { paragraph: endPara, ...charOffsetToRunPos(endChars, endRuns, false) };
      return { format: "docx", text: selState.text || "", page, start, end, collapsed: false };
    }
  }

  // Caret only
  return { format: "docx", text: "", page, start: caretPos, end: { ...caretPos }, collapsed: true };
}

async function pptxSel(el) {
  const r = await el.shellAction("ui");
  const ui = (r && r.ui) || {};
  const tabs = ui.tabs || [];
  const tab = tabs.find((t) => t.active) || tabs[0] || null;
  const slide = tab ? tab.index : 0;
  // Check for non-collapsed text-range selection set by pptx-caret.js.
  // Use JS-side anchorPos/caretPos directly (available without a WASM round-trip).
  const selState = el._nxPptxSel;
  // A multi-shape selection reports its first shape; "A1" means nothing is selected.
  // Fall back to the active text-selection shapeId (e.g. overflowing/zero-height shapes).
  // Text selected inside a table cell names the cell `<table id>#<row>,<col>`.
  const inCell = selState && selState.anchorPos && /^(.*)#(\d+),(\d+)$/.exec(selState.anchorPos.shapeId);
  const id = (ui.selection && ui.selection !== "A1" ? ui.selection.split(",")[0] : null) ||
    (inCell ? inCell[1] : selState && selState.anchorPos && selState.anchorPos.shapeId) || null;
  const s = id ? await hostAction(el, "host-selection", id) : {};
  if (!s.shapeId) return { format: "pptx", slide, shapeId: null, shapeName: null, text: null, textRange: null, collapsed: true };
  if (inCell && selState.text) {
    return {
      format: "pptx", slide, shapeId: s.shapeId, shapeName: s.shapeName || null,
      text: s.shapeText || "", textRange: null, collapsed: false,
      cell: { row: +inCell[2], col: +inCell[3], text: selState.text },
    };
  }

  if (selState && selState.text && selState.anchorPos && selState.caretPos) {
    const ap = selState.anchorPos;
    const cp = selState.caretPos;
    if (ap.shapeId === cp.shapeId && ap.offset !== cp.offset) {
      const from = Math.min(ap.offset, cp.offset);
      const to = Math.max(ap.offset, cp.offset);
      const start = shapeOffsetToParaRunPos(from, s.paragraphs, true);
      const end = shapeOffsetToParaRunPos(to, s.paragraphs, false);
      return {
        format: "pptx", slide, shapeId: s.shapeId, shapeName: s.shapeName || null,
        text: s.shapeText || "", textRange: { text: selState.text, start, end },
        collapsed: false,
      };
    }
  }

  return {
    format: "pptx", slide, shapeId: s.shapeId, shapeName: s.shapeName || null,
    text: s.shapeText || "", textRange: null, collapsed: true,
  };
}

export async function getSel(el, withValues = true) {
  const n = el.localName;
  if (n === "nitro-xlsx") return xlsxSel(el, withValues);
  if (n === "nitro-docx") return docxSel(el);
  if (n === "nitro-pptx") return pptxSel(el);
  return null;
}

export const nitroError = (code, message, from) =>
  Object.assign(new Error(message), from, { name: "NitroError", code: (from && from.code) || code });

/** A host read through the worker; engine failures reject as NitroError with the engine's code. */
export async function hostRead(el, op, arg) {
  try {
    return await hostAction(el, op, arg);
  } catch (e) {
    throw nitroError("open_failed", e && e.message ? e.message : String(e), e);
  }
}

/** Whole-document read as `schema: 1` JSON (#630). `opts.offset` / `opts.limit` page the docx
 *  blocks or pptx slides; a page past the limit reports `truncated` and `nextOffset`.
 *  Rejects with NitroError `no_document` or `bad_argument`; never resolves empty. */
async function getContent(el, opts) {
  if (!el.document) throw nitroError("no_document", "getContent() needs a loaded document");
  const o = opts || {};
  for (const k of ["offset", "limit"]) {
    if (o[k] !== undefined && !(Number.isInteger(o[k]) && o[k] >= 0)) {
      throw nitroError("bad_argument", `getContent: ${k} must be a non-negative integer`);
    }
  }
  return hostRead(el, "host-content", JSON.stringify(o.formatting ? { offset: o.offset, limit: o.limit, formatting: true } : { offset: o.offset, limit: o.limit }));
}

/** Values (and optionally formulas, number formats and cell styles) of any xlsx range, `Sheet!A1:F200` (#630).
 *  Rejects with NitroError `unsupported`, `no_document` or `bad_range` (empty address, unknown
 *  sheet, malformed range). */
async function getRange(el, address, opts) {
  if (el.localName !== "nitro-xlsx") throw nitroError("unsupported", "getRange() is only available on <nitro-xlsx>");
  if (!el.document) throw nitroError("no_document", "getRange() needs a loaded document");
  if (typeof address !== "string" || !address.trim()) throw nitroError("bad_range", "getRange: address must be a non-empty string");
  const o = opts || {};
  return hostRead(el, "host-range", JSON.stringify({ address, formulas: !!o.formulas, formats: !!o.formats, styles: !!o.styles }));
}

/** Word edits since the document was opened, each naming its paragraph by stable `paraId` (#698).
 *  Rejects with NitroError `unsupported` (xlsx, pptx) or `no_document`. */
async function getEditList(el) {
  if (el.localName !== "nitro-docx") throw nitroError("unsupported", "getEditList() is only available on <nitro-docx>");
  if (!el.document) throw nitroError("no_document", "getEditList() needs a loaded document");
  return hostRead(el, "host-edits", "");
}

/** The file's Office theme (colours and fonts), or null when it has none. */
async function getDocumentTheme(el) {
  if (!el.document) throw nitroError("no_document", "getDocumentTheme() needs a loaded document");
  return hostRead(el, "host-doc-theme", "");
}

export async function attach(el) {
  el.getSelection = () => getSel(el);
  el.getContent = (opts) => getContent(el, opts);
  el.getEditList = () => getEditList(el);
  el.getRange = (address, opts) => getRange(el, address, opts);
  el.getDocumentTheme = () => getDocumentTheme(el);
  // Tracked changes (#628): docx only; the logic is the lazy docx-review chunk. Other formats reject.
  const docx = el.localName === "nitro-docx";
  const rv = () => import("./docx-review.js");
  const revision = (name, run) => {
    el[name] = (...a) =>
      docx ? rv().then((m) => run(m, ...a)) : Promise.reject(nitroError("unsupported", `${name}() is only available on <nitro-docx>`));
  };
  revision("getRevisions", (m) => m.getRevisions(el));
  revision("acceptRevision", (m, id) => m.resolveRevision(el, "accept", id));
  revision("rejectRevision", (m, id) => m.resolveRevision(el, "reject", id));
  revision("acceptAll", (m) => m.resolveRevision(el, "accept"));
  revision("rejectAll", (m) => m.resolveRevision(el, "reject"));
  if (!el._readonly) await (await import("./dh.js")).attach(el);
}
