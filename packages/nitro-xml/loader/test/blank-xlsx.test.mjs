// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { describe, it } from "node:test";
import { blankFile, blankWorkbook } from "../lazy/blank-xlsx.js";

const CHECK = `
import sys, zipfile, xml.dom.minidom as d
z = zipfile.ZipFile(sys.argv[1])
assert z.testzip() is None
for n in z.namelist(): d.parseString(z.read(n))
print(" ".join(z.namelist()))
`;

describe("New workbook", () => {
  it("is a zip others can read, with every part it names", () => {
    // Catches: a wrong checksum, size or offset (Excel then offers to repair the file), and a part that is not XML.
    const dir = mkdtempSync(join(tmpdir(), "nx-blank-"));
    try {
      const file = join(dir, "blank.xlsx");
      writeFileSync(file, blankWorkbook());
      const names = execFileSync("python3", ["-I", "-c", CHECK, file], { encoding: "utf8" }).trim().split(" ");
      assert.deepEqual(names, ["[Content_Types].xml", "_rels/.rels", "xl/workbook.xml", "xl/_rels/workbook.xml.rels", "xl/styles.xml", "xl/worksheets/sheet1.xml"]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });

  it("is named Book1, then Book2", () => {
    // Catches: two new workbooks saved over each other under one name.
    assert.deepEqual([blankFile().name, blankFile().name], ["Book1.xlsx", "Book2.xlsx"]);
  });
});
