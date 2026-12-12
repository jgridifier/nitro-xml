<!-- SPDX-License-Identifier: MIT -->
# Agent API (`nitro-xml/agent`)

Give an AI agent the document as a set of tools. The kit turns Nitro's edit commands into MCP-style tool definitions, lets the agent address things the way a person would (`Data!C2`, a paragraph id, a shape id), and runs a **dry-run preview** so your app can show what the agent is about to change before it lands.

It sits on the same `applyEdit` commands the ribbon uses ([`edits/schema.json`](../edits/schema.json)), so an agent's edit is a normal edit: undoable, marks the document dirty, saved like any other. Nothing new loads with the viewer; the kit is a separate import.

Try it in the [agent playground](https://jgridifier.github.io/nitro-xml/demo/agent-playground.html): pick a tool, preview the change, apply it.

```js
import { createAgentKit } from "nitro-xml/agent";

const el = document.querySelector("nitro-xlsx");          // readonly="false" for edits
const kit = createAgentKit(el);

kit.tools;            // [{ name, description, inputSchema }] for this format, ready for an LLM API
await kit.call("get_content");                                         // { ok: true, data: { sheets: [...] } }
await kit.call("set_cell_input", { cell: "Data!C2", text: "=SUM(C3:C9)" }); // { ok: true, applied: { command: "setCellInput", sheet: 1, row: 1, col: 2, ... } }
```

## Wiring it to a model

`kit.tools` uses the MCP shape (`name`, `description`, `inputSchema` as JSON Schema). With the Anthropic Messages API, rename `inputSchema` to `input_schema`; with OpenAI function calling, wrap each as `{ type: "function", function: { name, description, parameters: inputSchema } }`. Then send every tool call the model makes to `kit.call(name, input)` and return the result as the tool result.

```js
const tools = kit.tools.map(({ name, description, inputSchema }) => ({ name, description, input_schema: inputSchema }));
// ... model responds with tool_use blocks ...
const result = await kit.call(block.name, block.input);  // never throws
```

`kit.call` never rejects. A failure comes back as `{ ok: false, error: { code, message } }`, and the message is written for the model to act on: an unknown tool lists the valid ones, an unknown sheet lists the sheet names, a bad block id says to call `get_content`.

To register tools before a file is open, use `toolsFor("xlsx" | "docx" | "pptx")`. The same list ships as JSON at `nitro-xml/agent/tools.json` for servers and other languages.

## Tools

Every format has these reads, then one tool per edit command:

| Tool | What it returns |
| --- | --- |
| `get_content` | The document as data ([getContent](../packages/nitro-xml/README.md#host-api)): docx blocks with ids, style and text (tables as rows); pptx slides with shape ids, text and notes; xlsx sheets with used ranges. |
| `get_range` | xlsx only: values, and optionally formulas, number formats and styles, of `Sheet1!A1:F20`. Styles come in the shape `apply_style` takes, so an agent can read a header's look and copy it. |
| `find_text` | Case-insensitive search that returns addresses: xlsx cells (`Data!B3`), docx block ids (and table row and column), pptx slide index and shape id. |
| `get_document_theme` | The file's own Office theme: colour slots (`accent1` to `accent6`, `dk1`, `lt1` and the rest) as `#RRGGBB` and the heading and body fonts, so new content stays on brand. In xlsx, `{ theme: 4 }` is `accent1`. `null` when the file has no theme. |

Edit tools are the `applyEdit` commands in snake case: `set_cell_input`, `apply_style`, `insert_rows`, `set_paragraph_text`, `set_table_cell_text`, `add_comment`, `set_shape_text`, `add_slide`, and so on. Each one's `inputSchema` lists its arguments; indexes are 0-based.

## Addresses

The kit resolves these before calling `applyEdit`, so the agent never counts indexes:

| Format | Address | Becomes |
| --- | --- | --- |
| xlsx | `cell: "Data!C2"`, `"'Q4 ''23'!B3"` or `"C2"` (first sheet) | `sheet`, `row`, `col` |
| xlsx | `range: "Data!A1:C3"` | `sheet` and `range: "A1:C3"` |
| xlsx | `sheet: "Data"` (name, case-insensitive) or an index | sheet index |
| docx | `blockId: "p12"` from `get_content` | `blockIndex` |
| pptx | `elementId` from `get_content` (already an `applyEdit` argument) | unchanged |

`kit.resolve(name, args)` returns the `applyEdit` spec without running it.

## Preview and apply

```js
const plan = [
  { name: "set_cell_input", arguments: { cell: "Data!C10", text: "=SUM(C2:C9)" } },
  { name: "apply_style", arguments: { range: "Data!C10", patch: { font: { bold: true } } } },
];
const p = await kit.preview(plan);
// { ok: true, applied: [...], changes: [{ kind: "added", at: "Data!C10", after: { value: 4210, formula: "SUM(C2:C9)" }, summary: "Data!C10 added: SUM(C2:C9)" }, ...] }
if (userAccepts(p.changes)) await kit.apply(plan);
```

`preview` copies the document as it is now (unsaved edits included), opens the copy in a scratch engine, runs the calls there and compares before and after. The live document, its selection, undo history and dirty state are untouched. `changes` are keyed by stable address:

- xlsx: one entry per cell whose value or formula changed (`Data!C10`), plus `sheet:<name>` for added, removed or resized sheets.
- docx: one entry per block id whose text, style or table rows changed.
- pptx: `slide:<i>`, `slide:<i>:notes` and `slide:<i>:<shapeId>` (name, text, frame).

Each change also has `summary`, one line for a review list ("Data!C2: 41 → 42", "paragraph p3: formatting", "new comment on p3 by Agent: "Tighten this""). `describeChange` is exported if you build your own change objects.

`apply(calls)` runs the same preview first and touches the live document only if every call succeeds there, so a plan whose third step is invalid changes nothing. On success it returns that preview's `changes` too, so an agent can report what it did from the document, not from its plan. Pass `{ validate: false }` to skip the dry run (each call still rolls back whole on its own failure).

The preview costs one save and one open of the document, so it is quick for normal files and grows with file size. In a spreadsheet, a cell's entry carries `numberFormat` and `style` (font, fill, borders, alignment) when it differs from the workbook default, so a formatting-only plan shows up too. In Word, new or changed comment threads appear as `comment:<id>`. In Word and PowerPoint, paragraph and shape entries carry their runs with formatting (and pptx shapes their fill and outline), so bold, colour or a new fill shows too.

## Edit files from Claude or any MCP client

`nitro-xml-mcp` is a Model Context Protocol server over stdio. Point it at a folder and an MCP client (Claude Desktop, Claude Code, your own agent runtime) can open the .xlsx, .docx and .pptx files in it, read them, preview edits and save, with the same tools as above. No browser, no other dependencies.

```bash
claude mcp add nitro-xml -- npx -y -p nitro-xml nitro-xml-mcp ~/Documents/reports
```

```json
{ "mcpServers": { "nitro-xml": { "command": "npx", "args": ["-y", "-p", "nitro-xml", "nitro-xml-mcp", "/Users/me/Documents/reports"] } } }
```

The server adds five tools to the kit's: `open_document` (returns a document id), `preview_changes` and `apply_changes` (a list of tool calls, checked on a private copy first), `save_document` (back to the same file, or a new path) and `close_document`. Every edit and read tool takes that `document` id. Paths are relative to the folder; anything outside it, through `..`, an absolute path or a symlink, is refused. Saving to a new path must keep the file type.

To embed it in your own process, `createMcpServer({ root, Handle })` from `nitro-xml/agent/mcp` returns `{ handle(message) }`, which answers one JSON-RPC message, and `serveStdio(server)` connects it to stdin and stdout.

## Outside the browser

`createAgentKit` also takes a wasm `Handle` from `nitro-xml/wasm`, so an agent can edit files on a server with the same tools:

```js
import { readFileSync, writeFileSync } from "node:fs";
import { initSync, Handle } from "nitro-xml/wasm";
import { createAgentKit } from "nitro-xml/agent";

initSync({ module: readFileSync(new URL(import.meta.resolve("nitro-xml/nitro_xml_wasm_bg.wasm"))) });
const h = new Handle(readFileSync("plan.docx"));
h.openDocument("plan.docx");
h.setReadOnly(false);
const kit = createAgentKit(h, { format: "docx" });
await kit.call("set_paragraph_text", { blockId: "p3", text: "Updated by the agent" });
writeFileSync("plan.docx", h.saveDocument());
```

## Versioning

`kit.version` is `1`. Tool names and argument names follow `applyEdit` and only grow; a rename or removal ships as a new kit version beside this one.
