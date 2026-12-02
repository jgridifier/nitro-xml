// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { attach } from "../lazy/s.js";

// A stand-in element whose worker records the op and answers with canned JSON.
function fakeEl(localName, reply = {}) {
  const sent = [];
  const el = {
    localName,
    _readonly: true,
    document: {
      _worker: { postMessage: (m) => sent.push(m) },
      _request: (_t, send) => {
        send();
        return Promise.resolve({ result: JSON.stringify(reply) });
      },
    },
  };
  return { el, sent };
}

describe("getContent() / getRange() host reads", () => {
  it("getRange sends the address and flags to host-range", async () => {
    // Catches: getRange() reading the UI selection instead of the requested sheet range (#630)
    const { el, sent } = fakeEl("nitro-xlsx", { values: [[1]] });
    await attach(el);
    const r = await el.getRange("Data!A1:B2", { formulas: true });
    assert.deepEqual(r, { values: [[1]] });
    assert.equal(sent[0].op, "host-range");
    assert.deepEqual(JSON.parse(sent[0].arg), { address: "Data!A1:B2", formulas: true, formats: false });
  });

  it("getRange rejects outside xlsx and for an empty address", async () => {
    // Catches: getRange() silently returning {} on docx or with no address (#630)
    const d = fakeEl("nitro-docx");
    await attach(d.el);
    await assert.rejects(() => d.el.getRange("A1"), TypeError);
    const x = fakeEl("nitro-xlsx");
    await attach(x.el);
    await assert.rejects(() => x.el.getRange(" "), TypeError);
    assert.equal(x.sent.length, 0);
  });

  it("getContent validates paging options and passes them through", async () => {
    // Catches: a negative or fractional limit reaching the engine as a huge usize (#630)
    const { el, sent } = fakeEl("nitro-docx", { schema: 1 });
    await attach(el);
    await assert.rejects(() => el.getContent({ limit: -1 }), RangeError);
    await assert.rejects(() => el.getContent({ offset: 1.5 }), RangeError);
    assert.deepEqual(await el.getContent({ offset: 2, limit: 5 }), { schema: 1 });
    assert.equal(sent[0].op, "host-content");
    assert.deepEqual(JSON.parse(sent[0].arg), { offset: 2, limit: 5 });
  });

  it("getContent resolves null before a document is loaded", async () => {
    // Catches: getContent() throwing on an element with no document (#630)
    const { el } = fakeEl("nitro-pptx");
    el.document = null;
    await attach(el);
    assert.equal(await el.getContent(), null);
    assert.equal(await el.getRange("A1").catch((e) => e.constructor), TypeError);
  });
});
