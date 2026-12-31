// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { MANIFEST } from "../lazy/embedded/manifest.js";
import { PPTX_SPEC } from "../lazy/ribbon/color-menu.js";
import { DOCX_SPEC } from "../lazy/ribbon/color-spec-docx.js";

const pptxRibbon = readFileSync(
  fileURLToPath(new URL("../../../../rs/crates/nitro-xml-wasm/src/pptx_edit.rs", import.meta.url)),
  "utf8",
);
const docxRibbon = ["mod", "home", "insert", "layout", "table", "picture", "references", "design"]
  .map((name) => readFileSync(fileURLToPath(new URL(`../../../../rs/crates/nitro-xml-wasm/src/docx_ribbon/${name}.rs`, import.meta.url)), "utf8"))
  .concat(readFileSync(fileURLToPath(new URL("../../../../rs/crates/nitro-xml-wasm/src/docx_edit.rs", import.meta.url)), "utf8"))
  .join("\n");

const cmds = (format) => MANIFEST[format].groups.flatMap((g) => g.items).map((it) => it.c).filter(Boolean);

describe("embedded pptx and docx toolbars", () => {
  it("shows only commands the PowerPoint editor ribbon emits", () => {
    // Catches: an embedded PowerPoint button for a command the editor does not implement.
    const bound = cmds("pptx");
    assert.ok(bound.length >= 12);
    for (const id of bound) assert.ok(pptxRibbon.includes(`id: "${id}"`), `${id} is not on the pptx ribbon`);
    for (const id of ["file.save", "edit.undo", "edit.redo", "home.cut", "home.copy", "home.paste", "home.bold", "home.strikethrough", "home.double-strike", "home.small-caps", "home.caps", "home.font-size", "home.grow-font", "home.shrink-font", "home.font-color", "home.font-name", "home.indent", "home.outdent", "home.line-spacing", "home.subscript", "home.superscript", "home.shape-fill", "home.shape-outline", "home.shape-dash", "home.layout", "home.align-justify", "home.bullets", "home.numbering", "insert.slide", "insert.duplicate-slide", "insert.move-slide-up", "insert.move-slide-down", "insert.text-box", "insert.shape", "insert.picture", "home.duplicate", "home.delete", "home.bring-forward", "home.send-backward", "home.bring-to-front", "home.send-to-back", "home.group", "home.ungroup", "home.delete-slide", "insert.table", "table.insert-row", "table.delete-column", "table.delete"]) {
      assert.ok(bound.includes(id), `missing embedded pptx command ${id}`);
    }
  });

  it("lists the shape Align and Distribute commands with the mode toggles pressed-aware", () => {
    // Catches: the embedded PowerPoint toolbar dropping Align/Distribute, or mode buttons that cannot show the active mode.
    const items = MANIFEST.pptx.groups.flatMap((g) => g.items);
    for (const id of ["left", "center", "right", "top", "middle", "bottom"]) assert.ok(cmds("pptx").includes(`arrange.align-${id}`), id);
    for (const id of ["horizontal", "vertical"]) assert.ok(cmds("pptx").includes(`arrange.distribute-${id}`), id);
    for (const id of ["arrange.align-to-slide", "arrange.align-to-selection"]) assert.ok(items.find((it) => it.c === id)?.p, `${id} lacks a pressed state`);
    assert.ok(!cmds("docx").some((c) => c.startsWith("arrange.")));
  });

  it("shows only commands the Word editor ribbon emits", () => {
    // Catches: an embedded Word button for a slide command, or a table command the editor does not write.
    const bound = cmds("docx");
    assert.ok(bound.length >= 12);
    for (const id of bound) assert.ok(docxRibbon.includes(`("${id}", "`), `${id} is not on the docx ribbon`);
    for (const id of ["file.save", "edit.undo", "home.cut", "home.copy", "home.paste", "home.bold", "home.strikethrough", "home.highlight", "home.font-color", "home.font-name", "home.indent", "home.outdent", "home.line-spacing", "home.shading", "home.border-bottom", "home.border-top", "home.border-left", "home.border-right", "home.border-double", "home.border-dash", "home.border-dot", "home.landscape", "home.narrow-margins", "home.moderate-margins", "home.wide-margins", "home.page-a4", "home.page-legal", "home.page-break-before", "home.space-before", "home.space-after", "home.hanging-indent", "home.first-line", "home.indent-right", "home.outdent-right", "home.double-underline", "home.caps", "home.small-caps", "home.double-strike", "home.hidden", "home.expand-spacing", "home.condense-spacing", "home.scale-up", "home.scale-down", "home.grow-font", "home.shrink-font", "home.subscript", "home.superscript", "home.align-justify", "home.numbering", "home.bullets", "home.style-normal", "home.style-title", "home.style-heading-1", "home.style-heading-2", "home.style-heading-3", "insert.page-break", "insert.picture", "insert.table", "table.insert-row", "table.delete-row", "table.insert-column", "table.delete-column", "table.cell-text", "table.delete"]) {
      assert.ok(bound.includes(id), `missing embedded docx command ${id}`);
    }
    assert.ok(bound.includes("home.small-caps"));
    assert.ok(cmds("pptx").includes("home.small-caps"));
    assert.ok(!bound.includes("insert.slide"));
    assert.ok(!bound.includes("home.group"));
    assert.ok(!bound.includes("home.ungroup"));
    assert.ok(cmds("pptx").includes("home.caps"));
    assert.ok(cmds("pptx").includes("home.double-strike"));
    assert.ok(cmds("pptx").includes("home.shape-dash"));
    assert.ok(!bound.includes("home.shape-dash"));
    assert.ok(!cmds("pptx").includes("home.hidden"));
    assert.ok(!cmds("pptx").includes("home.border-bottom"));
    assert.ok(!cmds("pptx").includes("home.border-top"));
    assert.ok(!cmds("pptx").includes("home.border-left"));
    assert.ok(!cmds("pptx").includes("home.border-right"));
    assert.ok(!cmds("pptx").includes("home.border-double"));
    assert.ok(!cmds("pptx").includes("home.border-dash"));
    assert.ok(!cmds("pptx").includes("home.border-dot"));
    assert.ok(!cmds("pptx").includes("home.landscape"));
    assert.ok(!cmds("pptx").includes("home.narrow-margins"));
    assert.ok(!cmds("pptx").includes("home.moderate-margins"));
    assert.ok(!cmds("pptx").includes("home.wide-margins"));
    assert.ok(!cmds("pptx").includes("home.page-a4"));
    assert.ok(!cmds("pptx").includes("home.page-legal"));
    assert.ok(!cmds("pptx").includes("home.expand-spacing"));
    assert.ok(!cmds("pptx").includes("home.condense-spacing"));
    assert.ok(!cmds("pptx").includes("home.scale-up"));
    assert.ok(!cmds("pptx").includes("home.scale-down"));
    assert.ok(!cmds("pptx").includes("home.shading"));
    assert.ok(!cmds("pptx").includes("home.page-break-before"));
  });

  it("puts Word's everyday tools before the ones that fold into More", () => {
    // Catches: Bold sharing a group with forty rare commands, so no width can show it outside the More menu.
    const ids = MANIFEST.docx.groups.map((g) => g.id);
    assert.deepEqual(ids.slice(0, 6), ["File", "Clipboard", "Font", "Styles", "Lists", "Alignment"]);
    assert.equal(ids.at(-1), "View");
    for (const g of MANIFEST.docx.groups.slice(2, 6)) assert.ok(g.items.length <= 8, `${g.id} is too wide to stay on the bar`);
    for (const id of ["Table", "More font", "Paragraph", "Borders", "Page setup"]) assert.ok(ids.indexOf(id) > ids.indexOf("Editing"), `${id} folds after Find`);
  });

  it("opens a colour menu that knows the command of the button", () => {
    // Catches: Font color painting the text one fixed red with no way to choose, or a button that opens a kind of menu nobody defined.
    for (const [format, spec] of [["docx", DOCX_SPEC], ["pptx", PPTX_SPEC]]) {
      const picks = MANIFEST[format].groups.flatMap((g) => g.items).filter((it) => it.pick);
      assert.ok(picks.some((it) => it.c === "home.font-color"), format);
      for (const it of picks) assert.equal(spec.kinds[it.pick]?.cmd, it.c, `${format} ${it.c}`);
    }
  });

  it("keeps a shell Copy for a read-only Word or PowerPoint toolbar", () => {
    // Catches: read-only embedded Copy disappearing, so ArrowRight from Copy never reaches Find or Next.
    for (const format of ["docx", "pptx"]) {
      const items = MANIFEST[format].groups.find((g) => g.id === "Clipboard").items;
      assert.ok(items.some((it) => it.o === "copy" && it.v === 1), `${format} clipboard has no view-only Copy`);
      assert.ok(items.some((it) => it.c === "home.copy"));
    }
    const xlsx = MANIFEST.xlsx.groups.find((g) => g.id === "Clipboard").items;
    assert.ok(xlsx.some((it) => it.o === "copy" && !it.v));
  });
});
