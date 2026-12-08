// SPDX-License-Identifier: MIT
import { createEventCoalescer } from "./events.js";
const registry =
typeof FinalizationRegistry !== "undefined"
? new FinalizationRegistry((free) => {
try {
free();
} catch {
}
})
: null;
export async function openDocument(bytes, opts = {}) {
return (await import("./lazy/session-open.js")).open(bytes, opts);
}
export class DocumentSession {
constructor(handle, opts) {
this._handle = handle;
this._memory = opts.memory;
this._canvas = opts.canvas;
this._root = opts.root;
this._name = opts.name;
this._openFrameApplied = false;
this._nodes = new Map();
this._images = new Map();
this._disposed = false;
this._measureCtx = null;
this._pendingLayoutReqs = null;
const h = handle;
this._events = createEventCoalescer((batch) => {
if (this._disposed) return;
h.pushEventBatch(batch);
});
if (registry) {
const free = () => {
try {
h.free();
} catch {
}
};
this._registryToken = {};
registry.register(this, free, this._registryToken);
}
}
get handle() {
return this._handle;
}
get name() {
return this._name;
}
get measureCount() {
return this._disposed ? 0 : this._handle.measureCount | 0;
}
get outlineCount() {
return this._disposed ? 0 : this._handle.outlineCount | 0;
}
get sheetTailComplete() {
return this._disposed || !this._handle || this._handle.t !== false;
}
pushEvent(ev) {
this._events.push(ev);
}
shellAction(op, arg = "") {
return this._disposed ? null : JSON.parse(this._handle.shellAction(op || "ui", arg || ""));
}
async tick(opts) {
return (await import("./lazy/session-tick.js")).tick.call(this, opts);
}
dispose() {
if (this._disposed) return;
this._disposed = true;
this._events.flushNow();
if (registry && this._registryToken) registry.unregister(this._registryToken);
try {
this._handle.free();
} catch {
}
}
}
