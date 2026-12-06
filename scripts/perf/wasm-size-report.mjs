// SPDX-License-Identifier: MIT
// Per-crate WASM size report (#632 M1). Reads a .wasm, splits the file into sections and, when the
// `name` custom section is present, attributes each function body to the Rust crate in its mangled
// name. Build with names kept (wasm-pack --dev, or release with `-C strip=none`) to get a crate table;
// a stripped release binary still gets the section table and an `unattributed` crate row.
// Usage: node scripts/perf/wasm-size-report.mjs <file.wasm> [--json out.json] [--top N]
import fs from 'node:fs';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

function leb(buf, pos) {
  let result = 0, shift = 0, b;
  do {
    b = buf[pos.i++];
    result |= (b & 0x7f) << shift;
    shift += 7;
  } while (b & 0x80);
  return result >>> 0;
}

/** Crate of a Rust-mangled symbol: legacy `_ZN<len><seg>...`, v0 `_RNv...`, or `<T as Trait>` forms. */
export function crateOf(name) {
  if (name.startsWith('_ZN')) {
    const decoded = name.replace(/\$LT\$/g, '<').replace(/\$GT\$/g, '>').replace(/\$u20\$/g, ' ').replace(/\$C\$/g, ',');
    let i = 3;
    const segs = [];
    while (i < decoded.length && /\d/.test(decoded[i])) {
      let n = '';
      while (/\d/.test(decoded[i])) n += decoded[i++];
      segs.push(decoded.slice(i, i + Number(n)));
      i += Number(n);
    }
    // `<nitro_xml_docx::Foo as core::fmt::Debug>::fmt` is mangled as one segment; take its first path.
    const first = segs[0] || '';
    const m = first.match(/^[<&\[ ]*(?:dyn )?([A-Za-z_][A-Za-z0-9_]*)::/);
    if (m) return m[1];
    if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(first)) return first;
    return 'unattributed';
  }
  if (name.startsWith('_R')) {
    // v0: the first crate root is `C[s<base62>_]<len><ident>`; impl paths (`X`) lead with the self type's crate.
    const re = /C(?:s[0-9A-Za-z]*_)?(\d+)([A-Za-z_]\w*)/g;
    for (let m; (m = re.exec(name)); ) {
      const n = Number(m[1]);
      const rest = m[2];
      if (n <= rest.length) return rest.slice(0, n);
    }
    return 'unattributed';
  }
  const m = name.match(/^(?:<)?([A-Za-z_][A-Za-z0-9_]*)::/);
  return m ? m[1] : 'unattributed';
}

export function parseWasm(buf) {
  if (buf.readUInt32BE(0) !== 0x0061736d) throw new Error('not a wasm binary');
  const pos = { i: 8 };
  const sections = [];
  let funcNames = null;
  let importedFuncs = 0;
  let bodies = [];
  while (pos.i < buf.length) {
    const id = buf[pos.i++];
    const size = leb(buf, pos);
    const start = pos.i;
    const end = start + size;
    let label = ['custom', 'type', 'import', 'function', 'table', 'memory', 'global', 'export', 'start', 'element', 'code', 'data', 'datacount', 'tag'][id] || `id${id}`;
    if (id === 0) {
      const p = { i: start };
      const nlen = leb(buf, p);
      const cname = buf.toString('utf8', p.i, p.i + nlen);
      p.i += nlen;
      label = `custom:${cname}`;
      if (cname === 'name') funcNames = parseNames(buf, p.i, end);
    } else if (id === 2) {
      const p = { i: start };
      const count = leb(buf, p);
      for (let k = 0; k < count; k++) {
        p.i += leb(buf, p); // module
        p.i += leb(buf, p); // field
        const kind = buf[p.i++];
        if (kind === 0) { leb(buf, p); importedFuncs++; }
        else if (kind === 1) { p.i++; const f = leb(buf, p); leb(buf, p); if (f & 1) leb(buf, p); }
        else if (kind === 2) { const f = leb(buf, p); leb(buf, p); if (f & 1) leb(buf, p); }
        else if (kind === 3) { p.i += 2; }
        else { p.i++; leb(buf, p); }
      }
    } else if (id === 10) {
      const p = { i: start };
      const count = leb(buf, p);
      for (let k = 0; k < count; k++) {
        const blen = leb(buf, p);
        bodies.push(blen);
        p.i += blen;
      }
    }
    sections.push({ label, bytes: size });
    pos.i = end;
  }
  return { sections, funcNames, importedFuncs, bodies };
}

function parseNames(buf, start, end) {
  const p = { i: start };
  const names = new Map();
  while (p.i < end) {
    const sub = buf[p.i++];
    const size = leb(buf, p);
    const subEnd = p.i + size;
    if (sub === 1) {
      const count = leb(buf, p);
      for (let k = 0; k < count; k++) {
        const idx = leb(buf, p);
        const len = leb(buf, p);
        names.set(idx, buf.toString('utf8', p.i, p.i + len));
        p.i += len;
      }
    }
    p.i = subEnd;
  }
  return names;
}

export function report(buf, top = 15) {
  const { sections, funcNames, importedFuncs, bodies } = parseWasm(buf);
  const crates = new Map();
  const fns = [];
  bodies.forEach((bytes, k) => {
    const name = funcNames?.get(importedFuncs + k) ?? '';
    const crate = name ? crateOf(name) : 'unattributed';
    crates.set(crate, (crates.get(crate) || 0) + bytes);
    fns.push({ name: name || `func[${importedFuncs + k}]`, bytes });
  });
  fns.sort((a, b) => b.bytes - a.bytes);
  const q = { params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 } };
  return {
    raw: buf.length,
    gzip: zlib.gzipSync(buf, { level: 9 }).length,
    brotli: zlib.brotliCompressSync(buf, q).length,
    namesPresent: !!funcNames,
    sections: sections.filter((s) => !s.label.startsWith('custom:') || s.bytes > 0)
      .sort((a, b) => b.bytes - a.bytes),
    crates: [...crates].map(([crate, bytes]) => ({ crate, bytes })).sort((a, b) => b.bytes - a.bytes),
    topFunctions: fns.slice(0, top),
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const file = args.find((a) => !a.startsWith('--') && args[args.indexOf(a) - 1] !== '--json' && args[args.indexOf(a) - 1] !== '--top');
  if (!file) { console.error('usage: wasm-size-report.mjs <file.wasm> [--json out.json] [--top N]'); process.exit(2); }
  const jsonAt = args.indexOf('--json');
  const topAt = args.indexOf('--top');
  const r = report(fs.readFileSync(file), topAt >= 0 ? Number(args[topAt + 1]) : 15);
  console.log(`${file}: raw ${r.raw} B, gzip ${r.gzip} B, brotli ${r.brotli} B`);
  console.log('\nsection                      bytes');
  for (const s of r.sections) console.log(s.label.padEnd(26), String(s.bytes).padStart(10));
  console.log(`\ncrate (code section${r.namesPresent ? '' : ', names stripped'})      bytes`);
  for (const c of r.crates) console.log(c.crate.padEnd(26), String(c.bytes).padStart(10));
  if (jsonAt >= 0) fs.writeFileSync(args[jsonAt + 1], JSON.stringify(r, null, 2) + '\n');
}
