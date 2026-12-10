// SPDX-License-Identifier: MIT
/**
 * Excel-fidelity sort / filter / chart entry points on the built xlsx-full demo (Chromium): the cell right-click menu's
 * Sort, Filter and Insert Chart submenus and the Custom Sort dialog (levels, Copy Level, Sort On).
 * Run: node tests/interaction/xlsx-sort-cf-dv.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a submenu row that does nothing or runs the wrong command, a disabled row with no reason, "Filter by
 * Selected Cell's Value" that is more than one undo step or leaves arrows on after undo, Clear Filter From <column>
 * clearing another column, Insert Chart that adds no chart, a Custom Sort dialog whose Copy Level / second level is
 * ignored by OK, and focus not returning to the grid. Every wait is on state (a frame-by-frame poll), never a delay.
 */
import { pathToFileURL, fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { startServer } from './server.mjs';
import { inEl } from './lib.mjs';
import { workbook, TABLE } from './xlsx-sort-filter.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r())));
/** Poll `fn` one frame apart until it is truthy or `ms` pass; returns the last value. */
const until = async (page, fn, ms = 10_000) => {
	const end = Date.now() + ms;
	let v;
	do {
		v = await fn();
		if (v) return v;
		await frame(page);
	} while (Date.now() < end);
	return v;
};

async function open(browser, base, file) {
	const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 } })).newPage();
	await page.route('**/samples/sample.xlsx', (route) => route.fulfill({ body: file, contentType: 'application/octet-stream' }));
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const sr = el && el.shadowRoot;
		return !!(sr && el.document && el._nxGridSel && el._nxCtxMenu && el._ch && sr.querySelector('.xg-c'));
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
const column = (page, col, from, to) =>
	inEl(page, 'xlsx', async (el, sr, a) => {
		const d = el._d;
		const r = `${a.col}${a.from}:${a.col}${a.to}`;
		const t = d.handle ? d.handle.cellText(0, r) : ((await d._request('cell-text', () => d._worker.postMessage({ type: 'cell-text', sheet: 0, range: r }))) || {}).result || '';
		return t.split('\n');
	}, { col, from, to });
const colIs = (page, col, from, to, want) => until(page, async () => (await column(page, col, from, to)).join(',') === want.join(','));
const shownRows = (page) => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].filter((h) => +h.dataset.index <= 9).length);
const arrowCount = (page) => inEl(page, 'xlsx', (el, sr) => sr.querySelectorAll('.xg-af').length);
const chartCount = (page) => inEl(page, 'xlsx', (el, sr) => sr.querySelectorAll('.xg-chart').length);
const gridFocused = (page) => inEl(page, 'xlsx', (el, sr) => !!sr.activeElement && sr.activeElement.classList.contains('nxp'));
/** The open menus, outermost first, each as its rows. */
const menus = (page) =>
	inEl(page, 'xlsx', (el, sr) =>
		[...sr.querySelectorAll('.nx-cx')].map((m) => ({
			label: m.getAttribute('aria-label'),
			rows: [...m.querySelectorAll('[role=menuitem]')].map((b) => ({ label: b.textContent, disabled: b.getAttribute('aria-disabled') === 'true', title: b.title, sub: b.getAttribute('aria-haspopup') === 'menu', expanded: b.getAttribute('aria-expanded') })),
		})));
const rightClick = async (page, col, row) => {
	const p = await cellPoint(page, col, row);
	await page.mouse.click(p.x, p.y, { button: 'right' });
	return until(page, async () => (await menus(page)).length > 0);
};
const click = (page, label) =>
	inEl(page, 'xlsx', (el, sr, l) => {
		const b = [...sr.querySelectorAll('.nx-cx [role=menuitem]')].find((x) => x.textContent === l && x.getAttribute('aria-disabled') !== 'true');
		if (b) b.click();
		return !!b;
	}, label);
const submenu = async (page, parent) => {
	if (!(await click(page, parent))) return null;
	return until(page, async () => {
		const m = await menus(page);
		return m.length === 2 ? m[1] : null;
	});
};
const closeMenus = async (page) => {
	await page.keyboard.press('Escape');
	return until(page, async () => (await menus(page)).length === 0);
};
const undo = (page) => page.keyboard.press('Control+z');
const dialogOpen = (page) => inEl(page, 'xlsx', (el, sr) => !!sr.querySelector('dialog.xg-sd[open]'));

export async function runXlsxSortCfDvChecks() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const browser = await pw.chromium.launch();
	const failures = [];
	const check = (ok, msg) => ok || failures.push(msg);
	try {
		let page = await open(browser, server.url, workbook(TABLE));
		const A = ['Ann', 'Bob', 'Cy', 'Di', 'Eve', 'Fay', 'Gus', 'Hal', 'Ivy'];

		// ---- Sort submenu ----
		await rightClick(page, 2, 2); // C3, Sales 80
		let sub = await submenu(page, 'Sort');
		check(!!sub && sub.rows.map((r) => r.label).join('|') === 'Sort A to Z|Sort Z to A|Custom Sort…', `Sort submenu rows: ${JSON.stringify(sub && sub.rows)}`);
		check(!!sub && sub.rows.every((r) => !r.disabled), 'a Sort row is disabled on a cell inside the data');
		await click(page, 'Sort Z to A');
		check(await colIs(page, 'A', 2, 10, ['Cy', 'Eve', 'Ann', 'Hal', 'Gus', 'Bob', 'Di', 'Fay', 'Ivy']), `Sort Z to A on Sales gave ${(await column(page, 'A', 2, 10)).join(',')}`);
		check(await until(page, () => gridFocused(page)), 'focus did not return to the grid after Sort Z to A');
		await undo(page);
		check(await colIs(page, 'A', 2, 10, A), 'one undo did not put Sort Z to A back');
		await rightClick(page, 2, 2);
		await submenu(page, 'Sort');
		await click(page, 'Sort A to Z');
		check(await colIs(page, 'C', 2, 10, ['40', '60', '80', '80', '90', '110', '120', '150', '200']), `Sort A to Z on Sales gave ${(await column(page, 'C', 2, 10)).join(',')}`);
		await undo(page);
		await colIs(page, 'A', 2, 10, A);

		// ---- keyboard: ArrowRight opens the submenu on its first row, ArrowLeft and Escape step back out ----
		await rightClick(page, 2, 2);
		const focusLabel = () => inEl(page, 'xlsx', (el, sr) => (sr.activeElement && sr.activeElement.getAttribute('role') === 'menuitem' ? sr.activeElement.textContent : null));
		// Walk down by ArrowDown until the Sort row has focus, whatever rows sit around it (bounded, and the labels passed are reported).
		const passed = [];
		for (let i = 0; i < 24 && passed[passed.length - 1] !== 'Sort'; i++) {
			await page.keyboard.press('ArrowDown');
			passed.push(await focusLabel());
		}
		check(passed[passed.length - 1] === 'Sort', `keyboard did not reach the Sort row; focus passed: ${passed.join(' > ')}`);
		await page.keyboard.press('ArrowRight');
		check(await until(page, async () => (await menus(page)).length === 2 && (await focusLabel()) === 'Sort A to Z'), `ArrowRight did not open the Sort submenu on its first row: ${await focusLabel()}`);
		await page.keyboard.press('ArrowLeft');
		check(await until(page, async () => (await menus(page)).length === 1 && (await focusLabel()) === 'Sort'), 'ArrowLeft did not close the submenu back onto Sort');
		await closeMenus(page);
		check(await until(page, () => gridFocused(page)), 'focus did not return to the grid after Escape from the menu');

		// ---- Filter submenu: nothing to clear or reapply yet, each greyed row says why ----
		await rightClick(page, 1, 1); // B2, East
		sub = await submenu(page, 'Filter');
		const row = (l) => sub && sub.rows.find((r) => r.label.startsWith(l));
		check(!!row('Filter by Selected Cell') && !row('Filter by Selected Cell').disabled, 'Filter by Selected Cell\'s Value is not offered on a data cell');
		check(row('Clear Filter From') && row('Clear Filter From').disabled && row('Clear Filter From').title.length > 0, `Clear Filter From without a filter: ${JSON.stringify(row('Clear Filter From'))}`);
		check(row('Reapply') && row('Reapply').disabled && row('Reapply').title.length > 0, `Reapply without a filter: ${JSON.stringify(row('Reapply'))}`);
		await click(page, "Filter by Selected Cell's Value");
		check(await until(page, async () => (await shownRows(page)) === 4 && (await arrowCount(page)) === 4), `Filter by value left ${await shownRows(page)} rows, ${await arrowCount(page)} arrows (want 4 rows, 4 arrows)`);
		await undo(page);
		check(await until(page, async () => (await shownRows(page)) === 10 && (await arrowCount(page)) === 0), `one undo left ${await shownRows(page)} rows, ${await arrowCount(page)} arrows (want the filter fully off)`);

		// ---- Filter on: Clear Filter From "Region", then Reapply ----
		await rightClick(page, 1, 1);
		await submenu(page, 'Filter');
		await click(page, "Filter by Selected Cell's Value");
		await until(page, async () => (await shownRows(page)) === 4);
		await rightClick(page, 1, 1);
		sub = await submenu(page, 'Filter');
		check(!!row('Clear Filter From "Region"') && !row('Clear Filter From "Region"').disabled, `Clear Filter From "Region" missing: ${JSON.stringify(sub && sub.rows)}`);
		check(!!row('Reapply') && !row('Reapply').disabled, 'Reapply is disabled with a filter on');
		await click(page, 'Clear Filter From "Region"');
		check(await until(page, async () => (await shownRows(page)) === 10 && (await arrowCount(page)) === 4), `Clear Filter From left ${await shownRows(page)} rows, ${await arrowCount(page)} arrows (want 10 rows, arrows still on)`);
		// A cell outside the filter's columns cannot be filtered by, and the row says why.
		await rightClick(page, 6, 1);
		sub = await submenu(page, 'Filter');
		check(!!row('Filter by Selected Cell') && row('Filter by Selected Cell').disabled && row('Filter by Selected Cell').title.length > 0, `Filter by value outside the filter: ${JSON.stringify(row('Filter by Selected Cell'))}`);
		await closeMenus(page);

		// ---- Insert Chart ----
		await page.mouse.click((await cellPoint(page, 0, 0)).x, (await cellPoint(page, 0, 0)).y);
		await page.keyboard.press('Shift+ArrowRight');
		await page.keyboard.press('Shift+ArrowRight');
		await page.keyboard.press('Shift+ArrowRight');
		await page.keyboard.press('Shift+ArrowDown');
		await page.keyboard.press('Shift+ArrowDown');
		await rightClick(page, 2, 1);
		sub = await submenu(page, 'Insert Chart');
		check(!!sub && sub.rows.map((r) => r.label).join('|') === 'Column Chart|Bar Chart|Line Chart|Pie Chart', `Insert Chart rows: ${JSON.stringify(sub && sub.rows)}`);
		await click(page, 'Column Chart');
		check(await until(page, async () => (await chartCount(page)) === 1), 'Insert Chart > Column Chart added no chart');
		await undo(page);
		check(await until(page, async () => (await chartCount(page)) === 0), 'one undo did not remove the inserted chart');

		// ---- Custom Sort dialog: two levels, Copy Level, Sort On ----
		await page.close();
		page = await open(browser, server.url, workbook(TABLE));
		await rightClick(page, 2, 2);
		await submenu(page, 'Sort');
		await click(page, 'Custom Sort…');
		check(await until(page, () => dialogOpen(page)), 'Custom Sort… opened no dialog');
		const d = page.locator('nitro-xlsx').locator('dialog.xg-sd');
		check((await d.locator('[data-testid="sort-on-0"]').inputValue()) === 'value', 'Sort On does not offer Cell Values');
		await d.locator('[data-testid="sort-col-0"]').selectOption({ label: 'Region' });
		await d.locator('[data-testid="sort-copy"]').click();
		check((await d.locator('[data-testid="sort-col-1"]').count()) === 1 && (await d.locator('[data-testid="sort-col-1"]').inputValue()) === (await d.locator('[data-testid="sort-col-0"]').inputValue()), 'Copy Level did not copy the selected level below it');
		await d.locator('[data-testid="sort-col-1"]').selectOption({ label: 'Sales' });
		await d.locator('[data-testid="sort-order-1"]').selectOption('desc');
		await d.locator('[data-testid="sort-ok"]').click();
		const sortErr = await inEl(page, 'xlsx', (el, sr) => (sr.querySelector('dialog.xg-sd [data-s=err]') || {}).textContent || '');
		check(!sortErr, 'Custom Sort dialog error: ' + sortErr);
		const sorted = await colIs(page, 'A', 2, 10, ['Cy', 'Ann', 'Fay', 'Gus', 'Di', 'Eve', 'Hal', 'Bob', 'Ivy']);
		const why = await inEl(page, 'xlsx', (el, sr) => { const e = sr.querySelector('dialog.xg-sd [data-s=err]'); const d = sr.querySelector('dialog.xg-sd'); return e ? e.textContent + ' levels=' + [...d.querySelectorAll('select')].map((x) => x.value).join('/') : 'dialog closed'; });
		check(sorted, `two-level sort gave ${(await column(page, 'A', 2, 10)).join(',')} (${why})`);
		check(await until(page, async () => !(await dialogOpen(page)) && (await gridFocused(page))), 'focus did not return to the grid after the Custom Sort dialog');
		await undo(page);
		check(await colIs(page, 'A', 2, 10, A), 'two-level sort was more than one undo step');
		await page.close();
	} finally {
		await browser.close();
		server.close();
	}
	return failures;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const failures = await runXlsxSortCfDvChecks();
	console.log(failures.length ? `xlsx sort/cf/dv FAIL\n  ${failures.join('\n  ')}` : 'xlsx sort/cf/dv: ok');
	process.exit(failures.length ? 1 : 0);
}
