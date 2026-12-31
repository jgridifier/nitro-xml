// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { hex, pen, points, readHtml, toHtml } from "../lazy/docx-clip.js";

/** Just enough of a parsed page: elements with inline styles, and text. */
const camel = (k) => k.trim().replace(/-(\w)/g, (_, c) => c.toUpperCase());
const h = (localName, attrs, ...kids) => {
  const node = { nodeType: 1, localName, className: attrs?.class || "", style: {}, getAttribute: (n) => attrs?.[n] ?? null };
  for (const d of (attrs?.style || "").split(";")) if (d.includes(":")) node.style[camel(d.slice(0, d.indexOf(":")))] = d.slice(d.indexOf(":") + 1).trim();
  node.childNodes = kids.map((k) => (typeof k === "string" ? { nodeType: 3, nodeValue: k } : k));
  node.childNodes.forEach((k, i) => (k.previousElementSibling = node.childNodes.slice(0, i).findLast((x) => x.nodeType === 1) || null));
  Object.defineProperty(node, "textContent", { get: () => node.childNodes.map((k) => k.nodeValue ?? k.textContent).join("") });
  return node;
};
const texts = (r) => r.lines.map((l) => l.runs.map((x) => x.text).join(""));

describe("Word clipboard", () => {
  it("writes copied cells as a table, merged cells and shading with it", () => {
    // Catches: cells copied out of a document reaching Excel or a mail as loose paragraphs, or a merged cell pushing its row apart.
    const line = (text) => [{ runs: [{ text }], whole: true }];
    const table = {
      rows: [[line("Metric"), line("Q3")], [line("Both"), []], [line("a"), line("b")]],
      widths: [1500, 3000],
      block: {
        borders: {},
        rows: [[{}, { shadingFill: "FFC000", verticalMerge: "restart" }], [{}, { verticalMerge: "continue" }], [{ gridSpan: 1 }, {}]],
      },
    };
    const html = toHtml({ lines: [{ runs: [{ text: "above" }], whole: true }, { table }] });
    assert.match(html, /^<p>.*above.*<\/p><table/);
    assert.equal(html.match(/<td/g).length, 5);
    assert.match(html, /<td rowspan="2" style="[^"]*background-color:#FFC000/);
    assert.match(html, /<col style="width:100px"><col style="width:200px">/);
    assert.match(toHtml({ lines: [{ table: { ...table, block: { rows: [[{ gridSpan: 2 }]] }, rows: [[line("x")]] } }] }), /<td colspan="2"/);
  });

  it("reads a web page's paragraphs, emphasis, headings, lists and links", () => {
    // Catches: text of a page pasted as one line, its line breaks in the source kept, or bold, links and list levels lost.
    const r = readHtml(
      h("body", null,
        h("h2", { style: "font-size:24px;font-weight:700" }, "Plan"),
        "\n  ",
        h("p", { style: "text-align:center" }, "One\n   ", h("b", null, "two"), " ", h("a", { href: "https://example.com/a" }, "three"), h("a", { href: "javascript:x()" }, "!")),
        h("ul", null, h("li", null, "a", h("ol", null, h("li", null, "b")))),
        h("style", null, "p{}"),
      ),
    );
    assert.deepEqual(texts(r), ["Plan", "One two three!", "a", "b"]);
    assert.deepEqual(r.lines[0], { whole: true, paragraph: { style: "Heading2" }, list: undefined, runs: [{ text: "Plan", look: {}, link: undefined }] });
    assert.equal(r.lines[1].paragraph.align, "center");
    assert.deepEqual(r.lines[1].runs.map((x) => [x.text, !!x.look.bold, x.link?.href]), [["One ", false, undefined], ["two", true, undefined], [" ", false, undefined], ["three", false, "https://example.com/a"], ["!", false, undefined]]);
    assert.deepEqual([r.lines[2].list, r.lines[3].list], [["bullet", 0], ["number", 1]]);
    assert.equal(r.exact, false);
  });

  it("reads Word's and Google Docs' HTML", () => {
    // Catches: Word's painted list number pasted as text, or the wrapper Google Docs puts round a copy (`<b>` that is not bold)
    // making everything bold, or the cells of a row run together.
    const word = readHtml(h("body", null, h("p", { class: "MsoListParagraph", style: "mso-list:l0 level2 lfo1" }, h("span", { style: "mso-list:Ignore" }, "1."), "item")));
    assert.deepEqual([texts(word), word.lines[0].list], [["item"], ["number", 1]]);
    const docs = readHtml(h("body", null, h("b", { style: "font-weight:normal" }, h("p", null, h("span", { style: "font-weight:700;color:#ff0000;font-size:14pt;background-color:rgb(255, 255, 255)" }, "x"), h("span", null, "y")))));
    assert.deepEqual(docs.lines[0].runs.map((x) => x.look), [{ bold: true, color: "#FF0000", fontSize: 14, highlight: undefined }, {}]);
    assert.equal(readHtml(h("body", null, h("p", null, " "))), null);
  });

  it("reads the cells of a spreadsheet as a table, and a page laid out with one as text", () => {
    // Catches: cells copied in Excel pasted as lines, a merged cell shifting the ones after it into the wrong column, numbers
    // losing their right alignment, or a mail built from nested tables turning into tables.
    const td = (attrs, ...kids) => h("td", attrs, ...kids);
    const sheet = readHtml(h("body", null, h("table", null,
      h("col", { width: "64" }), h("col", { width: "128" }), h("col", { width: "64" }),
      h("tbody", null,
        h("tr", null, td({ rowspan: "2" }, "a"), td({ colspan: "2" }, h("b", null, "b"))),
        h("tr", null, td({ align: "right" }, "12"), td(null, "x", h("br"), "y"))))));
    const { rows, widths } = sheet.lines[0].table;
    assert.deepEqual(widths, [960, 1920, 960]);
    assert.deepEqual(rows.map((r) => r.map((c) => c.map((l) => l.runs.map((x) => x.text).join("")).join("|"))), [["a", "b", ""], ["", "12", "x\ny"]]);
    assert.deepEqual([rows[0][1][0].runs[0].look, rows[1][1][0].paragraph], [{ bold: true }, { align: "right" }]);
    const mail = readHtml(h("body", null, h("table", null, h("tr", null, td(null, h("table", null, h("tr", null, td(null, "Hi"))))))));
    assert.deepEqual(texts(mail), ["Hi"]);
  });

  it("reads CSS colours and sizes, and the nearest highlighter", () => {
    // Catches: a transparent or white background pasted as a highlight, or a relative size taken as points.
    assert.deepEqual([hex("rgb(1, 2, 255)"), hex("rgba(0,0,0,0)"), hex("#abc"), hex("var(--x)")], ["0102FF", null, "AABBCC", null]);
    assert.deepEqual([points("16px"), points("11pt"), points("1.2em"), points("0px")], [12, 11, null, null]);
    assert.deepEqual([pen("#fffb00"), pen("#fafafa"), pen("transparent")], ["yellow", null, null]);
  });

  it("writes a selection as HTML that reads back the same", () => {
    // Catches: text pasted from here into a mail losing its look, nested lists closed in the wrong order, or text that
    // looks like a tag read as one.
    const run = (text, look = {}, link) => ({ text, look, link });
    const rich = { exact: true, lines: [
      { runs: [run("T")], paragraph: { style: "Heading1" }, whole: true },
      { runs: [run("a <b>", { bold: true, underline: true, highlight: "yellow", color: "#FF0000", fontFamily: "Arial", fontSize: 12 }), run("c", {}, { href: "https://e.com/?a=1&b" })], paragraph: { align: "both" }, whole: true },
      { runs: [run("1")], list: ["bullet", 0], whole: true },
      { runs: [run("1.1")], list: ["number", 1], whole: true },
      { runs: [run("2")], list: ["bullet", 0], whole: true },
      { runs: [run("end")], whole: false },
    ] };
    const html = toHtml(rich);
    assert.match(html, /^<h1><span style="">T<\/span><\/h1><p style="text-align:justify"><span style="font-family:'Arial';font-size:12pt;color:#FF0000;font-weight:bold;text-decoration:underline;background-color:#FFFF00">a &lt;b&gt;<\/span><a href="https:\/\/e\.com\/\?a=1&amp;b">/);
    assert.match(html, /<ul><li><span style="">1<\/span><ol><li><span style="">1\.1<\/span><\/li><\/ol><\/li><li><span style="">2<\/span><\/li><\/ul><p><span style="">end<\/span><\/p>$/);
    assert.equal(toHtml({ lines: [{ runs: [run("w", { italic: true })], whole: false }] }), '<span style="font-style:italic">w</span>');
  });
});
