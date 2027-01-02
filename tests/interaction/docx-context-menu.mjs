// SPDX-License-Identifier: MIT
/**
 * Word's right-click menu, and the dialogs' title bar, on the built docx-full demo (Chromium).
 * Run: node tests/interaction/docx-context-menu.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: the browser's own menu instead of the editor's; a right-click that leaves the caret where it was, or that drops
 * the selection it is on; Cut and Copy offered with nothing selected; no table rows inside a table, or table rows outside
 * one; a row that does not run its command; rows whose labels do not line up under their icons; Escape that does not give
 * the document its keys back; a dialog that its title does not move or its close mark does not close; in a narrow window,
 * tabs that lie under the collapse button, or a picked tab that stays out of view.
 * Every wait is on state, never a fixed delay.
 */
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const WAIT = { timeout: 20_000 };
const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage();
	await page.goto(`${server.url}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const el = document.querySelector('nitro-docx');
		return !!(el && el.document && el._nxCaretAt && el._nxWordMenu && el.shadowRoot.querySelector('.dve-print-line'));
	}, null, { timeout: 60_000 });
	await page.evaluate(() => document.querySelector('nitro-docx').document.whenEditReady());

	const menu = () =>
		page.evaluate(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const m = sr.querySelector('.nx-cx:not([data-sub])');
			if (!m) return null;
			const rows = [...m.querySelectorAll(':scope > [role=menuitem]')];
			const labelLeft = (b) => {
				const r = document.createRange();
				r.selectNodeContents([...b.childNodes].find((n) => n.nodeType === 3));
				return Math.round(r.getBoundingClientRect().left);
			};
			return {
				label: m.getAttribute('aria-label'),
				rows: rows.map((b) => b.textContent),
				off: rows.filter((b) => b.getAttribute('aria-disabled') === 'true').map((b) => b.textContent),
				icons: rows.filter((b) => b.querySelector('svg')).length,
				lefts: [...new Set(rows.map(labelLeft))],
			};
		});
	const opened = async (what) => {
		await page.waitForFunction(() => !!document.querySelector('nitro-docx').shadowRoot.querySelector('.nx-cx'), null, WAIT).catch(() => {
			throw new Error(`no menu: ${what}`);
		});
		return menu();
	};
	const closed = () => page.waitForFunction(() => !document.querySelector('nitro-docx').shadowRoot.querySelector('.nx-cx'), null, WAIT);
	/** The middle of word `n` of the first line of body text that has several words. */
	const word = (n) =>
		page.evaluate((i) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const box = sr.querySelector('.v').getBoundingClientRect();
			for (const span of sr.querySelectorAll('.dve-print-line > span')) {
				const words = [...(span.textContent || '').matchAll(/[A-Za-z]{4,}/g)];
				if (words.length < 4 || span.closest('.dve-print-table') || !span.firstChild || span.firstChild.nodeType !== 3) continue;
				const r = document.createRange();
				r.setStart(span.firstChild, words[i].index);
				r.setEnd(span.firstChild, words[i].index + words[i][0].length);
				const b = r.getBoundingClientRect();
				if (b.top < box.top || b.bottom > box.bottom) continue;
				return { x: b.left + b.width / 2, y: b.top + b.height / 2, text: words[i][0] };
			}
			return null;
		}, n);
	const caretX = () => page.evaluate(() => document.querySelector('nitro-docx').shadowRoot.querySelector('.nxc').getBoundingClientRect().left);
	const selected = () => page.evaluate(() => (document.querySelector('nitro-docx')._nxSel || {}).text || '');

	// 1. Plain text: the caret goes to the point, and nothing is selected to cut or copy.
	const [first, third] = [await word(0), await word(2)];
	if (!first || !third) throw new Error('the demo document has no line with four words');
	await page.mouse.click(first.x, first.y);
	await page.mouse.click(third.x, third.y, { button: 'right' });
	let m = await opened('on plain text');
	check(m.label === 'Text', `menu on plain text is named ${m.label}`);
	check(['Cut', 'Copy', 'Paste', 'Paragraph…', 'New Comment'].every((l) => m.rows.includes(l)), `rows on plain text: ${m.rows}`);
	check(m.off.join() === 'Cut,Copy', `disabled rows with nothing selected: ${m.off}`);
	check(!m.rows.includes('Merge Cells'), 'table rows outside a table');
	check(m.icons >= 4 && m.lefts.length === 1, `${m.icons} icons, labels start at ${m.lefts}`);
	check(Math.abs((await caretX()) - third.x) < 20, `the caret is at ${await caretX()}, the right-click was at ${third.x}`);
	await page.keyboard.press('Escape');
	await closed();

	// 2. On a selection: it stays, and Cut takes exactly it.
	await page.mouse.dblclick(third.x, third.y);
	await page.waitForFunction((t) => (document.querySelector('nitro-docx')._nxSel || {}).text === t, third.text, WAIT);
	await page.mouse.click(third.x, third.y, { button: 'right' });
	m = await opened('on a selected word');
	check((await selected()) === third.text, `the selection is "${await selected()}", was "${third.text}"`);
	check(!m.off.includes('Cut') && !m.off.includes('Copy'), `Cut and Copy on a selection are off: ${m.off}`);
	await page.keyboard.press('Escape');
	await closed();

	// 3. The keyboard opens it too, and Escape gives the keys back to the page.
	await page.keyboard.press('Shift+F10');
	await opened('by Shift+F10');
	await page.keyboard.press('Escape');
	await closed();
	await page.keyboard.type('Zq');
	const xml = async () => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save()))))['word/document.xml']().toString('utf8');
	check((await xml()).includes('Zq'), 'typing after Escape did not reach the document');

	// 4. Paragraph… opens the ribbon's dialog; its title moves it and its mark closes it.
	const pick = (l) => page.evaluate((t) => [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.nx-cx [role=menuitem]')].find((b) => b.textContent === t).click(), l);
	await page.mouse.click(first.x, first.y, { button: 'right' });
	await opened('for the Paragraph dialog');
	await pick('Paragraph…');
	const title = page.locator('[data-testid=paragraph-dialog] h2');
	await title.waitFor(WAIT);
	const a = await title.boundingBox();
	await page.mouse.move(a.x + 40, a.y + a.height / 2);
	await page.mouse.down();
	await page.mouse.move(a.x + 140, a.y + a.height / 2 + 60, { steps: 4 });
	await page.mouse.up();
	const b = await title.boundingBox();
	check(Math.abs(b.x - a.x - 100) < 2 && Math.abs(b.y - a.y - 60) < 2, `dragging the title by 100, 60 moved the dialog by ${b.x - a.x}, ${b.y - a.y}`);
	await page.mouse.click(b.x + b.width - 6, b.y + b.height / 2);
	await page.waitForFunction(() => !document.querySelector('[data-testid=paragraph-dialog]'), null, WAIT).catch(() => check(false, 'the close mark did not close the dialog'));

	// 5. In a table: its rows are there, and Insert Rows Below adds one.
	const first2 = await word(0);
	await page.mouse.click(first2.x, first2.y);
	await page.evaluate(() => document.querySelector('nitro-docx').shellAction('cmd', 'insert.table=2x2'));
	await page.waitForFunction(() => document.querySelector('nitro-docx')._nxInTable, null, WAIT).catch(() => {});
	const cell = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const box = sr.querySelector('.v').getBoundingClientRect();
		const line = [...sr.querySelectorAll('.dve-print-table .dve-print-line')].find((n) => n.getBoundingClientRect().top > box.top && n.getBoundingClientRect().bottom < box.bottom);
		const r = line && line.getBoundingClientRect();
		return r && { x: r.left + Math.min(8, r.width / 2), y: r.top + r.height / 2 };
	});
	if (cell) {
		const rowsIn = async () => ((await xml()).match(/<w:tr[ >]/g) || []).length;
		const n0 = await rowsIn();
		await page.mouse.click(cell.x, cell.y, { button: 'right' });
		m = await opened('in a table');
		check(m.label === 'Table' && ['Insert', 'Delete', 'Merge Cells', 'Split Cells…'].every((l) => m.rows.includes(l)), `rows in a table: ${m.label}: ${m.rows}`);
		await pick('Insert');
		await pick('Insert Rows Below');
		await closed();
		const end = Date.now() + WAIT.timeout;
		while ((await rowsIn()) !== n0 + 1 && Date.now() < end) await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
		check((await rowsIn()) === n0 + 1, `Insert Rows Below: ${n0} rows became ${await rowsIn()}`);
	} else check(false, 'no table in view to right-click');

	// 6. A narrow window: the strip of tabs ends before the collapse button and brings a picked tab into view.
	await page.setViewportSize({ width: 500, height: 800 });
	await page.waitForFunction(() => document.querySelector('.tabs [role=tablist]').hasAttribute('data-more'), null, WAIT).catch(() => check(false, '500 px: the strip does not show that more tabs follow'));
	const strip = () =>
		page.evaluate(() => {
			const s = document.querySelector('.tabs [role=tablist]').getBoundingClientRect();
			const t = document.querySelector('.tabs [role=tab][aria-selected=true]').getBoundingClientRect();
			return { end: s.right, collapse: document.querySelector('.rib > .col').getBoundingClientRect().left, left: t.left - s.left, right: s.right - t.right };
		});
	await page.evaluate(() => document.querySelector('[role=tab][data-t=Review]').click());
	const s = await strip();
	check(s.end <= s.collapse + 1, `500 px: the tabs end at ${s.end}, the collapse button starts at ${s.collapse}`);
	check(s.left >= -1 && s.right >= -1, `500 px: the picked tab is cut off (${s.left}, ${s.right})`);
} catch (e) {
	failures.push(String((e && e.stack) || e));
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error(`docx-context-menu: ${failures.length} failure(s)\n- ${failures.join('\n- ')}`);
	process.exit(1);
}
console.log('docx-context-menu: ok');
