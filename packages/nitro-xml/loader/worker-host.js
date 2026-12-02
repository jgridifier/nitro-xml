// SPDX-License-Identifier: MIT
import { takePrewarmedWorker, prewarmWorker, unsupportedFormatError } from "./bootstrap.js";
import { createEventCoalescer } from "./events.js";
import {
  isSupportedExtension,
  checkInputSize,
} from "./formats.js";
import { getDefaultFontSource } from "./font-source.js";
import { flushLayoutReadBatch, packLayoutReqs } from "./layout-readback.js";
export class WorkerDocument {
constructor(opts = {}) {
this._canvas = opts.canvas || null;
this._root = opts.root || null;
this._name = opts.name || "";
this._fontSource = opts.fontSource;
this._fonts = opts.fonts;
this._workerUrl = opts.workerUrl;
this._nodes = new Map();
this._images = new Map();
this._pending = new Map();
this._req = 0;
this._originalBytes = null;
this._ro = true;
this._viewerReloadAttempted = false;
this._editRecoveryAttempted = false;
this._journal = null;
this._replayingJournal = false;
this._worker = this._newWorker(true);
this._wireWorker();
this._events = createEventCoalescer((bytes) => {
this._worker.postMessage({ type: "events", bytes }, [bytes.buffer]);
});
this._measureCanvas = null;
this._pendingLayoutReqs = null;
this._strings = null;
this._measureCount = 0;
this._outlineCount = 0;
this._t = true;
}
get measureCount() {
return this._measureCount | 0;
}
get outlineCount() {
return this._outlineCount | 0;
}
get sheetTailComplete() {
return this._t !== false;
}
_newWorker(prewarm) {
return (
(prewarm && takePrewarmedWorker()) ||
(prewarm && prewarmWorker(this._workerUrl)) ||
(this._workerUrl ? new Worker(this._workerUrl, { type: "module" }) : new Worker(new URL("./worker.js", import.meta.url), { type: "module" }))
);
}
_wireWorker() {
this._worker.onmessage = (ev) => this._onMessage(ev.data);
this._worker.onerror = () => {
const err = Object.assign(new Error("Worker crashed"), { code: "worker_crashed" });
this._fatalError = err;
if (!this._pending.size) this.onError?.(err);
for (const [, p] of this._pending) p.reject(err);
this._pending.clear();
};
}
async open(buffer, name, opts = {}) {
const n = name || this._name;
if (n && !isSupportedExtension(n)) throw unsupportedFormatError();
this._name = n;
const u8 = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
this._originalBytes = null;
this._ro = opts.readonly !== false;
this._viewerReloadAttempted = false;
this._editRecoveryAttempted = false;
this._journal = null;
checkInputSize(u8.byteLength);
const opened = opts.signal
? await (await import("./lazy/abort.js")).withAbort(this, opts.signal, () => this._openBytes(u8, n, opts))
: await this._openBytes(u8, n, opts);
if (!this._ro && /\.(pptx|pptm|potx|potm)$/i.test(n)) await this._ej();
if (this._ro) {
void this._ensureOriginalBytes().catch((error) => this.onError?.(error));
}
return opened;
}
async _ensureOriginalBytes() {
if (this._originalBytes) return this._originalBytes;
const msg = await this._request("original-bytes", () => {
this._worker.postMessage({ type: "original-bytes" });
});
const raw = msg.bytes instanceof Uint8Array ? msg.bytes : new Uint8Array(msg.bytes);
this._originalBytes = new Uint8Array(raw);
return this._originalBytes;
}
async _ej() {
if (this._journal || this._ro) return this._journal;
const bytes = await this._ensureOriginalBytes();
if (!bytes) return this._journal;
const { createJournal } = await import("./lazy/journal.js");
return (this._journal = createJournal(bytes));
}
async reloadOnce() {
return (await import("./lazy/recovery.js")).reloadOnce.call(this);
}
async recoverEditOnce() {
return (await import("./lazy/recovery.js")).recoverEditOnce.call(this);
}
async _openBytes(buffer, name, opts = {}) {
const n = name || this._name;
const fontSource =
this._fontSource !== undefined ? this._fontSource : getDefaultFontSource();
const[f,s]=await(await import("./lazy/load-fonts.js")).prep(this._fonts,fontSource);
const readonly = opts.readonly !== false;
const u8 = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer);
const opened = await this._request("opened", () => {
this._worker.postMessage(
{ type: "open", bytes: u8, name: n, fontSource: s, fonts: f, readonly },
[u8.buffer],
);
});
this._t = opened.t !== false;
return opened;
}
async loadEditorChrome() {
return this._request("editor-chrome", () => {
this._worker.postMessage({ type: "editor-chrome" });
});
}
async editorKey(ev, mac) {
this._events.flushNow();
const msg = await this._request("editor-key", () => {
this._worker.postMessage({
type: "editor-key",
key: ev.key || "",
ctrl: !!ev.ctrlKey,
meta: !!ev.metaKey,
alt: !!ev.altKey,
shift: !!ev.shiftKey,
mac: !!mac,
});
});
try { return JSON.parse(msg.result || "{}"); } catch { return {}; }
}
async save() {
const bytes = (await this._request("saved", () => {
this._worker.postMessage({ type: "save" });
})).bytes;
if (this._journal && bytes) this._journal.markSave(bytes);
return bytes;
}
async applyEdit(spec) {
await this._ej();
const result = (await this._request("apply-edit", () => {
this._worker.postMessage({ type: "apply-edit", spec: spec || "" });
})).result;
if (this._journal && !this._replayingJournal && spec) {
this._journal.append({ spec: String(spec) });
}
return result;
}
async matchShortcut(ev, mac) {
return (await import("./lazy/shortcut.js")).matchShortcut.call(this, ev, mac);
}
pushEvent(ev) {
this._events.push(ev);
}
async shellAction(op, arg = "") {
const msg = await this._request("sa", () => this._worker.postMessage({ type: "sa", op, arg: arg || "" }));
try { return JSON.parse(msg.result); } catch { return { ui: null }; }
}
async tick() {
const prev = this._tickLock || Promise.resolve();
let release;
this._tickLock = new Promise((r) => { release = r; });
await prev;
try {
const { tickBody } = await import("./lazy/worker-host-tick.js");
return await tickBody(this);
} finally {
release();
}
}
dispose() {
this._events.flushNow();
for (const [, p] of this._pending) p.reject(new Error("document disposed"));
this._pending.clear();
try{this._worker.postMessage({type:"dispose"});}catch{}
if (this._fatalError || this._aborted) this._worker?.terminate();
else takePrewarmedWorker(this._worker);
this._worker=null;
}
async _flushPendingLayout() {
const reqs = this._pendingLayoutReqs;
this._pendingLayoutReqs = null;
if (!reqs || reqs.length === 0) return 0;
const strings = this._strings;
const valuesHolder = { values: null };
const n = flushLayoutReadBatch(
{
layoutCount: reqs.length,
resolve: (id) => (strings && strings[id]) || "",
takeLayoutReqs: () => reqs,
setLayoutResults: (values) => {
valuesHolder.values = values;
},
},
this._nodes,
);
if (valuesHolder.values) {
const values = valuesHolder.values;
await this._request("layout-acked", () => {
this._worker.postMessage({ type: "layout-results", values, gen: this._pendingLayoutGen }, [values.buffer]);
});
}
return n;
}
_queueLayout(layoutReqs, layoutCount, gen) {
if (!layoutCount || !layoutReqs) {
this._pendingLayoutReqs = null;
return;
}
// Frames can paint out of take order; only the newest take is answerable.
if (gen !== undefined && gen < (this._layoutGen | 0)) return;
this._layoutGen = gen;
this._pendingLayoutGen = gen;
this._pendingLayoutReqs = packLayoutReqs(
layoutReqs.nodes,
layoutReqs.kinds,
layoutReqs.props,
);
}
_measureCtx() {
if (typeof document === "undefined")
return this._canvas && this._canvas.getContext ? this._canvas.getContext("2d") : null;
if (!this._measureCanvas) {
this._measureCanvas = document.createElement("canvas");
this._measureCanvas.width = 1;
this._measureCanvas.height = 1;
}
return this._measureCanvas.getContext("2d");
}
_onMessage(msg) {
if (!msg || !msg.type) return;
if (msg.type === "geometry-commits") {
if (this._journal && !this._replayingJournal) {
for (const spec of msg.commits) this._journal.append({ spec });
}
return;
}
if (msg.type === "error") {
const error = Object.assign(new Error(msg.message), { code: msg.code, limit: msg.limit, actual: msg.actual, part: msg.part });
if (!this._pending.size) this.onError?.(error);
for (const [, p] of this._pending) {
p.reject(error);
}
this._pending.clear();
return;
}
const waiters = [...this._pending.entries()].filter(([, p]) => p.expect === msg.type);
if (waiters.length) {
const [id, p] = waiters[0];
this._pending.delete(id);
p.resolve(msg);
}
}
_request(expect, send) {
const id = ++this._req;
return new Promise((resolve, reject) => {
const started = Date.now();
const timer = setTimeout(() => {
const error = Object.assign(new Error(`Worker ${expect} exceeded time budget`), {
code: "NITRO_TIMEOUT", limit: 120000, actual: Date.now() - started,
});
this._worker.terminate();
this._fatalError = error;
for (const [, p] of this._pending) p.reject(error);
this._pending.clear();
}, 120000);
const finish = (fn) => (value) => { clearTimeout(timer); this._pending.delete(id); fn(value); };
this._pending.set(id, { expect, resolve: finish(resolve), reject: finish(reject) });
try {
if (this._fatalError) throw this._fatalError;
send();
} catch (error) { this._pending.get(id)?.reject(error); }
});
}
}
