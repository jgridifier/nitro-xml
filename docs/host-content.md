<!-- SPDX-License-Identifier: MIT -->
# Reading a document as data: `getContent()` and `getRange()`

Host apps (and agents) can read what is in an open document without unzipping the OOXML
themselves. Both calls are read-only: they never change the selection, focus, scroll position
or dirty state, they work in read-only and edit mode, and they include unsaved edits. Output is
plain JSON, versioned by `schema: 1`, typed in `packages/nitro-xml/loader/index.d.ts`. Ids match
the ones `getSelection()` reports.

| Call | Elements | Returns |
|---|---|---|
| `getContent(opts?)` | all three | docx: `title`, `outline[]`, `blocks[]` (paragraph, table, image); pptx: `slides[]` with `title`, `shapes[]` (every top-level shape in z-order, pictures included, each with `frame`), `notes`; xlsx: `sheets[]` with `usedRange` and, once the workbook can be edited, `charts[]` (`id`, type, title, source range) and `pivotTables[]`. With `{ formatting: true }`, docx paragraphs add `align` and `runs[]` (text with its own bold, italic, size, colour) and pptx shapes add `fill`, `line` and `paragraphs[]` of runs as painted (sizes in points) |
| `getEditList()` | `<nitro-docx>` | `edits[]`: what changed since open, each naming its paragraph by stable `paraId` (`insert`, `setText`, `format`, `move`, `delete`); see [co-editing](co-editing.md#word-paragraph-ids-that-survive-a-save) |
| `getRange(address, opts?)` | `<nitro-xlsx>` | `values`, and with `{ formulas: true, formats: true }` the formulas and number-format codes; with `{ styles: true }` a `styles` grid of indexes into `styleTable` (entry 0 is the workbook default), each entry in the shape `applyStyle` takes as `patch` |

`getContent({ offset, limit })` pages docx blocks and pptx slides (`truncated`, `nextOffset`).
`getRange` reads at most 50,000 cells per call (`truncated`, `nextRange`) and loads only the
requested window, not the whole sheet.

## Errors

Failures reject with a `NitroError` (`error.name === "NitroError"`, `error.code`). Nothing resolves
empty.

| Code | When |
|---|---|
| `no_document` | the element has no loaded document |
| `unsupported` | `getRange()` on docx or pptx |
| `bad_range` | empty address, unknown sheet, malformed range |
| `bad_argument` | negative or fractional `offset` / `limit` |
| `open_failed` | the document could not be read |

Before the first load the methods do not exist on the element; the React, Vue, Svelte and Angular
handles reject with `NITRO_NOT_READY` until the element is ready.

## Examples

Each snippet is a complete page; serve it next to the `nitro-xml` package.

### docx

```html
<nitro-docx id="doc"></nitro-docx>
<script type="module">
  import { initCore, defineNitroDocx } from "./nitro-xml/loader/index.js";
  await initCore();
  defineNitroDocx();
  const el = document.getElementById("doc");
  await el.loadUrl("./report.docx");
  const doc = await el.getContent();
  console.log(doc.title, doc.outline.map((h) => `${"  ".repeat(h.level)}${h.text}`).join("\n"));
  console.log(doc.blocks.filter((b) => b.type === "paragraph").map((b) => b.text).join("\n"));
</script>
```

### pptx

```html
<nitro-pptx id="deck"></nitro-pptx>
<script type="module">
  import { initCore, defineNitroPptx } from "./nitro-xml/loader/index.js";
  await initCore();
  defineNitroPptx();
  const el = document.getElementById("deck");
  await el.loadUrl("./deck.pptx");
  const deck = await el.getContent();
  for (const slide of deck.slides) {
    console.log(slide.index + 1, slide.title, slide.shapes.map((s) => s.text), slide.notes);
  }
</script>
```

### xlsx

```html
<nitro-xlsx id="book"></nitro-xlsx>
<script type="module">
  import { initCore, defineNitroXlsx } from "./nitro-xml/loader/index.js";
  await initCore();
  defineNitroXlsx();
  const el = document.getElementById("book");
  await el.loadUrl("./sales.xlsx");
  const { sheets } = await el.getContent();
  console.log(sheets); // [{ name, index, hidden, usedRange, charts, pivotTables }]
  // Page through a big range; each call reads at most 50,000 cells.
  let address = `${sheets[0].name}!${sheets[0].usedRange}`;
  while (address) {
    const r = await el.getRange(address, { formulas: true, formats: true });
    console.log(r.range, r.values.length, "rows");
    address = r.nextRange;
  }
  try {
    await el.getRange("Missing!A1");
  } catch (e) {
    console.log(e.name, e.code); // NitroError bad_range
  }
</script>
```

### Reading unsaved edits

```js
await el.document.applyEdit(JSON.stringify({ command: "setCellInput", sheet: 0, row: 0, col: 0, text: "Total" }));
const { values } = await el.getRange("Sheet1!A1");
console.log(values[0][0]); // "Total", before any save
```

Framework wrappers expose the same two methods on their handle (`ref.current.getContent()` in
React, a template ref in Vue, `bind:this` in Svelte, the component instance in Angular); see
`packages/nitro-xml/wrapper-contract.json`.
