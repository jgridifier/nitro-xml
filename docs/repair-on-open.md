# Repair on open

Office, given a file with unreadable content, says "We found a problem with some content ... Do you want us to
try to recover as much as we can?" and then opens what it could read. Nitro XML does the same, without the
question: it opens what it can, says what it could not read, and saves a valid file without the damage.

A repair is never silent. Every one produces a note `{code: "repaired", part, what, detail}` where `what` is

- `dropped`: the content was removed (an unreadable part, a relationship to a missing part, an element that used it);
- `defaulted`: an invalid value was replaced by its default (an unknown `w:jc`, `<c t="bogus">`, a sheet `state`);
- `truncated`: only the readable beginning of a damaged part was kept (the well-formed prefix, with the open
  elements closed, as Office does).

Notes go through `nitro_xml_opc::opc::repair::note`, a sink next to the hostile-file limit notes. The wasm
boundary drains both after the open into diagnostics `warnings` (code `repaired`) and `repairs`.

## Fatal and recoverable

| Case | Decision |
| --- | --- |
| Main document part unreadable or not XML (`xl/workbook.xml`, `word/document.xml`, `ppt/presentation.xml`), or the package's `officeDocument` relationship points nowhere | **Fatal.** Refused with a named error (`missing_part`, `parse`), as before. |
| Main part cut off | **Recoverable.** The readable prefix opens, noted `truncated`. |
| A worksheet, slide, styles, theme, master, layout, comments, header or footer, chart, picture, drawing, shared strings or metadata part that is cut off, garbled or missing | **Recoverable.** Prefix kept (`truncated`), or the part is dropped and the sheet or slide is shown empty (`dropped`). |
| A relationship whose target part is missing | **Recoverable.** The relationship is removed, and so is every element that used it (`dropped`). A missing worksheet or slide is the exception: an empty one takes its place (`defaulted`), so the sheet and slide positions stay as they were. |
| An enumerated attribute with an invalid value | **Recoverable.** The attribute is removed so the default applies (`defaulted`). |
| A DTD, entity declaration or nesting bomb | **Refused by the parser, as the hostile-file policy says.** In a main part or slide the open is refused with the named `dtd` or `depth` error. In an optional part the loader notes that it fell back to defaults, and saving drops the part. |
| Zip safety limits (`part_too_large`, `compression_ratio`, ...) | **Never a repair.** The file is refused with the named code. |

Relationships to `printerSettings`, `thumbnail`, `customXml` and the document-property parts are not reported when
they dangle: Office opens such files without complaint and nothing is shown from them.

## Where the repairs happen

- Every XML part read through `Package::text` / `take_text` is checked once (`repair::vet_text`): the tree parser for
  parts up to 1 MiB, an allocation-free scan above that. A damaged part becomes its recovered prefix, or is dropped.
  A deflate stream that fails part-way keeps the bytes inflated before the failure. This one place covers every
  format, and replaces `.expect("styles xml")` panics in the docx loaders.
- `Package::rels` removes relationships whose internal target is not in the package, with a note.
- Parts streamed instead of read whole (worksheets, shared strings, the docx body prefix) note a stream that failed or
  a worksheet that ends before `</worksheet>`.
- The loaders that used to default silently now note: worksheet shell parse failures, cell types, `sheet@state`,
  `w:jc`, pptx `a:pPr@algn` and `a:bodyPr@anchor` (tree walk, `repair::note_invalid_enums`), unreadable pictures and
  charts, slides, layouts, masters and themes that cannot be read, `sldId` and header/footer references without a
  relationship.

## Saving after a repair

`repair::repair_package(bytes)` reads every XML part, recovers or drops the damaged ones (an unreadable worksheet or
slide is replaced by an empty one so the others keep their place), removes dangling relationships and the elements
that used them, resets invalid enum values from `ENUM_RULES`, drops content-type overrides for parts that are gone,
and rewrites the zip. Parts that were fine are copied byte for byte.

- When the open noted anything, the wasm `Handle` runs `repair_package` once and **opens the repaired package**, so
  what is on screen is what saving writes. `takePackageBytes` and `save()` return the repaired bytes.
- Damage found after the open (a sheet scrolled into view, a slide visited) triggers one scan of the whole package;
  the new notes are shown and `saveDocument` rewrites the package at save time.
- Binary parts (images, embeddings) are not scanned when saving; an image that cannot be inflated is noted when the
  viewer reads it, and the file keeps it.

## The document is dirty after a repair

When saving would write different bytes than were opened, the element marks the document dirty (`nitro-change`,
`dirty === true`). This matches Office: a file it repaired opens as "[Repaired]" and prompts to save on close,
because saving changes it. A repair that changes no bytes (a note about a value the viewer defaulted while the
package stays as it was) does not mark it dirty.

## Host and UI

- `nitro-repaired` (`{notes: NitroRepairNote[]}`) fires once after open when there are notes. A part that is only
  read later can add notes: the event fires again with just the new ones.
- The shell chrome shows Office's yellow message bar (`part="repair-notice"`, `role="status"`, tokens `--nx-warn-bg`
  and `--nx-warn-border` with fallbacks): "This file was repaired. Some content couldn't be read.", a Details button
  (`aria-expanded`) that lists the parts and what happened, and a Dismiss button. A later repair shows it again.
- The notice is rendered by the Rust shell chrome; the only JavaScript is the lazy `lazy/repair-event.js`, so the
  eager loader budget is unchanged.

## Limits

- A damaged part that is never read (a sheet the user never opens) is found when something reads it, or by the one
  scan after the first late note. Opening and saving a file whose only damage sits in an unread sheet changes nothing.
- Every XML part gets one allocation-free scan on open (well-formedness, depth, entity references, DTD), not a second
  tree parse. It does not see an unbound namespace prefix or a duplicate attribute; those fail in the loader's own
  parse, which notes the fallback where it has a default (docx optional parts) and otherwise refuses the open.
- A missing sheet or slide part is replaced by an empty one rather than removed, which is what keeps `localSheetId`,
  `activeTab`, pivot caches and custom shows pointing at the right sheet or slide.
