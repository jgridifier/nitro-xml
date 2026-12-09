// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";

class FakeWorker {
  postMessage() {}
  terminate() {}
}
globalThis.Worker = FakeWorker;
const { WorkerDocument } = await import("../worker-host.js");
const { takePrewarmedWorker } = await import("../bootstrap.js");

describe("worker ownership", () => {
  it("gives each open document its own worker", () => {
    // Catches: a worker created on demand staying in the prewarm slot, so a second viewer on the page got the
    // same worker: the first viewer's rAF tick then built frames for the second's session, its `er` arrived before
    // the second armed edit-ready, and every shell action (repair Details, find, zoom) awaited it forever.
    takePrewarmedWorker();
    const a = new WorkerDocument({});
    const b = new WorkerDocument({});
    const c = new WorkerDocument({});
    assert.notEqual(a._worker, b._worker);
    assert.notEqual(b._worker, c._worker);
    assert.notEqual(a._worker, c._worker);
  });
});
