// SPDX-License-Identifier: MIT
// Range-request open (#622 M1): read the zip central directory with HTTP Range, fetch only the
// parts a first screen needs, and hand back a reduced (valid) zip. Lazy chunk, URL sources only.
// Returns { kind: "full", response } whenever Range cannot be used, so the caller keeps today's
// full download and output.
import { checkInputSize } from "../formats.js";

const TAIL = 64 * 1024;
const MERGE_GAP = 16 * 1024;
const LOCAL_SLACK = 1024;
const MAX_PARTS = 10000;
const MAX_PART_BYTES = 200 * 1024 * 1024;
const MAX_TOTAL_BYTES = 300 * 1024 * 1024;
const MAX_RATIO = 1000;
const MIN_RATIO_CHECK_BYTES = 10 * 1024 * 1024;
const dec = new TextDecoder();
const enc = new TextEncoder();

const limit = (code, message, extra) => Object.assign(new Error(message), { code }, extra);
const u16 = (v, o) => v.getUint16(o, true);
const u32 = (v, o) => v.getUint32(o, true);

/** Parts every first view needs besides the visible sheet. */
const ALWAYS = /^(\[content_types\]\.xml|_rels\/\.rels|docprops\/[^/]+|xl\/(workbook\.xml|_rels\/workbook\.xml\.rels|styles\.xml|sharedstrings\.xml|theme\/[^/]+))$/i;

function parseContentRange(h) {
  const m = /^bytes (\d+)-(\d+)\/(\d+)$/.exec(h || "");
  return m ? { start: +m[1], end: +m[2], total: +m[3] } : null;
}

/** Fetch bytes [start, end] and require a matching 206; null when the server did not honour it. */
async function rangeBytes(fetchFn, url, range, signal, tally) {
  const r = await fetchFn(url, { headers: { Range: range.header }, signal });
  if (r.status !== 206) {
    if (r.body) await r.body.cancel();
    return null;
  }
  const cr = parseContentRange(r.headers.get("content-range"));
  if (!cr) {
    if (r.body) await r.body.cancel();
    return null;
  }
  const bytes = new Uint8Array(await r.arrayBuffer());
  tally.bytes += bytes.length;
  tally.requests++;
  return { bytes, ...cr };
}

function findEocd(buf) {
  const v = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  for (let i = buf.length - 22; i >= 0; i--) {
    if (u32(v, i) === 0x06054b50 && i + 22 + u16(v, i + 20) === buf.length) {
      return { count: u16(v, i + 10), size: u32(v, i + 12), offset: u32(v, i + 16) };
    }
  }
  return null;
}

function parseCentral(cd, count) {
  const v = new DataView(cd.buffer, cd.byteOffset, cd.byteLength);
  const entries = [];
  let p = 0;
  for (let i = 0; i < count; i++) {
    if (p + 46 > cd.length || u32(v, p) !== 0x02014b50) return null;
    const n = u16(v, p + 28), m = u16(v, p + 30), k = u16(v, p + 32);
    if (p + 46 + n + m + k > cd.length) return null;
    entries.push({
      flags: u16(v, p + 8), method: u16(v, p + 10), time: u16(v, p + 12), date: u16(v, p + 14),
      crc: u32(v, p + 16), comp: u32(v, p + 20), size: u32(v, p + 24), offset: u32(v, p + 42),
      name: dec.decode(cd.subarray(p + 46, p + 46 + n)),
    });
    p += 46 + n + m + k;
  }
  return entries;
}

/** Same ceilings the engine applies on open (rs/crates/nitro-xml-opc zip), run on the full directory. */
export function checkDirectoryLimits(entries) {
  const files = entries.filter((e) => !e.name.endsWith("/"));
  if (files.length > MAX_PARTS) throw limit("too_many_parts", "too many parts", { limit: MAX_PARTS, actual: files.length });
  let total = 0;
  for (const e of files) {
    if (e.size > MAX_PART_BYTES) throw limit("part_too_large", "part exceeds the size limit", { limit: MAX_PART_BYTES, actual: e.size });
    if (e.size >= MIN_RATIO_CHECK_BYTES && e.comp > 0 && e.size > e.comp * MAX_RATIO) {
      throw limit("compression_ratio", "part exceeds the compression ratio limit", { limit: MAX_RATIO });
    }
    total += e.size;
  }
  if (total > MAX_TOTAL_BYTES) throw limit("total_too_large", "package exceeds the uncompressed limit", { limit: MAX_TOTAL_BYTES, actual: total });
}

async function inflate(e, data) {
  if (e.method === 0) return data;
  if (e.method !== 8) throw limit("unsupported_method", "unsupported zip method " + e.method);
  const ds = new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate-raw"));
  return new Uint8Array(await new Response(ds).arrayBuffer());
}

/** Zip part name (lower-cased) of the sheet to show first: activeTab, else the first sheet. */
export function firstSheetPart(workbookXml, relsXml) {
  const attr = (tag, name) => new RegExp("\\b" + name + '="([^"]*)"').exec(tag)?.[1];
  const sheets = [...workbookXml.matchAll(/<(?:\w+:)?sheet\b[^>]*>/g)].map((m) => m[0]);
  const active = Number(/<(?:\w+:)?workbookView\b[^>]*\bactiveTab="(\d+)"/.exec(workbookXml)?.[1] ?? 0);
  const rid = attr(sheets[active] || sheets[0] || "", "r:id");
  if (!rid) return null;
  for (const m of relsXml.matchAll(/<Relationship\b[^>]*>/g)) {
    if (attr(m[0], "Id") !== rid) continue;
    const t = attr(m[0], "Target");
    if (!t) return null;
    return (t.startsWith("/") ? t.slice(1) : "xl/" + t).replace(/&amp;/g, "&");
  }
  return null;
}

/** Fetch the stored bytes of the given entries (coalescing near neighbours); returns Map(entry -> raw data). */
async function fetchParts(fetchFn, url, entries, cdOffset, signal, tally) {
  const groups = [];
  for (const e of [...entries].sort((a, b) => a.offset - b.offset)) {
    const end = Math.min(cdOffset, e.offset + 30 + enc.encode(e.name).length + e.comp + LOCAL_SLACK);
    const g = groups[groups.length - 1];
    if (g && e.offset - g.end <= MERGE_GAP) { g.end = Math.max(g.end, end); g.entries.push(e); }
    else groups.push({ start: e.offset, end, entries: [e] });
  }
  const out = new Map();
  await Promise.all(groups.map(async (g) => {
    const got = await rangeBytes(fetchFn, url, { header: `bytes=${g.start}-${g.end - 1}` }, signal, tally);
    if (!got) throw limit("range_unsupported", "server stopped honouring Range");
    for (const e of g.entries) {
      let buf = got.bytes, at = e.offset - g.start;
      let v = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
      if (at + 30 > buf.length || u32(v, at) !== 0x04034b50) throw limit("bad_zip", "bad local header for " + e.name);
      const head = 30 + u16(v, at + 26) + u16(v, at + 28);
      if (at + head + e.comp > buf.length) {
        const more = await rangeBytes(fetchFn, url, { header: `bytes=${e.offset + head}-${e.offset + head + e.comp - 1}` }, signal, tally);
        if (!more) throw limit("range_unsupported", "server stopped honouring Range");
        buf = more.bytes; at = 0;
        out.set(e, buf.subarray(0, e.comp));
      } else out.set(e, buf.subarray(at + head, at + head + e.comp));
    }
  }));
  return out;
}

/** Assemble a valid zip holding only `kept`, with sizes and CRCs taken from the original directory. */
export function buildReducedZip(kept, data) {
  const parts = [];
  const dir = [];
  let off = 0;
  for (const e of kept) {
    const name = enc.encode(e.name), raw = data.get(e);
    const flags = e.flags & 0x0800;
    const l = new Uint8Array(30 + name.length), lv = new DataView(l.buffer);
    lv.setUint32(0, 0x04034b50, true); lv.setUint16(4, 20, true); lv.setUint16(6, flags, true);
    lv.setUint16(8, e.method, true); lv.setUint16(10, e.time, true); lv.setUint16(12, e.date, true);
    lv.setUint32(14, e.crc, true); lv.setUint32(18, e.comp, true); lv.setUint32(22, e.size, true);
    lv.setUint16(26, name.length, true); l.set(name, 30);
    const c = new Uint8Array(46 + name.length), cv = new DataView(c.buffer);
    cv.setUint32(0, 0x02014b50, true); cv.setUint16(4, 20, true); cv.setUint16(6, 20, true); cv.setUint16(8, flags, true);
    cv.setUint16(10, e.method, true); cv.setUint16(12, e.time, true); cv.setUint16(14, e.date, true);
    cv.setUint32(16, e.crc, true); cv.setUint32(20, e.comp, true); cv.setUint32(24, e.size, true);
    cv.setUint16(28, name.length, true); cv.setUint32(42, off, true); c.set(name, 46);
    parts.push(l, raw);
    dir.push(c);
    off += l.length + raw.length;
  }
  const dirLen = dir.reduce((n, c) => n + c.length, 0);
  const eocd = new Uint8Array(22), ev = new DataView(eocd.buffer);
  ev.setUint32(0, 0x06054b50, true); ev.setUint16(8, kept.length, true); ev.setUint16(10, kept.length, true);
  ev.setUint32(12, dirLen, true); ev.setUint32(16, off, true);
  const all = [...parts, ...dir, eocd];
  const out = new Uint8Array(all.reduce((n, a) => n + a.length, 0));
  let o = 0;
  for (const a of all) { out.set(a, o); o += a.length; }
  return out;
}

const whole = async (fetchFn, url, signal) => {
  const response = await fetchFn(url, { signal });
  if (!response.ok) throw new Error("fetch failed: " + response.status);
  return { kind: "full", response };
};

/**
 * Open an xlsx by URL with Range requests. Resolves `{ kind: "range", bytes, total, fetched,
 * requests, keptParts, skippedParts }`, or `{ kind: "full", response }` when the server ignores
 * Range, hides Content-Range (CORS), or the package needs the plain path (zip64, odd layout).
 */
export async function openByRange(url, { fetch: fetchFn = globalThis.fetch, signal } = {}) {
  const tally = { bytes: 0, requests: 0 };
  const tail = await rangeBytes(fetchFn, url, { header: `bytes=-${TAIL}` }, signal, tally);
  if (!tail) return whole(fetchFn, url, signal);
  checkInputSize(tail.total);
  const eocd = findEocd(tail.bytes);
  if (!eocd || eocd.offset === 0xffffffff || eocd.count === 0xffff || eocd.size === 0xffffffff) return whole(fetchFn, url, signal);
  const tailStart = tail.total - tail.bytes.length;
  let cd;
  if (eocd.offset >= tailStart) cd = tail.bytes.subarray(eocd.offset - tailStart, eocd.offset - tailStart + eocd.size);
  else {
    const got = await rangeBytes(fetchFn, url, { header: `bytes=${eocd.offset}-${eocd.offset + eocd.size - 1}` }, signal, tally);
    if (!got) return whole(fetchFn, url, signal);
    cd = got.bytes;
  }
  const entries = parseCentral(cd, eocd.count);
  if (!entries) return whole(fetchFn, url, signal);
  checkDirectoryLimits(entries);

  const byLower = new Map(entries.map((e) => [e.name.toLowerCase(), e]));
  if (!byLower.has("xl/workbook.xml")) return whole(fetchFn, url, signal);
  const want = new Set(entries.filter((e) => ALWAYS.test(e.name)));
  const small = await fetchParts(fetchFn, url, [...want], eocd.offset, signal, tally);
  const text = async (n) => {
    const e = byLower.get(n);
    return e ? dec.decode(await inflate(e, small.get(e))) : "";
  };
  const sheetName = firstSheetPart(await text("xl/workbook.xml"), await text("xl/_rels/workbook.xml.rels"));
  const sheet = sheetName && byLower.get(sheetName.toLowerCase());
  if (!sheet) return whole(fetchFn, url, signal);
  const sheetData = await fetchParts(fetchFn, url, [sheet], eocd.offset, signal, tally);
  const data = new Map([...small, ...sheetData]);
  const kept = entries.filter((e) => data.has(e));
  return {
    kind: "range", bytes: buildReducedZip(kept, data), total: tail.total, fetched: tally.bytes,
    requests: tally.requests, keptParts: kept.length, skippedParts: entries.length - kept.length,
  };
}
