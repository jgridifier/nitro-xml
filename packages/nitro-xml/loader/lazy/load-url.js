// SPDX-License-Identifier: MIT
import { checkInputSize, isSupportedExtension as ok, UNSUPPORTED_FORMAT_MESSAGE as UF } from "../formats.js";
import { makeRequest } from "./request.js";
import { wasmSupported as ws, unsupportedBrowserError as ube } from "../bootstrap.js";
/** Read the body while reporting loaded/total to the loading skeleton (`el._pg`, set by states.js). */
async function readBody(el, r, total) {
  if (!r.body) return r.arrayBuffer();
  const rd = r.body.getReader();
  const parts = [];
  let n = 0;
  for (;;) {
    const { done, value } = await rd.read();
    if (done) break;
    parts.push(value);
    n += value.byteLength;
    el._pg && el._pg(n, total);
  }
  const out = new Uint8Array(n);
  let o = 0;
  for (const p of parts) { out.set(p, o); o += p.byteLength; }
  return out.buffer;
}
const quiet = (e, o) => o?.signal?.aborted && e?.name === "AbortError";
export async function loadFile(el, f, n, opts) {
  try {
    const ab = opts?.signal && (await import("./abort.js"));
    ab?.throwIfAborted(opts.signal);
    checkInputSize(f.size);
    n = n || f.name || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    el._st("loading");
    const b = await f.arrayBuffer();
    ab?.throwIfAborted(opts.signal);
    await el.loadBuffer(b, n, opts);
  } catch (e) { if (!quiet(e, opts)) el._fail(e); throw e; }
  finally { el._rt = () => el.loadFile(f, n, opts); }
}
export async function loadUrl(el, u, opts) {
  try {
    const sg = opts?.signal;
    const ab = sg && (await import("./abort.js"));
    ab?.throwIfAborted(sg);
    if (!ws()) throw ube();
    const n = u.split("?")[0].split("#")[0].split("/").pop() || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    el._st("loading");
    const r = await makeRequest(opts)(u, { signal: sg });
    if (!r.ok) throw Object.assign(new Error("fetch failed: " + r.status), { code: "fetch_failed", status: r.status });
    const total = Number(r.headers.get("content-length"));
    checkInputSize(total);
    const b = await readBody(el, r, total);
    ab?.throwIfAborted(sg);
    await el.loadBuffer(b, n, opts);
  } catch (e) {
    if (opts?.signal?.aborted) e = (await import("./abort.js")).abortError();
    if (!quiet(e, opts)) el._fail(e);
    throw e;
  }
  finally { el._rt = () => el.loadUrl(u, opts); }
}
