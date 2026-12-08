// SPDX-License-Identifier: MIT
// Catches: a failed load of the lazy metafile chunk (network or CSP error) being swallowed, so an EMF/WMF image stays
// blank with no error event. The chunk is absent from the copy of apply.js under test, so the import rejects.
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, copyFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const strings = ["src", "nitro-metafile:emf;base64,AAAA"];
const setAttr = () => {
  const b = new Uint8Array(13);
  b[0] = 6;
  const v = new DataView(b.buffer);
  v.setUint32(1, 1, true);
  v.setUint32(5, 0, true);
  v.setUint32(9, 1, true);
  return b;
};
const target = (extra) => ({
  nodes: new Map([[1, { setAttribute() {} }]]),
  resolve: (id) => strings[id],
  ...extra,
});

describe("metafile chunk load failure", () => {
  it("reaches the document error sink", async () => {
    const dir = mkdtempSync(join(tmpdir(), "nx-apply-"));
    try {
      copyFileSync(new URL("../apply.js", import.meta.url), join(dir, "apply.js"));
      const { applyCommandBuffer } = await import(pathToFileURL(join(dir, "apply.js")).href);
      const got = await new Promise((resolve) => {
        applyCommandBuffer(setAttr(), target({ onError: resolve }));
      });
      assert.equal(got.code, "ERR_MODULE_NOT_FOUND");
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
