// SPDX-License-Identifier: MIT
/**
 * Catches: #622 M1 Range open downloading the whole package (or mangling it) instead of fetching
 * only the zip directory, workbook parts and the first sheet; and silently dropping the full
 * download fallback / size guards when a server ignores Range or hides Content-Range.
 */
import { describe, it, before, after } from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import { deflateRawSync, crc32 } from "node:zlib";
import { randomBytes } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { openByRange, firstSheetPart, checkDirectoryLimits } from "../lazy/range-zip.js";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../../..");
const PKG_DIR = join(ROOT, "packages/nitro-xml/pkg");

function zip(parts) {
  const chunks = [], dir = [];
  let off = 0;
  for (const { name, data, stored, descriptor } of parts) {
    const nb = Buffer.from(name), raw = stored ? data : deflateRawSync(data);
    const method = stored ? 0 : 8, crc = crc32(data);
    const l = Buffer.alloc(30 + nb.length + 5);
    l.writeUInt32LE(0x04034b50, 0); l.writeUInt16LE(20, 4); l.writeUInt16LE(descriptor ? 8 : 0, 6);
    l.writeUInt16LE(method, 8);
    if (!descriptor) { l.writeUInt32LE(crc, 14); l.writeUInt32LE(raw.length, 18); l.writeUInt32LE(data.length, 22); }
    l.writeUInt16LE(nb.length, 26); l.writeUInt16LE(5, 28); nb.copy(l, 30); // 5 bytes of local extra
    const dd = descriptor ? Buffer.alloc(16) : Buffer.alloc(0);
    if (descriptor) { dd.writeUInt32LE(0x08074b50, 0); dd.writeUInt32LE(crc, 4); dd.writeUInt32LE(raw.length, 8); dd.writeUInt32LE(data.length, 12); }
    const c = Buffer.alloc(46 + nb.length);
    c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt16LE(descriptor ? 8 : 0, 8);
    c.writeUInt16LE(method, 10); c.writeUInt32LE(crc, 16); c.writeUInt32LE(raw.length, 20); c.writeUInt32LE(data.length, 24);
    c.writeUInt16LE(nb.length, 28); c.writeUInt32LE(off, 42); nb.copy(c, 46);
    chunks.push(l, raw, dd); dir.push(c);
    off += l.length + raw.length + dd.length;
  }
  const d = Buffer.concat(dir), e = Buffer.alloc(22);
  e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(parts.length, 8); e.writeUInt16LE(parts.length, 10);
  e.writeUInt32LE(d.length, 12); e.writeUInt32LE(off, 16);
  return Buffer.concat([...chunks, d, e]);
}

const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"';
const sheetXml = (v) => `<?xml version="1.0"?><worksheet ${NS}><sheetData><row r="1"><c r="A1"><v>${v}</v></c></row></sheetData></worksheet>`;
// Sheets 2 and 3 carry incompressible padding in a trailing comment so they dominate the file size.
const padded = (v) => Buffer.concat([Buffer.from(sheetXml(v).replace("</worksheet>", "<!--")), Buffer.from(randomBytes(1_500_000).toString("base64")), Buffer.from("--></worksheet>")]);
const WB = `<?xml version="1.0"?><workbook ${NS}><bookViews><workbookView activeTab="1"/></bookViews><sheets><sheet name="A" sheetId="1" r:id="rId1"/><sheet name="B" sheetId="2" r:id="rId2"/><sheet name="C" sheetId="3" r:id="rId3"/></sheets></workbook>`;
const RELS = `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">${[1, 2, 3].map((i) => `<Relationship Id="rId${i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet${i}.xml"/>`).join("")}</Relationships>`;
const CT = `<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>${[1, 2, 3].map((i) => `<Override PartName="/xl/worksheets/sheet${i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>`).join("")}</Types>`;
const ROOT_RELS = `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`;
const B = (s) => Buffer.from(s);
const XLSX = zip([
  { name: "[Content_Types].xml", data: B(CT) },
  { name: "_rels/.rels", data: B(ROOT_RELS) },
  { name: "xl/workbook.xml", data: B(WB), descriptor: true },
  { name: "xl/_rels/workbook.xml.rels", data: B(RELS) },
  { name: "xl/worksheets/sheet1.xml", data: padded(1) },
  { name: "xl/worksheets/sheet2.xml", data: B(sheetXml(2)) },
  { name: "xl/worksheets/sheet3.xml", data: padded(3) },
]);

let server, base;
const seen = [];
let mode = "range";
before(async () => {
  server = http.createServer((req, res) => {
    const range = req.headers.range;
    seen.push(range || "full");
    const m = range && /^bytes=(\d*)-(\d*)$/.exec(range);
    if (mode === "ignore" || !m) { res.writeHead(200, { "content-length": XLSX.length }); return res.end(XLSX); }
    let s = m[1] === "" ? XLSX.length - +m[2] : +m[1];
    const e = m[1] === "" ? XLSX.length - 1 : Math.min(+m[2], XLSX.length - 1);
    s = Math.max(0, s);
    const h = { "content-length": e - s + 1 };
    if (mode !== "hidden") h["content-range"] = `bytes ${s}-${e}/${XLSX.length}`;
    res.writeHead(206, h);
    res.end(XLSX.subarray(s, e + 1));
  }).listen(0);
  await new Promise((r) => server.once("listening", r));
  base = `http://127.0.0.1:${server.address().port}/book.xlsx`;
});
after(() => server.close());

describe("range-zip open (#622 M1)", () => {
  it("fetches only the directory, workbook parts and the active sheet", async () => {
    mode = "range"; seen.length = 0;
    const r = await openByRange(base);
    assert.equal(r.kind, "range");
    assert.equal(r.total, XLSX.length);
    assert.ok(XLSX.length > 800_000);
    assert.ok(r.fetched < XLSX.length * 0.1, `fetched ${r.fetched} of ${XLSX.length}`);
    assert.ok(!seen.includes("full"));
    assert.equal(r.skippedParts, 2);
  });

  it("reduced zip is a valid package the engine opens (descriptor entry included)", async () => {
    mode = "range";
    const r = await openByRange(base);
    const v = new DataView(r.bytes.buffer, r.bytes.byteOffset);
    const eo = r.bytes.length - 22;
    assert.equal(v.getUint32(eo, true), 0x06054b50);
    assert.equal(v.getUint16(eo + 10, true), r.keptParts);
    // Engine opens it and sees the active sheet (needs the built wasm package).
    if (!existsSync(join(PKG_DIR, "nitro_xml_wasm_bg.wasm"))) return;
    const { initSync, Handle } = await import(join(PKG_DIR, "nitro_xml_wasm.js"));
    initSync({ module: readFileSync(join(PKG_DIR, "nitro_xml_wasm_bg.wasm")) });
    const h = new Handle(new Uint8Array(r.bytes));
    h.openDocument("book.xlsx");
    h.free();
  });

  it("falls back to the full download when the server ignores Range", async () => {
    mode = "ignore";
    const r = await openByRange(base);
    assert.equal(r.kind, "full");
    assert.deepEqual(Buffer.from(await r.response.arrayBuffer()), XLSX);
  });

  it("falls back when Content-Range is hidden (CORS)", async () => {
    mode = "hidden";
    const r = await openByRange(base);
    assert.equal(r.kind, "full");
    assert.deepEqual(Buffer.from(await r.response.arrayBuffer()), XLSX);
  });

  it("picks the activeTab sheet from workbook rels", () => {
    assert.equal(firstSheetPart(WB, RELS), "xl/worksheets/sheet2.xml");
    assert.equal(firstSheetPart(WB.replace(' activeTab="1"', ""), RELS), "xl/worksheets/sheet1.xml");
  });

  it("zip-bomb, ratio and part-size guards still trip on the full directory", () => {
    const e = (size, comp, name = "xl/a.bin") => ({ name, size, comp });
    assert.throws(() => checkDirectoryLimits([e(201 * 2 ** 20, 2 ** 20 * 201)]), { code: "part_too_large" });
    assert.throws(() => checkDirectoryLimits([e(160 * 2 ** 20, 1000), e(160 * 2 ** 20, 2 ** 30 / 1000, "b")]), { code: "compression_ratio" });
    assert.throws(() => checkDirectoryLimits([e(150 * 2 ** 20, 2 ** 20), e(150 * 2 ** 20, 2 ** 20, "b"), e(1 * 2 ** 20 + 1, 2 ** 20, "c")]), { code: "total_too_large" });
    assert.throws(() => checkDirectoryLimits(Array.from({ length: 10001 }, (_, i) => e(1, 1, "p" + i))), { code: "too_many_parts" });
  });
});
