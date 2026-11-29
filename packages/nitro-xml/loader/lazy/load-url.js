// SPDX-License-Identifier: MIT
import { checkInputSize, isSupportedExtension as ok, UNSUPPORTED_FORMAT_MESSAGE as UF } from "../formats.js";
import { wasmSupported as ws, unsupportedBrowserError as ube } from "../bootstrap.js";
export async function loadFile(el, f, n, opts) {
  try {
    checkInputSize(f.size);
    n = n || f.name || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    await el.loadBuffer(await f.arrayBuffer(), n, opts);
  } catch (e) { el._fail(e); throw e; }
}
export async function loadUrl(el, u, opts) {
  try {
    if (!ws()) throw ube();
    const n = u.split("?")[0].split("#")[0].split("/").pop() || "";
    if (!el._ok(n)) throw Object.assign(new Error(UF), { code: "unsupported_format" });
    // #622 M1, opt-in: read-only xlsx previews fetch only the directory and the first sheet by Range.
    let r;
    if (opts && opts.range && el._readonly !== false && /\.(xlsx|xlsm|xltx|xltm)$/i.test(n)) {
      const o = await (await import("./range-zip.js")).openByRange(u);
      if (o.kind === "range") return await el.loadBuffer(o.bytes, n, opts);
      r = o.response;
    } else r = await fetch(u);
    if (!r.ok) throw new Error("fetch failed: " + r.status);
    checkInputSize(Number(r.headers.get("content-length")));
    await el.loadBuffer(await r.arrayBuffer(), n, opts);
  } catch (e) { el._fail(e); throw e; }
}
