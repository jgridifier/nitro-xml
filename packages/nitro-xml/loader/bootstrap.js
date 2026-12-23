// SPDX-License-Identifier: MIT
import {
UNSUPPORTED_BROWSER_MESSAGE,
isSupportedExtension,
UNSUPPORTED_FORMAT_MESSAGE,
} from "./formats.js";
import { setDefaultFontSource, _fd } from "./font-source.js";
let cachedModule = null;
let initPromise = null;
let wasmMemory = null;
let prewarmedWorker = null;
export function defaultGlueUrl() {
return new URL("../pkg/nitro_xml_wasm.js", import.meta.url);
}
export function defaultWasmUrl() {
return new URL("../pkg/nitro_xml_wasm_bg.wasm", import.meta.url);
}
export function wasmSupported() {
return typeof WebAssembly === "object" && typeof WebAssembly.instantiate === "function";
}
export async function compileWasmModule(source) {
return (cachedModule = await (await import("./lazy/wasm-cache.js")).compile(source, cachedModule));
}
export async function initCore(opts = {}) {
if (!wasmSupported()) {
throw unsupportedBrowserError();
}
if (opts.fontSource !== undefined) {
setDefaultFontSource(opts.fontSource);
}
if(opts.fonts)_fd.f=opts.fonts;
if (initPromise) return initPromise;
initPromise = (async () => {
try {
const glueUrl = opts.glueUrl || defaultGlueUrl();
const wasmUrl = opts.wasmUrl || defaultWasmUrl();
const glue = await import( String(glueUrl));
let input = cachedModule;
if (!input) {
try {
const res = await fetch(String(wasmUrl));
if (!res.ok) throw new Error(`wasm fetch failed: ${res.status}`);
void compileWasmModule(res.clone()).catch(() => {/*best-effort: open reports*/});
input = res;
} catch {
input = String(wasmUrl);
}
}
const exports = await glue.default({ module_or_path: input });
wasmMemory = exports.memory || null;
return { glue, exports, memory: wasmMemory };
} catch (e) {
initPromise = null;
throw unsupportedBrowserError(e);
}
})();
return initPromise;
}
export function getWasmMemory() {
return wasmMemory;
}
export async function loadFormatModule(formatExt) {
return (await import("./lazy/modules.js")).loadFormatModule(formatExt);
}
export async function loadEditorModule() {
return (await import("./lazy/modules.js")).loadEditorModule();
}
export function prewarmWorker(workerUrl) {
if (typeof Worker === "undefined") return null;
if (prewarmedWorker) return prewarmedWorker;
try {
const w = prewarmedWorker = workerUrl ? new Worker(workerUrl, { type: "module" }) : new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
try {
const t = new TransformStream({}, {}, { highWaterMark: 1e9 });
w.postMessage({ type: "prewarm", module: t.readable }, [t.readable]);
fetch(defaultWasmUrl()).then(r => r.body.pipeTo(t.writable), e => t.writable.abort(e)).catch(() => {/*the worker fetches it*/});
} catch {
w.postMessage({ type: "prewarm" });
}
return w;
} catch {
return null;
}
}
export function takePrewarmedWorker(park) {
if(park){prewarmedWorker=park;return}
const w = prewarmedWorker;
prewarmedWorker = null;
return w;
}
export function unsupportedBrowserError(cause) {
const err = new Error(UNSUPPORTED_BROWSER_MESSAGE);
err.code = "unsupported_browser";
if (cause) err.cause = cause;
return err;
}
export function unsupportedFormatError() {
const err = new Error(UNSUPPORTED_FORMAT_MESSAGE);
err.code = "unsupported_format";
return err;
}
