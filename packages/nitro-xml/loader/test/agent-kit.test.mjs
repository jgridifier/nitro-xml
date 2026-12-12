// SPDX-License-Identifier: MIT
import { describe, it, before } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import catalog from "../../agent/tools.js";
import { toolsFor, createAgentKit, parseCell, splitSheet, cellAddress, describeChange } from "../../agent/index.js";

const root = new URL("../../../../", import.meta.url);
const fixture = (p) => readFileSync(new URL(`fixtures/${p}`, root));
const pkg = new URL("../../pkg/nitro_xml_wasm.js", import.meta.url);

describe("agent kit catalog", () => {
  it("tools.json and tools.js match edits/schema.json", () => {
    // Catches: an op added to edits/schema.json (or a description edit) without regenerating the agent tool catalog.
    execFileSync(process.execPath, [fileURLToPath(new URL("scripts/gen-agent-tools.mjs", root)), "--check"], { stdio: "pipe" });
  });

  it("every typed applyEdit command in index.d.ts has a tool", () => {
    // Catches: a command added to the NitroEditCommand union that agents cannot call.
    const dts = readFileSync(new URL("../index.d.ts", import.meta.url), "utf8");
    const typed = new Set();
    for (const m of dts.matchAll(/command: ((?:"[A-Za-z]+"(?: \| )?)+);/g)) for (const c of m[1].matchAll(/"([A-Za-z]+)"/g)) typed.add(c[1]);
    const tools = new Set(["xlsx", "docx", "pptx"].flatMap((f) => toolsFor(f).map((t) => t.name.replace(/_([a-z])/g, (_, c) => c.toUpperCase()))));
    // Typed but not handled by the live engine yet, so not offered to agents (the engine-acceptance test below guards the rest).
    const engineGaps = new Set(["applyCellStyle"]);
    const missing = [...typed].filter((c) => !tools.has(c) && !engineGaps.has(c));
    assert.deepEqual(missing, []);
  });

  it("tool names are unique per format and MCP-safe", () => {
    // Catches: two tools sharing a name in one format, or a name an MCP client rejects.
    for (const f of ["xlsx", "docx", "pptx"]) {
      const names = toolsFor(f).map((t) => t.name);
      assert.equal(new Set(names).size, names.length, f);
      for (const n of names) assert.match(n, /^[a-z][a-z0-9_]{0,63}$/);
    }
  });
});

describe("agent kit change summaries", () => {
  it("names the place and what changed, without calling a text edit formatting", () => {
    // Catches: a review line that says "formatting" for a pure text edit (runs carry text), or loses the old and new value.
    assert.equal(describeChange({ kind: "changed", at: "Data!C2", before: { value: 41 }, after: { value: 42 } }), "Data!C2: 41 → 42");
    const para = (text, bold) => ({ type: "paragraph", text, runs: [bold ? { text, bold } : { text }] });
    assert.equal(describeChange({ kind: "changed", at: "p3", before: para("a"), after: para("b") }), 'paragraph p3: text "a" → "b"');
    assert.equal(describeChange({ kind: "changed", at: "p3", before: para("a"), after: para("a", true) }), "paragraph p3: formatting");
    assert.equal(describeChange({ kind: "changed", at: "slide:0:s1", before: { name: "Title 1", fill: null }, after: { name: "Title 1", fill: "#FFF2CC" } }), "slide 1, Title 1: formatting");
  });
});

describe("agent kit addresses", () => {
  it("parses A1 cells with quoted sheet names", () => {
    // Catches: "'Q4 ''23'!AB10" losing the doubled quote or shifting the column by one.
    assert.deepEqual(parseCell("B3"), { sheet: undefined, row: 2, col: 1 });
    assert.deepEqual(parseCell("'Q4 ''23'!AB10"), { sheet: "Q4 '23", row: 9, col: 27 });
    assert.deepEqual(splitSheet("Data!A1:C3"), { sheet: "Data", ref: "A1:C3" });
    assert.equal(cellAddress("My sheet", 0, 26), "'My sheet'!AA1");
    assert.throws(() => parseCell("Sheet1!A0"), /not a cell address/);
  });

  it("resolves sheet names and cells to applyEdit indexes", async () => {
    // Catches: an agent's 'Data!C2' landing on the first sheet, or an unknown sheet silently editing sheet 0.
    const sent = [];
    const target = {
      applyEdit: (s) => (sent.push(JSON.parse(s)), "{}"),
      shellAction: () => JSON.stringify({ sheets: [{ name: "Summary", index: 0 }, { name: "Data", index: 1 }] }),
    };
    const kit = createAgentKit(target, { format: "xlsx" });
    assert.deepEqual(await kit.call("set_cell_input", { cell: "Data!C2", text: "=1+1" }), {
      ok: true,
      applied: { command: "setCellInput", sheet: 1, row: 1, col: 2, text: "=1+1" },
    });
    assert.deepEqual((await kit.call("apply_style", { range: "data!A1:B2", patch: { font: { bold: true } } })).applied, { command: "applyStyle", sheet: 1, range: "A1:B2", patch: { font: { bold: true } } });
    const bad = await kit.call("set_cell_input", { cell: "Nope!A1", text: "x" });
    assert.equal(bad.ok, false);
    assert.equal(bad.error.code, "bad_address");
    assert.equal(sent.length, 2);
    const unknown = await kit.call("set_paragraph_text", {});
    assert.equal(unknown.error.code, "unknown_tool");
    assert.match(unknown.error.message, /set_cell_input/);
  });
});

describe("agent kit on the engine", { skip: !existsSync(pkg) && "wasm pkg not built" }, () => {
  let Handle;
  before(async () => {
    const glue = await import(pkg);
    glue.initSync({ module: readFileSync(new URL("../../pkg/nitro_xml_wasm_bg.wasm", import.meta.url)) });
    Handle = glue.Handle;
  });
  const open = (bytes, name) => {
    const h = new Handle(new Uint8Array(bytes));
    h.openDocument(name);
    h.setReadOnly(false);
    return h;
  };
  const content = (h) => JSON.parse(h.shellAction("host-content", JSON.stringify({ limit: 1e9 })));

  it("the engine accepts every tool in the catalog", () => {
    // Catches: a catalog tool whose command an open document rejects as "unsupported edit op" (pptx addSlide, xlsx applyCellStyle did).
    const files = { xlsx: "agent-generated/openpyxl.xlsx", docx: "agent-generated/python-docx.docx", pptx: "agent-generated/python-pptx.pptx" };
    for (const [f, file] of Object.entries(files)) {
      const h = open(fixture(file), "doc." + f);
      let valid = "";
      try {
        h.applyEdit(JSON.stringify({ command: "notARealEditOp" }));
      } catch (e) {
        valid = String(e?.message ?? e);
      }
      h.free();
      const ops = new Set(valid.split("document: ")[1].split(" (see")[0].split(", "));
      const rejected = catalog.tools.filter((t) => t.format === f && t.command && !ops.has(t.command)).map((t) => t.name);
      assert.deepEqual(rejected, [], f);
    }
  });

  it("xlsx: a flat style patch is refused, and a number format shows in the preview", async () => {
    // Catches: apply_style({ patch: { bold: true } }) reporting success while the engine ignores the key (it reads font.bold).
    const h = open(fixture("agent-generated/openpyxl.xlsx"), "book.xlsx");
    const kit = createAgentKit(h, { format: "xlsx" });
    const sheet = content(h).sheets[0].name;
    const flat = await kit.call("apply_style", { range: `${sheet}!A1`, patch: { bold: true } });
    assert.equal(flat.ok, false);
    assert.equal(flat.error.code, "bad_argument");
    assert.match(flat.error.message, /font/);
    const p = await kit.preview([
      { name: "set_cell_input", arguments: { cell: `${sheet}!Z40`, text: "0.5" } },
      { name: "apply_style", arguments: { range: `${sheet}!Z40`, patch: { numFmt: "0.00%", font: { bold: true } } } },
    ]);
    assert.equal(p.ok, true, JSON.stringify(p.error));
    assert.equal(p.changes.find((c) => c.at.endsWith("!Z40")).after.numberFormat, "0.00%");
    h.free();
  });

  it("xlsx: bold and fill on existing cells show in the preview, and get_range returns patch-shaped styles", async () => {
    // Catches: a formatting-only plan previewing as "no change", or get_range styles that apply_style cannot take back.
    const h = open(fixture("agent-generated/openpyxl.xlsx"), "book.xlsx");
    const kit = createAgentKit(h, { format: "xlsx" });
    const sheet = content(h).sheets[0].name;
    const patch = { font: { italic: true }, fill: { type: "pattern", pattern: "solid", fgColor: { rgb: "FFFFF2CC" } } };
    const p = await kit.preview([{ name: "apply_style", arguments: { range: `${sheet}!B3`, patch } }]);
    assert.equal(p.ok, true, JSON.stringify(p.error));
    const b3 = p.changes.find((c) => c.at.endsWith("!B3"));
    assert.ok(b3, JSON.stringify(p.changes));
    assert.equal(b3.after.style.font.italic, true);
    assert.equal(b3.after.style.fill.fgColor.rgb, "FFFFF2CC");
    assert.equal(b3.after.value, b3.before.value);
    const r = await kit.call("get_range", { range: `${sheet}!A1:B3`, styles: true });
    assert.equal(r.ok, true);
    const look = r.data.styleTable[r.data.styles[0][0]];
    const copy = await kit.call("apply_style", { range: `${sheet}!C1`, patch: look });
    assert.equal(copy.ok, true, JSON.stringify(copy.error));
    h.free();
  });

  it("docx: a new comment shows in the preview", async () => {
    // Catches: add_comment previews as "no change", so a host shows an empty diff for a comment the agent is about to post.
    const h = open(fixture("agent-generated/python-docx.docx"), "doc.docx");
    const kit = createAgentKit(h, { format: "docx" });
    const target = content(h).blocks.find((b) => b.type === "paragraph" && b.text === "Editable source text.");
    const p = await kit.preview([{ name: "add_comment", arguments: { blockId: target.id, author: "Agent", text: "Tighten this" } }]);
    assert.equal(p.ok, true, JSON.stringify(p.error));
    const c = p.changes.find((x) => x.at.startsWith("comment:"));
    assert.equal(c.kind, "added");
    assert.deepEqual([c.after.on, c.after.text], [target.id, "Tighten this"]);
    assert.equal(c.summary, `new comment on ${target.id} by Agent: "Tighten this"`);
    h.free();
  });

  it("docx and pptx: formatting-only plans show in the preview", async () => {
    // Catches: bold on a paragraph or a new shape fill previewing as "no change", so a host shows an empty review for a real edit.
    const d = open(fixture("agent-generated/python-docx.docx"), "doc.docx");
    const dk = createAgentKit(d, { format: "docx" });
    const para = content(d).blocks.find((b) => b.type === "paragraph" && b.text === "Editable source text.");
    const dp = await dk.preview([{ name: "set_run_formatting", arguments: { blockId: para.id, bold: true } }]);
    assert.equal(dp.ok, true, JSON.stringify(dp.error));
    const dc = dp.changes.find((c) => c.at === para.id);
    assert.ok(dc, JSON.stringify(dp.changes));
    assert.ok(dc.after.runs.every((r) => r.bold === true));
    assert.equal(dc.summary, `paragraph ${para.id}: formatting`);
    assert.equal(dc.after.text, dc.before.text);
    d.free();
    const pp = open(fixture("agent-generated/python-pptx.pptx"), "deck.pptx");
    const pk = createAgentKit(pp, { format: "pptx" });
    const shape = content(pp).slides[0].shapes.find((x) => x.text);
    const p = await pk.preview([{ name: "set_shape_fill", arguments: { slideIndex: 0, elementId: shape.id, fillColor: "#FFF2CC" } }]);
    assert.equal(p.ok, true, JSON.stringify(p.error));
    const pc = p.changes.find((c) => c.at === `slide:0:${shape.id}`);
    assert.ok(pc, JSON.stringify(p.changes));
    assert.equal(String(pc.after.fill).toUpperCase(), "#FFF2CC");
    pp.free();
  });

  it("xlsx: preview reports the cell change and leaves the live workbook alone", async () => {
    // Catches: a dry run that edits the live document, or reports no change for a formula it would write.
    const h = open(fixture("agent-generated/openpyxl.xlsx"), "book.xlsx");
    const kit = createAgentKit(h, { format: "xlsx" });
    const sheet = content(h).sheets[0].name;
    const before = JSON.stringify(content(h));
    const p = await kit.preview([{ name: "set_cell_input", arguments: { cell: `${sheet}!Z40`, text: "=1+2" } }]);
    assert.equal(p.ok, true, JSON.stringify(p.error));
    const z = p.changes.find((c) => c.at.endsWith("!Z40"));
    assert.ok(z, JSON.stringify(p.changes));
    assert.equal(z.after.value, 3);
    assert.equal(JSON.stringify(content(h)), before);
    h.free();
  });

  it("xlsx: apply validates first and changes nothing when a later call fails", async () => {
    // Catches: half an agent's plan landing in the live document when its third call is invalid.
    const h = open(fixture("agent-generated/openpyxl.xlsx"), "book.xlsx");
    const kit = createAgentKit(h, { format: "xlsx" });
    const r = await kit.apply([
      { name: "set_cell_input", arguments: { cell: "Z40", text: "7" } },
      { name: "rename_sheet", arguments: { index: 99, name: "x" } },
    ]);
    assert.equal(r.ok, false);
    assert.equal(r.failedAt, 1);
    const read = JSON.parse(h.shellAction("host-range", JSON.stringify({ address: `${content(h).sheets[0].name}!Z40` })));
    assert.ok(!read.values || read.values[0][0] === null, JSON.stringify(read));
    // Catches: a successful apply that cannot say what it changed, so the agent reports from memory instead.
    const ok = await kit.apply([{ name: "set_cell_input", arguments: { cell: "Z40", text: "7" } }]);
    assert.equal(ok.ok, true, JSON.stringify(ok.error));
    const sheet = content(h).sheets[0].name;
    assert.ok(ok.changes.some((c) => c.summary === `${cellAddress(sheet, 39, 25)} added: 7`), JSON.stringify(ok.changes));
    assert.ok(ok.changes.some((c) => /^sheet .*: used range \S+ → \S*Z40$/.test(c.summary)), JSON.stringify(ok.changes));
    h.free();
  });

  it("docx: blockId addresses the paragraph that get_content listed", async () => {
    // Catches: content ids and applyEdit's blockIndex drifting apart (images and table cells are numbered differently).
    const h = open(fixture("agent-generated/python-docx.docx"), "doc.docx");
    const kit = createAgentKit(h, { format: "docx" });
    // `index` must come from the engine (getContent lists images as extra blocks, so counting drifts).
    const target = content(h).blocks.find((b) => b.text === "Editable source text.");
    assert.equal(typeof target.index, "number");
    const p = await kit.preview([{ name: "set_paragraph_text", arguments: { blockId: target.id, text: "Rewritten by the agent" } }]);
    assert.equal(p.ok, true, JSON.stringify(p.error));
    assert.deepEqual(p.changes.map((c) => [c.kind, c.at, c.after.text]), [["changed", target.id, "Rewritten by the agent"]]);
    const r = await kit.call("set_paragraph_text", { blockId: target.id, text: "Rewritten by the agent" });
    assert.equal(r.ok, true, JSON.stringify(r.error));
    assert.equal(content(h).blocks.find((b) => b.id === target.id).text, "Rewritten by the agent");
    const f = await kit.call("find_text", { text: "rewritten BY" });
    assert.deepEqual(f.data.hits.map((x) => x.blockId), [target.id]);
    h.free();
  });

  it("get_document_theme reads the file's brand colours, and null for a file without a theme", async () => {
    // Catches: the theme read missing from the kit, an empty {} for a theme-less file (so an agent invents colours), or system colours (dk1 as windowText) dropped.
    const h = open(readFileSync(new URL("demo/samples/deck.pptx", root)), "deck.pptx");
    const kit = createAgentKit(h, { format: "pptx" });
    assert.ok(kit.tools.some((t) => t.name === "get_document_theme"));
    const r = await kit.call("get_document_theme");
    assert.equal(r.ok, true, JSON.stringify(r.error));
    assert.equal(r.data.colors.accent1, "#4F81BD");
    assert.equal(r.data.colors.dk1, "#000000");
    assert.equal(r.data.fonts.body, "Calibri");
    h.free();
    const bare = open(readFileSync(new URL("demo/samples/sample.docx", root)), "s.docx");
    const none = await createAgentKit(bare, { format: "docx" }).call("get_document_theme");
    assert.deepEqual(none, { ok: true, data: null });
    bare.free();
  });

  it("pptx: shape text edit by elementId shows in the preview diff", async () => {
    // Catches: a pptx dry run that cannot see a shape's new text, so a host shows an empty review.
    const h = open(fixture("agent-generated/python-pptx.pptx"), "deck.pptx");
    const kit = createAgentKit(h, { format: "pptx" });
    const slide = content(h).slides.find((s) => s.shapes.some((x) => x.text));
    const shape = slide.shapes.find((x) => x.text);
    const p = await kit.preview([{ name: "set_shape_text", arguments: { slideIndex: slide.index, elementId: shape.id, text: "Agent title" } }]);
    assert.equal(p.ok, true, JSON.stringify(p.error));
    const c = p.changes.find((x) => x.at === `slide:${slide.index}:${shape.id}`);
    assert.equal(c && c.after.text, "Agent title");
    h.free();
  });
});
