// SPDX-License-Identifier: MIT
const RE = /^nitro-metafile:(?:emf|wmf);base64,(.+)$/i;
let cvt;
const pend = new WeakSet();
export function scheduleMetafileAttr(el, v) {
  const m = v && RE.exec(v);
  if (!m || pend.has(el)) return;
  pend.add(el);
  const b = atob(m[1]),
    u = new Uint8Array(b.length);
  for (let i = 0; i < b.length; i++) u[i] = b.charCodeAt(i);
  void Promise.resolve(cvt || import("emf-converter").then((x) => (cvt = x.convertMetafileToDataUrl)))
    .then((fn) => fn(u.buffer))
    .then((url) => {
      if (url && el.isConnected) el.src = url;
    })
    .catch((e) => {
      // A failed conversion leaves the image blank: report it on the viewer that owns the image (its shadow host).
      const x = e instanceof Error ? e : new Error(String(e));
      if (!x.code) x.code = "metafile_convert_failed";
      const host = el.getRootNode().host;
      if (!host || !host._emitError) throw x;
      host._emitError(x);
    })
    .finally(() => pend.delete(el));
}
