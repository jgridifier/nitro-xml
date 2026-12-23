#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * Static server for the perf harness (#6). Localhost only, no outbound requests.
 *
 * Sends Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp
 * (cross-origin isolation, required for performance.measureUserAgentSpecificMemory) and
 * Cache-Control: no-store by default (--cache switches to max-age for warm runs; the runner's
 * cold mode also disables the HTTP cache over CDP).
 *
 * Serves only /perf/ (minus node_modules), /fixtures/ and /packages/nitro-xml/. The upstream submodule is
 * never served; TS-engine bundles are built into /perf/dist/ts/ by build-ts.mjs.
 *
 * `compress`: send scripts, styles and the engine compressed the way a deployed app should (brotli at the highest
 * quality, as a build step would store it, or gzip when the browser does not ask for brotli), so timings show what a
 * user downloads rather than the raw file. Compressed copies are kept in memory; `precompress()` makes them before
 * timing starts, since the engine takes tens of seconds at that quality.
 *
 *   node perf/server.mjs [--port=8123] [--host=127.0.0.1] [--cache] [--compress]
 */
import { createServer } from 'node:http';
import { createReadStream, existsSync, readFileSync, statSync } from 'node:fs';
import { brotliCompressSync, constants, gzipSync } from 'node:zlib';
import { dirname, extname, join, normalize, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

export const REPO = join(dirname(fileURLToPath(import.meta.url)), '..');
const ALLOWED = ['perf', 'fixtures', 'packages/nitro-xml'];
const BLOCKED = ['perf/node_modules']; // never serve dependency trees

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json',
  '.wasm': 'application/wasm',
  '.ttf': 'font/ttf',
  '.woff2': 'font/woff2',
  '.xlsx': 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
  '.xlsm': 'application/vnd.ms-excel.sheet.macroEnabled.12',
  '.docx': 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  '.pptx': 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
};

/** File types a deployed app serves compressed. */
const COMPRESSIBLE = new Set(['.html', '.js', '.mjs', '.css', '.json', '.wasm']);
const packed = new Map();
/** `file` compressed with `enc` ('br' or 'gzip'), kept until the file changes. */
export function compressed(file, enc = 'br') {
  const key = `${enc}:${file}`;
  const mtime = statSync(file).mtimeMs;
  const hit = packed.get(key);
  if (hit && hit.mtime === mtime) return hit.body;
  const raw = readFileSync(file);
  const body = enc === 'br'
    ? brotliCompressSync(raw, { params: { [constants.BROTLI_PARAM_QUALITY]: 11, [constants.BROTLI_PARAM_SIZE_HINT]: raw.length } })
    : gzipSync(raw, { level: 9 });
  packed.set(key, { mtime, body });
  return body;
}
/** Make the compressed copies of `files` now (both encodings), so the first timed request does not wait for them. */
export function precompress(files) {
  for (const f of files) if (existsSync(f) && COMPRESSIBLE.has(extname(f))) for (const enc of ['br', 'gzip']) compressed(f, enc);
}

const ISOLATION = {
  'cross-origin-opener-policy': 'same-origin',
  'cross-origin-embedder-policy': 'require-corp',
  'cross-origin-resource-policy': 'same-origin',
};
/** `no-store` for cold runs; `cache` lets warm runs reuse HTTP and V8 code caches like a returning visitor. */
const CACHE_CONTROL = { 'no-store': 'no-store', cache: 'public, max-age=3600' };

/** Map a URL path to a file under REPO, or null when outside the allow-list / traversal. */
export function resolve(urlPath) {
  let p;
  try {
    p = normalize(decodeURIComponent(urlPath)).replace(/\\/g, '/');
  } catch {
    return null;
  }
  const rel = p.replace(/^\/+/, '');
  if (rel.split('/').includes('..')) return null;
  if (!ALLOWED.some((a) => rel === a || rel.startsWith(a + '/'))) return null;
  if (BLOCKED.some((b) => rel === b || rel.startsWith(b + '/'))) return null;
  const file = join(REPO, rel);
  if (!file.startsWith(REPO + sep)) return null;
  return file;
}

export function startServer({ port = 0, host = '127.0.0.1', cache = 'no-store', compress = false } = {}) {
  const HEADERS = { ...ISOLATION, 'cache-control': CACHE_CONTROL[cache] };
  /** How many responses went out with each content-encoding ('identity' for none). */
  const served = {};
  const server = createServer((req, res) => {
    if (req.method !== 'GET' && req.method !== 'HEAD') {
      res.writeHead(405, HEADERS).end();
      return;
    }
    const { pathname } = new URL(req.url, 'http://localhost');
    const file = resolve(pathname === '/' ? '/perf/pages/index.html' : pathname);
    if (!file || !existsSync(file) || !statSync(file).isFile()) {
      res.writeHead(404, { ...HEADERS, 'content-type': 'text/plain' }).end(`not found: ${pathname}`);
      return;
    }
    const type = MIME[extname(file)] ?? 'application/octet-stream';
    const accept = String(req.headers['accept-encoding'] || '');
    const enc = compress && COMPRESSIBLE.has(extname(file)) ? (/\bbr\b/.test(accept) ? 'br' : /\bgzip\b/.test(accept) ? 'gzip' : null) : null;
    served[enc || 'identity'] = (served[enc || 'identity'] || 0) + 1;
    if (enc) {
      const body = compressed(file, enc);
      res.writeHead(200, { ...HEADERS, 'content-type': type, 'content-encoding': enc, vary: 'accept-encoding', 'content-length': body.length });
      res.end(req.method === 'HEAD' ? undefined : body);
      return;
    }
    res.writeHead(200, {
      ...HEADERS,
      'content-type': type,
      'content-length': statSync(file).size,
    });
    if (req.method === 'HEAD') res.end();
    else createReadStream(file).pipe(res);
  });
  return new Promise((ok, fail) => {
    server.once('error', fail);
    server.listen(port, host, () => {
      const { port: p } = server.address();
      ok({ server, served, origin: `http://${host}:${p}`, close: () => new Promise((r) => server.close(r)) });
    });
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const a = Object.fromEntries(process.argv.slice(2).map((s) => s.replace(/^--/, '').split('=')));
  const { origin } = await startServer({ port: Number(a.port ?? 8123), host: a.host ?? '127.0.0.1', cache: a.cache ? 'cache' : 'no-store', compress: 'compress' in a });
  console.log(`perf server: ${origin}/perf/pages/xlsx.html?engine=ts&fixture=xlsx-S`);
}
