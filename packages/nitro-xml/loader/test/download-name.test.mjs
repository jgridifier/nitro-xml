// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { initSync, saveMetadata } from "../../pkg/nitro_xml_wasm.js";
initSync({ module: readFileSync(new URL("../../pkg/nitro_xml_wasm_bg.wasm", import.meta.url)) });
const metadata = (name, tag) => JSON.parse(saveMetadata(name, tag));

describe("Save metadata (#600, #756)", () => {
  it("retains names and format-specific defaults", () => {
    // Catches: unnamed Word/PowerPoint downloads being named workbook.xlsx.
    for (const ext of ["docx", "xlsx", "pptx"]) {
      assert.equal(metadata("", "nitro-" + ext).name, "document." + ext);
      assert.equal(metadata("report." + ext, "nitro-" + ext).name, "report." + ext);
    }
  });
  it("preserves macro and template MIME types independently of download override names", () => {
    // Catches: macro/template files being labelled as ordinary documents or generic bytes.
    const types = {
      docm: "application/vnd.ms-word.document.macroEnabled.12",
      dotm: "application/vnd.ms-word.template.macroEnabled.12",
      dotx: "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
      xlsm: "application/vnd.ms-excel.sheet.macroEnabled.12",
      xltm: "application/vnd.ms-excel.template.macroEnabled.12",
      xltx: "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
      pptm: "application/vnd.ms-powerpoint.presentation.macroEnabled.12",
      potm: "application/vnd.ms-powerpoint.template.macroEnabled.12",
      potx: "application/vnd.openxmlformats-officedocument.presentationml.template",
    };
    for (const [ext, type] of Object.entries(types)) {
      const name = "Résumé." + ext.toUpperCase();
      assert.deepEqual(metadata(name, ""), { name, type });
    }
    assert.throws(() => metadata("unknown.zip", ""), e => e.code === "unsupported_format");
  });
});
