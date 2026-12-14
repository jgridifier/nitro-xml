// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { initSync, mergePptx } from "../../pkg/nitro_xml_wasm.js";
initSync({ module: readFileSync(new URL("../../pkg/nitro_xml_wasm_bg.wasm", import.meta.url)) });
const base = readFileSync(new URL("../../../../fixtures/generated/pptx/slides_10.pptx", import.meta.url));

describe("mergePptx (#698)", () => {
  it("returns their copy unchanged with a JSON report when this side made no change", () => {
    // Catches: the wasm export dropping the report or re-saving bytes the host compares by ETag.
    const theirs = new Uint8Array(base);
    const out = mergePptx(base, base, theirs, "theirs");
    assert.ok(out.bytes instanceof Uint8Array);
    assert.deepEqual(Buffer.from(out.bytes), Buffer.from(theirs));
    const report = JSON.parse(out.report);
    assert.equal(report.result, "theirs");
    assert.equal(report.conflictCount, 0);
    assert.equal(report.applied.shapesChanged, 0);
  });
  it("refuses an unknown prefer with a stable code", () => {
    // Catches: a typo in `prefer` silently picking a side in conflicts.
    assert.throws(() => mergePptx(base, base, base, "newest"), (e) => e.code === "bad_argument");
  });
});
