// SPDX-License-Identifier: MIT
/**
 * PowerPoint table behaviour on the built pptx-full demo (Chromium), #1211: a click puts the caret at the click point in the
 * cell (Shift+click, Shift+arrows, a drag, a double-click select text inside it), a click on the table's frame selects the
 * table, typing on a table with no cell picked does nothing, Tab and Shift+Tab move to the next and previous cell and select
 * its text (Tab in the last cell adds a row), Esc leaves the cell with the table selected, F2 edits a cell, Undo restores text
 * and caret, a cell of one space is a cell of text and not an empty one, a merged cell is edited and Tab skips the cells it covers, and
 * Insert > Table opens a columns x rows grid picker (mouse and keyboard) and an "Insert Table..." dialog.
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
	// A locator that never resolves reports itself after 15 s, not 30 (a failing step should fail, not hang the stage).
	page.setDefaultTimeout(15_000);
	const pageErrors = [];
	page.on('pageerror', (e) => pageErrors.push(String(e)));
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	// The demo is still opening its sample: the slide paints before the "Opening..." veil is lifted and before the open is
	// finished (the document name is set last). A load or click now lands on the veil (`div.drop`), or on the error the
	// sample's open reports when this test replaces its deck under it. Wait for the open to finish.
	const veilGone = () => {
		const veil = document.querySelector('.over');
		const name = document.querySelector('[data-doc]');
		return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0) && !!name && name.textContent === 'deck.pptx';
	};
	await page.waitForFunction(veilGone, null, { timeout: 60_000 });
	// This test is about where typed characters land: AutoCorrect (pptx-autocorrect.mjs) would capitalize them.
	await page.evaluate(() => document.querySelector('nitro-pptx').setAttribute('autocorrect', 'off'));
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
		// No veil over the slide (a click would land on `div.drop`) before the next press.
		await page.waitForFunction(() => {
			const veil = document.querySelector('.over');
			return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0);
		}, null, { timeout: 60_000 });
	};
	const td = (r, c) => `td[data-row-index="${r}"][data-cell-index="${c}"]`;
	const rect = (sel) =>
		page.evaluate((s) => {
			const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
			if (!n) return null;
			const r = n.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		}, sel);
	const inSlide = (sel) => page.evaluate((s) => !!document.querySelector('nitro-pptx').shadowRoot.querySelector(s), sel);
	const barrier = () => page.evaluate(() => document.querySelector('nitro-pptx').getContent());
	const saved = async () => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
	const slideXml = async () => {
		await barrier();
		return (await saved())['ppt/slides/slide1.xml']().toString('utf8');
	};
	const texts = async () => cellTexts(await slideXml());
	const textsAre = (want) => async () => JSON.stringify(await texts()) === JSON.stringify(want);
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
	/** The selection highlight rectangles drawn inside cell (r, c): its text is selected. */
	const highlightIn = (r, c) =>
		page.evaluate(([row, col]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const cell = sr.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			const t = cell.getBoundingClientRect();
			return [...sr.querySelectorAll('.nxph-r')].some((n) => {
				const b = n.getBoundingClientRect();
				return b.width > 0 && b.left >= t.left - 1 && b.right <= t.right + 1 && b.top >= t.top - 1 && b.bottom <= t.bottom + 1;
			});
		}, [r, c]);
	/** The caret is in cell (r, c): shown there, or its text is selected (a selection hides the caret bar). */
	const inCell = async (r, c) => (await caretIn(r, c)) || (await highlightIn(r, c));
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
	/** The text of cell (r, c): its box, and the x of the boundary before character `k` (0 = its left edge). */
	const textBox = async (r, c) => {
		await centre(`${td(r, c)} span`);
		return rect(`${td(r, c)} span`);
	};
	const boundaryX = (r, c, k) =>
		page.evaluate(([row, col, at]) => {
			const sp = document.querySelector('nitro-pptx').shadowRoot.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"] span`);
			const rng = document.createRange();
			rng.setStart(sp.firstChild, at);
			rng.setEnd(sp.firstChild, at);
			return rng.getBoundingClientRect().left;
		}, [r, c, k]);
	/** What the click point lands on, for a failure message that says why a click did nothing. */
	const probe = (pt) =>
		page.evaluate(([x, y]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const top = sr.elementFromPoint(x, y);
			return JSON.stringify({ x, y, viewport: [innerWidth, innerHeight], scroll: [scrollX, scrollY], top: top && `${top.localName}.${top.className}`, cell: top && !!top.closest('td') });
		}, [pt.x, pt.y]);
	const FIXTURE = [['Name', 'Value'], ['Alpha', '42']];
	/** Undo until the table holds the fixture texts again. */
	const undoTo = async (want, why) => {
		await page.keyboard.press('Control+z');
		check(await until(textsAre(want)), why);
	};

	// ---- a deck with a formatted table ----
	await open(DECK, 'table.pptx');
	const original = await slideXml();
	check(JSON.stringify(cellTexts(original)) === JSON.stringify(FIXTURE), `the fixture table is not what the test expects: ${JSON.stringify(cellTexts(original))}`);

	// A click puts the caret at the click point, in the cell: the left edge of "Alpha".
	let box = await textBox(1, 0);
	let at = { x: box.x + 1, y: box.y + box.h / 2 };
	await page.mouse.click(at.x, at.y);
	// Catches: a click on a cell selecting the whole cell (or only the table) instead of putting the caret in it.
	check(await until(() => caretIn(1, 0)), `a click did not put the caret in the cell: ${await probe(at)} ${pageErrors}`);
	check(!(await inSlide('[data-testid="table-cell-selected"]')), 'a clicked cell shows as selected as a whole');
	check(!!(await selection()).shapeId, 'the click did not select the table');
	await page.keyboard.type('Q');
	// Catches: the caret landing at the end of the cell text (or replacing it) wherever the click was.
	check(await until(textsAre([['Name', 'Value'], ['QAlpha', '42']])), `typing after a click at the start of "Alpha": ${JSON.stringify(await texts())}`);
	let xml = await slideXml();
	// Catches: the cell write-back rebuilding the cell bare, so it loses its 12pt size, its colour and its margins.
	check(xml.includes('<a:rPr dirty="0" lang="en-US" sz="1200"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>QAlpha</a:t>'), 'the edited run lost its run properties');
	check(xml.split('marT="45720"').length - 1 === 4, 'a cell edit changed the cell properties of the table');
	await undoTo(FIXTURE, 'Undo did not restore the cell text');
	check(await until(() => caretIn(1, 0)), 'Undo did not put the caret back in the cell');

	// A click between "Al" and "pha".
	at = { x: await boundaryX(1, 0, 2), y: box.y + box.h / 2 };
	await page.mouse.click(at.x, at.y);
	await page.keyboard.type('-');
	check(await until(textsAre([['Name', 'Value'], ['Al-pha', '42']])), `typing after a click in the middle of "Alpha": ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (middle click)');

	// A click past the end of the text goes to its end.
	at = { x: box.x + box.w + 3, y: box.y + box.h / 2 };
	await page.mouse.click(at.x, at.y);
	await page.keyboard.type('Z');
	check(await until(textsAre([['Name', 'Value'], ['AlphaZ', '42']])), `typing after a click past the end of "Alpha": ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (end click)');

	// Shift+click extends the selection inside the cell.
	await page.mouse.click(box.x + 1, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'the click at the start did not put the caret in the cell');
	await page.keyboard.down('Shift');
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	await page.keyboard.up('Shift');
	check(await until(() => highlightIn(1, 0)), 'Shift+click did not select text in the cell');
	await page.keyboard.type('W');
	// Catches: Shift+click dropping the cell for the table (or selecting nothing), so the typed letter lands elsewhere.
	check(await until(textsAre([['Name', 'Value'], ['W', '42']])), `typing over a Shift+click selection: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (Shift+click)');

	// Down on the last line of a cell goes to the cell below, Up on the first line to the one above; past the table's edge the caret stays.
	await page.mouse.click(box.x + 1, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'the click before ArrowUp did not put the caret in the cell');
	await page.keyboard.press('ArrowUp');
	// Catches: ArrowUp / ArrowDown stopping at the start or end of the cell's text instead of moving to the next cell.
	check(await until(() => caretIn(0, 0)), 'ArrowUp on the first line did not move the caret to the cell above');
	await page.keyboard.press('Home');
	await page.keyboard.type('U');
	check(await until(textsAre([['UName', 'Value'], ['Alpha', '42']])), `typing after ArrowUp: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (ArrowUp)');
	await page.keyboard.press('Home');
	await page.keyboard.press('ArrowDown');
	check(await until(() => caretIn(1, 0)), 'ArrowDown on the last line did not move the caret to the cell below');
	await page.keyboard.press('ArrowDown');
	await page.keyboard.type('D');
	check(await until(textsAre([['Name', 'Value'], ['AlphaD', '42']])), `typing after ArrowDown in the last row: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (ArrowDown)');

	// Shift+Enter starts a line in the cell, and Home and End go by line there (the break is no text of a run).
	await page.mouse.click(box.x + 1, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'the click before Shift+Enter did not put the caret in the cell');
	await page.keyboard.press('End');
	await page.keyboard.press('Shift+Enter');
	await page.keyboard.type('xy');
	await page.keyboard.press('Home');
	await page.keyboard.type('H');
	await page.keyboard.press('End');
	await page.keyboard.type('E');
	// Catches: Home / End in a cell going to the start / end of the whole cell instead of the line, and Shift+Enter making a
	// new paragraph.
	const byLine = async () => (await slideXml()).split('<a:tr ')[2].split(/<a:tc[ >]/)[1].split(/<a:br\b/).map((l) => [...l.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join(''));
	check(await until(async () => (await byLine()).join('|') === 'Alpha|HxyE'), `Home and End on the second line of a cell: ${JSON.stringify(await byLine())}`);
	for (let i = 0; i < 6 && !(await textsAre(FIXTURE)()); i++) await page.keyboard.press('Control+z');
	check(await until(textsAre(FIXTURE)), 'Undo did not restore the cell text (Shift+Enter)');

	// Shift+Arrow extends it too.
	await page.mouse.click(box.x + 1, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'the click before Shift+Arrow did not put the caret in the cell');
	await page.keyboard.press('Shift+ArrowRight');
	await page.keyboard.press('Shift+ArrowRight');
	await page.keyboard.type('X');
	check(await until(textsAre([['Name', 'Value'], ['Xpha', '42']])), `typing over a Shift+Arrow selection: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (Shift+Arrow)');

	// A drag along the text selects it.
	await page.mouse.move(box.x + 1, box.y + box.h / 2);
	await page.mouse.down();
	await page.mouse.move(box.x + box.w + 3, box.y + box.h / 2, { steps: 6 });
	await page.mouse.up();
	await page.keyboard.type('D');
	// Catches: a drag in a cell moving the table (or selecting nothing) instead of selecting the cell's text.
	check(await until(textsAre([['Name', 'Value'], ['D', '42']])), `typing over a dragged selection: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (drag)');

	// A double-click selects the word.
	await page.mouse.dblclick(box.x + box.w / 2, box.y + box.h / 2);
	await page.keyboard.type('Y');
	check(await until(textsAre([['Name', 'Value'], ['Y', '42']])), `typing over a double-clicked word: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell text (double-click)');

	// A click on the table's frame selects the table: no caret, and typing does nothing to any cell.
	const slide = await rect('[aria-roledescription=slide]');
	await page.mouse.click(slide.x + slide.w - 8, slide.y + slide.h - 8);
	check(await until(async () => !(await selection()).shapeId), 'a click on the empty slide did not clear the selection');
	const frame = await rect('[data-pptx-kind="table"]');
	await page.mouse.click(frame.x + 2, frame.y + frame.h / 2);
	// Catches: a click on the frame putting the caret into a cell (or doing nothing), instead of selecting the table.
	check(await until(async () => !!(await selection()).shapeId), `a click on the table's frame did not select the table: ${JSON.stringify(await selection())}`);
	check(await caretHidden(), 'a click on the table frame left a caret showing');
	const tableId = (await selection()).shapeId;
	const errsTyping = errors.length;
	await page.keyboard.type('kz');
	await page.keyboard.press('Enter');
	await barrier();
	// Catches: typing on a table selected as a whole silently editing cell (0,0), a cell nobody picked.
	check(JSON.stringify(await texts()) === JSON.stringify(FIXTURE), `typing on a table with no cell picked edited a cell: ${JSON.stringify(await texts())}`);
	check(errors.length === errsTyping, `typing on a selected table raised error events: ${errors.slice(errsTyping)}`);
	check((await selection()).shapeId === tableId, 'typing on a selected table dropped the table selection');
	check(await caretHidden(), 'typing on a selected table started a caret');

	// Tab from the whole table goes to the first cell and selects its text.
	await page.keyboard.press('Tab');
	check(await until(() => inCell(0, 0)), 'Tab on a selected table did not go to the first cell');
	check(await until(() => highlightIn(0, 0)), 'Tab did not select the text of the first cell');
	await page.keyboard.type('N');
	check(await until(textsAre([['N', 'Value'], ['Alpha', '42']])), `typing after Tab replaces the cell's text: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the first cell');

	// Esc leaves the cell: the table stays selected, no caret, and typing still does nothing.
	box = await textBox(1, 1);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(1, 1)), 'a click on the last cell did not put the caret in it');
	await page.keyboard.type('5');
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '425']])), `typing at the end of "42": ${JSON.stringify(await texts())}`);
	await page.keyboard.press('Backspace');
	check(await until(textsAre(FIXTURE)), 'Backspace in a cell did not delete a character');
	await page.keyboard.press('Home');
	await page.keyboard.type('1');
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '142']])), 'Home then typing did not insert at the start of the cell');
	await page.keyboard.press('Escape');
	// Catches: Esc dropping the table selection, or leaving the caret blinking in the cell.
	check(await until(() => caretHidden()), 'the caret still shows after Esc');
	check((await selection()).shapeId === tableId, 'Esc dropped the table selection');
	await page.keyboard.type('v');
	await barrier();
	check(JSON.stringify(await texts()) === JSON.stringify([['Name', 'Value'], ['Alpha', '142']]), `typing after Esc edited the cell it left: ${JSON.stringify(await texts())}`);
	// F2 edits the last cell, the caret at its end.
	await page.keyboard.press('F2');
	check(await until(() => caretIn(1, 1)), 'F2 did not put the caret in the cell');
	await page.keyboard.type('7');
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '1427']])), `F2 then typing: ${JSON.stringify(await texts())}`);
	// Enter makes a new paragraph in the cell.
	await page.keyboard.press('Enter');
	await page.keyboard.type('8');
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '1427\n8']])), `Enter in a cell: ${JSON.stringify(await texts())}`);
	await page.keyboard.press('Control+z');
	// The typing run (7, Enter, 8) is one undo step, as in a text box; the caret is back in the cell.
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '142']])), `Undo after 7, Enter and 8: ${JSON.stringify(await texts())}`);
	check(await until(() => caretIn(1, 1)), 'Undo of the typing run did not put the caret back in the cell');
	// Then the "1", the Backspace and the "5" are one step each.
	for (const want of ['42', '425', '42']) {
		await page.keyboard.press('Control+z');
		check(await until(textsAre([['Name', 'Value'], ['Alpha', want]])), `Undo of the earlier typing: wanted ${want}, got ${JSON.stringify(await texts())}`);
	}

	// Tab and Shift+Tab move between cells and select their text.
	box = await textBox(0, 0);
	await page.mouse.click(box.x + box.w / 2, box.y + box.h / 2);
	check(await until(() => caretIn(0, 0)), 'the click on the first cell did not put the caret in it');
	await page.keyboard.press('Tab');
	// Catches: Tab leaving the table (focus) or demoting a paragraph, instead of going to the next cell.
	check(await until(() => inCell(0, 1)), 'Tab did not go to the next cell');
	// Catches: Tab moving the caret to the next cell without selecting its text (the typed letter would append to "Value").
	check(await until(() => highlightIn(0, 1)), 'Tab did not select the text of the next cell');
	await page.keyboard.type('T');
	check(await until(textsAre([['Name', 'T'], ['Alpha', '42']])), `typing after Tab: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell after Tab and typing');
	await page.keyboard.press('Tab');
	check(await until(() => inCell(1, 0)), 'Tab at the end of a row did not wrap to the next row');
	await page.keyboard.press('Shift+Tab');
	check(await until(() => inCell(0, 1)), 'Shift+Tab did not go back to the previous row');
	await page.keyboard.press('Shift+Tab');
	check(await until(() => inCell(0, 0)), 'Shift+Tab did not go to the previous cell');
	check(await until(() => highlightIn(0, 0)), 'Shift+Tab did not select the text of the previous cell');
	await page.keyboard.type('S');
	check(await until(textsAre([['S', 'Value'], ['Alpha', '42']])), `typing after Shift+Tab: ${JSON.stringify(await texts())}`);
	await undoTo(FIXTURE, 'Undo did not restore the cell after Shift+Tab and typing');
	// Catches: text typed right after Tab, before the next cell has the caret, landing in the cell Tab left.
	box = await textBox(0, 0);
	await page.mouse.click(box.x + box.w / 2, box.y + box.h / 2);
	check(await until(() => caretIn(0, 0)), 'the click on the first cell did not put the caret in it');
	for (const t of ['x', 'y', 'z']) {
		await page.keyboard.press('Tab');
		await page.keyboard.type(t);
	}
	check(await until(textsAre([['Name', 'x'], ['y', 'z']])), `filling cells with Tab in between, quickly: ${JSON.stringify(await texts())}`);
	await page.keyboard.press('Control+z');
	await page.keyboard.press('Control+z');
	await undoTo(FIXTURE, 'Undo did not restore the cells filled quickly');

	// Tab in the last cell adds a row (as one undo step), copying the last row's cell properties and height.
	box = await textBox(1, 1);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(1, 1)), 'the click on the last cell did not put the caret in it');
	const rowsBefore = (await texts()).length;
	await page.keyboard.press('Tab');
	// Catches: Tab in the last cell doing nothing, or adding a row that is not the last row's style.
	check(await until(async () => (await texts()).length === rowsBefore + 1), 'Tab in the last cell did not add a row');
	check(await until(() => caretIn(2, 0)), 'Tab in the last cell did not put the caret in the first cell of the new row');
	xml = await slideXml();
	check(xml.split('<a:tr h="457200"').length - 1 === 3, 'the added row does not have the last row\'s height');
	check(xml.split('marT="45720"').length - 1 === 6, `the added row's cells do not have the last row's cell properties: ${xml.slice(xml.lastIndexOf('<a:tr'))}`);
	// An empty cell is the painter's stand-in; a cell holding one space is a cell of text, in the DOM and for the caret.
	check(await inSlide(`${td(2, 0)} [data-pptx-empty-cell]`), 'an empty cell is not marked as the painter\'s empty-cell stand-in');
	await page.keyboard.type(' ');
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '42'], [' ', '']])), `typing a space in the new cell: ${JSON.stringify(await texts())}`);
	// Catches: a cell holding one space painting the empty-cell stand-in, which the caret code reads as no text.
	check(await until(async () => !(await inSlide(`${td(2, 0)} [data-pptx-empty-cell]`))), 'a cell holding one space looks like an empty cell in the DOM');
	// Catches: the caret code reading a one-space cell as empty, so the caret sits at the cell's left edge, before the space.
	const caretLeft = () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[part="pptx-caret"]').getBoundingClientRect().left);
	check(await until(async () => Math.abs((await caretLeft()) - (await boundaryX(2, 0, 1))) < 1.5), `the caret in a one-space cell is not after the space: caret ${await caretLeft()}, end of the space ${await boundaryX(2, 0, 1)}`);
	await page.keyboard.type('a');
	// Catches: the caret treating a one-space cell as empty, so the next letter lands before the space.
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '42'], [' a', '']])), `typing after a space in a cell: ${JSON.stringify(await texts())}`);
	await page.keyboard.press('Backspace');
	await page.keyboard.press('Backspace');
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '42'], ['', '']])), `Backspace over "a" and the space: ${JSON.stringify(await texts())}`);
	check(await until(() => inSlide(`${td(2, 0)} [data-pptx-empty-cell]`)), 'a cell emptied again is not marked as empty');
	await page.keyboard.type('n');
	check(await until(textsAre([['Name', 'Value'], ['Alpha', '42'], ['n', '']])), `typing in the new row: ${JSON.stringify(await texts())}`);
	xml = await slideXml();
	check(xml.includes('sz="1200"><a:solidFill><a:srgbClr val="000000"/></a:solidFill></a:rPr><a:t>n</a:t>') || /sz="1200"[^>]*>(<a:[^>]*>)*<a:t>n<\/a:t>/.test(xml), 'text typed into the new row lost the last row\'s text size');
	// Undo takes back the letter, the Backspaces, the letters typed, then the row (each run of one kind is one step).
	for (let n = 0; n < 4 && (await texts()).length > rowsBefore; n++) {
		await page.keyboard.press('Control+z');
		await barrier();
	}
	// Catches: the added row needing two undo steps (the row and its cells), or Undo leaving the caret in a cell that is gone.
	check(await until(async () => (await texts()).length === rowsBefore), `Undo did not remove the added row: ${JSON.stringify(await texts())}`);
	check(await until(() => caretIn(1, 1)), 'Undo of the added row did not put the caret back in the last cell');
	await page.keyboard.press('Control+y');
	check(await until(async () => (await texts()).length === rowsBefore + 1), 'Redo did not bring the row back');

	check(errors.length === 0, `error events during normal editing: ${errors}`);

	// ---- Insert > Table: a columns x rows grid picker ----
	await open(DECK, 'picker.pptx');
	const rowsOf = async () => ((await slideXml()).match(/<a:tr[ >]/g) || []).length;
	const colsOf = async () => ((await slideXml()).match(/<a:gridCol[ >]/g) || []).length;
	const tableCount = async () => ((await slideXml()).match(/<a:tbl>/g) || []).length;
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	const tableBtn = page.getByRole('button', { name: 'Insert a table' });
	const picker = page.locator('[data-testid="table-picker"]');
	const label = page.locator('[data-testid="table-picker-label"]');
	const cell = (c, r) => page.locator(`[data-testid="table-picker-cell-${c}x${r}"]`);
	const lit = () => page.locator('[data-testid="table-picker-grid"] [data-on]').count();
	// Catches: a table the picker inserts changing the document before a size is chosen.
	check((await tableCount()) === 1 && (await rowsOf()) === 2 && (await colsOf()) === 2, 'the fixture does not start with one 2 x 2 table');

	// Mouse: hover highlights a block and names it; a click inserts that size, selected.
	await tableBtn.click();
	check(await until(() => picker.isVisible()), 'the Table button did not open the grid picker');
	check((await picker.locator('[data-testid="table-picker-dialog"]').textContent()) === 'Insert Table...', 'the picker has no "Insert Table..." item under the grid');
	await cell(4, 3).hover();
	// Catches: hover highlighting the wrong block, or the label not naming the size (columns x rows, as Office does).
	check(await until(async () => (await label.textContent()) === '4 x 3 Table'), `the label for 4 columns and 3 rows reads ${JSON.stringify(await label.textContent())}`);
	check((await lit()) === 12, `hovering 4 x 3 highlighted ${await lit()} cells`);
	await cell(2, 1).hover();
	check(await until(async () => (await label.textContent()) === '2 x 1 Table'), 'the label did not follow the hover back to 2 x 1');
	check((await lit()) === 2, `hovering 2 x 1 highlighted ${await lit()} cells`);
	await cell(4, 3).click();
	check(await until(async () => (await tableCount()) === 2), 'a click on the grid did not insert a table');
	// Catches: the picker's N x M being ignored (always 2 x 2), or rows and columns swapped.
	check((await rowsOf()) === 2 + 3 && (await colsOf()) === 2 + 4, `the 4 x 3 table has ${(await rowsOf()) - 2} rows and ${(await colsOf()) - 2} columns`);
	check(!(await picker.isVisible()), 'the picker stayed open after an insert');
	check(await until(async () => !!(await selection()).shapeId && (await selection()).shapeId !== tableId), 'the inserted table is not the selection');

	// Keyboard: Enter opens the picker with the grid focused; the arrows grow and shrink; Enter inserts; Esc closes.
	await tableBtn.focus();
	await page.keyboard.press('Enter');
	check(await until(() => picker.isVisible()), 'Enter on the Table button did not open the picker');
	check(await until(async () => (await label.textContent()) === '1 x 1 Table'), `the keyboard picker starts at ${JSON.stringify(await label.textContent())}`);
	for (const key of ['ArrowRight', 'ArrowRight', 'ArrowDown']) await page.keyboard.press(key);
	check(await until(async () => (await label.textContent()) === '3 x 2 Table'), `Right, Right, Down gave ${JSON.stringify(await label.textContent())}`);
	await page.keyboard.press('ArrowLeft');
	await page.keyboard.press('ArrowUp');
	// Catches: an arrow growing without limit, or shrinking past one cell.
	check(await until(async () => (await label.textContent()) === '2 x 1 Table'), `Left, Up gave ${JSON.stringify(await label.textContent())}`);
	for (const key of ['ArrowLeft', 'ArrowLeft', 'ArrowUp']) await page.keyboard.press(key);
	check((await label.textContent()) === '1 x 1 Table', `shrinking past one cell gave ${JSON.stringify(await label.textContent())}`);
	for (let n = 0; n < 12; n++) await page.keyboard.press('ArrowRight');
	for (let n = 0; n < 10; n++) await page.keyboard.press('ArrowDown');
	check((await label.textContent()) === '10 x 8 Table', `growing past the grid gave ${JSON.stringify(await label.textContent())}`);
	for (let n = 0; n < 7; n++) await page.keyboard.press('ArrowLeft');
	for (let n = 0; n < 5; n++) await page.keyboard.press('ArrowUp');
	check((await label.textContent()) === '3 x 3 Table', `Left x7 and Up x5 gave ${JSON.stringify(await label.textContent())}`);
	await page.keyboard.press('Enter');
	check(await until(async () => (await tableCount()) === 3), 'Enter in the picker did not insert a table');
	check((await rowsOf()) === 2 + 3 + 3 && (await colsOf()) === 2 + 4 + 3, 'the 3 x 3 table from the keyboard has the wrong size');
	check(!(await picker.isVisible()), 'the picker stayed open after Enter');
	await tableBtn.focus();
	await page.keyboard.press('Enter');
	check(await until(() => picker.isVisible()), 'the picker did not open the second time');
	await page.keyboard.press('Escape');
	// Catches: Esc leaving the picker open, or inserting.
	check(await until(async () => !(await picker.isVisible())), 'Esc did not close the picker');
	check((await tableCount()) === 3, 'Esc inserted a table');
	// Office gives the keyboard back to the slide, not to the ribbon button.
	check(await page.evaluate(() => !!document.activeElement?.closest('nitro-pptx')), 'the slide did not get the keyboard back after Esc');

	// "Insert Table..." opens a rows and columns dialog.
	await tableBtn.click();
	await picker.locator('[data-testid="table-picker-dialog"]').click();
	const dialog = page.locator('[data-testid="table-dialog"]');
	check(await until(() => dialog.isVisible()), 'the "Insert Table..." item did not open the dialog');
	check(!(await picker.isVisible()), 'the picker stayed open under the dialog');
	await page.locator('[data-testid="table-dialog-cols"]').fill('0');
	await page.locator('[data-testid="table-dialog-ok"]').click();
	// Catches: a size of zero being clamped into a table instead of refused with a message.
	check(await until(async () => /whole number/.test((await dialog.locator('[data-e]').textContent()) || '')), 'a size of 0 columns showed no message');
	check((await tableCount()) === 3, 'a refused size inserted a table');
	await page.locator('[data-testid="table-dialog-cols"]').fill('6');
	await page.locator('[data-testid="table-dialog-rows"]').fill('4');
	await page.keyboard.press('Enter');
	check(await until(async () => (await tableCount()) === 4), 'Enter in the dialog did not insert a table');
	check((await rowsOf()) === 2 + 3 + 3 + 4 && (await colsOf()) === 2 + 4 + 3 + 6, 'the dialog\'s 6 x 4 table has the wrong size');
	check(!(await dialog.isVisible().catch(() => false)), 'the dialog stayed open after OK');
	await page.keyboard.press('Control+z');
	check(await until(async () => (await tableCount()) === 3), 'Undo did not take the dialog table back out in one step');
	check(errors.length === 0, `error events from the table picker: ${errors}`);

	// ---- a table of merged cells: the cell a merge starts in is edited like any cell; the cells it covers are not painted ----
	await open(mergedDeck(), 'merged.pptx');
	const mergedXml = await slideXml();
	const errs0 = errors.length;
	box = await textBox(0, 0);
	await page.mouse.click(box.x + box.w / 2, box.y + box.h / 2);
	check(await until(() => caretIn(0, 0)), 'a click on a merged cell did not put the caret in it');
	await page.keyboard.type('x');
	// Catches: a merged cell refusing text (it was refused before Merge Cells existed), or typing into it changing another cell.
	check(await until(async () => (await slideXml()) !== mergedXml), 'typing into a merged cell changed nothing');
	check(JSON.stringify(cellTexts(await slideXml())[0]).includes('x') && JSON.stringify(cellTexts(await slideXml())[1]) === JSON.stringify(cellTexts(mergedXml)[1]), `typing into a merged cell gave ${JSON.stringify(cellTexts(await slideXml()))}`);
	check(errors.length === errs0, `typing into a merged cell raised an error event: ${errors.slice(errs0)}`);
	check(!!(await selection()).shapeId, 'typing in a merged cell dropped the table selection');
	await page.keyboard.press('Control+z');
	check(await until(async () => (await slideXml()) === mergedXml), 'Ctrl+Z did not take the typed letter out of the merged cell');
	await page.keyboard.press('Escape');
	await page.keyboard.press('Control+b');
	// Catches: Bold on a table throwing a rolled-back text_body_missing, or leaving some of its cells as they were (#1269).
	const plainRuns = (xml) => [...xml.matchAll(/<a:r>(.*?)<\/a:r>/gs)].filter((m) => m[1].includes('<a:t>') && !/<a:rPr[^>]* b="1"/.test(m[1])).length;
	const tableOf = (xml) => xml.slice(xml.indexOf('<a:tbl>'), xml.indexOf('</a:tbl>')).replace(/<a:tc hMerge="1">.*?<\/a:tc>/gs, '');
	check(await until(async () => plainRuns(tableOf(await slideXml())) === 0), `Bold on a table left ${plainRuns(tableOf(await slideXml()))} pieces of its text as they were`);
	check(errors.length === errs0, `Bold on a table raised an error event: ${errors.slice(errs0)}`);
	await page.keyboard.press('Control+z');
	check(await until(async () => (await slideXml()) === mergedXml), 'one Ctrl+Z did not take Bold off the whole table');
	// Tab in a merged table goes cell to cell, over the cells a merge covers; Tab past the last cell adds a row after a merged one.
	const errsTab = errors.length;
	await page.keyboard.press('Tab');
	check(await until(() => inCell(0, 0)), 'Tab on a merged table did not go to its first cell');
	await page.keyboard.press('Tab');
	check(await until(() => inCell(1, 0)), 'Tab in a merged table did not skip to the next cell it paints');
	const rows = (await texts()).length;
	await page.keyboard.press('Tab');
	check(await until(async () => (await texts()).length === rows + 1), 'Tab past a merged last row did not add a row');
	check(errors.length === errsTab, `Tab in a merged table raised an error event: ${errors.slice(errsTab)}`);
	await page.keyboard.press('Control+z');
	check(await until(async () => (await slideXml()) === mergedXml), 'one Ctrl+Z did not take the added row out of the merged table');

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
console.log('ok pptx table cells: click puts the caret at the click point, Shift+click / Shift+arrows / drag / double-click select in the cell, the frame selects the table, typing on a selected table does nothing, Tab selects the next cell\'s text and adds a row at the end, Esc leaves, a one-space cell is text, Undo restores, a merged cell is edited and Tab skips what it covers, the Insert > Table grid and dialog');
