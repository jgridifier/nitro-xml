// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { WorkerDocument } from "../worker-host.js";
import { patch } from "../lazy/wp.js";

const reqs = (n) => ({ nodes: new Uint32Array(n), kinds: new Uint8Array(n), props: new Uint32Array(n) });

describe("layout read-back batch generations (#602)", () => {
  it("keeps the newest take when frames paint out of order", async () => {
    // Catches: a mut-frame painted after a newer take-frame replacing its layout batch, so the reply
    // (4 requests) hit the worker's 5-request batch: "expected 20 layout values, got 16".
    const posted = [];
    patch(WorkerDocument); // layout methods are installed lazily on first tick
    const doc = Object.create(WorkerDocument.prototype);
    doc._nodes = new Map();
    doc._strings = {};
    doc._request = async (_t, send) => send();
    doc._worker = { postMessage: (m) => posted.push(m) };
    doc._queueLayout(reqs(5), 5, 2); // newer take paints first
    doc._queueLayout(reqs(4), 4, 1); // older take paints late: must be dropped
    await doc._flushPendingLayout();
    assert.equal(posted.length, 1);
    assert.equal(posted[0].values.length, 5 * 4);
    assert.equal(posted[0].gen, 2);
  });
});
