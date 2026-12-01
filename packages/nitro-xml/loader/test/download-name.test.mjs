// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { downloadName } from "../lazy/download.js";

const el = (ext, { src = "", fn = "" } = {}) => ({
  _fn: fn,
  getAttribute: (k) => (k === "src" ? src : null),
  _ok: (n) => n.toLowerCase().endsWith("." + ext),
});

describe("Save download name (#600)", () => {
  it("falls back to document.<ext> per element type", () => {
    // Catches: every format downloading as workbook.xlsx when the file was not opened via src.
    assert.equal(downloadName(el("docx")), "document.docx");
    assert.equal(downloadName(el("pptx")), "document.pptx");
    assert.equal(downloadName(el("xlsx")), "document.xlsx");
  });
  it("keeps the opened file name, then src basename; explicit name wins", () => {
    // Catches: opened file name (notes.docx / sample.xlsx) being replaced on Save.
    assert.equal(downloadName(el("docx", { fn: "notes.docx", src: "a/b.docx" })), "notes.docx");
    assert.equal(downloadName(el("pptx", { src: "x/deck.pptx?v=1" })), "deck.pptx");
    assert.equal(downloadName(el("docx", { fn: "notes.docx" }), "out.docx"), "out.docx");
  });
});
