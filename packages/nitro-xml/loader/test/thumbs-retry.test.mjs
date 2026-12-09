// Catches: a thumbnail render that rejected once stayed cached, so every later request for that slide (the Presenter View next-slide preview) got the same rejection for the whole session.
// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";

function fakeSlide() {
  const slide = {
    style: { width: "1280px", height: "720px" },
    querySelectorAll: () => [],
    querySelector: () => null,
    removeAttribute() {},
    setAttribute() {},
    cloneNode: () => ({ ...slide, style: {} }),
  };
  return slide;
}

describe("createThumbs retry", () => {
  it("retries a render that rejected once on the next request", async () => {
    globalThis.requestAnimationFrame = (cb) => setTimeout(cb, 0);
    let calls = 0;
    const slide = fakeSlide();
    const host = {
      style: {},
      setAttribute() {},
      remove() {},
      loadBuffer: async () => {},
      shellAction: async () => {
        if (++calls === 1) throw new Error("transient");
      },
      shadowRoot: {
        querySelector: () => slide,
        querySelectorAll: () => [],
      },
    };
    globalThis.document = { createElement: () => host, body: { append() {} } };
    const { createThumbs } = await import("../lazy/ribbon/thumbs.js");
    const t = createThumbs();
    t.start(new Uint8Array(1), "a.pptx", 3);
    await assert.rejects(t.render(1), /transient/);
    const r = await t.render(1);
    assert.ok(r && r.w === 1280);
    assert.equal(calls, 2);
    // The success is cached again (no render per request), and the failure was reported once, to its one caller.
    assert.equal(await t.render(1), r);
    assert.equal(calls, 2);
  });
});
