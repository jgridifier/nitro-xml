// SPDX-License-Identifier: MIT
// Host request hook for URL sources: `{ headers }` or `{ fetch }` applies to every request.
export function makeRequest(opts) {
  const o = opts || {};
  const f = o.fetch;
  if (f !== undefined && typeof f !== "function") throw hookErr("request hook `fetch` must be a function");
  const h = o.headers;
  return async (url, init) => {
    const i = { ...init };
    if (h !== undefined) {
      try {
        const src = typeof h === "function" ? await h(url) : h;
        const m = new Headers(i.headers);
        new Headers(src).forEach((v, k) => m.set(k, v));
        i.headers = m;
      } catch (e) { throw hookErr("request hook failed", e); }
    }
    if (!f) return fetch(url, i);
    try { return await f(url, i); } catch (e) { throw hookErr("request hook failed", e); }
  };
}
function hookErr(message, cause) {
  const e = new Error(message, cause === undefined ? undefined : { cause });
  e.code = "request_hook_failed";
  return e;
}
