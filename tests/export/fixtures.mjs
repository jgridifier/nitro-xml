// SPDX-License-Identifier: MIT
// Fixtures the export test builds in memory (no committed binary): a stored-entry ZIP writer and a spreadsheet
// with a print area, A4 landscape, grid lines, and a frozen pane scrolled past rows and columns the grid hides behind it.

const CRC = new Uint32Array(256).map((_, n) => {
	let c = n;
	for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
	return c >>> 0;
});
const crc32 = (b) => {
	let c = 0xffffffff;
	for (const x of b) c = CRC[(c ^ x) & 0xff] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};

/** ZIP of stored (uncompressed) entries: `files` is `[[name, text], ...]`. */
export function zip(files) {
	const enc = new TextEncoder();
	const parts = [];
	const central = [];
	let offset = 0;
	for (const [name, text] of files) {
		const n = enc.encode(name);
		const d = enc.encode(text);
		const crc = crc32(d);
		const local = new DataView(new ArrayBuffer(30));
		local.setUint32(0, 0x04034b50, true);
		local.setUint16(4, 20, true);
		local.setUint32(14, crc, true);
		local.setUint32(18, d.length, true);
		local.setUint32(22, d.length, true);
		local.setUint16(26, n.length, true);
		parts.push(new Uint8Array(local.buffer), n, d);
		const cd = new DataView(new ArrayBuffer(46));
		cd.setUint32(0, 0x02014b50, true);
		cd.setUint16(4, 20, true);
		cd.setUint16(6, 20, true);
		cd.setUint32(16, crc, true);
		cd.setUint32(20, d.length, true);
		cd.setUint32(24, d.length, true);
		cd.setUint16(28, n.length, true);
		cd.setUint32(42, offset, true);
		central.push(new Uint8Array(cd.buffer), n);
		offset += 30 + n.length + d.length;
	}
	const cdSize = central.reduce((s, p) => s + p.length, 0);
	const end = new DataView(new ArrayBuffer(22));
	end.setUint32(0, 0x06054b50, true);
	end.setUint16(8, files.length, true);
	end.setUint16(10, files.length, true);
	end.setUint32(12, cdSize, true);
	end.setUint32(16, offset, true);
	const all = [...parts, ...central, new Uint8Array(end.buffer)];
	const out = new Uint8Array(all.reduce((s, p) => s + p.length, 0));
	let at = 0;
	for (const p of all) (out.set(p, at), (at += p.length));
	return out;
}

const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"';

/**
 * One sheet "Data", cells B3:Q70 (16 columns x 68 rows: "r<row>c<col>" text in column B, numbers on every sixth row; sparse so the pixel
 * comparison measures structure, not glyph anti-aliasing), print
 * area B3:Q70 (unless `area` is false), A4 landscape, 0.5 in margins, grid lines on (`gridLines`) and headings off
 * (`headings`), frozen at B3 (xSplit 1, ySplit 2) but scrolled to C8 (sheetView topLeftCell) so
 * the grid hides columns A-B and rows 1 to 7 behind the panes. Cells outside the print area hold the text "OUTSIDE".
 */
export function printAreaXlsx({ gridLines = true, headings = false, area = true } = {}) {
	const col = (c) => String.fromCharCode(65 + c);
	let rows = '';
	for (let r = 1; r <= 75; r++) {
		let cells = '';
		for (let c = 0; c < 20; c++) {
			const inside = r >= 3 && r <= 70 && c >= 1 && c <= 16;
			const ref = `${col(c)}${r}`;
			if (c === 1 && inside) cells += `<c r="${ref}" t="inlineStr"><is><t>r${r}c${c}</t></is></c>`;
			else if (inside) cells += r % 6 === 0 ? `<c r="${ref}"><v>${r * 100 + c}</v></c>` : '';
			else cells += `<c r="${ref}" t="inlineStr"><is><t>OUTSIDE</t></is></c>`;
		}
		rows += `<row r="${r}">${cells}</row>`;
	}
	const sheet = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet ${NS}><sheetViews><sheetView workbookViewId="0" topLeftCell="C8"><pane xSplit="1" ySplit="2" topLeftCell="C10" activePane="bottomRight" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="20" width="12" customWidth="1"/></cols><sheetData>${rows}</sheetData>${gridLines || headings ? `<printOptions${gridLines ? ' gridLines="1"' : ''}${headings ? ' headings="1"' : ''}/>` : ''}<pageMargins left="0.5" right="0.5" top="0.5" bottom="0.5" header="0.3" footer="0.3"/><pageSetup paperSize="9" orientation="landscape"/></worksheet>`;
	return zip([
		['[Content_Types].xml', '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>'],
		['_rels/.rels', '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>'],
		['xl/workbook.xml', `<?xml version="1.0" encoding="UTF-8"?><workbook ${NS}><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets>${area ? '<definedNames><definedName name="_xlnm.Print_Area" localSheetId="0">Data!$B$3:$Q$70</definedName></definedNames>' : ''}</workbook>`],
		['xl/_rels/workbook.xml.rels', '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>'],
		['xl/worksheets/sheet1.xml', sheet],
	]);
}
