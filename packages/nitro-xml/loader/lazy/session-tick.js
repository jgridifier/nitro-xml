// SPDX-License-Identifier: MIT
// DocumentSession.tick body (main-thread path) and its helpers; dynamic-imported from session.js so
// apply/measure/layout-readback work stays off the eager loader budget.
import { applyCommandBuffer } from "../apply.js";
import { flushMeasureBatch } from "../measure.js";
import { flushLayoutReadBatch, packLayoutReqs } from "../layout-readback.js";
function flushPendingLayout(s) {
const reqs = s._pendingLayoutReqs;
s._pendingLayoutReqs = null;
if (!reqs || reqs.length === 0) return 0;
return flushLayoutReadBatch(
{
layoutCount: reqs.length,
resolve: (id) => s._handle.resolve(id),
takeLayoutReqs: () => reqs,
setLayoutResults: (values, gen) => s._handle.setLayoutResults(values, gen),
},
s._nodes,
);
}
function takeLayoutAfterApply(s) {
const h = s._handle;
if ((h.layoutCount | 0) === 0) {
s._pendingLayoutReqs = null;
return;
}
const taken = h.takeLayoutReqs();
s._pendingLayoutReqs = packLayoutReqs(taken[0], taken[1], taken[2], taken[3]);
}
function ensureMeasureCtx(s) {
if (typeof document === "undefined") {
return s._canvas && s._canvas.getContext ? s._canvas.getContext("2d") : null;
}
if (!s._measureCtx) {
const c = document.createElement("canvas");
c.width = 1;
c.height = 1;
s._measureCtx = c.getContext("2d");
}
return s._measureCtx;
}
function measureHandle(s, ctx) {
const h = s._handle;
return {
get measureCount() {
return h.measureCount;
},
resolve: (id) => h.resolve(id),
setMeasureResults: (widths, gen) => h.setMeasureResults(widths, gen),
takeMeasureReqs: () => h.takeMeasureReqs(),
_ctx: ctx,
};
}
export async function tick(opts = {}) {
if (this._disposed) return { measured: 0, outlined: 0, ops: 0, layoutReads: 0 };
if (opts.canvas !== undefined) this._canvas = opts.canvas;
if (opts.root !== undefined) this._root = opts.root;
const layoutReads = flushPendingLayout(this);
const ctx = ensureMeasureCtx(this);
const handle = measureHandle(this, ctx);
const measured = flushMeasureBatch(handle, ctx);
let outlined = 0;
if ((this._handle.outlineCount | 0) > 0) {
const { flushOutlineBatch } = await import("./glyph-outline.js");
outlined = flushOutlineBatch(this._handle, ctx);
}
if (this._handle.t !== false || this._openFrameApplied) this._handle.prepareFrame();
else this._openFrameApplied = true;
const commands = this._handle.takeFrameCommands();
const drawCtx = this._canvas && this._canvas.getContext
? this._canvas.getContext("2d")
: null;
const { ops, error, part } = applyCommandBuffer(commands, {
canvas: drawCtx,
root: this._root,
resolve: (id) => this._handle.resolve(id),
images: this._images,
nodes: this._nodes,
append: this._handle.frameAppend,
});
if (part) this._root.dispatchEvent(new Event("nx-frame"));
takeLayoutAfterApply(this);
this._events.flushNow();
return { measured, outlined, ops, layoutReads, error };
}
