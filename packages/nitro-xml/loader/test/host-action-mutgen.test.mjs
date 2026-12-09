// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { hostAction } from "../lazy/autofilter.js";

describe("hostAction", () => {
  it("moves the mutation count after flushing events, before posting the op", async () => {
    // Catches: hostAction posting a shell op without bumping `_nxMutGen` (as `shellAction` does). A frame the worker paints
    // while handling the flushed events (a fill drag's pointer release) then left the count equal to the painted one, and
    // `WorkerDocument.tick` short-circuited on the older grid: the filled cells were not repainted.
    const seen = [];
    const d = {
      _nxMutGen: 4,
      _worker: { postMessage: (m) => seen.push(["post", m.op, d._nxMutGen]) },
      _events: { flushNow: () => seen.push(["flush", d._nxMutGen]) },
      _request: (_kind, send) => {
        send();
        return Promise.resolve({ result: "{}" });
      },
    };
    await hostAction({ document: d }, "host-fill-last");
    assert.equal(d._nxMutGen, 5);
    // The bump comes after the flush (the events it flushes are what may paint) and before the op is posted.
    assert.deepEqual(seen, [["flush", 4], ["post", "host-fill-last", 5]]);
  });
});
