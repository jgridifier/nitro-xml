// SPDX-License-Identifier: MIT
/**
 * Word tables are editable on the built docx-full demo (Chromium), #522.
 * Run: node tests/interaction/docx-table.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a click inside a table cell leaving the caret in the previous paragraph (typing then
 * lands outside the table); Tab / Shift+Tab / Up / Down / Left / Right not moving through cells;
 * Tab in the last cell not adding a row; the Table Layout tab showing outside a table; insert and
 * delete row / column not saving valid w:tbl markup; any table edit taking more than one undo step.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';
import { writeFileSync } from 'node:fs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-table-site');
/** Set to a directory to keep the saved, table-edited documents (for the Open XML / LibreOffice validators). */
const KEEP = process.env.DOCX_TABLE_KEEP || '';
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
const server = createServer((req, rsp) => {
	try {
		const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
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

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });
	await page.waitForTimeout(600);

	/** Part names and the bytes of [Content_Types].xml / the relationships: what Word needs to open the package. */
	const packageParts = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		const z = zipEntries(bytes);
		return { names: Object.keys(z).sort().join('|'), types: z['[Content_Types].xml']().toString('utf8'), rels: z['word/_rels/document.xml.rels']().toString('utf8') };
	};
	const docXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		return zipEntries(bytes)['word/document.xml']().toString('utf8');
	};
	/** Text of each row's cells, from the saved w:tbl (first table). */
	const tableRows = async () => {
		const xml = await docXml();
		const tbl = /<w:tbl>[\s\S]*?<\/w:tbl>/.exec(xml)?.[0] || '';
		return (tbl.match(/<w:tr[ >][\s\S]*?<\/w:tr>/g) || []).map((tr) =>
			(tr.match(/<w:tc>[\s\S]*?<\/w:tc>/g) || []).map((tc) => (tc.match(/<w:t[ >][^<]*|<w:t>[^<]*/g) || []).map((t) => t.replace(/^<w:t[^>]*>/, '')).join('')),
		);
	};
	/** Client rect of the painted line whose text starts with `text`. */
	const lineRect = (text) =>
		page.evaluate((t) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim() === t || (n.textContent || '').trim().startsWith(t));
			if (!line) return null;
			const r = line.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		}, text);
	const clickEnd = async (text) => {
		const r = await lineRect(text);
		if (!r) throw new Error(`no painted line starting ${JSON.stringify(text)}`);
		// Just right of the text, inside the cell.
		const x = await page.evaluate((t) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim().startsWith(t));
			const spans = [...line.querySelectorAll('span')].filter((s) => s.textContent);
			return spans[spans.length - 1].getBoundingClientRect().right + 3;
		}, text);
		await page.mouse.click(x, r.y + r.h / 2);
		await page.waitForTimeout(250);
	};
	const caretBox = () =>
		page.evaluate(() => {
			const c = document.querySelector('nitro-docx').shadowRoot.querySelector('.nxc');
			if (!c || getComputedStyle(c).display === 'none') return null;
			const r = c.getBoundingClientRect();
			return { x: r.x, y: r.y, h: r.height };
		});
	const tab = (name) => page.locator(`[role=tab][data-t="${name}"]`);
	const cmd = async (id) => {
		await page.locator(`button.rb[data-testid="ribbon-command-${id}"]`).click();
		await page.waitForTimeout(500);
	};
	const press = async (k, n = 1) => {
		for (let i = 0; i < n; i++) await page.keyboard.press(k);
		await page.waitForTimeout(300);
	};

	/** Load notes.docx afresh and wait for its edit session. */
	const reload = async () => {
		await page.evaluate(async () => {
			const el = document.querySelector('nitro-docx');
			const ready = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
			await el.loadBuffer(await (await fetch('./samples/notes.docx')).arrayBuffer(), 'notes.docx');
			await ready;
		});
		await page.waitForTimeout(600);
	};
	/** Rows, cells per row and gridCol count of the first saved w:tbl, plus the table count. */
	const shape = async () => {
		const xml = await docXml();
		const tbls = xml.match(/<w:tbl>[\s\S]*?<\/w:tbl>/g) || [];
		const tbl = tbls[0] || '';
		const trs = tbl.match(/<w:tr[ >][\s\S]*?<\/w:tr>/g) || [];
		return {
			tables: tbls.length,
			rows: trs.length,
			cells: trs.map((tr) => (tr.match(/<w:tc>/g) || []).length),
			grid: (tbl.match(/<w:gridCol /g) || []).length,
			xml,
		};
	};
	const selText = () => page.evaluate(() => document.querySelector('nitro-docx')._nxSel?.text ?? '');
	const ctxTab = () => tab('Table Layout');
	const undo = async () => {
		await page.locator('nitro-docx').focus();
		await page.keyboard.press('Control+z');
		await page.waitForTimeout(500);
	};

	// 1. #522: click in a body paragraph, then in a cell; typing lands in the cell.
	const body = await lineRect('This sample document');
	check(!!body, 'no body paragraph painted');
	await page.mouse.click(body.x + 40, body.y + body.h / 2);
	await page.waitForTimeout(250);
	check(!(await ctxTab().isVisible()), 'Table Layout tab shows while the caret is outside a table');
	await clickEnd('Files opened');
	await page.keyboard.type('ZZ');
	await page.waitForTimeout(400);
	let rows = await tableRows();
	check(rows[1]?.[0] === 'Files openedZZ', `typing after a cell click did not land in the cell: ${JSON.stringify(rows[1])}`);
	check(!/docuZZ|ZZment/.test(await docXml()), 'typing leaked into the body paragraph');
	await clickEnd('12,400');
	await page.keyboard.type('Q');
	await page.waitForTimeout(400);
	rows = await tableRows();
	check(rows[1]?.[1] === '12,400Q', `numeric cell click did not land: ${JSON.stringify(rows[1])}`);
	check(await ctxTab().isVisible(), 'Table Layout tab is not shown with the caret in a table');
	await undo();
	await undo();
	rows = await tableRows();
	check(rows[1]?.[0] === 'Files opened' && rows[1]?.[1] === '12,400', `undo of cell typing: ${JSON.stringify(rows[1])}`);

	// 2. Tab / Shift+Tab walk the cells and select what they enter; Tab in the last cell adds a row.
	await reload();
	await clickEnd('Metric');
	await press('Tab');
	check((await selText()) === 'Q2', `Tab did not select the next cell: ${JSON.stringify(await selText())}`);
	await press('Tab');
	check((await selText()) === 'Q3', 'second Tab did not reach the third cell');
	await press('Tab');
	check((await selText()) === 'Files opened', 'Tab at the end of a row did not wrap to the next row');
	await press('Tab', 1);
	await press('Tab', 1);
	await press('Tab', 1);
	check((await selText()) === 'Median open time', 'Tab did not step on to the third row');
	await press('Tab', 1);
	await press('Shift+Tab');
	check((await selText()) === 'Median open time', 'Shift+Tab did not come back one cell');
	// One key at a time: a second key typed before the selection replace settles would replace again.
	await page.keyboard.type('Z');
	for (let i = 0; i < 40 && (await tableRows())[2]?.[0] !== 'Z'; i++) await page.waitForTimeout(100);
	await page.keyboard.type('ed');
	await page.waitForTimeout(400);
	rows = await tableRows();
	check(rows[2]?.[0] === 'Zed', `typing over the Tab selection did not replace the cell: ${JSON.stringify(rows[2])}`);
	await clickEnd('99.7%');
	let sh = await shape();
	check(sh.rows === 4, 'fixture table is not 4 rows');
	await press('Tab');
	sh = await shape();
	check(sh.rows === 5 && sh.cells.every((n) => n === 3), `Tab in the last cell did not add a full row: ${JSON.stringify(sh.cells)}`);
	await page.keyboard.type('New');
	await page.waitForTimeout(400);
	rows = await tableRows();
	check(rows[4]?.[0] === 'New', `typing in the new row went elsewhere: ${JSON.stringify(rows[4])}`);
	await undo();
	await undo();
	sh = await shape();
	check(sh.rows === 4, `undo of Tab-added row left ${sh.rows} rows`);

	// 3. Up / Down keep the column; Left / Right cross cell edges.
	await reload();
	await clickEnd('12,400');
	await press('ArrowDown');
	await page.keyboard.type('D');
	await page.waitForTimeout(300);
	rows = await tableRows();
	check(rows[2]?.[1] === '410 msD', `ArrowDown left the column: ${JSON.stringify(rows[2])}`);
	await press('ArrowUp');
	await press('ArrowUp');
	await page.keyboard.type('U');
	await page.waitForTimeout(300);
	rows = await tableRows();
	check(rows[0]?.[1] === 'Q2U', `ArrowUp x2 did not reach the header cell above: ${JSON.stringify(rows[0])}`);
	await reload();
	await clickEnd('Metric');
	await press('ArrowRight');
	await page.keyboard.type('R');
	await page.waitForTimeout(300);
	rows = await tableRows();
	check(rows[0]?.[1] === 'RQ2', `ArrowRight did not cross into the next cell: ${JSON.stringify(rows[0])}`);
	await press('ArrowLeft', 2); // past the typed R, then over the cell edge
	await page.keyboard.type('L');
	await page.waitForTimeout(300);
	rows = await tableRows();
	check(rows[0]?.[0] === 'MetricL', `ArrowLeft did not cross back: ${JSON.stringify(rows[0])}`);

	// 4. Table Layout ribbon: insert and delete rows and columns, each one undo step.
	await reload();
	await clickEnd('Files opened');
	check(await ctxTab().isVisible(), 'Table Layout tab missing in a table');
	await ctxTab().click();
	const orig = await shape();
	const parts0 = await packageParts();
	await cmd('tablelayout.row-below');
	sh = await shape();
	check(sh.rows === 5 && sh.cells.every((n) => n === 3) && sh.grid === 3, `Insert Below: ${JSON.stringify(sh.cells)}`);
	await cmd('tablelayout.row-above');
	sh = await shape();
	check(sh.rows === 6, `Insert Above gave ${sh.rows} rows`);
	await cmd('tablelayout.col-right');
	sh = await shape();
	check(sh.cells.every((n) => n === 4) && sh.grid === 4, `Insert Right: cells ${JSON.stringify(sh.cells)} grid ${sh.grid}`);
	await cmd('tablelayout.col-left');
	sh = await shape();
	check(sh.cells.every((n) => n === 5) && sh.grid === 5, `Insert Left: cells ${JSON.stringify(sh.cells)} grid ${sh.grid}`);
	check(await ctxTab().isVisible(), 'Table Layout tab vanished after an edit inside the table');
	if (KEEP) {
		mkdirSync(KEEP, { recursive: true });
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		writeFileSync(join(KEEP, 'table-edited.docx'), bytes);
	}
	await page.keyboard.type('here');
	await page.waitForTimeout(300);
	await cmd('tablelayout.delete-column');
	sh = await shape();
	check(sh.cells.every((n) => n === 4) && sh.grid === 4, `Delete Column: cells ${JSON.stringify(sh.cells)} grid ${sh.grid}`);
	await cmd('tablelayout.delete-row');
	sh = await shape();
	check(sh.rows === 5, `Delete Row gave ${sh.rows} rows`);
	const parts1 = await packageParts();
	check(parts1.names === parts0.names && parts1.types === parts0.types && parts1.rels === parts0.rels, 'a table edit changed the package parts, content types or relationships');
	// Undo walks back one step per edit: delete row, delete column, typing, then the inserts.
	await undo();
	check((await shape()).rows === 6, 'undo did not restore the deleted row in one step');
	await undo();
	check((await shape()).cells.every((n) => n === 5), 'undo did not restore the deleted column in one step');
	await undo();
	await undo();
	check((await shape()).cells.every((n) => n === 4), 'undo of Insert Left was not one step');
	await undo();
	check((await shape()).cells.every((n) => n === 3), 'undo of Insert Right was not one step');
	await undo();
	await undo();
	sh = await shape();
	check(sh.rows === orig.rows && sh.grid === orig.grid, `undo did not bring the table back: ${JSON.stringify(sh.cells)}`);
	check(sh.xml === orig.xml, 'saved document differs from the original after undoing every table edit');
	// Redo reapplies.
	await page.keyboard.press('Control+y');
	await page.waitForTimeout(400);
	check((await shape()).rows === 5, 'redo did not reapply Insert Below');

	// 5. Delete Table removes the w:tbl and undo brings it back; leaving the table hides the tab.
	await cmd('tablelayout.delete-table');
	sh = await shape();
	check(sh.tables === 0, 'Delete Table left the w:tbl in the saved file');
	await undo();
	check((await shape()).tables === 1, 'undo of Delete Table did not restore the table');
	const b2 = await lineRect('This sample document');
	await page.mouse.click(b2.x + 40, b2.y + b2.h / 2);
	await page.waitForTimeout(300);
	check(!(await ctxTab().isVisible()), 'Table Layout tab still shown after the caret left the table');
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx table:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx table');
