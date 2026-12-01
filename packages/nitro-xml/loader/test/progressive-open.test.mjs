// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { patch } from "../lazy/wp.js";

class FakeDoc {
  constructor() {
    this._name = "big.xlsx";
    this._eP = new Promise((r) => (this._eR = r));
  }
  _onMessage() {}
  applyEdit() {
    return Promise.resolve("direct");
  }
  editorKey() {
    return Promise.resolve({ handled: true });
  }
}

describe("progressive open (#737)", () => {
  it("refuses applyEdit with edit_not_ready until the worker reports parse-complete", async () => {
    // Catches: edits during background parse being silently dropped or queued behind a hidden wait.
    patch(FakeDoc);
    const d = new FakeDoc();
    await assert.rejects(d.applyEdit("{}"), { code: "edit_not_ready" });
    d._fp = 1;
    d._onMessage({ type: "er" });
    assert.equal(d._eR, null);
    await d.whenEditReady();
  });

  it("defers parse-complete until after first paint", async () => {
    // Catches: `er` racing ahead of the first grid paint so hosts see parse-complete first.
    const d = new FakeDoc();
    let ready = false;
    d._eP.then(() => (ready = true));
    d._onMessage({ type: "er" });
    await Promise.resolve();
    assert.equal(ready, false);
    d._fp = 1;
    d._fpQ();
    await d._eP;
    assert.equal(ready, true);
  });

  it("swallows typed edit keys while parsing but lets navigation through", async () => {
    // Catches: typed characters reaching a read-only worker and vanishing without a hint.
    const d = new FakeDoc();
    d._eR = () => {};
    assert.deepEqual(await d.editorKey({ key: "x" }), {});
    assert.deepEqual(await d.editorKey({ key: "ArrowDown" }), { handled: true });
  });
});
