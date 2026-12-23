// SPDX-License-Identifier: MIT
// Compiled-module cache (Cache API); loaded on first compile, not at registration.
const CACHE_NAME = "nitro-xml-wasm-v1";
// In the document worker this is the first lazy chunk, loaded while the engine downloads: fetch the chunks the
// open and the first frame need now, not one after another once the engine is ready (#1399). A failed fetch is
// reported where the chunk is used.
if (typeof document === "undefined" && typeof WorkerGlobalScope !== "undefined") {
for (const p of [import("./load-fonts.js"), import("./frame-build.js"), import("./worker-extra.js"), import("./save.js"), import("./worker-results.js"), import("./worker-chrome.js"), import("./edit-warm.js"), import("./calc-warm.js")]) p.catch(() => {/* reported where used */});
}
export async function compile(source, cachedModule) {
if (source instanceof WebAssembly.Module) {
cachedModule = source;
return source;
}
if (cachedModule) return cachedModule;
let mod;
if (typeof ReadableStream !== "undefined" && source instanceof ReadableStream) {
// The engine bytes the page started downloading before this worker had loaded (bootstrap.js prewarmWorker, #1399).
// Load the glue beside them, so initCore finds it ready once the module is compiled.
import(new URL("../../pkg/nitro_xml_wasm.js", import.meta.url).href).catch(() => {/* initCore imports it and reports */});
try {
const res = new Response(source, { headers: { "content-type": "application/wasm" } });
mod = typeof WebAssembly.compileStreaming === "function" ? await WebAssembly.compileStreaming(res) : await WebAssembly.compile(await res.arrayBuffer());
} catch {
// A failed or cut-off download: initCore fetches the engine itself and reports a real failure.
return cachedModule;
}
return mod;
}
if (typeof Response !== "undefined" && source instanceof Response) {
if (typeof WebAssembly.compileStreaming === "function") {
mod = await WebAssembly.compileStreaming(source.clone());
} else {
mod = await WebAssembly.compile(await source.arrayBuffer());
}
await putModuleInCache(source.url || CACHE_NAME, source).catch(() => { /* best-effort: a failed cache write only costs the next load a recompile */ });
} else if (typeof source === "string" || source instanceof URL) {
const url = String(source);
const fromCache = await getModuleFromCache(url).catch(() => null /* best-effort: an unreadable cache is a miss, the fetch below runs */);
if (fromCache) {
cachedModule = fromCache;
return fromCache;
}
const res = await fetch(url);
if (!res.ok) throw new Error(`wasm fetch failed: ${res.status}`);
if (typeof WebAssembly.compileStreaming === "function") {
mod = await WebAssembly.compileStreaming(res.clone());
} else {
mod = await WebAssembly.compile(await res.arrayBuffer());
}
await putModuleInCache(url, res).catch(() => { /* best-effort: see above */ });
} else {
mod = await WebAssembly.compile(source);
}
cachedModule = mod;
return mod;
}
async function getModuleFromCache(url) {
if (typeof caches === "undefined") return null;
const cache = await caches.open(CACHE_NAME);
const hit = await cache.match(url);
if (!hit) return null;
return WebAssembly.compile(await hit.arrayBuffer());
}
async function putModuleInCache(url, res) {
if (typeof caches === "undefined" || !url || !res || !res.clone) return;
await (await caches.open(CACHE_NAME)).put(url, res.clone());
}
