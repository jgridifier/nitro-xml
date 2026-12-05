// SPDX-License-Identifier: MIT
// Static server for the built demo (SPA fallback, correct wasm/js MIME types).
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";

const ROOT = join(import.meta.dirname, "dist/demo/browser");
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".wasm": "application/wasm", ".css": "text/css", ".json": "application/json" };
createServer(async (req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, "http://x").pathname)).replace(/^(\.\.[/\\])+/, "");
  try {
    const rel = path === "/" ? "/index.html" : path;
    const file = await readFile(join(ROOT, rel));
    res.writeHead(200, { "content-type": TYPES[extname(rel)] ?? "application/octet-stream" }).end(file);
  } catch (e) {
    if (e.code !== "ENOENT") { res.writeHead(500).end(String(e)); return; }
    res.writeHead(404).end("not found");
  }
}).listen(5192, "127.0.0.1");
