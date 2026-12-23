// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { buildAndPostFrame } from "../lazy/frame-build.js";

const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

function xlsxHandle(warmed) {
  return {
    t: true,
    measureCount: 0,
    outlineCount: 0,
    layoutCount: 0,
    prepareFrame() {},
    takeChromeIfDirty: () => null,
    takeFormulaChromeIfDirty: () => null,
    exportStrings: () => [],
    takeFrameCommands: () => new Uint8Array(0),
    setReadOnly() {},
    loadEditorChrome() {},
    documentFormat: () => "xlsx",
    warmCalc(ms) {
      warmed.push(ms);
      return warmed.length < 4 ? 40 : -1;
    },
  };
}

describe("xlsx calculation engine build", () => {
  it("is built in idle slices by an editable session and never by a viewer", async () => {
    // Catches: the engine (hundreds of MiB on a large workbook) being built for a document that
    // is only read, or an editor never building it so its first commit pays for the whole build.
    const viewerWarmed = [];
    await buildAndPostFrame(xlsxHandle(viewerWarmed), { _pendingEditorChrome: 0, postMessage() {} }, { type: "frame" });
    await settle();
    assert.deepEqual(viewerWarmed, [], "a viewer must not build the engine");

    const editorWarmed = [];
    const posted = [];
    const worker = { _pendingEditorChrome: 1, postMessage: (msg) => posted.push(msg.type) };
    await buildAndPostFrame(xlsxHandle(editorWarmed), worker, { type: "frame" });
    await settle();
    assert.equal(editorWarmed.length, 4, "an editor builds until the engine is ready, then stops");
    assert.ok(editorWarmed.every((ms) => ms <= 8), "idle slices are short");
    assert.ok(posted.includes("er"));
  });

  it("does not make a commit wait, and says so only after a second", async () => {
    // Catches: a commit arriving mid-build blocking on the rest of it (a ten second freeze on a
    // large workbook), or "Calculating" flashing for a build that was quick.
    const warmed = [];
    const posted = [];
    const handle = xlsxHandle(warmed);
    handle.warmCalc = (ms) => {
      warmed.push(ms);
      return warmed.length < 6 ? 30 : -2;
    };
    const worker = { _pendingEditorChrome: 1, postMessage: (msg) => posted.push(msg) };
    await buildAndPostFrame(handle, worker, { type: "frame" });
    worker._calcWarmCommit();
    await settle();
    assert.equal(warmed.length, 6, "the build carries on in slices");
    assert.deepEqual(
      posted.filter((m) => m.type === "calc"),
      [{ type: "calc", p: -1, r: 1 }],
      "no progress shown for a short wait; a repaint is asked for once the edits are calculated",
    );
  });

  it("repaints after a build during which a commit was calculated at once", async () => {
    // Catches: a commit taken once the engine itself was built (its last, stale-mark step) being calculated in full
    // but only the typed cell repainting, so the formulas that read it showed their old values until something else
    // repainted the grid.
    const warmed = [];
    const posted = [];
    const handle = xlsxHandle(warmed);
    handle.warmCalc = (ms) => {
      warmed.push(ms);
      return warmed.length < 6 ? 95 : -1;
    };
    const worker = { _pendingEditorChrome: 1, postMessage: (msg) => posted.push(msg) };
    await buildAndPostFrame(handle, worker, { type: "frame" });
    worker._calcWarmCommit();
    await settle();
    assert.deepEqual(posted.filter((m) => m.type === "calc"), [{ type: "calc", p: -1, r: 1 }]);
  });
});
