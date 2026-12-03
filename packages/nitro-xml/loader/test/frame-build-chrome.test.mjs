// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { buildAndPostFrame } from "../lazy/frame-build.js";

describe("frame-build pending editor chrome", () => {
  it("posts the first frame before soft-share unlock and edit-ready", async () => {
    // Catches: await setReadOnly before postMessage so embed first-paint L (~1s)
    // includes ensure_edit; paint must post first, then unlock + edit-ready.
    const calls = [];
    const handle = {
      t: true,
      parseEdit() {
        calls.push(["parseEdit"]);
        return true;
      },
      measureCount: 0,
      outlineCount: 0,
      layoutCount: 0,
      prepareFrame() {
        calls.push(["prepareFrame"]);
      },
      takeChromeIfDirty() {
        return null;
      },
      takeFormulaChromeIfDirty() {
        return null;
      },
      exportStrings() {
        return [];
      },
      takeFrameCommands() {
        return new Uint8Array(0);
      },
      setReadOnly(v) {
        calls.push(["setReadOnly", v]);
      },
      loadEditorChrome() {
        calls.push(["loadEditorChrome"]);
      },
    };
    const workerSelf = {
      _pendingEditorChrome: 1,
      postMessage(msg) {
        calls.push(["postMessage", msg && msg.type]);
      },
    };
    await buildAndPostFrame(handle, workerSelf, { type: "frame" });
    assert.equal(workerSelf._pendingEditorChrome, 0);
    assert.deepEqual(calls, [
      ["prepareFrame"],
      ["postMessage", "frame"],
      ["parseEdit"],
      ["setReadOnly", false],
      ["loadEditorChrome"],
      ["postMessage", "er"],
    ]);
  });
  it("chunked edit parse: er posts only after the last slice", async () => {
    // Catches: unlocking the edit session / posting `er` before the final parseEdit
    // slice finishes (edits would race a half-materialised workbook), or never stepping.
    const calls = [];
    let steps = 0;
    const handle = {
      t: true,
      prepareFrame() {},
      takeChromeIfDirty() {
        return null;
      },
      takeFormulaChromeIfDirty() {
        return null;
      },
      exportStrings() {
        return [];
      },
      takeFrameCommands() {
        return new Uint8Array(0);
      },
      parseEdit() {
        steps += 1;
        calls.push(["parseEdit", steps]);
        return steps >= 3;
      },
      setReadOnly(v) {
        calls.push(["setReadOnly", v]);
      },
      loadEditorChrome() {
        calls.push(["loadEditorChrome"]);
      },
    };
    let done;
    const erPosted = new Promise((r) => (done = r));
    const workerSelf = {
      _pendingEditorChrome: 1,
      postMessage(msg) {
        calls.push(["postMessage", msg && msg.type]);
        if (msg && msg.type === "er") done();
      },
    };
    await buildAndPostFrame(handle, workerSelf, { type: "frame" });
    assert.ok(!calls.some((c) => c[0] === "postMessage" && c[1] === "er"));
    await erPosted;
    assert.deepEqual(calls, [
      ["postMessage", "frame"],
      ["parseEdit", 1],
      ["parseEdit", 2],
      ["parseEdit", 3],
      ["setReadOnly", false],
      ["loadEditorChrome"],
      ["postMessage", "er"],
    ]);
  });
});
