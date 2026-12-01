// SPDX-License-Identifier: MIT
import { checkInputSize, isSupportedExtension as ok, UNSUPPORTED_FORMAT_MESSAGE as UF } from "../formats.js";
import { makeRequest } from "./request.js";
import { wasmSupported as ws, unsupportedBrowserError as ube } from "../bootstrap.js";
const quiet = (e, o) => o?.signal?.aborted && e?.name === "AbortError";
export async function loadFile(el, f, n, opts) {
  try {
    const ab = opts?.signal && (await import("./abort.js"));
    ab?.throwIfAborted(opts.signal);
    checkInputSize(f.size);
    n = n || f.name || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    const b = await f.arrayBuffer();
    ab?.throwIfAborted(opts.signal);
    await el.loadBuffer(b, n, opts);
  } catch (e) { if (!quiet(e, opts)) el._fail(e); throw e; }
}
export async function loadUrl(el, u, opts) {
  try {
    const sg = opts?.signal;
    const ab = sg && (await import("./abort.js"));
    ab?.throwIfAborted(sg);
    if (!ws()) throw ube();
    const n = u.split("?")[0].split("#")[0].split("/").pop() || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    const r = await makeRequest(opts)(u, { signal: sg });
    if (!r.ok) throw new Error("fetch failed: " + r.status);
    checkInputSize(Number(r.headers.get("content-length")));
    const b = await r.arrayBuffer();
    ab?.throwIfAborted(sg);
    await el.loadBuffer(b, n, opts);
  } catch (e) {
    if (opts?.signal?.aborted) e = (await import("./abort.js")).abortError();
    if (!quiet(e, opts)) el._fail(e);
    throw e;
  }
}
