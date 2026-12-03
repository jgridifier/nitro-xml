// SPDX-License-Identifier: MIT
// WorkerDocument layout read-back + measure-canvas methods, installed by wp.js patch() on first tick
// (every caller, tickBody and paint-frame, runs after patch); kept off the eager loader budget.
import { flushLayoutReadBatch, packLayoutReqs } from "../layout-readback.js";
export const layoutMethods = {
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
this._worker.postMessage({ type: "layout-results", values, gen: this._layoutGen }, [values.buffer]);
});
}
return n;
},
_queueLayout(layoutReqs, layoutCount, gen) {
if (!layoutCount || !layoutReqs) {
this._pendingLayoutReqs = null;
return;
}
// Only the newest take is answerable.
if (gen !== undefined && gen < (this._layoutGen | 0)) return;
this._layoutGen = gen;
this._pendingLayoutReqs = packLayoutReqs(
layoutReqs.nodes,
layoutReqs.kinds,
layoutReqs.props,
);
},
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
};
