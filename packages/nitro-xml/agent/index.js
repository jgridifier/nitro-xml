// SPDX-License-Identifier: MIT
// Agent kit: the applyEdit vocabulary as MCP-style tools, stable addresses ('Sheet1!B3', docx block
// ids, pptx shape ids) and a dry-run preview that reports what a set of calls would change.
// Not loaded by the viewer; import it from `nitro-xml/agent` when you wire up an agent.
import catalog from "./tools.js";

export const AGENT_KIT_VERSION = 1;

const FORMATS = ["xlsx", "docx", "pptx"];
const WRITE = new Map(catalog.tools.filter((t) => t.command).map((t) => [`${t.format}:${t.name}`, t]));

/** MCP-style tool definitions (`name`, `description`, `inputSchema`) for one format. */
export function toolsFor(format) {
  if (!FORMATS.includes(format)) throw kitError("bad_format", `toolsFor: format must be one of ${FORMATS.join(", ")}`);
  return catalog.tools
    .filter((t) => t.format === format || t.format === "*")
    .map(({ name, description, inputSchema }) => ({ name, description, inputSchema: structuredClone(inputSchema) }));
}

function kitError(code, message) {
  return Object.assign(new Error(message), { name: "NitroError", code });
}
const errInfo = (e) => ({ code: (e && e.code) || "edit_failed", message: (e && e.message) || String(e) });

// ---------- A1 addresses ----------

/** 'B3' -> { row: 2, col: 1 }; 'Sheet1!B3' and "'My sheet'!B3" also give `sheet`. */
export function parseCell(addr) {
  const { sheet, ref } = splitSheet(addr);
  const m = /^\$?([A-Za-z]{1,3})\$?(\d{1,7})$/.exec(ref);
  if (!m) throw kitError("bad_address", `not a cell address: ${addr}`);
  let col = 0;
  for (const ch of m[1].toUpperCase()) col = col * 26 + (ch.charCodeAt(0) - 64);
  const row = Number(m[2]) - 1;
  if (row < 0) throw kitError("bad_address", `not a cell address: ${addr}`);
  return { sheet, row, col: col - 1 };
}

/** 'Sheet1!A1:C3' -> { sheet: 'Sheet1', ref: 'A1:C3' }; no sheet part -> sheet undefined. */
export function splitSheet(addr) {
  const s = String(addr).trim();
  const q = /^'((?:[^']|'')+)'!(.+)$/.exec(s);
  if (q) return { sheet: q[1].replace(/''/g, "'"), ref: q[2] };
  const i = s.lastIndexOf("!");
  return i > 0 ? { sheet: s.slice(0, i), ref: s.slice(i + 1) } : { sheet: undefined, ref: s };
}

export function colName(col) {
  let s = "";
  for (let n = col + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s;
  return s;
}
const quoteSheet = (name) => (/^[A-Za-z_][A-Za-z0-9_.]*$/.test(name) ? name : `'${name.replace(/'/g, "''")}'`);
export const cellAddress = (sheet, row, col) => `${quoteSheet(sheet)}!${colName(col)}${row + 1}`;

// ---------- targets ----------

const parse = (r) => (typeof r === "string" ? (r ? JSON.parse(r) : {}) : r || {});

/** Normalises a Nitro element, a WorkerDocument/DocumentSession or a raw wasm `Handle`. */
function adapt(target, opts) {
  if (!target) throw kitError("no_document", "createAgentKit needs a Nitro element or document handle");
  const tag = typeof target.localName === "string" ? target.localName : "";
  if (tag.startsWith("nitro-")) {
    const el = target;
    const doc = () => {
      if (!el.document) throw kitError("no_document", "the element has no loaded document");
      return el.document;
    };
    return {
      format: tag.slice(6),
      name: () => opts.name || el.getAttribute?.("file-name") || `document.${tag.slice(6)}`,
      apply: (spec) => doc().applyEdit(spec),
      read: async (op, arg) => {
        if (op === "host-content" && el.getContent) return el.getContent(JSON.parse(arg || "{}"));
        if (op === "host-doc-theme" && el.getDocumentTheme) return el.getDocumentTheme();
        if (op === "host-range" && el.getRange) {
          const a = JSON.parse(arg);
          return el.getRange(a.address, a);
        }
        return parse(await doc().shellAction(op, arg));
      },
      bytes: () => doc().save(),
      scratch: opts.openScratch || defaultScratch,
    };
  }
  if (typeof target.applyEdit !== "function" || typeof target.shellAction !== "function") {
    throw kitError("no_document", "target must be a Nitro element, a document session or a wasm Handle");
  }
  const raw = typeof target.saveDocument === "function"; // wasm Handle: sync, strings
  const format = opts.format || (typeof target.documentFormat === "function" ? target.documentFormat() : undefined);
  if (!FORMATS.includes(format)) throw kitError("bad_format", "pass { format } for this target");
  return {
    format,
    name: () => opts.name || `document.${format}`,
    apply: async (spec) => target.applyEdit(spec),
    read: async (op, arg) => parse(await target.shellAction(op, arg)),
    bytes: async () => (raw ? target.saveDocument() : target.save()),
    scratch: opts.openScratch || (raw ? handleScratch(target.constructor) : defaultScratch),
  };
}

const handleScratch = (Handle) => async (bytes, name) => {
  const h = new Handle(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes));
  h.openDocument(name);
  h.setReadOnly(false);
  return h;
};

async function defaultScratch(bytes, name) {
  const { initCore } = await import("../loader/bootstrap.js");
  const { glue } = await initCore();
  return handleScratch(glue.Handle)(bytes, name);
}

// ---------- the kit ----------

/**
 * Wraps a document for an agent. Every method resolves; failures come back as
 * `{ ok: false, error: { code, message } }` so a model can read and recover from them.
 */
export function createAgentKit(target, opts = {}) {
  const a = adapt(target, opts);
  return makeKit(a);
}

function makeKit(a) {
  const format = a.format;
  let sheets = null; // xlsx sheet names, cached per kit; refreshed after a structural edit
  let blocks = null; // docx id -> model index

  const content = () => a.read("host-content", JSON.stringify({ limit: 1e9 }));
  async function sheetNames() {
    if (!sheets) sheets = (await content()).sheets.map((s) => s.name);
    return sheets;
  }
  async function sheetIndex(s) {
    if (s === undefined || s === null || s === "") return 0;
    if (Number.isInteger(s)) return s;
    if (/^\d+$/.test(String(s))) return Number(s);
    const names = await sheetNames();
    let i = names.indexOf(String(s));
    if (i < 0) i = names.findIndex((n) => n.toLowerCase() === String(s).toLowerCase());
    if (i < 0) throw kitError("bad_address", `no sheet named '${s}' (sheets: ${names.join(", ")})`);
    return i;
  }
  async function blockIndex(id) {
    if (!blocks || !blocks.has(id)) {
      blocks = new Map();
      for (const b of (await content()).blocks || []) if (b.index !== undefined) blocks.set(b.id, b.index);
    }
    if (!blocks.has(id)) throw kitError("bad_address", `no paragraph or table with id '${id}' (ids come from get_content)`);
    return blocks.get(id);
  }

  /** The applyEdit spec a write tool call stands for (addresses resolved to indexes). */
  async function resolve(name, args = {}) {
    const tool = WRITE.get(`${format}:${name}`);
    if (!tool) {
      const valid = toolsFor(format).map((t) => t.name);
      throw kitError("unknown_tool", `no ${format} tool '${name}'; valid: ${valid.join(", ")}`);
    }
    strictKeys(tool.inputSchema, args, "");
    const spec = { command: tool.command, ...args };
    if (format === "xlsx") {
      if (typeof spec.cell === "string") {
        const c = parseCell(spec.cell);
        Object.assign(spec, { sheet: c.sheet ?? spec.sheet, row: c.row, col: c.col });
        delete spec.cell;
      }
      if (typeof spec.range === "string" && "sheet" in tool.inputSchema.properties) {
        const r = splitSheet(spec.range);
        if (r.sheet !== undefined) Object.assign(spec, { sheet: r.sheet, range: r.ref });
      }
      if ("sheet" in tool.inputSchema.properties || spec.sheet !== undefined) spec.sheet = await sheetIndex(spec.sheet);
    }
    if (format === "docx" && typeof spec.blockId === "string") {
      spec.blockIndex = await blockIndex(spec.blockId);
      delete spec.blockId;
    }
    return spec;
  }

  async function run(name, args) {
    const spec = await resolve(name, args);
    await a.apply(JSON.stringify(spec));
    if (format === "xlsx" && /Sheet$/.test(spec.command)) sheets = null;
    if (format === "docx") blocks = null;
    return spec;
  }

  async function read(name, args = {}) {
    if (name === "get_content") return content1(args);
    if (name === "get_range") {
      if (format !== "xlsx") throw kitError("unsupported", "get_range is xlsx only");
      return a.read("host-range", JSON.stringify({ address: args.range, formulas: !!args.formulas, formats: !!args.formats, styles: !!args.styles }));
    }
    if (name === "get_document_theme") {
      const t = await a.read("host-doc-theme", "");
      return t && t.colors ? t : null;
    }
    if (name === "find_text") return find(args.text, args.limit);
    return undefined;
  }
  const content1 = (args) => a.read("host-content", JSON.stringify(args.formatting ? { offset: args.offset, limit: args.limit, formatting: true } : { offset: args.offset, limit: args.limit }));

  async function find(text, limit = 50) {
    if (typeof text !== "string" || !text) throw kitError("bad_argument", "find_text needs text");
    const q = text.toLowerCase();
    const hits = [];
    const push = (h) => hits.length < limit && hits.push(h);
    const c = await content();
    if (format === "docx") {
      for (const b of c.blocks || []) {
        if (b.type === "paragraph" && b.text.toLowerCase().includes(q)) push({ blockId: b.id, text: b.text });
        if (b.type === "table")
          b.rows.forEach((row, r) => row.forEach((t, col) => t.toLowerCase().includes(q) && push({ blockId: b.id, row: r, col, text: t })));
      }
    } else if (format === "pptx") {
      for (const s of c.slides || []) {
        for (const sh of s.shapes) if ((sh.text || "").toLowerCase().includes(q)) push({ slideIndex: s.index, elementId: sh.id, text: sh.text });
        if ((s.notes || "").toLowerCase().includes(q)) push({ slideIndex: s.index, notes: true, text: s.notes });
      }
    } else {
      for (const s of c.sheets || []) {
        if (!s.usedRange) continue;
        const r = await a.read("host-range", JSON.stringify({ address: `${quoteSheet(s.name)}!${s.usedRange}`, formulas: false, formats: false }));
        const origin = parseCell(s.usedRange.split(":")[0]);
        (r.values || []).forEach((row, i) =>
          row.forEach((v, j) => {
            if (v !== null && v !== undefined && String(v).toLowerCase().includes(q)) push({ cell: cellAddress(s.name, origin.row + i, origin.col + j), value: v });
          }),
        );
      }
    }
    return { hits, truncated: hits.length >= limit };
  }

  return {
    format,
    version: AGENT_KIT_VERSION,
    /** MCP-style tool definitions for this document's format. */
    get tools() {
      return toolsFor(format);
    },
    resolve,
    /** Run one tool call against the live document (undoable, marks it dirty like a user edit). */
    async call(name, args = {}) {
      try {
        const data = await read(name, args);
        if (data !== undefined) return { ok: true, data };
        const spec = await run(name, args);
        return { ok: true, applied: spec };
      } catch (e) {
        return { ok: false, error: errInfo(e) };
      }
    },
    /**
     * Run write calls on a scratch copy of the document and report what they would change.
     * The live document, its selection, undo history and dirty state are untouched.
     */
    async preview(calls) {
      return previewCalls(a, calls);
    },
    /**
     * Apply several write calls. With `{ validate: true }` (default) they are first run on a scratch
     * copy; if any fails, nothing touches the live document.
     */
    async apply(calls, { validate = true } = {}) {
      let changes;
      if (validate) {
        const p = await previewCalls(a, calls);
        if (!p.ok) return { ok: false, error: p.error, failedAt: p.failedAt, applied: [] };
        changes = p.changes;
      }
      const applied = [];
      for (let i = 0; i < calls.length; i++) {
        try {
          applied.push(await run(calls[i].name, calls[i].arguments || calls[i].args || {}));
        } catch (e) {
          return { ok: false, error: errInfo(e), failedAt: i, applied };
        }
      }
      // The dry run's diff is what the live document just went through, so the caller can report it.
      return changes ? { ok: true, applied, changes } : { ok: true, applied };
    },
  };
}

async function previewCalls(a, calls) {
  if (!Array.isArray(calls) || !calls.length) return { ok: false, error: { code: "bad_argument", message: "preview needs a non-empty array of { name, arguments }" } };
  let scratch;
  try {
    const bytes = await a.bytes();
    scratch = await a.scratch(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes), a.name());
  } catch (e) {
    return { ok: false, error: errInfo(e) };
  }
  try {
    const kit = makeKit(adapt(scratch, { format: a.format }));
    const before = await snapshot(kit, a.format, scratch);
    const applied = [];
    for (let i = 0; i < calls.length; i++) {
      const c = calls[i] || {};
      const r = await kit.call(c.name, c.arguments || c.args || {});
      if (!r.ok) return { ok: false, error: r.error, failedAt: i, applied, changes: [] };
      if (r.applied) applied.push(r.applied);
    }
    const after = await snapshot(kit, a.format, scratch);
    return { ok: true, applied, changes: diff(a.format, before, after) };
  } finally {
    try { scratch.free ? scratch.free() : scratch.dispose && scratch.dispose(); } catch { /* scratch copy: nothing to keep */ }
  }
}

const MAX_CELLS = 250_000;

/**
 * Refuse keys the schema closes off (`additionalProperties: false`), at any depth. The engine ignores unknown style
 * keys, so `{ bold: true }` in place of `{ font: { bold: true } }` would otherwise "succeed" and change nothing.
 */
function strictKeys(schema, value, at) {
  if (!schema || !value || typeof value !== "object" || Array.isArray(value)) return;
  const props = schema.properties || {};
  for (const [k, v] of Object.entries(value)) {
    if (props[k]) strictKeys(props[k], v, at ? `${at}.${k}` : k);
    else if (schema.additionalProperties === false)
      throw kitError("bad_argument", `${at || "arguments"} has no key '${k}'; allowed: ${Object.keys(props).join(", ")}`);
  }
}

/** Comparable view of a document: docx blocks, pptx shapes and notes, xlsx cell inputs. */
async function snapshot(kit, format, h) {
  const read = async (op, arg) => parse(await h.shellAction(op, arg));
  // Formatting too, so a bold or a fill change shows in a preview (xlsx reads styles per range below).
  const c = await read("host-content", JSON.stringify(format === "xlsx" ? { limit: 1e9 } : { limit: 1e9, formatting: true }));
  const map = new Map();
  if (format === "docx") {
    for (const b of c.blocks || []) map.set(b.id, b.type === "table" ? { type: "table", rows: b.rows } : b.type === "paragraph" ? { type: "paragraph", text: b.text, style: b.style, align: b.align, runs: b.runs } : { type: b.type, alt: b.alt });
    // Comment threads, so add/reply/resolve/delete show in a preview.
    const threads = await read("comments", "").catch(() => null);
    for (const t of (threads && threads.comments) || [])
      map.set(`comment:${t.id}`, { on: t.anchor && t.anchor.start && t.anchor.start.paragraph, author: t.author, text: t.text, resolved: !!t.resolved, replies: (t.replies || []).map((r) => ({ author: r.author, text: r.text })) });
  } else if (format === "pptx") {
    for (const s of c.slides || []) {
      map.set(`slide:${s.index}`, { title: s.title, shapes: s.shapes.length });
      map.set(`slide:${s.index}:notes`, { text: s.notes || "" });
      for (const sh of s.shapes) map.set(`slide:${s.index}:${sh.id}`, { name: sh.name, text: sh.text, frame: sh.frame, fill: sh.fill, line: sh.line, paragraphs: sh.paragraphs });
    }
  } else {
    let budget = MAX_CELLS;
    for (const s of c.sheets || []) {
      map.set(`sheet:${s.name}`, { index: s.index, usedRange: s.usedRange });
      if (!s.usedRange || budget <= 0) continue;
      const r = await read("host-range", JSON.stringify({ address: `${quoteSheet(s.name)}!${s.usedRange}`, formulas: true, formats: true, styles: true }));
      const o = parseCell(s.usedRange.split(":")[0]);
      const styles = r.styles || [];
      (r.values || []).forEach((row, i) =>
        row.forEach((v, j) => {
          if (budget-- <= 0) return;
          const f = r.formulas && r.formulas[i] && r.formulas[i][j];
          const nf = r.formats && r.formats[i] && r.formats[i][j];
          const slot = styles[i] ? styles[i][j] : undefined;
          // Slot 0 is the workbook's default style; anything else is formatting.
          const styled = slot !== undefined && slot !== 0;
          // Empty cells count only once formatted (a header row painted before it is typed).
          if (v === null && !f && !styled) return;
          const cell = f ? { value: v, formula: f } : { value: v };
          if (nf && nf !== "General") cell.numberFormat = nf;
          if (styled) cell.style = lookStyle(r.styleTable[slot]);
          map.set(cellAddress(s.name, o.row + i, o.col + j), cell);
        }),
      );
    }
  }
  return map;
}

/** A style without the number format (reported as numberFormat) or empty parts. */
function lookStyle(st) {
  const out = {};
  for (const [k, v] of Object.entries(st || {})) {
    if (k === "numFmt") continue;
    if (v && typeof v === "object" && !Object.keys(v).length) continue;
    out[k] = v;
  }
  return out;
}

function diff(format, before, after) {
  const out = [];
  const same = (x, y) => JSON.stringify(x) === JSON.stringify(y);
  for (const [k, v] of after) {
    if (!before.has(k)) out.push({ kind: "added", at: k, after: v });
    else if (!same(before.get(k), v)) out.push({ kind: "changed", at: k, before: before.get(k), after: v });
  }
  for (const [k, v] of before) if (!after.has(k)) out.push({ kind: "removed", at: k, before: v });
  for (const c of out) c.summary = describeChange(c);
  return out;
}

const short = (v, n = 60) => {
  const s = v === null || v === undefined ? "empty" : typeof v === "string" ? `"${v}"` : String(v);
  return s.length > n ? s.slice(0, n - 1) + "…\"" : s;
};

/** Where a change is, in words a reviewer reads: `Data!C2`, `paragraph p12`, `slide 2, Title 1`. */
function placeOf(c) {
  const at = c.at;
  const v = c.after || c.before || {};
  let m;
  if ((m = /^slide:(\d+):notes$/.exec(at))) return `slide ${+m[1] + 1} notes`;
  if ((m = /^slide:(\d+):(.+)$/.exec(at))) return `slide ${+m[1] + 1}, ${v.name || m[2]}`;
  if ((m = /^slide:(\d+)$/.exec(at))) return `slide ${+m[1] + 1}`;
  if ((m = /^sheet:(.+)$/.exec(at))) return `sheet ${m[1]}`;
  if ((m = /^comment:(.+)$/.exec(at))) return `comment ${m[1]}`;
  if (v.type === "paragraph" || v.type === "table") return `${v.type} ${at}`;
  return at;
}

/** Which parts of a value differ, by key (text, formula, style, runs, fill...). */
function changedKeys(b, a) {
  const keys = new Set([...Object.keys(b || {}), ...Object.keys(a || {})]);
  return [...keys].filter((k) => JSON.stringify((b || {})[k]) !== JSON.stringify((a || {})[k]));
}

/**
 * One short line for a preview change, for a review list: "Data!C2: 41 → 42",
 * "paragraph p3: formatting", "new comment on p3 by Agent: "Tighten this"". Values are quoted as found.
 */
export function describeChange(c) {
  const place = placeOf(c);
  const v = c.after || c.before || {};
  if (c.at.startsWith("comment:")) {
    if (c.kind === "added") return `new comment on ${v.on} by ${v.author}: ${short(v.text)}`;
    if (c.kind === "removed") return `comment removed from ${v.on}`;
    const k = changedKeys(c.before, c.after);
    if (k.length === 1 && k[0] === "resolved") return `comment on ${v.on} ${c.after.resolved ? "resolved" : "reopened"}`;
    if (k.includes("replies")) return `reply on ${v.on}: ${short((c.after.replies || []).at(-1)?.text)}`;
    return `comment on ${v.on} changed`;
  }
  if (c.kind === "added") return `${place} added${"value" in v ? `: ${short(v.formula || v.value)}` : v.text ? `: ${short(v.text)}` : ""}`;
  if (c.kind === "removed") return `${place} removed`;
  const k = changedKeys(c.before, c.after);
  const parts = [];
  if (k.includes("value") || k.includes("formula")) {
    const from = c.before.formula || c.before.value;
    const to = c.after.formula || c.after.value;
    parts.push(`${short(from)} → ${short(to)}`);
  } else if (k.includes("text")) parts.push(`text ${short(c.before.text)} → ${short(c.after.text)}`);
  if (k.includes("numberFormat")) parts.push(`number format ${c.after.numberFormat || "General"}`);
  // Runs carry their text too: a text edit alone is not reported as formatting.
  const noText = (x) => JSON.stringify(x, (key, val) => (key === "text" ? undefined : val));
  const look = k.filter((x) => ["style", "runs", "paragraphs", "align", "fill", "line"].includes(x));
  if (look.some((x) => !["runs", "paragraphs"].includes(x) || noText(c.before[x]) !== noText(c.after[x]))) parts.push("formatting");
  if (k.includes("frame")) parts.push("moved or resized");
  if (k.includes("usedRange")) parts.push(`used range ${c.before.usedRange || "empty"} → ${c.after.usedRange || "empty"}`);
  const rest = k.filter((x) => !["value", "formula", "text", "numberFormat", "style", "runs", "paragraphs", "align", "fill", "line", "frame", "usedRange"].includes(x));
  if (rest.length) parts.push(rest.join(", "));
  return `${place}: ${[...new Set(parts)].join("; ")}`;
}
