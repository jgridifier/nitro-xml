#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// MCP server over stdio: lets an MCP client (Claude Desktop, Claude Code, any agent runtime) open .xlsx, .docx and
// .pptx files under one folder, read them, preview edits and save, with the same tools as `nitro-xml/agent`.
// Dependency-free: newline-delimited JSON-RPC 2.0 as the MCP stdio transport specifies. Node only.
import { readFile, writeFile, realpath } from "node:fs/promises";
import { resolve, relative, isAbsolute, extname, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import catalog from "./tools.js";
import { createAgentKit } from "./index.js";

const PROTOCOL = "2025-06-18";
const FORMATS = new Set(["xlsx", "docx", "pptx"]);
const DOC = { type: "string", description: "Document id from open_document (or its path)." };

const OWN = [
  {
    name: "open_document",
    description: "Open an .xlsx, .docx or .pptx file under the server's folder. Returns a document id, its format, and the tool names that work on it. Call get_content next to see what is in it.",
    inputSchema: { type: "object", required: ["path"], properties: { path: { type: "string", description: "File path, relative to the server's folder." } } },
  },
  {
    name: "save_document",
    description: "Write the document to disk: back to the file it came from, or to `path` (a new .xlsx/.docx/.pptx under the server's folder).",
    inputSchema: { type: "object", required: ["document"], properties: { document: DOC, path: { type: "string" } } },
  },
  {
    name: "close_document",
    description: "Close a document without saving. Unsaved edits are dropped.",
    inputSchema: { type: "object", required: ["document"], properties: { document: DOC } },
  },
  {
    name: "preview_changes",
    description: "Dry-run a list of edit tool calls on a private copy and return what would change (cells, paragraphs, shapes, notes), without touching the document. Use before apply_changes for anything non-trivial.",
    inputSchema: { type: "object", required: ["document", "calls"], properties: { document: DOC, calls: { type: "array", items: { type: "object", required: ["name"], properties: { name: { type: "string" }, arguments: { type: "object" } } } } } },
  },
  {
    name: "apply_changes",
    description: "Apply a list of edit tool calls. They are checked on a private copy first; if any fails, nothing is changed and the failing step is reported.",
    inputSchema: { type: "object", required: ["document", "calls"], properties: { document: DOC, calls: { type: "array", items: { type: "object", required: ["name"], properties: { name: { type: "string" }, arguments: { type: "object" } } } } } },
  },
];

/** Every kit tool once (first format wins on a shared name), with a required `document` argument added. */
function kitTools() {
  const seen = new Map();
  for (const t of catalog.tools) {
    if (seen.has(t.name)) {
      const s = seen.get(t.name);
      if (!s.formats.includes(t.format)) s.formats.push(t.format);
      continue;
    }
    seen.set(t.name, { ...t, formats: t.format === "*" ? ["xlsx", "docx", "pptx"] : [t.format] });
  }
  return [...seen.values()].map((t) => {
    const s = structuredClone(t.inputSchema || { type: "object", properties: {} });
    s.properties = { document: DOC, ...(s.properties || {}) };
    s.required = ["document", ...(s.required || []).filter((r) => r !== "document")];
    const only = t.formats.length === 3 ? "" : ` (${t.formats.join(", ")} only)`;
    return { name: t.name, description: t.description + only, inputSchema: s };
  });
}

/**
 * The server's state and request handler, without any I/O: `handle(message)` takes one JSON-RPC message and
 * resolves to the response (or `null` for a notification). Tests and custom transports use this directly.
 */
export function createMcpServer({ root = process.cwd(), Handle, name = "nitro-xml" } = {}) {
  if (typeof Handle !== "function") throw new TypeError("createMcpServer needs { Handle } from nitro-xml/wasm (after initSync)");
  const base = resolve(root);
  const docs = new Map();
  let serial = 0;
  const tools = [...OWN, ...kitTools()];

  // Paths stay inside the folder, symlinks included, so a model cannot read or overwrite files elsewhere.
  async function inside(p, mustExist) {
    if (typeof p !== "string" || !p) throw err("bad_argument", "path is required");
    const full = resolve(base, p);
    const check = (f) => {
      const rel = relative(base, f);
      if (rel.startsWith("..") || isAbsolute(rel)) throw err("outside_root", `${p} is outside the folder this server may use`);
    };
    check(full);
    const real = await realpath(mustExist ? full : dirname(full)).catch(() => null);
    if (!real) throw err("not_found", `${p} does not exist`);
    check(real);
    if (!FORMATS.has(extname(full).slice(1).toLowerCase())) throw err("bad_format", `${p} is not an .xlsx, .docx or .pptx file`);
    return full;
  }
  const err = (code, message) => Object.assign(new Error(message), { code });
  const doc = (id) => {
    const d = docs.get(id) || [...docs.values()].find((x) => x.path === id || relative(base, x.path) === id);
    if (!d) throw err("unknown_document", `no open document ${JSON.stringify(id)}; open: ${[...docs.keys()].join(", ") || "none"}`);
    return d;
  };

  async function call(tool, args = {}) {
    switch (tool) {
      case "open_document": {
        const path = await inside(args.path, true);
        const already = [...docs.values()].find((x) => x.path === path);
        if (already) return { document: already.id, format: already.format, path: relative(base, path), alreadyOpen: true };
        const format = extname(path).slice(1).toLowerCase();
        const h = new Handle(new Uint8Array(await readFile(path)));
        h.openDocument(path);
        h.setReadOnly(false);
        const id = `doc${++serial}`;
        const kit = createAgentKit(h, { format });
        docs.set(id, { id, path, format, h, kit });
        return { document: id, format, path: relative(base, path), tools: kit.tools.map((t) => t.name) };
      }
      case "save_document": {
        const d = doc(args.document);
        const to = args.path ? await inside(args.path, false) : d.path;
        if (extname(to).slice(1).toLowerCase() !== d.format) throw err("bad_format", `a ${d.format} document must be saved as .${d.format}`);
        await writeFile(to, d.h.saveDocument());
        return { saved: relative(base, to) };
      }
      case "close_document": {
        const d = doc(args.document);
        d.h.free();
        docs.delete(d.id);
        return { closed: d.id };
      }
      case "preview_changes":
        return doc(args.document).kit.preview(args.calls);
      case "apply_changes":
        return doc(args.document).kit.apply(args.calls);
      default: {
        const { document, ...rest } = args;
        return doc(document).kit.call(tool, rest);
      }
    }
  }

  async function handle(msg) {
    const { id, method, params = {} } = msg || {};
    const reply = (result) => (id === undefined ? null : { jsonrpc: "2.0", id, result });
    const fail = (code, message) => (id === undefined ? null : { jsonrpc: "2.0", id, error: { code, message } });
    switch (method) {
      case "initialize":
        return reply({
          protocolVersion: typeof params.protocolVersion === "string" ? params.protocolVersion : PROTOCOL,
          capabilities: { tools: {} },
          serverInfo: { name, version: String(catalog.version) },
          instructions: "Open a file with open_document, read it with get_content, preview edits with preview_changes, apply them, then save_document.",
        });
      case "ping":
        return reply({});
      case "tools/list":
        return reply({ tools });
      case "tools/call": {
        if (!tools.some((t) => t.name === params.name)) return fail(-32602, `unknown tool ${params.name}`);
        try {
          const out = await call(params.name, params.arguments || {});
          const isError = out && out.ok === false;
          return reply({ content: [{ type: "text", text: JSON.stringify(out) }], isError: !!isError });
        } catch (e) {
          const error = { code: e.code || "failed", message: String(e.message || e) };
          return reply({ content: [{ type: "text", text: JSON.stringify({ ok: false, error }) }], isError: true });
        }
      }
      default:
        if (typeof method === "string" && method.startsWith("notifications/")) return null;
        return fail(-32601, `method not found: ${method}`);
    }
  }

  return { handle, tools, documents: docs };
}

/** Serve MCP over newline-delimited JSON on `input` / `output` (stdin / stdout by default). */
export function serveStdio(server, input = process.stdin, output = process.stdout) {
  let buf = "";
  let chain = Promise.resolve();
  input.setEncoding("utf8");
  input.on("data", (chunk) => {
    buf += chunk;
    let nl;
    while ((nl = buf.indexOf("\n")) >= 0) {
      const line = buf.slice(0, nl).trim();
      buf = buf.slice(nl + 1);
      if (!line) continue;
      // One message at a time, in order: edits on the same document must not interleave.
      chain = chain.then(async () => {
        let msg;
        try {
          msg = JSON.parse(line);
        } catch {
          output.write(JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "parse error" } }) + "\n");
          return;
        }
        const res = await server.handle(msg);
        if (res) output.write(JSON.stringify(res) + "\n");
      });
    }
  });
}

async function main() {
  const root = process.argv[2] || process.cwd();
  const { initSync, Handle } = await import("../pkg/nitro_xml_wasm.js");
  initSync({ module: await readFile(new URL("../pkg/nitro_xml_wasm_bg.wasm", import.meta.url)) });
  serveStdio(createMcpServer({ root, Handle }));
}

if (process.argv[1] && (await realpath(process.argv[1]).catch(() => "")) === fileURLToPath(import.meta.url)) {
  main().catch((e) => {
    process.stderr.write(`nitro-xml-mcp: ${e.stack || e}\n`);
    process.exit(1);
  });
}
