// SPDX-License-Identifier: MIT
// A small workbook the rule-dialog tests (xlsx-cf-manager.mjs, xlsx-data-validation.mjs) load into the demo: numbers
// in A1:A10, a status column in B, a second sheet with a list, a style sheet with two `dxf`s, and whatever rule markup
// the test puts after `sheetData`. Built here so each rule under test is visible next to its check.
import { deflateRawSync } from 'node:zlib';

const CRC = (() => {
	const t = new Uint32Array(256);
	for (let n = 0; n < 256; n++) {
		let c = n;
		for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
		t[n] = c >>> 0;
	}
	return t;
})();
const crc32 = (buf) => {
	let c = 0xffffffff;
	for (const b of buf) c = CRC[(c ^ b) & 0xff] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};

/** A zip of `[name, text]` pairs. */
export function zip(parts) {
	const chunks = [];
	const central = [];
	let offset = 0;
	for (const [name, body] of parts) {
		const raw = Buffer.from(body, 'utf8');
		const data = deflateRawSync(raw);
		const nameB = Buffer.from(name, 'utf8');
		const head = Buffer.alloc(30);
		head.writeUInt32LE(0x04034b50, 0);
		head.writeUInt16LE(20, 4);
		head.writeUInt16LE(8, 8);
		head.writeUInt32LE(crc32(raw), 14);
		head.writeUInt32LE(data.length, 18);
		head.writeUInt32LE(raw.length, 22);
		head.writeUInt16LE(nameB.length, 26);
		chunks.push(head, nameB, data);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0);
		c.writeUInt16LE(20, 4);
		c.writeUInt16LE(20, 6);
		c.writeUInt16LE(8, 10);
		c.writeUInt32LE(crc32(raw), 16);
		c.writeUInt32LE(data.length, 20);
		c.writeUInt32LE(raw.length, 24);
		c.writeUInt16LE(nameB.length, 28);
		c.writeUInt32LE(offset, 42);
		central.push(c, nameB);
		offset += 30 + nameB.length + data.length;
	}
	const cd = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(parts.length, 8);
	end.writeUInt16LE(parts.length, 10);
	end.writeUInt32LE(cd.length, 12);
	end.writeUInt32LE(offset, 16);
	return Buffer.concat([...chunks, cd, end]);
}

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const str = (r, t) => `<c r="${r}" t="inlineStr"><is><t>${t}</t></is></c>`;

/** dxf 0 is a red fill with dark red text, dxf 1 a blue fill with bold blue text. */
const STYLES = `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs><dxfs count="2"><dxf><font><color rgb="FF9C0006"/></font><fill><patternFill><bgColor rgb="FFFFC7CE"/></patternFill></fill></dxf><dxf><font><b/><color rgb="FF0000FF"/></font><fill><patternFill><bgColor rgb="FFDDEBF7"/></patternFill></fill></dxf></dxfs></styleSheet>`;

/** `tail` is the markup after `sheetData` (conditionalFormatting, dataValidations). */
export function fixture(tail = '') {
	const rows = [];
	for (let r = 1; r <= 10; r++) rows.push(`<row r="${r}"><c r="A${r}"><v>${r}</v></c>${str(`B${r}`, r % 2 ? 'Open' : 'Closed')}</row>`);
	const sheet1 = `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData>${tail}</worksheet>`;
	const lists = `${XML}<worksheet ${NS}><sheetData>${['Low', 'Mid', 'High'].map((v, i) => `<row r="${i + 1}">${str(`A${i + 1}`, v)}</row>`).join('')}</sheetData></worksheet>`;
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/><sheet name="Lists" sheetId="2" r:id="rId2"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', STYLES],
		['xl/worksheets/sheet1.xml', sheet1],
		['xl/worksheets/sheet2.xml', lists],
	]);
}
