// SPDX-License-Identifier: MIT
import { checkInputSize, isSupportedExtension as ok, UNSUPPORTED_FORMAT_MESSAGE as UF } from "../formats.js";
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
export async function loadFile(el, f, n, opts) {
  try {
    checkInputSize(f.size);
    n = n || f.name || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    el._st("loading");
    await el.loadBuffer(await f.arrayBuffer(), n, opts);
  } catch (e) { el._fail(e); throw e; }
  finally { el._rt = () => el.loadFile(f, n, opts); }
}
export async function loadUrl(el, u, opts) {
  try {
    if (!ws()) throw ube();
    const n = u.split("?")[0].split("#")[0].split("/").pop() || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    el._st("loading");
    const r = await fetch(u);
    if (!r.ok) throw Object.assign(new Error("fetch failed: " + r.status), { code: "fetch_failed", status: r.status });
    const total = Number(r.headers.get("content-length"));
    checkInputSize(total);
    await el.loadBuffer(await readBody(el, r, total), n, opts);
  } catch (e) { el._fail(e); throw e; }
  finally { el._rt = () => el.loadUrl(u, opts); }
}
