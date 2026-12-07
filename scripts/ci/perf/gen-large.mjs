#!/usr/bin/env node
// SPDX-License-Identifier: MIT
/**
 * Deterministic generators for the large-file perf track (tests/perf/large-files.mjs).
 *
 *   node scripts/ci/perf/gen-large.mjs <out-dir> [--size smoke|full] [--only id,id]
 *
 * Writes into <out-dir> at run time; nothing generated is committed. Same size => byte-identical output
 * (seeded PRNG, fixed zip timestamps, no wall-clock input). Ids and what they model:
 *
 *   docx-book      a long report: Heading 1/2, body paragraphs with bold/italic runs, bulleted and numbered lists,
 *                  7x4 tables with a shaded header row, inline PNG figures with captions, header and page-number footer.
 *                  full = about 300 pages (170 sections lay out to 408 pages in the viewer; see the PR for the 400-page run).
 *   xlsx-100kx20   one sheet, 100,000 rows x 20 columns: ids, shared strings, dates, decimals, percentages, and
 *                  three formula columns with cached values (SUM, product, IF); frozen header row, widths.
 *   xlsx-50sheets  50 sheets of 3,000 rows x 12 columns (values and formulas), one shared string table.
 *   xlsx-1m        one sheet of 1,000,000 values (100,000 rows x 10 columns), no formulas.
 *   pptx-200       200 slides cycling text + picture, table, bar/line/pie chart (cached values), text + two
 *                  pictures; title and content placeholders from one master and two layouts.
 *
 * `smoke` is about a tenth of that, for the PR gate job.
 */
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { deflateRawSync, deflateSync, crc32 } from 'node:zlib';

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS_R = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const NS_PKG_REL = 'http://schemas.openxmlformats.org/package/2006/relationships';
const NS_CT = 'http://schemas.openxmlformats.org/package/2006/content-types';
const NS_A = 'http://schemas.openxmlformats.org/drawingml/2006/main';
const NS_P = 'http://schemas.openxmlformats.org/presentationml/2006/main';
const NS_C = 'http://schemas.openxmlformats.org/drawingml/2006/chart';
const NS_W = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
const NS_S = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main';
const REL = (t) => `${NS_R}/${t}`;

export const SIZES = {
  smoke: { docxSections: 25, xlsxRows: 10000, sheets: 50, sheetRows: 200, mRows: 10000, slides: 40 },
  // Section counts are calibrated so the docx lays out to about 300 pages; see tests/perf/large-files.mjs (pages metric).
  full: { docxSections: 125, xlsxRows: 100000, sheets: 50, sheetRows: 3000, mRows: 100000, slides: 200 },
};

// ---- deterministic helpers -------------------------------------------------------------------
export function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const pick = (r, xs) => xs[Math.floor(r() * xs.length)];
const esc = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

// Lowercase only (plus capitalised sentence starts): the harness types an uppercase marker 'Z' and counts it.
const VOCAB = ('system market account report window analysis customer schedule revenue forecast project quarter budget ' +
  'supplier contract delivery policy review growth region product service safety quality training process target ' +
  'operation platform security network storage metric baseline outcome strategy resource portfolio inventory ' +
  'compliance incident approval milestone dependency risk change capacity release feature design standard ' +
  'partner channel pricing margin cost income asset balance transfer invoice payment ledger audit finance ' +
  'department manager engineer analyst director committee board meeting agenda summary appendix section figure').split(' ');
const words = (r, n) => Array.from({ length: n }, () => pick(r, VOCAB));
const sentence = (r, n) => {
  const w = words(r, n);
  return w[0][0].toUpperCase() + w[0].slice(1) + ' ' + w.slice(1).join(' ') + '.';
};
const paragraph = (r, sentences) => Array.from({ length: sentences }, () => sentence(r, 8 + Math.floor(r() * 10))).join(' ');

// ---- zip writer (deflate, fixed timestamp) ----------------------------------------------------
function zip(parts) {
  const files = [];
  const chunks = [];
  let off = 0;
  const push = (b) => { chunks.push(b); off += b.length; };
  for (const [name, data] of parts) {
    const raw = Buffer.isBuffer(data) ? data : Buffer.from(data, 'utf8');
    const stored = /\.(png)$/.test(name);
    const body = stored ? raw : deflateRawSync(raw, { level: 6 });
    const nm = Buffer.from(name);
    const crc = crc32(raw);
    const h = Buffer.alloc(30);
    h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt16LE(0x0800, 6);
    h.writeUInt16LE(stored ? 0 : 8, 8); h.writeUInt16LE(0, 10); h.writeUInt16LE(0x21, 12); // 1980-01-01 00:00
    h.writeUInt32LE(crc, 14); h.writeUInt32LE(body.length, 18); h.writeUInt32LE(raw.length, 22);
    h.writeUInt16LE(nm.length, 26);
    files.push({ nm, crc, csize: body.length, usize: raw.length, method: stored ? 0 : 8, off });
    push(h); push(nm); push(body);
  }
  const cdStart = off;
  for (const f of files) {
    const c = Buffer.alloc(46);
    c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt16LE(0x0800, 8);
    c.writeUInt16LE(f.method, 10); c.writeUInt16LE(0, 12); c.writeUInt16LE(0x21, 14);
    c.writeUInt32LE(f.crc, 16); c.writeUInt32LE(f.csize, 20); c.writeUInt32LE(f.usize, 24);
    c.writeUInt16LE(f.nm.length, 28); c.writeUInt32LE(f.off, 42);
    push(c); push(f.nm);
  }
  const e = Buffer.alloc(22);
  e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(files.length, 8); e.writeUInt16LE(files.length, 10);
  e.writeUInt32LE(off - cdStart, 12); e.writeUInt32LE(cdStart, 16);
  push(e);
  return Buffer.concat(chunks);
}

const contentTypes = (defaults, overrides) =>
  `${XML}<Types xmlns="${NS_CT}">` +
  defaults.map(([e, t]) => `<Default Extension="${e}" ContentType="${t}"/>`).join('') +
  overrides.map(([p, t]) => `<Override PartName="${p}" ContentType="${t}"/>`).join('') + '</Types>';
const rels = (items) =>
  `${XML}<Relationships xmlns="${NS_PKG_REL}">` +
  items.map(([id, type, target]) => `<Relationship Id="${id}" Type="${type}" Target="${target}"/>`).join('') + '</Relationships>';
const DEF_XML = ['xml', 'application/xml'];
const DEF_RELS = ['rels', 'application/vnd.openxmlformats-package.relationships+xml'];
const DEF_PNG = ['png', 'image/png'];
const CT_CORE = '/docProps/core.xml', CT_APP = '/docProps/app.xml';
const OV_CORE = [CT_CORE, 'application/vnd.openxmlformats-package.core-properties+xml'];
const OV_APP = [CT_APP, 'application/vnd.openxmlformats-officedocument.extended-properties+xml'];
const core = (title) =>
  `${XML}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" ` +
  'xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" ' +
  'xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">' +
  `<dc:title>${esc(title)}</dc:title><dc:creator>nitro-xml perf generator</dc:creator>` +
  '<dcterms:created xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:created>' +
  '<dcterms:modified xsi:type="dcterms:W3CDTF">2024-01-01T00:00:00Z</dcterms:modified></cp:coreProperties>';
const app = (application, extra = '') =>
  `${XML}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties">` +
  `<Application>${application}</Application>${extra}</Properties>`;
const rootRels = (main) => rels([
  ['rId1', REL('officeDocument'), main],
  ['rId2', 'http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties', 'docProps/core.xml'],
  ['rId3', REL('extended-properties'), 'docProps/app.xml'],
]);

// ---- PNG (smooth gradient plus a few shapes and mild noise; deflated, ~20-40 KB) ---------------
function png(w, h, seed) {
  const r = rng(seed);
  const hue = [r() * 255, r() * 255, r() * 255];
  const cx = r() * w, cy = r() * h, rad = 20 + r() * 60;
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) {
    const row = y * (w * 3 + 1);
    raw[row] = 0;
    for (let x = 0; x < w; x++) {
      const inC = (x - cx) ** 2 + (y - cy) ** 2 < rad * rad;
      for (let c = 0; c < 3; c++) {
        let v = (hue[c] + (x * (c + 1) + y * (3 - c)) * 0.4) % 256;
        if (inC) v = 255 - v;
        raw[row + 1 + x * 3 + c] = (v + ((r() * 24) | 0)) & 255;
      }
    }
  }
  const chunk = (type, data) => {
    const b = Buffer.alloc(12 + data.length);
    b.writeUInt32BE(data.length, 0); b.write(type, 4, 'latin1'); data.copy(b, 8);
    b.writeUInt32BE(crc32(b.subarray(4, 8 + data.length)), 8 + data.length);
    return b;
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 2;
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}

// ---- xlsx --------------------------------------------------------------------------------------
const colName = (i) => { let s = ''; for (let n = i + 1; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + ((n - 1) % 26)) + s; return s; };
const num = (x) => String(+x.toFixed(4));

// cellXfs indices (see stylesXml): 0 normal, 1 header, 2 date, 3 0.00, 4 currency, 5 percent, 6 integer with separator
const COLS_20 = ['id', 'name', 'cat', 'date', 'amt', 'amt', 'amt', 'amt', 'amt', 'amt', 'qty', 'pct', 'name', 'amt', 'amt', 'amt', 'pct', 'mul', 'sum', 'flag'];
const COLS_12 = ['id', 'name', 'cat', 'date', 'amt', 'amt', 'amt', 'qty', 'pct', 'mul', 'sum', 'flag'];
const COLS_10 = ['id', 'name', 'cat', 'date', 'amt', 'amt', 'qty', 'pct', 'name', 'amt'];
const HEADERS = { id: 'Id', name: 'Name', cat: 'Category', date: 'Date', amt: 'Amount', qty: 'Quantity', pct: 'Share', mul: 'Total', sum: 'Sum', flag: 'Band' };
const CATS = ['Hardware', 'Software', 'Services', 'Travel', 'Training', 'Licences', 'Facilities', 'Marketing', 'Legal', 'Research', 'Support', 'Logistics'];

function stylesXml() {
  return `${XML}<styleSheet xmlns="${NS_S}">` +
    '<numFmts count="1"><numFmt numFmtId="164" formatCode="&quot;$&quot;#,##0.00"/></numFmts>' +
    '<fonts count="2"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font>' +
    '<font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Calibri"/><family val="2"/></font></fonts>' +
    '<fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill>' +
    '<fill><patternFill patternType="solid"><fgColor rgb="FF1F4E79"/><bgColor indexed="64"/></patternFill></fill></fills>' +
    '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>' +
    '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>' +
    '<cellXfs count="7"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>' +
    '<xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1"/>' +
    '<xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>' +
    '<xf numFmtId="2" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>' +
    '<xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>' +
    '<xf numFmtId="10" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>' +
    '<xf numFmtId="3" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs>' +
    '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>';
}

/** Shared string table builder: index by text. */
function sst() {
  const list = [], idx = new Map();
  let refs = 0;
  return {
    id(s) { refs++; let i = idx.get(s); if (i === undefined) { i = list.length; idx.set(s, i); list.push(s); } return i; },
    xml() {
      return `${XML}<sst xmlns="${NS_S}" count="${refs}" uniqueCount="${list.length}">` +
        list.map((s) => `<si><t xml:space="preserve">${esc(s)}</t></si>`).join('') + '</sst>';
    },
  };
}

function sheetXml(cols, rows, seed, S, poolSize) {
  const r = rng(seed);
  const names = Array.from({ length: poolSize }, () => `${pick(r, VOCAB)} ${pick(r, VOCAB)}`.replace(/^./, (c) => c.toUpperCase()));
  const parts = [];
  const last = `${colName(cols.length - 1)}${rows + 1}`;
  parts.push(`${XML}<worksheet xmlns="${NS_S}" xmlns:r="${NS_R}"><dimension ref="A1:${last}"/>` +
    '<sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>' +
    '<selection pane="bottomLeft" activeCell="A2" sqref="A2"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="15"/>' +
    `<cols>${cols.map((c, i) => `<col min="${i + 1}" max="${i + 1}" width="${c === 'name' ? 24 : c === 'cat' ? 14 : 12}" customWidth="1"/>`).join('')}</cols><sheetData>`);
  parts.push(`<row r="1">${cols.map((c, i) => `<c r="${colName(i)}1" s="1" t="s"><v>${S.id(HEADERS[c])}</v></c>`).join('')}</row>`);
  const CH = 500;
  for (let r0 = 2; r0 <= rows + 1; r0 += CH) {
    const buf = [];
    for (let row = r0; row < Math.min(r0 + CH, rows + 2); row++) {
      const cells = [];
      const vals = [];
      cols.forEach((c, i) => {
        const ref = `${colName(i)}${row}`;
        let v;
        switch (c) {
          case 'id': v = row - 1; cells.push(`<c r="${ref}"><v>${v}</v></c>`); break;
          case 'name': v = pick(r, names); cells.push(`<c r="${ref}" t="s"><v>${S.id(v)}</v></c>`); break;
          case 'cat': v = pick(r, CATS); cells.push(`<c r="${ref}" t="s"><v>${S.id(v)}</v></c>`); break;
          case 'date': v = 44927 + Math.floor(r() * 1100); cells.push(`<c r="${ref}" s="2"><v>${v}</v></c>`); break;
          case 'amt': v = Math.round(r() * 1e6) / 100; cells.push(`<c r="${ref}" s="${i % 2 ? 3 : 4}"><v>${num(v)}</v></c>`); break;
          case 'qty': v = 1 + Math.floor(r() * 500); cells.push(`<c r="${ref}" s="6"><v>${v}</v></c>`); break;
          case 'pct': v = Math.round(r() * 1000) / 1000; cells.push(`<c r="${ref}" s="5"><v>${num(v)}</v></c>`); break;
          case 'mul': { // price column times quantity column
            const a = cols.indexOf('amt'), q = cols.indexOf('qty');
            v = vals[a] * vals[q];
            cells.push(`<c r="${ref}" s="4"><f>${colName(a)}${row}*${colName(q)}${row}</f><v>${num(v)}</v></c>`); break;
          }
          case 'sum': {
            const a = cols.indexOf('amt'), b = cols.lastIndexOf('amt', cols.indexOf('mul'));
            v = 0; for (let k = a; k <= b; k++) if (typeof vals[k] === 'number') v += vals[k];
            cells.push(`<c r="${ref}" s="3"><f>SUM(${colName(a)}${row}:${colName(b)}${row})</f><v>${num(v)}</v></c>`); break;
          }
          case 'flag': {
            const sumCol = cols.indexOf('sum');
            v = vals[sumCol] > 15000 ? 'High' : 'Low';
            cells.push(`<c r="${ref}" t="str"><f>IF(${colName(sumCol)}${row}&gt;15000,"High","Low")</f><v>${v}</v></c>`); break;
          }
        }
        vals.push(v);
      });
      buf.push(`<row r="${row}">${cells.join('')}</row>`);
    }
    parts.push(buf.join(''));
  }
  parts.push(`</sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>`);
  return parts.join('');
}

function xlsx({ sheets, cols, rows, seed, poolSize, title }) {
  const S = sst();
  const parts = [];
  const names = Array.from({ length: sheets }, (_, i) => (sheets === 1 ? 'Data' : `Data${String(i + 1).padStart(2, '0')}`));
  names.forEach((_, i) => parts.push([`xl/worksheets/sheet${i + 1}.xml`, sheetXml(cols, rows, seed + i * 7919, S, poolSize)]));
  parts.unshift(
    ['[Content_Types].xml', contentTypes([DEF_XML, DEF_RELS], [
      ['/xl/workbook.xml', 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml'],
      ...names.map((_, i) => [`/xl/worksheets/sheet${i + 1}.xml`, 'application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml']),
      ['/xl/styles.xml', 'application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml'],
      ['/xl/sharedStrings.xml', 'application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml'],
      OV_CORE, OV_APP])],
    ['_rels/.rels', rootRels('xl/workbook.xml')],
    ['docProps/core.xml', core(title)],
    ['docProps/app.xml', app('Microsoft Excel')],
    ['xl/workbook.xml', `${XML}<workbook xmlns="${NS_S}" xmlns:r="${NS_R}"><bookViews><workbookView/></bookViews><sheets>` +
      names.map((n, i) => `<sheet name="${n}" sheetId="${i + 1}" r:id="rId${i + 1}"/>`).join('') + '</sheets></workbook>'],
    ['xl/_rels/workbook.xml.rels', rels([
      ...names.map((_, i) => [`rId${i + 1}`, REL('worksheet'), `worksheets/sheet${i + 1}.xml`]),
      [`rId${sheets + 1}`, REL('styles'), 'styles.xml'],
      [`rId${sheets + 2}`, REL('sharedStrings'), 'sharedStrings.xml']])],
    ['xl/styles.xml', stylesXml()],
  );
  parts.push(['xl/sharedStrings.xml', S.xml()]);
  return zip(parts);
}

// ---- docx --------------------------------------------------------------------------------------
const W = `xmlns:w="${NS_W}" xmlns:r="${NS_R}" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" ` +
  `xmlns:a="${NS_A}" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"`;

function docxStyles() {
  const ps = (id, name, based, next, ppr, rpr, extra = '') =>
    `<w:style w:type="paragraph" w:styleId="${id}"><w:name w:val="${name}"/>${based ? `<w:basedOn w:val="${based}"/>` : ''}` +
    `${next ? `<w:next w:val="${next}"/>` : ''}${extra}<w:qFormat/><w:pPr>${ppr}</w:pPr><w:rPr>${rpr}</w:rPr></w:style>`;
  return `${XML}<w:styles xmlns:w="${NS_W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/>` +
    '<w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US"/></w:rPr></w:rPrDefault>' +
    '<w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>' +
    '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>' +
    '<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style>' +
    '<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:uiPriority w:val="99"/><w:semiHidden/>' +
    '<w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>' +
    '<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:uiPriority w:val="39"/>' +
    '<w:tblPr><w:tblBorders>' + ['top', 'left', 'bottom', 'right', 'insideH', 'insideV'].map((b) => `<w:${b} w:val="single" w:sz="4" w:space="0" w:color="808080"/>`).join('') + '</w:tblBorders></w:tblPr></w:style>' +
    ps('Heading1', 'heading 1', 'Normal', 'Normal', '<w:keepNext/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/>', '<w:b/><w:color w:val="1F3864"/><w:sz w:val="36"/>') +
    ps('Heading2', 'heading 2', 'Normal', 'Normal', '<w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="1"/>', '<w:b/><w:color w:val="2F5496"/><w:sz w:val="28"/>') +
    ps('ListParagraph', 'List Paragraph', 'Normal', '', '<w:spacing w:after="60"/><w:ind w:left="720"/>', '') +
    ps('Caption', 'caption', 'Normal', 'Normal', '<w:spacing w:after="200"/><w:jc w:val="center"/>', '<w:i/><w:color w:val="44546A"/><w:sz w:val="18"/>') +
    ps('Header', 'header', 'Normal', '', '<w:tabs><w:tab w:val="center" w:pos="4680"/><w:tab w:val="right" w:pos="9360"/></w:tabs><w:spacing w:after="0"/>', '<w:color w:val="7F7F7F"/><w:sz w:val="18"/>') +
    ps('Footer', 'footer', 'Normal', '', '<w:tabs><w:tab w:val="center" w:pos="4680"/><w:tab w:val="right" w:pos="9360"/></w:tabs><w:spacing w:after="0"/>', '<w:color w:val="7F7F7F"/><w:sz w:val="18"/>') +
    '</w:styles>';
}

function docxNumbering() {
  const lvl = (i, fmt, text, font) =>
    `<w:lvl w:ilvl="${i}"><w:start w:val="1"/><w:numFmt w:val="${fmt}"/><w:lvlText w:val="${text}"/><w:lvlJc w:val="left"/>` +
    `<w:pPr><w:ind w:left="${720 + i * 360}" w:hanging="360"/></w:pPr>${font ? `<w:rPr><w:rFonts w:ascii="${font}" w:hAnsi="${font}" w:hint="default"/></w:rPr>` : ''}</w:lvl>`;
  return `${XML}<w:numbering xmlns:w="${NS_W}">` +
    `<w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/>${lvl(0, 'bullet', '', 'Symbol')}${lvl(1, 'bullet', 'o', 'Courier New')}</w:abstractNum>` +
    `<w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="hybridMultilevel"/>${lvl(0, 'decimal', '%1.')}${lvl(1, 'lowerLetter', '%2.')}</w:abstractNum>` +
    '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>';
}

function docx({ sections, seed, title }) {
  const r = rng(seed);
  const N_IMG = 8;
  const imgs = Array.from({ length: N_IMG }, (_, i) => png(480, 270, seed + 101 * (i + 1)));
  const body = [];
  const p = (text, style) => `<w:p>${style ? `<w:pPr><w:pStyle w:val="${style}"/></w:pPr>` : ''}<w:r><w:t xml:space="preserve">${esc(text)}</w:t></w:r></w:p>`;
  const rich = () => {
    const s = words(r, 5 + Math.floor(r() * 5)).join(' ');
    return `<w:p><w:r><w:t xml:space="preserve">${esc(paragraph(r, 3))} </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">${esc(s)}</w:t></w:r>` +
      `<w:r><w:t xml:space="preserve"> ${esc(paragraph(r, 2))} </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">${esc(words(r, 4).join(' '))}</w:t></w:r>` +
      `<w:r><w:t xml:space="preserve"> ${esc(paragraph(r, 2))}</w:t></w:r></w:p>`;
  };
  const list = (numId, n) => Array.from({ length: n }, () =>
    `<w:p><w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="${numId}"/></w:numPr></w:pPr><w:r><w:t xml:space="preserve">${esc(sentence(r, 6 + Math.floor(r() * 8)))}</w:t></w:r></w:p>`).join('');
  const cell = (t, w, head) => `<w:tc><w:tcPr><w:tcW w:w="${w}" w:type="dxa"/>${head ? '<w:shd w:val="clear" w:color="auto" w:fill="D9E2F3"/>' : ''}</w:tcPr>` +
    `<w:p><w:pPr><w:spacing w:after="0"/></w:pPr><w:r>${head ? '<w:rPr><w:b/></w:rPr>' : ''}<w:t xml:space="preserve">${esc(t)}</w:t></w:r></w:p></w:tc>`;
  const table = () => {
    const W4 = [2400, 2320, 2320, 2320];
    const rows = [`<w:tr><w:trPr><w:tblHeader/></w:trPr>${['Item', 'Owner', 'Status', 'Value'].map((h, i) => cell(h, W4[i], true)).join('')}</w:tr>`];
    for (let i = 0; i < 6; i++) {
      rows.push(`<w:tr>${[pick(r, VOCAB), pick(r, CATS), pick(r, ['Open', 'Closed', 'Pending', 'Blocked']), `$${(r() * 9000).toFixed(2)}`].map((t, k) => cell(t, W4[k], false)).join('')}</w:tr>`);
    }
    return `<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="9360" w:type="dxa"/><w:tblLook w:val="04A0"/></w:tblPr>` +
      `<w:tblGrid>${W4.map((w) => `<w:gridCol w:w="${w}"/>`).join('')}</w:tblGrid>${rows.join('')}</w:tbl><w:p/>`;
  };
  let figId = 0;
  const figure = (k) => {
    const id = ++figId;
    const cx = 4572000, cy = 2571750;
    return `<w:p><w:pPr><w:keepNext/><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="${cx}" cy="${cy}"/>` +
      `<wp:docPr id="${id}" name="Figure ${id}" descr="Generated figure ${id}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr>` +
      `<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="${id}" name="image${k}.png"/><pic:cNvPicPr/></pic:nvPicPr>` +
      `<pic:blipFill><a:blip r:embed="rIdImg${k}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="${cx}" cy="${cy}"/></a:xfrm>` +
      '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>' +
      p(`Figure ${id}: ${sentence(r, 6).replace(/\.$/, '')}`, 'Caption');
  };
  body.push(`<w:p><w:pPr><w:jc w:val="center"/><w:spacing w:before="2400" w:after="240"/></w:pPr><w:r><w:rPr><w:b/><w:sz w:val="56"/></w:rPr><w:t>${esc(title)}</w:t></w:r></w:p>`);
  body.push(`<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:color w:val="7F7F7F"/></w:rPr><w:t>Generated for large-file performance measurement</w:t></w:r></w:p>`);
  body.push('<w:p><w:r><w:br w:type="page"/></w:r></w:p>');
  for (let s = 0; s < sections; s++) {
    body.push(p(`${s + 1}. ${sentence(r, 4).replace(/\.$/, '')}`, 'Heading1'));
    body.push(rich(), rich(), rich());
    body.push(p(`${s + 1}.1 ${sentence(r, 3).replace(/\.$/, '')}`, 'Heading2'));
    body.push(rich());
    body.push(list(1, 5));
    body.push(rich(), rich());
    if (s % 2 === 0) body.push(list(2, 4));
    body.push(table());
    if (s % 3 === 0) body.push(figure((s / 3) % N_IMG));
    body.push(rich(), rich());
  }
  const sect = '<w:sectPr><w:headerReference w:type="default" r:id="rIdHdr"/><w:footerReference w:type="default" r:id="rIdFtr"/>' +
    '<w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>';
  const doc = `${XML}<w:document ${W}><w:body>${body.join('')}${sect}</w:body></w:document>`;
  const hdr = `${XML}<w:hdr ${W}>${p(title, 'Header')}</w:hdr>`;
  const ftr = `${XML}<w:ftr ${W}><w:p><w:pPr><w:pStyle w:val="Footer"/><w:jc w:val="right"/></w:pPr><w:r><w:t xml:space="preserve">Page </w:t></w:r>` +
    '<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>' +
    '<w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:ftr>';
  const parts = [
    ['[Content_Types].xml', contentTypes([DEF_XML, DEF_RELS, DEF_PNG], [
      ['/word/document.xml', 'application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml'],
      ['/word/styles.xml', 'application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml'],
      ['/word/numbering.xml', 'application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml'],
      ['/word/header1.xml', 'application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml'],
      ['/word/footer1.xml', 'application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml'],
      OV_CORE, OV_APP])],
    ['_rels/.rels', rootRels('word/document.xml')],
    ['docProps/core.xml', core(title)],
    ['docProps/app.xml', app('Microsoft Office Word')],
    ['word/document.xml', doc],
    ['word/_rels/document.xml.rels', rels([
      ['rIdSty', REL('styles'), 'styles.xml'], ['rIdNum', REL('numbering'), 'numbering.xml'],
      ['rIdHdr', REL('header'), 'header1.xml'], ['rIdFtr', REL('footer'), 'footer1.xml'],
      ...imgs.map((_, i) => [`rIdImg${i}`, REL('image'), `media/image${i}.png`])])],
    ['word/styles.xml', docxStyles()], ['word/numbering.xml', docxNumbering()],
    ['word/header1.xml', hdr], ['word/footer1.xml', ftr],
    ...imgs.map((b, i) => [`word/media/image${i}.png`, b]),
  ];
  return zip(parts);
}

// ---- pptx --------------------------------------------------------------------------------------
const PNS = `xmlns:a="${NS_A}" xmlns:r="${NS_R}" xmlns:p="${NS_P}"`;
const GRP = '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>';
const xfrm = (x, y, w, h) => `<a:xfrm><a:off x="${x}" y="${y}"/><a:ext cx="${w}" cy="${h}"/></a:xfrm>`;

function pptxTheme() {
  const fill = '<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>';
  return `${XML}<a:theme xmlns:a="${NS_A}" name="Nitro Perf"><a:themeElements><a:clrScheme name="Nitro">` +
    '<a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1>' +
    '<a:dk2><a:srgbClr val="1F497D"/></a:dk2><a:lt2><a:srgbClr val="EEECE1"/></a:lt2>' +
    '<a:accent1><a:srgbClr val="4F81BD"/></a:accent1><a:accent2><a:srgbClr val="C0504D"/></a:accent2><a:accent3><a:srgbClr val="9BBB59"/></a:accent3>' +
    '<a:accent4><a:srgbClr val="8064A2"/></a:accent4><a:accent5><a:srgbClr val="4BACC6"/></a:accent5><a:accent6><a:srgbClr val="F79646"/></a:accent6>' +
    '<a:hlink><a:srgbClr val="0000FF"/></a:hlink><a:folHlink><a:srgbClr val="800080"/></a:folHlink></a:clrScheme>' +
    '<a:fontScheme name="Nitro"><a:majorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont>' +
    '<a:minorFont><a:latin typeface="Calibri"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme>' +
    `<a:fmtScheme name="Nitro"><a:fillStyleLst>${fill}${fill}${fill}</a:fillStyleLst>` +
    `<a:lnStyleLst>${[1, 2, 3].map(() => `<a:ln w="9525">${fill}</a:ln>`).join('')}</a:lnStyleLst>` +
    `<a:effectStyleLst>${[1, 2, 3].map(() => '<a:effectStyle><a:effectLst/></a:effectStyle>').join('')}</a:effectStyleLst>` +
    `<a:bgFillStyleLst>${fill}${fill}${fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>`;
}

const ph = (id, name, type, idx, geom, text = '') =>
  `<p:sp><p:nvSpPr><p:cNvPr id="${id}" name="${name}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="${type}"${idx ? ` idx="${idx}"` : ''}/></p:nvPr></p:nvSpPr>` +
  `<p:spPr>${geom}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>${text || '<a:p><a:endParaRPr lang="en-US"/></a:p>'}</p:txBody></p:sp>`;

function pptxMaster() {
  const lvl = (n, sz, marL) => `<a:lvl${n}pPr marL="${marL}" indent="-285750"><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/><a:defRPr sz="${sz}"/></a:lvl${n}pPr>`;
  return `${XML}<p:sldMaster ${PNS}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg><p:spTree>${GRP}` +
    ph(2, 'Title Placeholder 1', 'title', 0, xfrm(609600, 274638, 10972800, 1143000) + '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>') +
    ph(3, 'Text Placeholder 2', 'body', 1, xfrm(609600, 1600200, 10972800, 4525963) + '<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>') +
    '</p:spTree></p:cSld>' +
    '<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>' +
    '<p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/><p:sldLayoutId id="2147483650" r:id="rId2"/></p:sldLayoutIdLst>' +
    '<p:txStyles><p:titleStyle><a:lvl1pPr algn="l"><a:defRPr sz="3600" b="1"><a:solidFill><a:schemeClr val="tx2"/></a:solidFill><a:latin typeface="+mj-lt"/></a:defRPr></a:lvl1pPr></p:titleStyle>' +
    `<p:bodyStyle>${lvl(1, 2400, 342900)}${lvl(2, 2000, 742950)}${lvl(3, 1800, 1143000)}</p:bodyStyle><p:otherStyle><a:lvl1pPr><a:defRPr sz="1800"/></a:lvl1pPr></p:otherStyle></p:txStyles></p:sldMaster>`;
}

const layout = (name, type, withBody) =>
  `${XML}<p:sldLayout ${PNS} type="${type}" preserve="1"><p:cSld name="${name}"><p:spTree>${GRP}` +
  ph(2, 'Title 1', 'title', 0, '') + (withBody ? ph(3, 'Content Placeholder 2', 'body', 1, '') : '') +
  '</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>';

function chartXml(kind, r, k) {
  const cats = ['P1', 'P2', 'P3', 'P4', 'P5', 'P6'];
  const nSer = kind === 'pie' ? 1 : 3;
  const ser = Array.from({ length: nSer }, (_, s) => {
    const vals = cats.map(() => Math.round(r() * 900 + 100));
    const col = String.fromCharCode(66 + s);
    return `<c:ser><c:idx val="${s}"/><c:order val="${s}"/><c:tx><c:strRef><c:f>Sheet1!$${col}$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>Series ${s + 1}</c:v></c:pt></c:strCache></c:strRef></c:tx>` +
      `<c:cat><c:strRef><c:f>Sheet1!$A$2:$A$7</c:f><c:strCache><c:ptCount val="6"/>${cats.map((c, i) => `<c:pt idx="${i}"><c:v>${c}</c:v></c:pt>`).join('')}</c:strCache></c:strRef></c:cat>` +
      `<c:val><c:numRef><c:f>Sheet1!$${col}$2:$${col}$7</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="6"/>${vals.map((v, i) => `<c:pt idx="${i}"><c:v>${v}</c:v></c:pt>`).join('')}</c:numCache></c:numRef></c:val>` +
      (kind === 'line' ? '<c:smooth val="0"/>' : '') + '</c:ser>';
  }).join('');
  const axes = '<c:axId val="111"/><c:axId val="222"/>';
  const plot = kind === 'bar' ? `<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/>${ser}<c:gapWidth val="150"/>${axes}</c:barChart>`
    : kind === 'line' ? `<c:lineChart><c:grouping val="standard"/><c:varyColors val="0"/>${ser}<c:marker val="1"/>${axes}</c:lineChart>`
      : `<c:pieChart><c:varyColors val="1"/>${ser}<c:firstSliceAng val="0"/></c:pieChart>`;
  const ax = kind === 'pie' ? '' :
    '<c:catAx><c:axId val="111"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:numFmt formatCode="General" sourceLinked="0"/><c:majorTickMark val="out"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/><c:crossAx val="222"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/><c:noMultiLvlLbl val="0"/></c:catAx>' +
    '<c:valAx><c:axId val="222"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:majorGridlines/><c:numFmt formatCode="General" sourceLinked="0"/><c:majorTickMark val="out"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/><c:crossAx val="111"/><c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx>';
  return `${XML}<c:chartSpace xmlns:c="${NS_C}" xmlns:a="${NS_A}" xmlns:r="${NS_R}"><c:roundedCorners val="0"/><c:chart>` +
    `<c:title><c:tx><c:rich><a:bodyPr/><a:p><a:r><a:rPr lang="en-US" sz="1600"/><a:t>Chart ${k}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title><c:autoTitleDeleted val="0"/>` +
    `<c:plotArea><c:layout/>${plot}${ax}</c:plotArea><c:legend><c:legendPos val="b"/><c:overlay val="0"/></c:legend><c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart></c:chartSpace>`;
}

function pptx({ slides, seed, title }) {
  const r = rng(seed);
  const N_IMG = 12;
  const imgs = Array.from({ length: N_IMG }, (_, i) => png(480, 360, seed + 31 * (i + 1)));
  const parts = [];
  const overrides = [
    ['/ppt/presentation.xml', 'application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml'],
    ['/ppt/slideMasters/slideMaster1.xml', 'application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml'],
    ['/ppt/slideLayouts/slideLayout1.xml', 'application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml'],
    ['/ppt/slideLayouts/slideLayout2.xml', 'application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml'],
    ['/ppt/theme/theme1.xml', 'application/vnd.openxmlformats-officedocument.theme+xml'],
    OV_CORE, OV_APP,
  ];
  const pres = [['rId1', REL('slideMaster'), 'slideMasters/slideMaster1.xml'], ['rId2', REL('theme'), 'theme/theme1.xml']];
  const titleSp = (t) => ph(2, 'Title 1', 'title', 0, '', `<a:p><a:r><a:rPr lang="en-US"/><a:t>${esc(t)}</a:t></a:r></a:p>`);
  const bullets = (n) => ph(3, 'Content Placeholder 2', 'body', 1, '',
    Array.from({ length: n }, () => `<a:p><a:r><a:rPr lang="en-US"/><a:t>${esc(sentence(r, 6 + Math.floor(r() * 6)))}</a:t></a:r></a:p>`).join(''));
  const pic = (id, rid, x, y, w, h) =>
    `<p:pic><p:nvPicPr><p:cNvPr id="${id}" name="Picture ${id}" descr="Generated picture"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr>` +
    `<p:blipFill><a:blip r:embed="${rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>${xfrm(x, y, w, h)}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>`;
  const table = (id) => {
    const colW = [2743200, 2743200, 2743200, 2743200];
    const cell = (t, head) => `<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1600"${head ? ' b="1"' : ''}/><a:t>${esc(t)}</a:t></a:r></a:p></a:txBody>` +
      `<a:tcPr>${head ? '<a:solidFill><a:srgbClr val="D9E2F3"/></a:solidFill>' : ''}</a:tcPr></a:tc>`;
    const row = (cells, head) => `<a:tr h="457200">${cells.map((c) => cell(c, head)).join('')}</a:tr>`;
    const rows = [row(['Region', 'Owner', 'Status', 'Value'], true)];
    for (let i = 0; i < 6; i++) rows.push(row([pick(r, CATS), pick(r, VOCAB), pick(r, ['Open', 'Closed', 'Pending']), `$${(r() * 9000).toFixed(2)}`], false));
    return `<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="${id}" name="Table ${id}"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>` +
      `<p:xfrm><a:off x="609600" y="1600200"/><a:ext cx="10972800" cy="3200400"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">` +
      `<a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>${colW.map((w) => `<a:gridCol w="${w}"/>`).join('')}</a:tblGrid>${rows.join('')}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>`;
  };
  const chartFrame = (id, rid) =>
    `<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="${id}" name="Chart ${id}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>` +
    `<p:xfrm><a:off x="1219200" y="1600200"/><a:ext cx="9753600" cy="4525963"/></p:xfrm><a:graphic><a:graphicData uri="${NS_C}">` +
    `<c:chart xmlns:c="${NS_C}" r:id="${rid}"/></a:graphicData></a:graphic></p:graphicFrame>`;

  const sldIds = [];
  let chartN = 0;
  for (let i = 1; i <= slides; i++) {
    const kind = (i - 1) % 4;
    const srels = [['rId1', REL('slideLayout'), `../slideLayouts/slideLayout${kind === 0 || kind === 3 ? 1 : 2}.xml`]];
    let shapes;
    const t = `${i}. ${sentence(r, 4).replace(/\.$/, '')}`;
    if (kind === 0) { // text + one picture
      srels.push(['rId2', REL('image'), `../media/image${i % N_IMG}.png`]);
      shapes = titleSp(t) + bullets(4).replace('<p:spPr></p:spPr>', `<p:spPr>${xfrm(609600, 1600200, 5791200, 4525963)}</p:spPr>`) + pic(4, 'rId2', 6705600, 1752600, 4876800, 3657600);
    } else if (kind === 1) { // table
      shapes = titleSp(t) + table(4);
    } else if (kind === 2) { // chart
      chartN++;
      const ck = ['bar', 'line', 'pie'][chartN % 3];
      parts.push([`ppt/charts/chart${chartN}.xml`, chartXml(ck, r, chartN)]);
      overrides.push([`/ppt/charts/chart${chartN}.xml`, 'application/vnd.openxmlformats-officedocument.drawingml.chart+xml']);
      srels.push(['rId2', REL('chart'), `../charts/chart${chartN}.xml`]);
      shapes = titleSp(t) + chartFrame(4, 'rId2');
    } else { // text + two pictures
      srels.push(['rId2', REL('image'), `../media/image${i % N_IMG}.png`], ['rId3', REL('image'), `../media/image${(i + 5) % N_IMG}.png`]);
      shapes = titleSp(t) + bullets(3).replace('<p:spPr></p:spPr>', `<p:spPr>${xfrm(609600, 1600200, 5181600, 4525963)}</p:spPr>`) +
        pic(4, 'rId2', 6096000, 1600200, 2667000, 2000250) + pic(5, 'rId3', 8839200, 1600200, 2667000, 2000250);
    }
    parts.push([`ppt/slides/slide${i}.xml`, `${XML}<p:sld ${PNS}><p:cSld><p:spTree>${GRP}${shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>`]);
    parts.push([`ppt/slides/_rels/slide${i}.xml.rels`, rels(srels)]);
    overrides.push([`/ppt/slides/slide${i}.xml`, 'application/vnd.openxmlformats-officedocument.presentationml.slide+xml']);
    pres.push([`rId${i + 2}`, REL('slide'), `slides/slide${i}.xml`]);
    sldIds.push(`<p:sldId id="${255 + i}" r:id="rId${i + 2}"/>`);
  }
  parts.unshift(
    ['[Content_Types].xml', contentTypes([DEF_XML, DEF_RELS, DEF_PNG], overrides)],
    ['_rels/.rels', rootRels('ppt/presentation.xml')],
    ['docProps/core.xml', core(title)],
    ['docProps/app.xml', app('Microsoft Office PowerPoint', `<Slides>${slides}</Slides>`)],
    ['ppt/presentation.xml', `${XML}<p:presentation ${PNS}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>` +
      `<p:sldIdLst>${sldIds.join('')}</p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>`],
    ['ppt/_rels/presentation.xml.rels', rels(pres)],
    ['ppt/slideMasters/slideMaster1.xml', pptxMaster()],
    ['ppt/slideMasters/_rels/slideMaster1.xml.rels', rels([['rId1', REL('slideLayout'), '../slideLayouts/slideLayout1.xml'], ['rId2', REL('slideLayout'), '../slideLayouts/slideLayout2.xml'], ['rId3', REL('theme'), '../theme/theme1.xml']])],
    ['ppt/slideLayouts/slideLayout1.xml', layout('Title and Content', 'obj', true)],
    ['ppt/slideLayouts/_rels/slideLayout1.xml.rels', rels([['rId1', REL('slideMaster'), '../slideMasters/slideMaster1.xml']])],
    ['ppt/slideLayouts/slideLayout2.xml', layout('Title Only', 'titleOnly', false)],
    ['ppt/slideLayouts/_rels/slideLayout2.xml.rels', rels([['rId1', REL('slideMaster'), '../slideMasters/slideMaster1.xml']])],
    ['ppt/theme/theme1.xml', pptxTheme()],
    ...imgs.map((b, i) => [`ppt/media/image${i}.png`, b]),
  );
  return zip(parts);
}

// ---- entry points ------------------------------------------------------------------------------
export const FIXTURES = {
  'docx-book': { ext: 'docx', make: (z) => docx({ sections: z.docxSections, seed: 1001, title: 'Annual Operations Report' }) },
  'xlsx-100kx20': { ext: 'xlsx', make: (z) => xlsx({ sheets: 1, cols: COLS_20, rows: z.xlsxRows, seed: 2002, poolSize: 4000, title: 'Ledger' }) },
  'xlsx-50sheets': { ext: 'xlsx', make: (z) => xlsx({ sheets: z.sheets, cols: COLS_12, rows: z.sheetRows, seed: 3003, poolSize: 800, title: 'Regional Workbook' }) },
  'xlsx-1m': { ext: 'xlsx', make: (z) => xlsx({ sheets: 1, cols: COLS_10, rows: z.mRows, seed: 4004, poolSize: 3000, title: 'Million Cells' }) },
  'pptx-200': { ext: 'pptx', make: (z) => pptx({ slides: z.slides, seed: 5005, title: 'Quarterly Business Review' }) },
};

/** Write the fixtures; returns [{id, path, bytes, ms}]. */
export function generate(outDir, size = 'full', only = null) {
  const z = SIZES[size];
  if (!z) throw new Error(`gen-large: unknown size ${size}`);
  mkdirSync(outDir, { recursive: true });
  const out = [];
  for (const [id, f] of Object.entries(FIXTURES)) {
    if (only && !only.includes(id)) continue;
    const t0 = Date.now();
    const buf = f.make(z);
    const path = join(outDir, `${id}.${f.ext}`);
    writeFileSync(path, buf);
    out.push({ id, path, bytes: buf.length, ms: Date.now() - t0 });
  }
  return out;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const a = process.argv.slice(2);
  const flag = (n) => (a.includes(n) ? a[a.indexOf(n) + 1] : null);
  const dir = a.find((x) => !x.startsWith('--') && x !== flag('--size') && x !== flag('--only'));
  if (!dir) { console.error('usage: gen-large.mjs <out-dir> [--size smoke|full] [--only id,id]'); process.exit(2); }
  for (const f of generate(dir, flag('--size') ?? 'full', flag('--only')?.split(','))) {
    console.log(`${f.id.padEnd(14)} ${(f.bytes / 1048576).toFixed(1).padStart(7)} MiB  ${f.ms} ms  ${f.path}`);
  }
}
