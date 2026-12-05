// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { attach } from "../lazy/s.js";

// A stand-in <nitro-docx>: the worker answers host ops from `replies`, shellAction records commands.
function fakeEl(localName, replies = {}) {
  const sent = [];
  const cmds = [];
  const el = {
    localName,
    _readonly: true,
    document: {
      _worker: { postMessage: (m) => sent.push(m) },
      _events: { flushNow() {} },
      _request: (_t, send) => {
        const before = sent.length;
        send();
        const m = sent[before];
        const r = replies[m.op];
        return r instanceof Error ? Promise.reject(r) : Promise.resolve({ result: JSON.stringify(r || {}) });
      },
    },
    shellAction: async (op, arg) => cmds.push([op, arg]),
  };
  return { el, sent, cmds };
}

describe("revision host API", () => {
  it("resolves by the command the engine check names, and rejects with codes instead of resolving empty", async () => {
    // Catches: acceptRevision(id) running a command the check did not approve (or the whole document), a numeric id sent as a number, and failures arriving as bare Errors with no code (#628)
    const { el, sent, cmds } = fakeEl("nitro-docx", { "host-review-check": { cmd: "review.accept-id=7" } });
    await attach(el);
    await el.acceptRevision(7);
    assert.deepEqual(JSON.parse(sent[0].arg), { action: "accept", id: "7" });
    assert.deepEqual(cmds, [["cmd", "review.accept-id=7"]]);
    const code = (c) => (e) => e.name === "NitroError" && e.code === c;
    await assert.rejects(() => el.rejectRevision(), code("bad_argument"));
    await assert.rejects(() => el.rejectRevision({}), code("bad_argument"));
    assert.equal(cmds.length, 1, "a refused call runs nothing");
    const ro = fakeEl("nitro-docx", { "host-review-check": Object.assign(new Error("read-only"), { code: "read_only" }) });
    await attach(ro.el);
    await assert.rejects(() => ro.el.acceptAll(), code("read_only"));
    assert.equal(ro.cmds.length, 0);
    const none = fakeEl("nitro-docx");
    none.el.document = null;
    await attach(none.el);
    await assert.rejects(() => none.el.getRevisions(), code("no_document"));
    const x = fakeEl("nitro-xlsx");
    await attach(x.el);
    await assert.rejects(() => x.el.getRevisions(), code("unsupported"));
    await assert.rejects(() => x.el.acceptAll(), code("unsupported"));
  });

  it("getRevisions returns the schema'd rows without engine-internal fields", async () => {
    // Catches: getRevisions() leaking the pane's internal fields (pid, start, end) or dropping the schema marker (#628)
    const row = { id: "3", kind: "insert", author: "Ann", date: null, text: "x", color: "#C0392B", paragraphMark: false, bid: "p0", pid: "p0", start: 1, end: 2 };
    const { el } = fakeEl("nitro-docx", { "host-revisions": { schema: 1, format: "docx", count: 1, revisions: [row] } });
    await attach(el);
    const r = await el.getRevisions();
    assert.equal(r.schema, 1);
    assert.deepEqual(r.revisions, [{ id: "3", kind: "insert", author: "Ann", date: null, text: "x", color: "#C0392B", paragraphMark: false, block: "p0" }]);
  });
});
