// SPDX-License-Identifier: MIT
/**
 * PowerPoint table cell editing on the built pptx-full demo (Chromium), #1211 slice 2: click selects a cell, typing replaces
 * its text, double-click / F2 edit it, Tab and Shift+Tab move (Tab in the last cell adds a row), Esc leaves the cell with
 * the table selected, Undo restores text and cell, and a merged cell refuses with a message.
 * Run: node tests/interaction/pptx-table-cells.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-table-cells-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
const server = createServer((req, rsp) => {
	const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
	try {
		if (!f.startsWith(SITE) || !statSync(f).isFile()) throw new Error('404');
		rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
		createReadStream(f).pipe(rsp);
	} catch {
		rsp.writeHead(404).end();
	}
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
// Wait for the state the next assertion reads (never a fixed sleep); on timeout the assertion reports the actual state.
const until = async (fn, ms = 10_000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await new Promise((r) => setTimeout(r, 25));
	}
	return false;
};

// ---- a stored zip writer, to make the merged-cell deck from the fixture ----
const CRC = Array.from({ length: 256 }, (_, n) => {
	let c = n;
	for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
	return c >>> 0;
});
const crc32 = (b) => {
	let c = 0xffffffff;
	for (const x of b) c = CRC[(c ^ x) & 255] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};
const zipStore = (files) => {
	const parts = [];
	const central = [];
	let off = 0;
	for (const [name, data] of Object.entries(files)) {
		const nb = Buffer.from(name);
		const crc = crc32(data);
		const lh = Buffer.alloc(30);
		lh.writeUInt32LE(0x04034b50, 0);
		lh.writeUInt16LE(20, 4);
		lh.writeUInt16LE(0x21, 12);
		lh.writeUInt32LE(crc, 14);
		lh.writeUInt32LE(data.length, 18);
		lh.writeUInt32LE(data.length, 22);
		lh.writeUInt16LE(nb.length, 26);
		parts.push(lh, nb, data);
		const ch = Buffer.alloc(46);
		ch.writeUInt32LE(0x02014b50, 0);
		ch.writeUInt16LE(20, 4);
		ch.writeUInt16LE(20, 6);
		ch.writeUInt16LE(0x21, 14);
		ch.writeUInt32LE(crc, 16);
		ch.writeUInt32LE(data.length, 20);
		ch.writeUInt32LE(data.length, 24);
		ch.writeUInt16LE(nb.length, 28);
		ch.writeUInt32LE(off, 42);
		central.push(ch, nb);
		off += 30 + nb.length + data.length;
	}
	const cd = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(Object.keys(files).length, 8);
	end.writeUInt16LE(Object.keys(files).length, 10);
	end.writeUInt32LE(cd.length, 12);
	end.writeUInt32LE(off, 16);
	return Buffer.concat([...parts, cd, end]);
};

// The fixture deck: a 2 x 2 table (Name, Value / Alpha, 42) whose runs carry sz=1200 and whose cells carry margins.
const DECK = readFileSync(join(ROOT, 'fixtures/agent-generated/pptxgenjs.pptx'));
/** The same deck with both rows merged across (gridSpan 2 and hMerge): every cell is part of a merge. */
const mergedDeck = () => {
	const z = zipEntries(DECK);
	const files = {};
	for (const name of Object.keys(z)) files[name] = z[name]();
	let n = 0;
	const merges = ['<a:tc gridSpan="2">', '<a:tc hMerge="1">', '<a:tc gridSpan="2">', '<a:tc hMerge="1">'];
	files['ppt/slides/slide1.xml'] = Buffer.from(files['ppt/slides/slide1.xml'].toString('utf8').replace(/<a:tc>/g, () => merges[n++]));
	return zipStore(files);
};

/** Rows of cell texts of the saved slide's first table. */
const cellTexts = (xml) =>
	xml
		.split('<a:tr ')
		.slice(1)
		.map((row) =>
			row
				.split(/<a:tc[ >]/)
				.slice(1)
				.map((tc) => [...tc.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('\n')),
		);

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	const pageErrors = [];
	page.on('pageerror', (e) => pageErrors.push(String(e)));
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	// The demo is still opening its sample: the slide paints before the "Opening..." veil is lifted and before the open is
	// finished (the document name is set last). A load or click now lands on the veil, or on the error the sample's open
	// reports when this test replaces its deck under it. Wait for the open to finish.
	await page.waitForFunction(() => {
		const veil = document.querySelector('.over');
		const name = document.querySelector('[data-doc]');
		return !!veil && veil.hidden && !!name && name.textContent === 'deck.pptx';
	}, null, { timeout: 60_000 });
	const errors = [];
	await page.exposeFunction('__nxErr', (m) => errors.push(m));
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__nxErr(String((e.detail && e.detail.code) || (e.detail && e.detail.message) || e.detail))));

	const open = async (bytes, name) => {
		await page.evaluate(async ([b64, n]) => {
			const bin = atob(b64);
			const u8 = new Uint8Array(bin.length);
			for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
			await document.querySelector('nitro-pptx').loadBuffer(u8.buffer, n);
		}, [bytes.toString('base64'), name]);
		await until(() => page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('td[data-row-index="1"][data-cell-index="0"]')));
	};
	const td = (r, c) => `td[data-row-index="${r}"][data-cell-index="${c}"]`;
	const rect = (sel) =>
		page.evaluate((s) => {
			const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
			if (!n) return null;
			const r = n.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		}, sel);
	const barrier = () => page.evaluate(() => document.querySelector('nitro-pptx').getContent());
	const saved = async () => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
	const slideXml = async () => {
		await barrier();
		return (await saved())['ppt/slides/slide1.xml']().toString('utf8');
	};
	const texts = async () => cellTexts(await slideXml());
	const sameCell = async (r, c) => {
		const box = await rect('[data-testid="table-cell-selected"]');
		const cell = await rect(td(r, c));
		return !!box && !!cell && Math.abs(box.x - cell.x) < 2 && Math.abs(box.y - cell.y) < 2 && Math.abs(box.w - cell.w) < 3 && Math.abs(box.h - cell.h) < 3;
	};
	const caretIn = (r, c) =>
		page.evaluate(([row, col]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const bar = sr.querySelector('[part="pptx-caret"]');
			const cell = sr.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			if (!bar || !cell || bar.style.display === 'none') return false;
			const b = bar.getBoundingClientRect();
			const t = cell.getBoundingClientRect();
			return b.left >= t.left - 1 && b.right <= t.right + 1 && b.top >= t.top - 1 && b.bottom <= t.bottom + 1;
		}, [r, c]);
	const caretHidden = () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[part="pptx-caret"]').style.display === 'none');
	const message = () => page.evaluate(() => {
		const n = document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-testid="table-cell-message"]');
		return n && !n.hidden ? n.textContent : '';
	});
	const selection = () => page.evaluate(() => document.querySelector('nitro-pptx').getSelection());
	/** The middle of an element, scrolled into the viewport first: a page laid out taller (other fonts) must not push it off screen. */
	const centre = async (sel) => {
		// The slide is fitted to its desk and repainted after a load or a resize: read the box again until it holds still,
		// scrolling it into view each time, so the click lands where the cell is when the button goes down.
		let last = '';
		let r = null;
		await until(async () => {
			await page.evaluate((s) => {
				const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
				if (n) n.scrollIntoView({ block: 'center', inline: 'center' });
			}, sel);
			r = await rect(sel);
			const now = JSON.stringify(r);
			const still = !!r && now === last;
			last = now;
			return still;
		});
		return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
	};
	/** What the click point lands on, for a failure message that says why a click did nothing. */
	const probe = (pt) =>
		page.evaluate(([x, y]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const top = sr.elementFromPoint(x, y);
			return JSON.stringify({ x, y, viewport: [innerWidth, innerHeight], scroll: [scrollX, scrollY], top: top && `${top.localName}.${top.className}`, cell: top && !!top.closest('td') });
		}, [pt.x, pt.y]);

	// ---- a deck with a formatted table ----
	await open(DECK, 'table.pptx');
	const original = await slideXml();
	check(JSON.stringify(cellTexts(original)) === '[["Name","Value"],["Alpha","42"]]', `the fixture table is not what the test expects: ${JSON.stringify(cellTexts(original))}`);

	// Click selects the cell; typing replaces its text.
	let p = await centre(td(1, 0));
	await page.mouse.click(p.x, p.y);
	// Catches: a click on a table cell selecting only the table, so the cell the next keys act on is unknown (and unseen).
	check(await until(() => sameCell(1, 0)), `a click on a cell did not select that cell: ${await probe(p)} ${pageErrors}`);
	check((await selection()).shapeId, 'the click did not select the table');
	await page.keyboard.type('Z');
	// Catches: typing on a selected cell appending to its text or being refused, instead of replacing it as PowerPoint does.
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Z","42"]]'), `typing over a selected cell: ${JSON.stringify(await texts())}`);
	let xml = await slideXml();
	// Catches: the cell write-back rebuilding the cell bare, so it loses its 12pt size, its colour and its margins.
	check(xml.includes('<a:rPr dirty="0" lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>Z</a:t>'), 'the edited run lost its run properties');
	check(xml.split('marT="45720"').length - 1 === 4, 'a cell edit changed the cell properties of the table');
	// Undo restores the text and the selected cell.
	await page.keyboard.press('Control+z');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","42"]]'), 'Undo did not restore the cell text');
	// Catches: Undo restoring the text but not the selected cell (the next typed key lands nowhere, or replaces nothing).
	check(await until(() => sameCell(1, 0)), 'Undo did not restore the selected cell');
	await page.keyboard.type('Y');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Y","42"]]'), 'typing after Undo did not replace the restored cell');
	await page.keyboard.press('Control+z');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","42"]]'), 'second Undo did not restore the cell text');

	// Double-click edits the cell with the caret at the point clicked (here past the end of "42").
	await centre(`${td(1, 1)} span`); // scrolls the text into view
	const t11 = await rect(`${td(1, 1)} span`);
	await page.mouse.dblclick(t11.x + t11.w - 0.5, t11.y + t11.h / 2);
	// Catches: a double-click selecting a word, or the whole cell, instead of putting the caret in the cell.
	check(await until(() => caretIn(1, 1)), 'a double-click did not put the caret in the cell');
	check(!(await rect('[data-testid="table-cell-selected"]')), 'a double-clicked cell still shows as selected as a whole');
	await page.keyboard.type('5');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","425"]]'), `typing after a double-click: ${JSON.stringify(await texts())}`);
	await page.keyboard.press('Backspace');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","42"]]'), 'Backspace in a cell did not delete a character');
	await page.keyboard.press('Home');
	await page.keyboard.type('1');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","142"]]'), 'Home then typing did not insert at the start of the cell');

	// Esc leaves the cell: the table stays selected, the cell is selected as a whole, typing replaces its text.
	await page.keyboard.press('Escape');
	// Catches: Esc dropping the table selection, or leaving the caret blinking in the cell.
	check(await until(() => sameCell(1, 1)), 'Esc did not leave the cell selected');
	check(await caretHidden(), 'the caret still shows after Esc');
	const tableId = (await selection()).shapeId;
	check(!!tableId, 'Esc dropped the table selection');
	// F2 edits the last clicked cell, the caret at its end.
	await page.keyboard.press('F2');
	check(await until(() => caretIn(1, 1)), 'F2 did not put the caret in the cell');
	await page.keyboard.type('7');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","1427"]]'), `F2 then typing: ${JSON.stringify(await texts())}`);
	// Enter makes a new paragraph in the cell.
	await page.keyboard.press('Enter');
	await page.keyboard.type('8');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","1427\\n8"]]'), `Enter in a cell: ${JSON.stringify(await texts())}`);
	await page.keyboard.press('Control+z');
	// The typing run (7, Enter, 8) is one undo step, as in a text box; the caret is back in the cell.
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","142"]]'), `Undo after 7, Enter and 8: ${JSON.stringify(await texts())}`);
	check(await until(() => caretIn(1, 1)), 'Undo of the typing run did not put the caret back in the cell');
	await page.keyboard.type('7');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","1427"]]'), `typing after the Undo: ${JSON.stringify(await texts())}`);

	// Tab and Shift+Tab move between cells and select their text.
	p = await centre(td(0, 0));
	await page.mouse.click(p.x, p.y);
	check(await until(() => sameCell(0, 0)), 'the click on the first cell did not select it');
	await page.keyboard.press('Tab');
	// Catches: Tab leaving the table (focus) or demoting a paragraph, instead of going to the next cell.
	check(await until(() => sameCell(0, 1)), 'Tab did not select the next cell');
	await page.keyboard.press('Tab');
	check(await until(() => sameCell(1, 0)), 'Tab at the end of a row did not wrap to the next row');
	await page.keyboard.press('Shift+Tab');
	check(await until(() => sameCell(0, 1)), 'Shift+Tab did not go back to the previous row');

	// Tab in the last cell adds a row (as one undo step), copying the last row's cell properties and height.
	await page.keyboard.press('Tab');
	await page.keyboard.press('Tab');
	check(await until(() => sameCell(1, 1)), 'Tab did not reach the last cell');
	const rowsBefore = (await texts()).length;
	await page.keyboard.press('Tab');
	// Catches: Tab in the last cell doing nothing, or adding a row that is not the last row's style.
	check(await until(async () => (await texts()).length === rowsBefore + 1), 'Tab in the last cell did not add a row');
	check(await until(() => sameCell(2, 0)), 'Tab in the last cell did not select the first cell of the new row');
	xml = await slideXml();
	check(xml.split('<a:tr h="457200"').length - 1 === 3, 'the added row does not have the last row\'s height');
	check(xml.split('marT="45720"').length - 1 === 6, `the added row's cells do not have the last row's cell properties: ${xml.slice(xml.lastIndexOf('<a:tr'))}`);
	await page.keyboard.type('n');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","1427"],["n",""]]'), `typing in the new row: ${JSON.stringify(await texts())}`);
	xml = await slideXml();
	check(xml.includes('sz="1200"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>n</a:t>') || /sz="1200"[^>]*>(<a:[^>]*>)*<a:t>n<\/a:t>/.test(xml), 'text typed into the new row lost the last row\'s text size');
	await page.keyboard.press('Control+z');
	check(await until(async () => JSON.stringify(await texts()) === '[["Name","Value"],["Alpha","1427"],["",""]]'), 'Undo did not take back the typed letter');
	await page.keyboard.press('Control+z');
	// Catches: the added row needing two undo steps (the row and its cells), or Undo leaving the caret in a cell that is gone.
	check(await until(async () => (await texts()).length === rowsBefore), 'one more Undo did not remove the added row');
	check(await until(() => caretIn(1, 1)), 'Undo of the added row did not put the caret back in the last cell');
	await page.keyboard.press('Control+y');
	check(await until(async () => (await texts()).length === rowsBefore + 1), 'Redo did not bring the row back');

	check(errors.length === 0, `error events during normal editing: ${errors}`);

	// ---- a table of merged cells refuses, with a message and an error event ----
	await open(mergedDeck(), 'merged.pptx');
	const mergedXml = await slideXml();
	const errs0 = errors.length;
	p = await centre(td(0, 0));
	await page.mouse.click(p.x, p.y);
	check(await until(() => sameCell(0, 0)), 'a click on a merged cell did not select it');
	await page.keyboard.type('x');
	// Catches: typing into a merged cell being a silent no-op, or an uncaught page error.
	check(await until(async () => /merged/i.test(await message())), `typing into a merged cell showed no message: ${JSON.stringify(await message())}`);
	check(await until(() => errors.length > errs0), 'typing into a merged cell raised no error event');
	check(errors.slice(errs0).every((c) => c === 'table_cell_merged'), `the refusal has the wrong code: ${errors.slice(errs0)}`);
	check((await slideXml()) === mergedXml, 'typing into a merged cell changed the file');
	check(await sameCell(0, 0), 'a refused key dropped the cell selection');
	check((await selection()).shapeId === tableId || !!(await selection()).shapeId, 'a refused key dropped the table selection');
	// The same for F2 + typing, and for Tab past the last cell (it would add a row beside a merged one).
	await page.keyboard.press('Escape');
	await page.keyboard.press('Control+b');
	// Catches: Bold on a table throwing a rolled-back text_body_missing, or doing nothing silently.
	check(await until(async () => /format/i.test(await message())), `Bold on a table showed no message: ${JSON.stringify(await message())}`);
	await page.keyboard.press('Tab');
	check(await until(() => sameCell(1, 0)), 'Tab in a merged table did not go to the next cell');
	const rows = (await texts()).length;
	await page.keyboard.press('Tab');
	check(await until(async () => /merged/i.test(await message())), `Tab past a merged last row showed no message: ${JSON.stringify(await message())}`);
	check((await texts()).length === rows, 'Tab past a merged last row added a row');
	check((await slideXml()) === mergedXml, 'the refusals changed the file');

	// Catches: any of this throwing an uncaught page error.
	check(pageErrors.length === 0, `uncaught page errors: ${pageErrors}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx table cells:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx table cells: click selects, typing replaces, double-click / F2 edit, Tab moves and adds a row, Esc leaves, Undo restores text and cell, merged cells refuse with a message');
