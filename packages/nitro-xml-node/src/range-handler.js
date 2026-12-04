// SPDX-License-Identifier: MIT
// Framework-agnostic (req, res) handler: GET/HEAD/OPTIONS over files under `root`.
// Range policy: exactly one byte range per request. Multi-range requests are
// refused with 416 (no multipart/byteranges); malformed Range headers get 400.
import { open, realpath } from "node:fs/promises";
import { posix, resolve, sep } from "node:path";

const EXPOSE = "Content-Range, Content-Length, ETag, Accept-Ranges";
const ALLOW_REQ = "Range, If-Range, If-None-Match";

function optionError(code, message) {
  return Object.assign(new TypeError(message), { code });
}

function send(res, status, headers = {}, body = "") {
  res.writeHead(status, { "Content-Length": Buffer.byteLength(body), ...headers });
  res.end(body);
}

/** Decode and normalise the request path; null when it could escape the root. */
function cleanPath(url) {
  const raw = (url ?? "").split(/[?#]/, 1)[0];
  let decoded;
  try {
    decoded = decodeURIComponent(raw);
  } catch {
    return null;
  }
  if (decoded.includes("\0") || decoded.includes("\\")) return null;
  const parts = decoded.split("/").filter((p) => p !== "" && p !== ".");
  if (parts.includes("..") || parts.length === 0) return null;
  return posix.join(...parts);
}

/** @returns {{start:number,end:number}|"invalid"|"multi"|"unsatisfiable"} */
function parseRange(header, size) {
  const m = /^bytes=(.*)$/.exec(header.trim());
  if (!m) return "invalid";
  if (m[1].includes(",")) return "multi";
  const spec = /^(\d*)-(\d*)$/.exec(m[1].trim());
  if (!spec || (spec[1] === "" && spec[2] === "")) return "invalid";
  if (spec[1] === "") {
    const n = Number(spec[2]);
    if (n === 0 || size === 0) return "unsatisfiable";
    return { start: Math.max(0, size - n), end: size - 1 };
  }
  const start = Number(spec[1]);
  const end = spec[2] === "" ? size - 1 : Math.min(Number(spec[2]), size - 1);
  if (spec[2] !== "" && Number(spec[2]) < start) return "invalid";
  if (start >= size) return "unsatisfiable";
  return { start, end };
}

export function createRangeHandler(options) {
  if (!options || typeof options.root !== "string" || options.root === "")
    throw optionError("NITRO_NODE_BAD_OPTIONS", "createRangeHandler: `root` must be a non-empty string");
  if (options.authorize !== undefined && typeof options.authorize !== "function")
    throw optionError("NITRO_NODE_BAD_OPTIONS", "createRangeHandler: `authorize` must be a function");
  const { authorize, cors } = options;
  const rootAbs = resolve(options.root);

  const corsHeaders = () => {
    if (!cors) return {};
    return {
      "Access-Control-Allow-Origin": cors === true ? "*" : cors,
      "Access-Control-Expose-Headers": EXPOSE,
      ...(cors === true ? {} : { Vary: "Origin" }),
    };
  };

  return async function rangeHandler(req, res) {
    const base = corsHeaders();
    const fail = (status, extra = {}) => send(res, status, { ...base, ...extra });

    if (req.method === "OPTIONS" && cors) {
      return fail(204, {
        "Access-Control-Allow-Methods": "GET, HEAD, OPTIONS",
        "Access-Control-Allow-Headers": ALLOW_REQ,
        "Access-Control-Max-Age": "600",
      });
    }
    if (req.method !== "GET" && req.method !== "HEAD") return fail(405, { Allow: "GET, HEAD, OPTIONS" });

    const rel = cleanPath(req.url);
    if (rel === null) return fail(404);

    try {
      if (authorize) await authorize(req, rel);
    } catch {
      // Intentional mapping, not a swallow: any authorize failure is a 403 with no detail.
      return fail(403);
    }

    let handle;
    try {
      const rootReal = await realpath(rootAbs);
      const target = await realpath(resolve(rootReal, rel));
      if (target !== rootReal && !target.startsWith(rootReal + sep)) return fail(404);
      handle = await open(target, "r");
      const st = await handle.stat();
      if (!st.isFile()) {
        await handle.close();
        return fail(404);
      }
      const size = st.size;
      const etag = `"${size.toString(16)}-${Math.trunc(st.mtimeMs * 1000).toString(16)}"`;
      const headers = {
        ...base,
        "Accept-Ranges": "bytes",
        ETag: etag,
        "Last-Modified": st.mtime.toUTCString(),
        "Content-Type": "application/octet-stream",
        "Cache-Control": "private, no-cache",
      };

      if (req.headers["if-none-match"] === etag) {
        await handle.close();
        return send(res, 304, headers);
      }

      let status = 200;
      let start = 0;
      let end = size - 1;
      const rangeHeader = req.headers.range;
      const ifRange = req.headers["if-range"];
      if (rangeHeader !== undefined && (ifRange === undefined || ifRange === etag)) {
        const r = parseRange(rangeHeader, size);
        if (r === "invalid") {
          await handle.close();
          return send(res, 400, base);
        }
        if (r === "multi" || r === "unsatisfiable") {
          await handle.close();
          return send(res, 416, { ...base, "Content-Range": `bytes */${size}` });
        }
        ({ start, end } = r);
        status = 206;
        headers["Content-Range"] = `bytes ${start}-${end}/${size}`;
      }
      const length = size === 0 ? 0 : end - start + 1;
      headers["Content-Length"] = length;
      res.writeHead(status, headers);
      if (req.method === "HEAD" || length === 0) {
        await handle.close();
        return void res.end();
      }
      const stream = handle.createReadStream({ start, end, autoClose: true });
      stream.on("error", (err) => res.destroy(err));
      res.on("close", () => stream.destroy());
      stream.pipe(res);
    } catch (err) {
      if (handle) await handle.close();
      if (err?.code === "ENOENT" || err?.code === "ENOTDIR" || err?.code === "ELOOP") return fail(404);
      if (err?.code === "EACCES" || err?.code === "EPERM") return fail(403);
      if (res.headersSent) return void res.destroy(err);
      return send(res, 500, { ...base, "Content-Type": "application/json" }, JSON.stringify({ code: "NITRO_NODE_IO", errno: err?.code ?? null }));
    }
  };
}
