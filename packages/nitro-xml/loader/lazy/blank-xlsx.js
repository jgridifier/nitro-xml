// SPDX-License-Identifier: MIT
/**
 * File > New workbook (#1466): the bytes of an empty workbook with one sheet, and `file.new` for a host without the full
 * ribbon. The full ribbon hands the file to the host like one the user picked, so the host's own "leave without saving?"
 * applies; here the element asks.
 */
import { openDialog } from "./xlsx-dialog-kit.js";

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const OOXML = "http://schemas.openxmlformats.org";
const MAIN = `xmlns="${OOXML}/spreadsheetml/2006/main"`;
const REL = `${OOXML}/officeDocument/2006/relationships`;
const RELS = `${XML}<Relationships xmlns="${OOXML}/package/2006/relationships">`;
const CT = "application/vnd.openxmlformats-officedocument.spreadsheetml";
const PARTS = [
  ["[Content_Types].xml", `${XML}<Types xmlns="${OOXML}/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
  ["_rels/.rels", `${RELS}<Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
  ["xl/workbook.xml", `${XML}<workbook ${MAIN} xmlns:r="${REL}"><bookViews><workbookView/></bookViews><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>`],
  ["xl/_rels/workbook.xml.rels", `${RELS}<Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
  [
    "xl/styles.xml",
    `${XML}<styleSheet ${MAIN}><fonts count="1"><font><sz val="11"/><color rgb="FF000000"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>`,
  ],
  ["xl/worksheets/sheet1.xml", `${XML}<worksheet ${MAIN}><sheetViews><sheetView tabSelected="1" workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/><sheetData/><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>`],
];

const crc32 = (bytes) => {
  let c = ~0;
  for (const b of bytes) {
    c ^= b;
    for (let k = 0; k < 8; k++) c = (c >>> 1) ^ (c & 1 ? 0xedb88320 : 0);
  }
  return ~c >>> 0;
};

/** An empty workbook as file bytes: a zip whose parts are stored as they are. */
export function blankWorkbook() {
  const enc = new TextEncoder();
  const [files, index] = [[], []];
  let at = 0;
  const record = (sig, size, fields) => {
    const v = new DataView(new ArrayBuffer(size));
    v.setUint32(0, sig, true);
    for (const [pos, width, n] of fields) width === 4 ? v.setUint32(pos, n, true) : v.setUint16(pos, n, true);
    return new Uint8Array(v.buffer);
  };
  for (const [name, text] of PARTS) {
    const [n, data] = [enc.encode(name), enc.encode(text)];
    // The 26 bytes both headers share: version, flags, method, 1 January 1980, checksum, sizes, name length.
    const shared = (o) => [[o, 2, 20], [o + 8, 2, 0x21], [o + 10, 4, crc32(data)], [o + 14, 4, data.length], [o + 18, 4, data.length], [o + 22, 2, n.length]];
    const local = record(0x04034b50, 30, shared(4));
    index.push(record(0x02014b50, 46, [[4, 2, 20], ...shared(6), [42, 4, at]]), n);
    files.push(local, n, data);
    at += local.length + n.length + data.length;
  }
  const size = index.reduce((s, b) => s + b.length, 0);
  const all = [...files, ...index, record(0x06054b50, 22, [[8, 2, PARTS.length], [10, 2, PARTS.length], [12, 4, size], [16, 4, at]])];
  const out = new Uint8Array(at + size + 22);
  let pos = 0;
  for (const b of all) {
    out.set(b, pos);
    pos += b.length;
  }
  return out;
}

let made = 0;
/** The next new workbook as a file, named as Excel names them: Book1, Book2 and so on. */
export const blankFile = () => new File([blankWorkbook()], `Book${++made}.xlsx`, { type: `${CT}.sheet` });

/** `file.new` on the element itself: unsaved changes are asked about first. */
export async function open(el) {
  if (el.dirty) {
    const { dlg, done } = openDialog(el, {
      testid: "new-workbook",
      title: "New workbook",
      html: `<p style="margin:0">This workbook has changes that aren't saved. Start a new one without them?</p>
<div class="foot"><button type="button" class="ok" data-testid="new-workbook-cancel">Keep editing</button><button type="button" data-testid="new-workbook-discard">Don't save</button></div>`,
    });
    dlg.style.width = "min(380px,calc(100vw - 24px))";
    let go = false;
    dlg.querySelector("[data-testid=new-workbook-cancel]").addEventListener("click", () => dlg.close());
    dlg.querySelector("[data-testid=new-workbook-discard]").addEventListener("click", () => {
      go = true;
      dlg.close();
    });
    await done;
    if (!go) return;
  }
  await el.loadFile(blankFile());
}
