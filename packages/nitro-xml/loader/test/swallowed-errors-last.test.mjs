// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";

// Fail the first resolution of the lazy load-url chunk only (a dropped network); later imports succeed.
register(
  "data:text/javascript," +
    encodeURIComponent(
      'let n=0;export async function resolve(s,c,next){if(s.endsWith("lazy/load-url.js")&&n++===0)throw new Error("chunk 404");return next(s,c)}',
    ),
);
globalThis.HTMLElement = class {
  dispatchEvent(ev) {
    (this.events ||= []).push(ev);
    return true;
  }
};
globalThis.CustomEvent = class {
  constructor(type, init) {
    this.type = type;
    Object.assign(this, init);
  }
};
const { ViewerElement } = await import("../element.js");

describe("last swallowed loader errors (#1127)", () => {
  it("a failed lazy-chunk import on connect reaches the element's error event with a code", async () => {
    // Catches: connectedCallback's loadUrl(src).catch(() => {}) hiding a failed load-url chunk import
    class El extends ViewerElement {
      _surf() {}
      _bind() {}
      getAttribute() {
        return "http://x/a.docx";
      }
    }
    const el = new El();
    el.connectedCallback();
    await new Promise((r) => setTimeout(r, 50));
    const errs = (el.events || []).filter((e) => e.type === "error");
    assert.equal(errs.length, 1);
    assert.equal(errs[0].detail.code, "load_chunk_failed");
    assert.equal(errs[0].detail.message, "chunk 404");
  });
});
