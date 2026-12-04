#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * Tiny dependency-free HTTP server with Range / ETag / HEAD support, for the streaming
 * first-paint harness (#733). Optional injected latency and bandwidth cap mimic
 * EFS-behind-an-API (--rtt-ms) and S3 (--kbps).
 *
 *   node perf/large/range-server.mjs [--root=<dir>] [--port=4560] [--rtt-ms=0] [--kbps=0]
 *
 * Library use: `startRangeServer({ root, port, rttMs, kbps, headers, files })`.
 * `files` maps a URL path to an absolute file path; otherwise paths resolve under `root`.
 */
import { createServer } from "node:http";
import { createReadStream } from "node:fs";
import { stat } from "node:fs/promises";
import { extname, join, normalize, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const TYPES = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".mjs": "text/javascript",
  ".wasm": "application/wasm",
  ".json": "application/json",
  ".css": "text/css",
  ".xlsx": "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
};

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Parse a single `bytes=a-b` range. Returns {start,end} | "unsatisfiable" | null (no/ignored header). */
export function parseRange(header, size) {
  if (!header) return null;
  const m = /^bytes=(\d*)-(\d*)$/.exec(header.trim());
  if (!m || (m[1] === "" && m[2] === "")) return "unsatisfiable";
  let start;
  let end;
  if (m[1] === "") {
    const n = Number(m[2]);
    if (n === 0) return "unsatisfiable";
    start = Math.max(0, size - n);
    end = size - 1;
  } else {
    start = Number(m[1]);
    end = m[2] === "" ? size - 1 : Math.min(Number(m[2]), size - 1);
  }
  if (start >= size || start > end) return "unsatisfiable";
  return { start, end };
}

/** Throttled byte stream: writes `kbps` KiB/s in 10 ms slices. */
async function pipeThrottled(src, res, kbps) {
  const perTick = Math.max(1, Math.floor((kbps * 1024) / 100));
  let pending = Buffer.alloc(0);
  const flush = async (all) => {
    while (pending.length >= perTick || (all && pending.length)) {
      const chunk = pending.subarray(0, perTick);
      pending = pending.subarray(chunk.length);
      if (!res.write(chunk)) await new Promise((r) => res.once("drain", r));
      await sleep(10);
    }
  };
  for await (const buf of src) {
    pending = Buffer.concat([pending, buf]);
    await flush(false);
  }
  await flush(true);
  res.end();
}

export function startRangeServer({ root = ".", port = 0, host = "127.0.0.1", rttMs = 0, kbps = 0, headers = {}, files = {} } = {}) {
  const rootAbs = resolve(root);
  const log = [];
  const server = createServer(async (req, res) => {
    try {
      const pathname = decodeURIComponent(new URL(req.url, "http://x").pathname);
      let file = files[pathname];
      if (!file) {
        file = join(rootAbs, normalize(pathname));
        if (file !== rootAbs && !file.startsWith(rootAbs + sep)) {
          res.writeHead(403).end("forbidden");
          return;
        }
      }
      let st;
      try {
        st = await stat(file);
      } catch (e) {
        if (e.code !== "ENOENT") throw e;
      }
      if (!st || !st.isFile()) {
        res.writeHead(404).end("not found");
        return;
      }
      if (rttMs > 0) await sleep(rttMs);
      const size = st.size;
      const etag = `"${size.toString(16)}-${Math.floor(st.mtimeMs).toString(16)}"`;
      const base = {
        ...headers,
        "accept-ranges": "bytes",
        etag,
        "last-modified": st.mtime.toUTCString(),
        "content-type": TYPES[extname(file)] ?? "application/octet-stream",
        "cache-control": "no-store",
      };
      if (req.method !== "GET" && req.method !== "HEAD") {
        res.writeHead(405, { allow: "GET, HEAD" }).end();
        return;
      }
      let range = parseRange(req.headers.range, size);
      const ifRange = req.headers["if-range"];
      if (range && ifRange && ifRange !== etag) range = null; // stale validator: full body
      if (req.headers["if-none-match"] === etag && !range) {
        res.writeHead(304, base).end();
        return;
      }
      if (range === "unsatisfiable") {
        log.push({ method: req.method, path: pathname, status: 416, bytes: 0 });
        res.writeHead(416, { ...base, "content-range": `bytes */${size}` }).end();
        return;
      }
      const start = range ? range.start : 0;
      const end = range ? range.end : size - 1;
      const len = size === 0 ? 0 : end - start + 1;
      const status = range ? 206 : 200;
      log.push({ method: req.method, path: pathname, status, bytes: req.method === "HEAD" ? 0 : len, range: req.headers.range ?? null });
      res.writeHead(status, {
        ...base,
        "content-length": len,
        ...(range ? { "content-range": `bytes ${start}-${end}/${size}` } : {}),
      });
      if (req.method === "HEAD" || len === 0) {
        res.end();
        return;
      }
      const src = createReadStream(file, { start, end });
      if (kbps > 0) await pipeThrottled(src, res, kbps);
      else src.pipe(res);
    } catch (e) {
      if (!res.headersSent) res.writeHead(500);
      res.end(String(e && e.message));
      console.error("range-server:", e);
    }
  });
  return new Promise((ok, fail) => {
    server.once("error", fail);
    server.listen(port, host, () => {
      const { port: p } = server.address();
      ok({
        server,
        port: p,
        origin: `http://${host}:${p}`,
        log,
        close: () => new Promise((r) => { server.close(r); server.closeAllConnections(); }),
      });
    });
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const a = Object.fromEntries(process.argv.slice(2).map((s) => {
    const [k, v] = s.replace(/^--/, "").split("=");
    return [k, v ?? "true"];
  }));
  const s = await startRangeServer({
    root: a.root ?? ".",
    port: Number(a.port ?? 4560),
    rttMs: Number(a["rtt-ms"] ?? 0),
    kbps: Number(a.kbps ?? 0),
  });
  console.error(`range-server: ${s.origin} root=${resolve(a.root ?? ".")} rtt=${a["rtt-ms"] ?? 0}ms kbps=${a.kbps ?? 0}`);
}
