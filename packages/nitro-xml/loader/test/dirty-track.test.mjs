// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { trackDirty } from "../lazy/ribbon/dirty.js";

const wait = (ms) => new Promise((r) => setTimeout(r, ms));

function makeEl() {
  const el = {
    ep: 0,
    sent: [],
    fail: false,
    _d: {
      _savedPositions: new WeakMap(),
      _worker: { postMessage: (m) => el.sent.push(m.type) },
      _request: async (_, send) => {
        send();
        if (el.fail) throw new Error("worker gone");
        return { ep: el.ep };
      },
    },
    addEventListener() {},
    removeEventListener() {},
  };
  return el;
}

describe("trackDirty", () => {
  it("undo back to the saved position reads clean, and asks the worker only for the position", async () => {
    // Catches: a content-changed latch that stays dirty after undoing back to the saved state, or a probe that serialises the document.
    const el = makeEl();
    const events = [];
    const t = trackDirty(el, (d) => events.push(d));
    await t.rebase();
    el.ep = 3;
    t.touch();
    await wait(400);
    el.ep = 0;
    t.touch();
    await wait(400);
    assert.deepEqual(events, [true, false]);
    assert.deepEqual([...new Set(el.sent)], ["edit-pos"]);
    t.destroy();
  });

  it("a failed query is reported and leaves the state unchanged", async () => {
    // Catches: a swallowed worker error that silently flips the unsaved flag back to clean.
    const el = makeEl();
    const errors = [];
    const events = [];
    const t = trackDirty(el, (d) => events.push(d), null, (e) => errors.push(e));
    await t.rebase();
    el.ep = 2;
    t.touch();
    await wait(400);
    assert.deepEqual(events, [true]);
    el.fail = true;
    t.touch();
    await wait(400);
    assert.equal(errors.length, 1);
    assert.deepEqual(events, [true]);
    t.destroy();
  });

  it("bytes that no save of this document produced are reported, not taken as the saved state", async () => {
    // Catches: a stray nitro-save event clearing unsaved changes that were never written out.
    const el = makeEl();
    const errors = [];
    const events = [];
    const t = trackDirty(el, (d) => events.push(d), null, (e) => errors.push(e));
    await t.rebase();
    t.force();
    t.saved(new Uint8Array(1));
    assert.equal(errors.length, 1);
    assert.deepEqual(events, [true]);
    t.destroy();
  });
});
