// SPDX-License-Identifier: MIT
/**
 * xlsx right-click context menus (#557) on the built xlsx-full demo (Chromium): cells, row headers and column headers.
 * Run: node tests/interaction/xlsx-context-menu.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a right-click that opens nothing or leaves the selection where it was; a click inside a range that
 * collapses it; Shift+F10 / the Menu key not opening the menu, arrow keys not moving over its rows, or focus not
 * coming back to the grid on close; a row that does not run its command (Clear Contents, Paste, Insert, Row Height,
 * Hide / Unhide) or is not aria-disabled when it cannot run; and a refused clipboard read failing silently.
 * Every wait is on state (a page predicate or a frame), never a fixed delay.
 */
import { pathToFileURL, fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { startServer } from './server.mjs';
import { inEl, uiState, savedContains } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r())));
/** Poll `fn` (one frame apart) until it returns something truthy or `ms` pass. */
const until = async (page, fn, ms = 8000) => {
	const end = Date.now() + ms;
	let v;
	do {
		v = await fn();
		if (v) return v;
		await frame(page);
	} while (Date.now() < end);
	return v;
};

/** In-memory system clipboard, or one that refuses every read and write. */
const clipboardScript = (denied) => `(() => {
	let held = '';
	const deny = () => Promise.reject(new DOMException('denied', 'NotAllowedError'));
	Object.defineProperty(navigator, 'clipboard', { configurable: true, value: ${denied}
		? { writeText: deny, readText: deny }
		: { writeText: (t) => ((held = t), Promise.resolve()), readText: () => Promise.resolve(held) } });
	window.__nitroErrors = [];
	document.addEventListener('error', (e) => window.__nitroErrors.push((e.detail && e.detail.code) || String(e.detail)), true);
})()`;

async function open(browser, base, denied) {
	const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 } })).newPage();
	await page.addInitScript(clipboardScript(denied));
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const sr = el && el.shadowRoot;
		return !!(sr && el.document && el._nxGridSel && el._nxCtxMenu && el._ch && (el._ch.querySelector('[data-g="cells.insert"]') || (el._ch.querySelector('.nx-cs')?.dataset.cs || '').includes('cells.insert:')) && sr.querySelector('.xg-c'));
	}, null, { timeout: 60_000 });
	return page;
}

const cellPoint = (page, col, row) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const hs = (s, k) => [...sr.querySelectorAll(s)].find((h) => Number(h.dataset.index) === k).getBoundingClientRect();
		const c = hs('.xg-hdr-col .xg-hd', a.col);
		const r = hs('.xg-hdr-row .xg-hd', a.row);
		return { x: c.x + c.width / 2, y: r.y + r.height / 2 };
	}, { col, row });
const headerPoint = (page, kind, index) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const h = [...sr.querySelectorAll(a.kind === 'col' ? '.xg-hdr-col .xg-hd' : '.xg-hdr-row .xg-hd')].find((x) => Number(x.dataset.index) === a.index);
		if (!h) return null;
		const r = h.getBoundingClientRect();
		return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
	}, { kind, index });
const headerSize = (page, kind, index) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const h = [...sr.querySelectorAll(a.kind === 'col' ? '.xg-hdr-col .xg-hd' : '.xg-hdr-row .xg-hd')].find((x) => Number(x.dataset.index) === a.index);
		if (!h) return null;
		const r = h.getBoundingClientRect();
		return a.kind === 'col' ? r.width : r.height;
	}, { kind, index });
const menuState = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const m = sr.querySelector('.nx-cx');
		if (!m) return null;
		return {
			role: m.getAttribute('role'),
			label: m.getAttribute('aria-label'),
			rows: [...m.querySelectorAll('[role=menuitem]')].map((b) => ({ label: b.textContent, disabled: b.getAttribute('aria-disabled') === 'true' })),
			focusRow: sr.activeElement && sr.activeElement.getAttribute('role') === 'menuitem' ? sr.activeElement.textContent : null,
		};
	});
const gridFocused = (page) => inEl(page, 'xlsx', (el, sr) => !!sr.activeElement && sr.activeElement.classList.contains('nxp'));
const selection = async (page) => (await uiState(page, 'xlsx')).selection;
const pick = (page, label) =>
	inEl(page, 'xlsx', (el, sr, l) => {
		const b = [...sr.querySelectorAll('.nx-cx [role=menuitem]')].find((x) => x.textContent === l);
		if (!b) return false;
		b.click();
		return true;
	}, label);
/** Text painted in the cell at column `col`, row `row` (0-based). */
const cellText = async (page, col, row) => {
	const p = await cellPoint(page, col, row);
	return inEl(page, 'xlsx', (el, sr, q) => sr.elementsFromPoint(q.x, q.y).filter((e) => e.classList.contains('xg-c') || e.classList.contains('xg-tx')).map((e) => e.textContent).join('|'), p);
};
const menuGone = (page) => until(page, async () => !(await menuState(page)));

export async function runXlsxContextMenuChecks() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const browser = await pw.chromium.launch();
	const failures = [];
	const check = (ok, msg) => ok || failures.push(msg);
	try {
		const page = await open(browser, server.url, false);
		const rightClick = async (p) => {
			await page.mouse.click(p.x, p.y, { button: 'right' });
			return until(page, () => menuState(page));
		};

		// ---- cells: opens at the pointer, moves the selection outside it, keeps a range under it ----
		const c4 = await cellPoint(page, 2, 3);
		let m = await rightClick(c4);
		check(!!m && m.role === 'menu' && m.label === 'Cell', `right-click on a cell: menu ${JSON.stringify(m)}`);
		const want = ['Cut', 'Copy', 'Paste', 'Paste Special…', 'Insert…', 'Delete…', 'Clear Contents', 'Filter', 'Sort', 'Insert Chart', 'New Comment', 'Insert Note', 'Format Cells…', 'Pick From Drop-down List…', 'Define Name…', 'Link…'];
		check(m && JSON.stringify(m.rows.map((r) => r.label)) === JSON.stringify(want), `cell menu rows: ${m && m.rows.map((r) => r.label)}`);
		// Paste Special… waits for copied cells, as Excel's does for its clipboard.
		check(m && m.rows.every((r) => !r.disabled || r.label === 'Paste Special…'), `cell menu has a disabled row: ${m && JSON.stringify(m.rows.filter((r) => r.disabled))}`);
		check((await selection(page)) === 'C4', `right-click outside the selection did not select C4: ${await selection(page)}`);
		check(m && m.focusRow === 'Cut', `focus is not on the first row: ${m && m.focusRow}`);
		await page.keyboard.press('Escape');
		check(await menuGone(page), 'Escape did not close the menu');
		check(await until(page, () => gridFocused(page)), 'focus did not return to the grid after Escape');

		await page.mouse.click(c4.x, c4.y);
		await page.keyboard.press('Shift+ArrowRight');
		await page.keyboard.press('Shift+ArrowDown');
		check(await until(page, async () => (await selection(page)) === 'C4:D5'), `could not build the C4:D5 range: ${await selection(page)}`);
		const d5 = await cellPoint(page, 3, 4);
		await rightClick(d5);
		check((await selection(page)) === 'C4:D5', `right-click inside the range changed it: ${await selection(page)}`);
		await page.keyboard.press('Escape');
		await menuGone(page);
		const h9 = await cellPoint(page, 7, 8);
		await rightClick(h9);
		check((await selection(page)) === 'H9', `right-click outside the range did not select H9: ${await selection(page)}`);
		await page.mouse.click(10, 10); // click-away
		check(await menuGone(page), 'a click away did not close the menu');

		// ---- cells: Copy then Paste through the menu; Clear Contents ----
		const before = await cellText(page, 2, 3);
		check(before !== '', 'the demo has no value in C4 to copy');
		await rightClick(c4);
		await pick(page, 'Copy');
		const e4 = await cellPoint(page, 4, 3);
		await rightClick(e4);
		await pick(page, 'Paste');
		check(await until(page, async () => (await cellText(page, 4, 3)) === before), `Paste did not put ${JSON.stringify(before)} in E4: ${JSON.stringify(await cellText(page, 4, 3))}`);
		await rightClick(e4);
		await pick(page, 'Clear Contents');
		check(await until(page, async () => (await cellText(page, 4, 3)) === ''), 'Clear Contents did not empty E4');

		// ---- keyboard: Shift+F10 and the Menu key open it at the selection; arrows move; focus comes back ----
		await page.mouse.click(c4.x, c4.y);
		await page.keyboard.press('Shift+F10');
		m = await until(page, () => menuState(page));
		check(!!m && m.label === 'Cell', `Shift+F10 opened no cell menu: ${JSON.stringify(m)}`);
		await page.keyboard.press('ArrowDown');
		check(await until(page, async () => (await menuState(page)).focusRow === 'Copy'), 'ArrowDown did not move focus to Copy');
		await page.keyboard.press('End');
		check(await until(page, async () => (await menuState(page)).focusRow === 'Link…'), 'End did not move focus to the last row');
		await page.keyboard.press('Escape');
		check(await menuGone(page) && (await until(page, () => gridFocused(page))), 'Escape after Shift+F10 did not close the menu and refocus the grid');
		await page.keyboard.press('ContextMenu');
		check(!!(await until(page, () => menuState(page))), 'the Menu key opened no menu');
		await page.keyboard.press('Escape');
		await menuGone(page);

		// ---- row headers ----
		const r7 = await headerPoint(page, 'row', 6);
		m = await rightClick(r7);
		check(!!m && m.label === 'Row', `right-click on a row header: menu ${JSON.stringify(m)}`);
		check((await selection(page)) === '7:7', `right-click on row header 7 selected ${await selection(page)}`);
		const rowRows = m ? m.rows.map((r) => r.label) : [];
		check(['Insert', 'Delete', 'Row Height…', 'Hide', 'Unhide'].every((l) => rowRows.includes(l)), `row menu rows: ${rowRows}`);
		check(m && m.rows.find((r) => r.label === 'Unhide').disabled, 'Unhide is enabled with nothing hidden');
		await pick(page, 'Hide');
		check(await until(page, async () => (await headerPoint(page, 'row', 6)) === null), 'Hide did not remove the row 7 header');
		check(await savedContains(page, 'xlsx', 'hidden="1"'), 'the saved sheet has no hidden="1" row');
		// Select rows 6:8 around the hidden one (a cell range over it, widened to whole rows).
		const c6 = await cellPoint(page, 2, 5);
		await page.mouse.click(c6.x, c6.y);
		await page.keyboard.press('Shift+ArrowDown');
		await page.keyboard.press('Shift+ArrowDown');
		check(await until(page, async () => (await selection(page)) === 'C6:C8'), `could not select C6:C8: ${await selection(page)}`);
		await page.keyboard.press('Shift+Space');
		check(await until(page, async () => (await selection(page)) === '6:8'), `could not select rows 6:8: ${await selection(page)}`);
		const r8 = await headerPoint(page, 'row', 7);
		m = await rightClick(r8);
		check((await selection(page)) === '6:8', `right-click inside the row selection changed it: ${await selection(page)}`);
		check(m && !m.rows.find((r) => r.label === 'Unhide').disabled, 'Unhide is disabled with a hidden row selected around');
		await pick(page, 'Unhide');
		check(await until(page, async () => (await headerPoint(page, 'row', 6)) !== null), 'Unhide did not bring the row 7 header back');

		const r3 = await headerPoint(page, 'row', 2);
		await rightClick(r3);
		await pick(page, 'Row Height…');
		const dlg = await until(page, () => inEl(page, 'xlsx', (el, sr) => !!sr.querySelector('.nx-cs-dlg input[type=number]')));
		check(!!dlg, 'Row Height… opened no dialog');
		if (dlg) {
			await inEl(page, 'xlsx', (el, sr) => {
				const i = sr.querySelector('.nx-cs-dlg input[type=number]');
				i.value = '48';
				[...sr.querySelectorAll('.nx-cs-dlg button')].find((b) => b.textContent === 'OK').click();
			});
			check(await until(page, async () => (await headerSize(page, 'row', 2)) > 55), `Row Height 48pt left row 3 at ${await headerSize(page, 'row', 2)}px`);
			check(await savedContains(page, 'xlsx', 'ht="48"'), 'the saved sheet has no ht="48" row');
			check(await until(page, () => gridFocused(page)), 'focus did not return to the grid after the Row Height dialog');
		}
		const r2 = await headerPoint(page, 'row', 1);
		await rightClick(r2);
		const a3 = await cellText(page, 0, 2);
		await pick(page, 'Insert');
		check(await until(page, async () => (await cellText(page, 0, 3)) === a3), `Insert on a row header did not shift row 3 (${a3}) down: row 4 is ${await cellText(page, 0, 3)}`);

		// ---- column headers ----
		const colB = await headerPoint(page, 'col', 1);
		m = await rightClick(colB);
		check(!!m && m.label === 'Column' && m.rows.some((r) => r.label === 'Column Width…'), `column header menu: ${JSON.stringify(m)}`);
		check((await selection(page)) === 'B:B', `right-click on column header B selected ${await selection(page)}`);
		await pick(page, 'Column Width…');
		check(!!(await until(page, () => inEl(page, 'xlsx', (el, sr) => !!sr.querySelector('.nx-cs-dlg input[type=number]')))), 'Column Width… opened no dialog');
		const wBefore = await headerSize(page, 'col', 1);
		await inEl(page, 'xlsx', (el, sr) => {
			sr.querySelector('.nx-cs-dlg input[type=number]').value = '30';
			[...sr.querySelectorAll('.nx-cs-dlg button')].find((b) => b.textContent === 'OK').click();
		});
		check(await until(page, async () => (await headerSize(page, 'col', 1)) > wBefore + 40), 'Column Width 30 did not widen column B');

		// ---- contextmenu="browser": the host keeps the browser's own menu (#557) ----
		// Catches: a host that asked for the browser's menu still getting ours, or the browser's being suppressed.
		await page.evaluate(() => {
			window.__ctxPrevented = [];
			window.addEventListener('contextmenu', (e) => window.__ctxPrevented.push(e.defaultPrevented));
			document.querySelector('nitro-xlsx').setAttribute('contextmenu', 'browser');
		});
		await page.mouse.click(c4.x, c4.y, { button: 'right' });
		await page.waitForTimeout(400);
		check(!(await menuState(page)), 'contextmenu="browser": a right-click still opened our menu');
		check(JSON.stringify(await page.evaluate(() => window.__ctxPrevented)) === '[false]', `contextmenu="browser": the browser's menu was suppressed: ${JSON.stringify(await page.evaluate(() => window.__ctxPrevented))}`);
		await page.keyboard.press('Escape');
		await page.mouse.click(c4.x, c4.y);
		await page.keyboard.press('Shift+F10');
		await page.waitForTimeout(400);
		check(!(await menuState(page)), 'contextmenu="browser": Shift+F10 still opened our menu');
		await page.keyboard.press('Escape');
		await page.evaluate(() => document.querySelector('nitro-xlsx').removeAttribute('contextmenu'));
		m = await rightClick(c4);
		check(!!m && m.label === 'Cell', `removing contextmenu="browser" did not bring our menu back: ${JSON.stringify(m)}`);
		await page.keyboard.press('Escape');
		await page.close();

		// ---- a refused clipboard read says so ----
		const denied = await open(browser, server.url, true);
		await denied.mouse.click(c4.x, c4.y, { button: 'right' });
		await until(denied, () => menuState(denied));
		await pick(denied, 'Paste');
		const errs = await until(denied, async () => {
			const e = await denied.evaluate(() => window.__nitroErrors);
			return e.includes('clipboard_denied') && e;
		});
		check(!!errs, 'a refused clipboard read raised no clipboard_denied error');
		await denied.close();
	} finally {
		await browser.close();
		server.close();
	}
	return failures;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const failures = await runXlsxContextMenuChecks();
	console.log(failures.length ? `xlsx context menu FAIL\n  ${failures.join('\n  ')}` : 'xlsx context menu: ok');
	process.exit(failures.length ? 1 : 0);
}
