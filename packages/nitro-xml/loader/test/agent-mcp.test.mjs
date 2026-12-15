// SPDX-License-Identifier: MIT
import { describe, it, before, after } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, existsSync, mkdtempSync, copyFileSync, symlinkSync, rmSync, mkdirSync } from "node:fs";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { createMcpServer } from "../../agent/mcp.js";

const fixtures = fileURLToPath(new URL("../../../../fixtures/agent-generated/", import.meta.url));
const pkg = new URL("../../pkg/nitro_xml_wasm.js", import.meta.url);

describe("MCP server", { skip: !existsSync(pkg) && "wasm pkg not built" }, () => {
  let Handle, dir, outside, server, n = 0;
  const rpc = async (method, params) => (await server.handle({ jsonrpc: "2.0", id: ++n, method, params }));
  const tool = async (name, args) => {
    const r = await rpc("tools/call", { name, arguments: args });
    return { ...JSON.parse(r.result.content[0].text), isError: r.result.isError };
  };
  before(async () => {
    const glue = await import(pkg);
    glue.initSync({ module: readFileSync(new URL("../../pkg/nitro_xml_wasm_bg.wasm", import.meta.url)) });
    Handle = glue.Handle;
    dir = mkdtempSync(join(tmpdir(), "nx-mcp-"));
    outside = mkdtempSync(join(tmpdir(), "nx-mcp-out-"));
    mkdirSync(join(dir, "in"));
    copyFileSync(join(fixtures, "openpyxl.xlsx"), join(dir, "in", "book.xlsx"));
    copyFileSync(join(fixtures, "python-pptx.pptx"), join(outside, "secret.pptx"));
    symlinkSync(join(outside, "secret.pptx"), join(dir, "in", "link.pptx"));
    server = createMcpServer({ root: dir, Handle });
  });
  after(() => {
    rmSync(dir, { recursive: true, force: true });
    rmSync(outside, { recursive: true, force: true });
  });

  it("lists every tool with a required document argument", async () => {
    // Catches: an edit tool exposed over MCP that a client cannot aim at a document, or a duplicate tool name across formats.
    const init = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "t", version: "0" } });
    assert.deepEqual(init.result.capabilities, { tools: {} });
    const { tools } = (await rpc("tools/list")).result;
    const names = tools.map((t) => t.name);
    assert.equal(new Set(names).size, names.length);
    for (const t of tools.filter((t) => t.name !== "open_document")) assert.ok(t.inputSchema.required.includes("document"), t.name);
    assert.equal(await server.handle({ jsonrpc: "2.0", method: "notifications/initialized" }), null);
  });

  it("opens, previews, applies and saves a workbook on disk", async () => {
    // Catches: an MCP edit that never reaches the file on save, or a preview that edits the open document.
    const o = await tool("open_document", { path: "in/book.xlsx" });
    assert.equal(o.format, "xlsx");
    const sheet = (await tool("get_content", { document: o.document })).data.sheets[0].name;
    const call = { name: "set_cell_input", arguments: { cell: `${sheet}!Z40`, text: "=2*21" } };
    const p = await tool("preview_changes", { document: o.document, calls: [call] });
    assert.equal(p.changes.find((c) => c.at.endsWith("!Z40")).after.value, 42);
    const read = async (doc) => (await tool("get_range", { document: doc, range: `${sheet}!Z40` })).data.values[0][0];
    assert.equal(await read(o.document), null);
    assert.equal((await tool("apply_changes", { document: o.document, calls: [call] })).ok, true);
    assert.equal((await tool("save_document", { document: o.document, path: "out.xlsx" })).saved, "out.xlsx");
    const again = await tool("open_document", { path: "out.xlsx" });
    assert.equal(await read(again.document), 42);
  });

  it("refuses files outside its folder, symlinks included", async () => {
    // Catches: a model reading or overwriting files outside the folder it was given (../ paths, absolute paths, a symlink out).
    for (const path of ["../x.xlsx", join(outside, "secret.pptx"), "in/link.pptx"]) {
      const r = await tool("open_document", { path });
      assert.equal(r.isError, true, path);
      assert.equal(r.error.code, "outside_root", path);
    }
    const o = await tool("open_document", { path: "in/book.xlsx" });
    assert.equal((await tool("save_document", { document: o.document, path: "../escape.xlsx" })).error.code, "outside_root");
    assert.equal((await tool("save_document", { document: o.document, path: "book.docx" })).error.code, "bad_format");
  });

  it("speaks newline-delimited JSON-RPC on stdio", async () => {
    // Catches: the bin entry failing to start, or writing anything but one JSON message per line to stdout.
    const bin = fileURLToPath(new URL("../../agent/mcp.js", import.meta.url));
    const child = spawn(process.execPath, [bin, dir], { stdio: ["pipe", "pipe", "inherit"] });
    let out = "";
    child.stdout.on("data", (d) => (out += d));
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18" } }) + "\n");
    child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "open_document", arguments: { path: "in/book.xlsx" } } }) + "\n");
    child.stdin.end();
    await new Promise((r) => child.on("close", r));
    const lines = out.trim().split("\n").map((l) => JSON.parse(l));
    assert.deepEqual(lines.map((l) => l.id), [1, 2]);
    assert.equal(JSON.parse(lines[1].result.content[0].text).format, "xlsx");
  });
});
