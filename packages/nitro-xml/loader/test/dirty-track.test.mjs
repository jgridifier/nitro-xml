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

  it("the baseline is the position the document opened at, so an edit made before the tracker looks reads dirty", async () => {
    // Catches: a baseline read after the first edit (the frame learns of the open late) taking the edited state as the saved one, so the document reads "No changes" for the whole session.
    const el = makeEl();
    el._d._basePos = 0;
    el.ep = 4; // the edit landed before rebase ran
    const events = [];
    const t = trackDirty(el, (d) => events.push(d));
    await t.rebase();
    await wait(20);
    assert.deepEqual(events, [true]);
    assert.equal(t.dirty, true);
    t.destroy();
  });

  it("a failed read of a clean document reads as changed, and is reported", async () => {
    // Catches: a failed position read leaving the document "clean", so a tab with unsaved edits closes without a warning.
    const el = makeEl();
    const errors = [];
    const events = [];
    const t = trackDirty(el, (d) => events.push(d), null, (e) => errors.push(e));
    await t.rebase();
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

  it("a query in flight when the document is disposed or replaced is dropped, not reported or applied", async () => {
    // Catches: loadBuffer disposing the old worker handle under an in-flight edit-pos, whose "document disposed" rejection surfaced as a nitro-error (and whose late answer could rebase the new document).
    const el = makeEl();
    const errors = [];
    const events = [];
    const t = trackDirty(el, (d) => events.push(d), null, (e) => errors.push(e));
    await t.rebase();
    const old = el._d;
    let reject;
    old._request = () => new Promise((_, r) => (reject = r));
    t.touch();
    await wait(400);
    // The document is replaced: the old handle is disposed (as WorkerHost.dispose does) and its pending request rejected.
    el._d = { ...makeEl()._d, _request: async () => ({ ep: 0 }) };
    old._worker = null;
    reject(new Error("document disposed"));
    await wait(10);
    assert.deepEqual(errors, []);
    assert.deepEqual(events, []);
    // A late answer for the old document does not become the new document's position.
    let answer;
    old._worker = { postMessage() {} };
    old._request = () => new Promise((r) => (answer = r));
    el._d = old;
    t.touch();
    await wait(400);
    el._d = { ...makeEl()._d, _request: async () => ({ ep: 0 }) };
    answer({ ep: 7 });
    await wait(10);
    assert.deepEqual(events, []);
    assert.deepEqual(errors, []);
    t.destroy();
  });
});
