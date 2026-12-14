// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { saveVersion, mergeRemote } from "../lazy/cosave.js";

function fakeElement({ name = "book.xlsx", tag = "\"v1\"", readonly = false } = {}) {
  const el = new EventTarget();
  const events = [];
  for (const t of ["nitro-conflict", "nitro-save", "nitro-merge"]) el.addEventListener(t, (e) => events.push([t, e.detail]));
  let n = 0;
  el._d = { _name: name, save: async () => new Uint8Array([++n]) };
  el._readonly = readonly;
  el._versionTag = tag;
  el._mergeBase = null;
  el.saved = [];
  el._dT = { saved: (b) => el.saved.push(b) };
  el.localName = "nitro-xlsx";
  return { el, events };
}

describe("saveVersion (#698)", () => {
  it("sends the version tag it opened with and keeps the new one", async () => {
    // Catches: a save that forgets the opened ETag, or keeps the old one after storage moved on.
    const { el, events } = fakeElement();
    const seen = [];
    const out = await saveVersion(el, async (bytes, info) => {
      seen.push(info);
      return new Response(null, { status: 200, headers: { ETag: "\"v2\"" } });
    });
    assert.deepEqual(seen, [{ versionTag: "\"v1\"", name: "book.xlsx" }]);
    assert.equal(out.versionTag, "\"v2\"");
    assert.equal(el._versionTag, "\"v2\"");
    assert.deepEqual([...el._mergeBase], [1]);
    assert.equal(el.saved.length, 1);
    assert.deepEqual(events.map((e) => e[0]), ["nitro-save"]);
  });

  it("reports a precondition failure as a conflict and leaves the document unsaved", async () => {
    // Catches: a 412 from storage read as a plain error, or clearing unsaved changes that never reached storage.
    const { el, events } = fakeElement();
    await assert.rejects(
      saveVersion(el, async () => ({ status: 412 })),
      (e) => e.code === "save_conflict" && e.versionTag === "\"v1\"" && e.mine instanceof Uint8Array,
    );
    assert.equal(el.saved.length, 0);
    assert.equal(el._versionTag, "\"v1\"");
    assert.equal(events.length, 1);
    assert.equal(events[0][0], "nitro-conflict");
    assert.equal(events[0][1].status, 412);
    assert.equal(events[0][1].versionTag, "\"v1\"");
  });

  it("takes a plain object answer and other failures", async () => {
    // Catches: hosts that answer from a Graph SDK (no Response) losing the new tag, or a 500 counted as saved.
    const { el } = fakeElement();
    await saveVersion(el, async () => ({ versionTag: "etag-3" }));
    assert.equal(el._versionTag, "etag-3");
    await assert.rejects(saveVersion(el, async () => ({ conflict: true })), { code: "save_conflict" });
    await assert.rejects(saveVersion(el, async () => ({ ok: false, status: 500 })), { code: "save_failed" });
    assert.equal(el._versionTag, "etag-3");
  });

  it("refuses without a put function or while read-only", async () => {
    // Catches: a read-only viewer writing to storage.
    await assert.rejects(saveVersion(fakeElement().el), { code: "bad_argument" });
    await assert.rejects(saveVersion(fakeElement({ readonly: true }).el, async () => ({})), { code: "read_only" });
  });
});

describe("mergeRemote guards (#698)", () => {
  it("refuses formats it cannot merge and missing bytes", async () => {
    // Catches: a file silently replaced by their copy because merge does not know its format.
    const other = fakeElement({ name: "plan.odp" }).el;
    other.localName = "nitro-viewer";
    await assert.rejects(mergeRemote(other, new Uint8Array(1)), { code: "merge_unsupported" });
    const deck = fakeElement({ name: "plan.pptx" }).el;
    deck.localName = "nitro-pptx";
    await assert.rejects(mergeRemote(deck, null), { code: "bad_argument" });
    const doc = fakeElement({ name: "memo.docx" }).el;
    doc.localName = "nitro-docx";
    await assert.rejects(mergeRemote(doc, null), { code: "bad_argument" });
    await assert.rejects(mergeRemote(fakeElement().el, null), { code: "bad_argument" });
  });
});
