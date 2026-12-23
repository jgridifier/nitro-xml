// SPDX-License-Identifier: MIT
/**
 * Excel sheet-tab management gate (issue #684): add, rename, reorder, duplicate, colour,
 * hide/unhide, delete, undo and the save round-trip, driven through the real tab bar.
 * Run: node tests/interaction/xlsx-sheet-tabs.mjs   (XLSX_TABS_ONLY=<id substring> to filter)
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const sleep = (page, ms) => page.waitForTimeout(ms);

const tabs = (page) =>
	page.evaluate(() => [...document.querySelectorAll('.shbar .sheets [role=tab]')].map((t) => ({
		name: t.textContent,
		cur: t.getAttribute('aria-current') === 'true',
		color: t.style.getPropertyValue('--tc'),
	})));
const names = async (page) => (await tabs(page)).map((t) => t.name);
const until = async (page, fn, ms = 4000) => {
	let v;
	for (let t = 0; t < ms; t += 100) {
		v = await fn();
		if (v) return v;
		await sleep(page, 100);
	}
	return v;
};
const sameList = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const waitNames = (page, want) => until(page, async () => sameList(await names(page), want));
const tab = (page, name) => page.locator('.shbar .sheets [role=tab]', { hasText: new RegExp(`^${name.replace(/[()]/g, '\\$&')}$`) });
const pos = (page) => page.evaluate(() => document.querySelector('[data-pos]')?.textContent);
const gridError = (page) =>
	page.evaluate(() => /out of range/.test(document.querySelector('nitro-xlsx')?.shadowRoot?.textContent || '') || /out of range/.test(document.body.innerText));
const undo = (page) => page.evaluate(() => document.querySelector('nitro-xlsx').shellAction('cmd', 'edit.undo'));
const box = async (page, name) => until(page, () => tab(page, name).boundingBox());
const menuItem = (page, label) => page.locator('.shm [role=menuitem]', { hasText: new RegExp(`^${label}`) });

async function saved(page) {
	const arr = await page.evaluate(async () => Array.from(await document.querySelector('nitro-xlsx').save()));
	const z = zipEntries(Buffer.from(arr));
	const wb = z['xl/workbook.xml']().toString('utf8');
	const sheets = [...wb.matchAll(/<sheet\b[^>]*>/g)].map((m) => ({
		name: /name="([^"]*)"/.exec(m[0])?.[1],
		state: /state="([^"]*)"/.exec(m[0])?.[1] || 'visible',
	}));
	const colors = {};
	for (const [n, get] of Object.entries(z)) {
		if (!/^xl\/worksheets\/sheet\d+\.xml$/.test(n)) continue;
		const c = /<tabColor rgb="([0-9A-F]{8})"/.exec(get().toString('utf8').slice(0, 4000));
		if (c) colors[n] = c[1];
	}
	return { sheets, colors };
}

async function addSheet(page) {
	await page.click('.shbar [data-sa=add]');
	await until(page, async () => (await names(page)).length === 2);
}

const CHECKS = [
	{
		id: 'xlsx.sheet-tabs.add-paints-blank-grid',
		// Catches: Insert sheet / + opening to "sheet index 1 out of range" instead of an empty grid, and a stale "Sheet N of M".
		fn: async (page) => {
			const n0 = (await names(page)).length;
			await addSheet(page);
			const n = await names(page);
			if (n.length !== n0 + 1 || !(await tabs(page))[n.length - 1].cur) return `expected a new current tab, got ${JSON.stringify(await tabs(page))}`;
			await sleep(page, 500);
			if (await gridError(page)) return 'grid shows "out of range" after + ';
			// Catches: the + button pushed to the far edge of the window instead of standing beside the last tab.
			const gap = await page.evaluate(() => {
				const l = [...document.querySelectorAll('.shbar .sheets [role=tab]')].pop().getBoundingClientRect();
				return document.querySelector('.shbar [data-sa=add]').getBoundingClientRect().left - l.right;
			});
			if (gap < 0 || gap > 24) return `the + button stands ${gap}px after the last tab`;
			if (!/Sheet 2 of 2/.test((await pos(page)) || '')) return `status bar says "${await pos(page)}"`;
			// Catches: the new sheet still drawing the previous sheet's cells.
			const cells = () => page.evaluate(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[role=gridcell]')].map((c) => c.textContent).filter(Boolean));
			if (!(await until(page, async () => (await cells()).length === 0))) return `a new sheet shows ${JSON.stringify((await cells()).slice(0, 5))}`;
			// Excel positions: + inserted after the active sheet (Sheet1 -> end); Shift+F11 inserts before the active one.
			if (!sameList(n, ['Sheet1', 'Sheet2'])) return `+ order ${n}`;
			await page.keyboard.press('Shift+F11');
			if (!(await waitNames(page, ['Sheet1', 'Sheet3', 'Sheet2']))) return `Shift+F11 should insert before the active sheet: ${await names(page)}`;
			if ((await tabs(page))[1].cur !== true) return 'Shift+F11 did not select the new sheet';
			await tab(page, 'Sheet1').click();
			await page.click('.shbar [data-sa=add]');
			if (!(await waitNames(page, ['Sheet1', 'Sheet4', 'Sheet3', 'Sheet2']))) return `+ should insert after the active sheet: ${await names(page)}`;
			return null;
		},
	},
	{
		id: 'xlsx.sheet-tabs.rename-validates-and-round-trips',
		// Catches: double-click not renaming, or Excel's name rules (blank, duplicate, illegal characters) accepted.
		fn: async (page) => {
			await addSheet(page);
			const second = (await names(page))[1];
			await tab(page, second).dblclick();
			const input = page.locator('.shbar input.shn');
			if (!(await until(page, () => input.count()))) return 'double-click did not open the rename box';
			await input.fill('Bad:Name');
			await input.press('Enter');
			if (!(await until(page, () => page.locator('.shbar .shn-err').isVisible()))) return 'illegal name was not refused with a message';
			await input.fill('Budget 2026');
			await input.press('Enter');
			if (!(await waitNames(page, [(await names(page))[0], 'Budget 2026']))) return `rename not applied: ${await names(page)}`;
			const s = await saved(page);
			if (!s.sheets.some((x) => x.name === 'Budget 2026')) return `saved workbook lacks the new name: ${JSON.stringify(s.sheets)}`;
			return null;
		},
	},
	{
		id: 'xlsx.sheet-tabs.drag-reorder-and-undo',
		// Catches: dragging a tab not reordering (or not undoing in one step), and order lost on save.
		fn: async (page) => {
			await addSheet(page);
			const [a, b] = await names(page);
			const ta = await box(page, a);
			const tb = await box(page, b);
			if (!ta || !tb) return 'tabs not laid out';
			await page.mouse.move(ta.x + ta.width / 2, ta.y + ta.height / 2);
			await page.mouse.down();
			await page.mouse.move(tb.x + tb.width - 4, tb.y + tb.height / 2, { steps: 6 });
			if (!(await page.locator('.shbar .sheets [data-ins]').count())) return 'no drop marker while dragging';
			await page.mouse.up();
			if (!(await waitNames(page, [b, a]))) return `reorder not applied: ${await names(page)}`;
			const s = await saved(page);
			if (!sameList(s.sheets.map((x) => x.name), [b, a])) return `saved order ${JSON.stringify(s.sheets)}`;
			await undo(page);
			if (!(await waitNames(page, [a, b]))) return `undo did not restore order: ${await names(page)}`;
			return null;
		},
	},
	{
		id: 'xlsx.sheet-tabs.menu-duplicate-colour-hide-delete',
		// Catches: right-click menu actions (Duplicate, Tab Color, Hide/Unhide, Delete) missing or not persisted on save.
		fn: async (page) => {
			const first = (await names(page))[0];
			await tab(page, first).click({ button: 'right' });
			await menuItem(page, 'Duplicate').click();
			const dup = `${first} (2)`;
			if (!(await waitNames(page, [first, dup]))) return `duplicate missing: ${await names(page)}`;
			await tab(page, dup).click({ button: 'right' });
			await menuItem(page, 'Tab Color').click();
			await page.locator('.shm .sw').nth(0).click();
			if (!(await until(page, async () => (await tabs(page))[1].color))) return 'tab colour not shown';
			let s = await saved(page);
			if (!Object.keys(s.colors).length) return `tabColor not saved: ${JSON.stringify(s)}`;
			await tab(page, dup).click({ button: 'right' });
			await menuItem(page, 'Hide').click();
			if (!(await waitNames(page, [first]))) return `hide did not remove the tab: ${await names(page)}`;
			s = await saved(page);
			if (!s.sheets.some((x) => x.state === 'hidden')) return `hidden state not saved: ${JSON.stringify(s.sheets)}`;
			await tab(page, first).click({ button: 'right' });
			if (await menuItem(page, 'Hide').isEnabled()) return 'the only visible sheet can be hidden';
			await menuItem(page, 'Unhide').click();
			await page.locator('.shm [role=menuitem]', { hasText: dup }).click();
			if (!(await waitNames(page, [first, dup]))) return `unhide failed: ${await names(page)}`;
			await tab(page, dup).click({ button: 'right' });
			await menuItem(page, 'Delete').click();
			await page.locator('.shc .shc-ok').click();
			if (!(await waitNames(page, [first]))) return `delete failed: ${await names(page)}`;
			await undo(page);
			if (!(await waitNames(page, [first, dup]))) return `undo delete failed: ${await names(page)}`;
			return null;
		},
	},
	{
		id: 'xlsx.sheet-tabs.ctrl-pgup-pgdn-switch-sheets',
		// Catches: Ctrl+PageUp/PageDown not switching sheets from the grid (Excel's tab-switch shortcuts).
		fn: async (page) => {
			await addSheet(page);
			await page.mouse.click(400, 300);
			await page.keyboard.press('Control+PageUp');
			if (!(await until(page, async () => (await tabs(page))[0].cur))) return 'Ctrl+PageUp did not select the previous sheet';
			await page.keyboard.press('Control+PageDown');
			if (!(await until(page, async () => (await tabs(page))[1].cur))) return 'Ctrl+PageDown did not select the next sheet';
			return null;
		},
	},
	{
		id: 'xlsx.sheet-tabs.file-with-coloured-and-hidden-tabs-opens-as-saved',
		// Catches: a file that arrives with a coloured tab and a hidden sheet opening plain or with the hidden sheet shown.
		fn: async (page) => {
			await addSheet(page);
			await tab(page, 'Sheet2').click({ button: 'right' });
			await menuItem(page, 'Tab Color').click();
			await page.locator('.shm .sw').nth(4).click();
			await addSheet(page);
			await tab(page, 'Sheet3').click({ button: 'right' });
			await menuItem(page, 'Hide').click();
			if (!(await waitNames(page, ['Sheet1', 'Sheet2']))) return `setup: ${await names(page)}`;
			const arr = await page.evaluate(async () => Array.from(await document.querySelector('nitro-xlsx').save()));
			await page.locator('input[type=file]').first().setInputFiles({ name: 'tabs.xlsx', mimeType: 'application/octet-stream', buffer: Buffer.from(arr) });
			if (!(await until(page, async () => (await tabs(page))[1]?.color, 8000))) return `reopened file lost the tab colour: ${JSON.stringify(await tabs(page))}`;
			if (!sameList(await names(page), ['Sheet1', 'Sheet2'])) return `hidden sheet shown after reopen: ${await names(page)}`;
			await sleep(page, 800);
			await tab(page, 'Sheet2').click({ button: 'right' });
			if (!(await until(page, () => menuItem(page, 'Unhide').count()))) return `no context menu after reopen: ${await page.evaluate(() => document.querySelectorAll('.shm').length)}`;
			if (!(await menuItem(page, 'Unhide').isEnabled())) return 'Unhide is not offered for the hidden sheet';
			return null;
		},
	},
	{
		id: 'xlsx.sheet-tabs.move-or-copy-dialog',
		// Catches: Move or Copy missing, or "Create a copy" moving instead of copying.
		fn: async (page) => {
			await addSheet(page);
			await tab(page, 'Sheet1').click({ button: 'right' });
			await menuItem(page, 'Move or Copy').click();
			await page.locator('.shc select').selectOption({ label: '(move to end)' });
			await page.locator('.shc button', { hasText: 'OK' }).click();
			if (!(await waitNames(page, ['Sheet2', 'Sheet1']))) return `move to end: ${await names(page)}`;
			await tab(page, 'Sheet2').click({ button: 'right' });
			await menuItem(page, 'Move or Copy').click();
			await page.locator('.shc select').selectOption({ label: 'Sheet2' });
			await page.locator('.shc input[type=checkbox]').check();
			await page.locator('.shc button', { hasText: 'OK' }).click();
			if (!(await waitNames(page, ['Sheet2 (2)', 'Sheet2', 'Sheet1']))) return `copy before: ${await names(page)}`;
			return null;
		},
	},
];

export async function runXlsxSheetTabsChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.XLSX_TABS_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch({ executablePath: process.env.HOST_API_CHROME || undefined });
			try {
				for (const c of CHECKS.filter((x) => !only || x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					if (process.env.XLSX_TABS_DEBUG) {
						page.on('console', (m) => console.log('console:', m.text()));
						page.on('pageerror', (e) => console.log('pageerror in', c.id, ':', String(e.stack).slice(0, 700)));
					}
					// Catches: the engine throwing (e.g. "sheet index 1 out of range") behind a tab click that still looks fine.
					const errors = [];
					page.on('pageerror', (e) => errors.push(String(e.message || e).split('\n')[0]));
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
						if (!msg && errors.length) msg = `page error: ${errors[0]}`;
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg || '' });
					await context.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `xlsx sheet-tabs: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxSheetTabsChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
