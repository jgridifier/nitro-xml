// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { linkAt } from "../lazy/pptx-slideshow.js";

// A painted node: a box, a parent chain, attributes and the computed style a test gives it.
const node = (box, attrs = {}, style = {}, parent = null) => ({
  attrs, style, parentElement: parent, textContent: attrs.text || "",
  getAttribute: (k) => attrs[k] ?? null,
  getBoundingClientRect: () => ({ left: box[0], top: box[1], right: box[0] + box[2], bottom: box[1] + box[3], width: box[2], height: box[3] }),
});
const slide = (nodes) => {
  const dom = node([0, 0, 1000, 600]);
  for (const n of nodes) if (!n.parentElement) n.parentElement = dom;
  dom.querySelectorAll = (sel) => nodes.filter((n) => (sel === "[data-nitro-href]" ? "data-nitro-href" in n.attrs : "data-nitro-shape-href" in n.attrs));
  return { _v: { querySelector: () => dom } };
};
globalThis.getComputedStyle = (n) => ({ display: "block", visibility: "visible", opacity: "1", ...n.style });

describe("PowerPoint slide show links", () => {
  it("follows the link under the click: a text link first, then the top linked shape", () => {
    // Catches: a click on a linked shape or a linked word in the slide show advancing the slide instead of opening the
    // link, the wrong one of two stacked linked shapes winning, or a hidden or not-yet-built shape still taking clicks.
    const back = node([100, 100, 400, 300], { "data-nitro-shape-href": "https://back.example/" });
    const front = node([300, 200, 300, 200], { "data-nitro-shape-href": "https://front.example/" });
    const hidden = node([0, 0, 1000, 600], { "data-nitro-shape-href": "https://hidden.example/" }, { display: "none" });
    const run = node([120, 120, 60, 20], { "data-nitro-href": "mailto:a@example.com", text: "mail" }, {}, back);
    const el = slide([hidden, back, front, run]);
    assert.deepEqual(linkAt(el, 130, 125), { href: "mailto:a@example.com", text: "mail" });
    assert.equal(linkAt(el, 150, 300).href, "https://back.example/");
    assert.equal(linkAt(el, 400, 300).href, "https://front.example/", "the shape painted last is on top");
    assert.equal(linkAt(el, 800, 500), null, "the hidden shape's link is not followed");
    front.style = { opacity: "0" };
    assert.equal(linkAt(el, 400, 300).href, "https://back.example/", "a shape not built yet is not clickable");
    assert.equal(linkAt({ _v: { querySelector: () => null } }, 1, 1), null);
  });
});
