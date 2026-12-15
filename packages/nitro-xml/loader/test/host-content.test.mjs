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
    assert.deepEqual(JSON.parse(sent[0].arg), { address: "Data!A1:B2", formulas: true, formats: false, styles: false });
    await el.getRange("A1", { styles: true });
    assert.equal(JSON.parse(sent[1].arg).styles, true);
  });

  it("getDocumentTheme reads host-doc-theme and passes null through", async () => {
    // Catches: getDocumentTheme() missing from the element, sending the wrong op, or turning a theme-less file's null into {}.
    const { el, sent } = fakeEl("nitro-pptx", { colors: { accent1: "#4F81BD" }, fonts: { body: "Calibri" } });
    await attach(el);
    assert.equal((await el.getDocumentTheme()).colors.accent1, "#4F81BD");
    assert.equal(sent[0].op, "host-doc-theme");
    const bare = fakeEl("nitro-docx", null);
    await attach(bare.el);
    assert.equal(await bare.el.getDocumentTheme(), null);
  });

  it("reads reject with a NitroError code instead of resolving empty", async () => {
    // Catches: getRange()/getContent() returning {} or null (or a bare TypeError) for no document, wrong format, empty address or bad paging (#630)
    const code = (c) => (e) => e.name === "NitroError" && e.code === c;
    const d = fakeEl("nitro-docx");
    await attach(d.el);
    await assert.rejects(() => d.el.getRange("A1"), code("unsupported"));
    const x = fakeEl("nitro-xlsx");
    await attach(x.el);
    await assert.rejects(() => x.el.getRange(" "), code("bad_range"));
    await assert.rejects(() => d.el.getContent({ limit: -1 }), code("bad_argument"));
    await assert.rejects(() => d.el.getContent({ offset: 1.5 }), code("bad_argument"));
    assert.equal(x.sent.length + d.sent.length, 0);
    const none = fakeEl("nitro-xlsx");
    none.el.document = null;
    await attach(none.el);
    await assert.rejects(() => none.el.getContent(), code("no_document"));
    await assert.rejects(() => none.el.getRange("A1"), code("no_document"));
  });

  it("engine rejections keep their code and become NitroError", async () => {
    // Catches: a worker `bad_range` arriving as a plain Error with no name, so hosts cannot branch on it (#630)
    const { el } = fakeEl("nitro-xlsx");
    el.document._request = () => Promise.reject(Object.assign(new Error("sheet \"X\" not found"), { code: "bad_range" }));
    await attach(el);
    await assert.rejects(() => el.getRange("X!A1"), (e) => e.name === "NitroError" && e.code === "bad_range" && /not found/.test(e.message));
  });

  it("getContent passes paging options through", async () => {
    // Catches: paging options dropped before reaching the engine (#630)
    const { el, sent } = fakeEl("nitro-docx", { schema: 1 });
    await attach(el);
    assert.deepEqual(await el.getContent({ offset: 2, limit: 5 }), { schema: 1 });
    assert.equal(sent[0].op, "host-content");
    assert.deepEqual(JSON.parse(sent[0].arg), { offset: 2, limit: 5 });
    await el.getContent({ formatting: true });
    assert.equal(JSON.parse(sent[1].arg).formatting, true);
  });

  it("getEditList reads host-edits on Word and refuses other formats", async () => {
    // Catches: getEditList() missing, sending the wrong op, or resolving empty on xlsx/pptx instead of rejecting (#698)
    const edits = { schema: 1, format: "docx", edits: [{ op: "setText", paraId: "1A2B3C4D", text: "b", was: "a", formatChanged: false }] };
    const d = fakeEl("nitro-docx", edits);
    await attach(d.el);
    assert.deepEqual(await d.el.getEditList(), edits);
    assert.equal(d.sent[0].op, "host-edits");
    const code = (c) => (e) => e.name === "NitroError" && e.code === c;
    const x = fakeEl("nitro-xlsx");
    await attach(x.el);
    await assert.rejects(() => x.el.getEditList(), code("unsupported"));
    const none = fakeEl("nitro-docx");
    none.el.document = null;
    await attach(none.el);
    await assert.rejects(() => none.el.getEditList(), code("no_document"));
    assert.equal(x.sent.length + none.sent.length, 0);
  });
});
