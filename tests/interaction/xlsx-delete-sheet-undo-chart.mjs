// SPDX-License-Identifier: MIT
/**
 * xlsx: deleting a sheet that holds a chart read from the FILE and pressing Ctrl+Z brings the chart back, on screen
 * and in the saved workbook (the sheet was rebuilt without its drawing, so the chart vanished and a later edit or
 * save could drop it). Real mouse and keyboard against the xlsx demo, chart workbook opened through the file input.
 * Waits on state only: a node-side loop over animation frames, never a fixed delay and never an async predicate
 * handed to waitForFunction.
 * Run: node tests/interaction/xlsx-delete-sheet-undo-chart.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
// Sheets "Features" and "Table"; "Table" holds three charts and a picture, "Features" holds comments.
const BOOK = join(HERE, '../../fixtures/upstream/xlsx/2f38830758e8_openpyxl-features.xlsx');
const CHART_SHEET = 'Table';
const FRAMES = 1200;

const frame = (page) => page.evaluate(() => new Promise(requestAnimationFrame));
/** Poll `read` once per frame until `done(value)`; the error names what never held. */
const until = async (page, label, read, done) => {
	let v = await read();
	for (let i = 0; i < FRAMES && !done(v); i++) {
		await frame(page);
		v = await read();
	}
	if (!done(v)) throw new Error(`${label}: last seen ${JSON.stringify(v)}`);
	return v;
};
const inEl = (page, fn, arg) =>
	page.evaluate(([src, a]) => {
		const el = document.querySelector('nitro-xlsx');
		// Before the element mounts there is nothing to read: report null so a state wait can retry.
		if (!el || !el.shadowRoot) return null;
		// eslint-disable-next-line no-new-func
		return new Function('el', 'sr', 'a', `return (${src})(el, el.shadowRoot, a)`)(el, el.shadowRoot, a);
	}, [fn.toString(), arg]);
const chartCount = async (page) => (await inEl(page, (el, sr) => sr.querySelectorAll('.xg-chart').length)) ?? 0;
const tabNames = (page) =>
	page.evaluate(() => [...document.querySelectorAll('.shbar .sheets [role=tab]')].map((t) => t.textContent));
const tab = (page, name) => page.locator('.shbar .sheets [role=tab]', { hasText: new RegExp(`^${name}$`) });

const load = async (page, buffer) => {
	await page.locator('input[type=file]').first().setInputFiles({ name: 'book.xlsx', mimeType: 'application/octet-stream', buffer });
	await until(page, 'tabs after load', () => tabNames(page), (n) => n.includes(CHART_SHEET));
};
const showChartSheet = async (page) => {
	await tab(page, CHART_SHEET).click();
	return until(page, 'charts painted on the chart sheet', () => chartCount(page), (n) => n > 0);
};
const saveBytes = async (page) => Buffer.from(await inEl(page, async (el) => Array.from(await el.save())));
const saved = async (page) => {
	return zipEntries(await saveBytes(page));
};
const chartParts = (z) => Object.keys(z).filter((n) => /^xl\/charts\/chart\d+\.xml$/.test(n)).sort();

const CHECKS = [
	{
		id: 'xlsx.delete-sheet-undo.file-chart-survives',
		// Catches: Undo of Delete Sheet rebuilding the sheet without the drawing a file-loaded chart lives in.
		fn: async (page) => {
			await load(page, readFileSync(BOOK));
			const before = await showChartSheet(page);
			const partsBefore = chartParts(await saved(page));
			if (partsBefore.length < 3) return `the fixture lost its charts before any edit: ${partsBefore.join()}`;

			await tab(page, CHART_SHEET).click({ button: 'right' });
			await page.locator('.shm [role=menuitem]', { hasText: /^Delete/ }).click();
			await page.locator('.shc .shc-ok').click();
			await until(page, 'the sheet is deleted', () => tabNames(page), (n) => !n.includes(CHART_SHEET));

			// Ctrl+Z from the grid, which must hold the focus: click a cell.
			await page.mouse.click(400, 300);
			await page.keyboard.press('Control+Z');
			await until(page, 'the sheet is back', () => tabNames(page), (n) => n.includes(CHART_SHEET));
			await showChartSheet(page);
			await until(page, `all ${before} charts painted again`, () => chartCount(page), (n) => n === before);

			const z = await saved(page);
			const partsAfter = chartParts(z);
			if (partsAfter.join() !== partsBefore.join()) return `saved chart parts changed: ${partsBefore.join()} -> ${partsAfter.join()}`;
			const rebuilt = await saveBytes(page);

			// Reopen the saved bytes: the charts are still drawn.
			await load(page, rebuilt);
			const reopened = await showChartSheet(page);
			await until(page, 'charts after reopen', () => chartCount(page), (n) => n === reopened);
			if (reopened !== before) return `reopened workbook shows ${reopened} chart(s), expected ${before}`;
			return null;
		},
	},
];

export async function runXlsxDeleteSheetUndoChartChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch({ executablePath: process.env.HOST_API_CHROME || undefined });
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await page.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
						await until(page, 'the xlsx element mounts', async () => !!(await inEl(page, (el, sr) => !!(el.document && sr.querySelector('.xg-c')))), Boolean);
						msg = await c.fn(page);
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
	const summary = `xlsx delete-sheet undo (chart): ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxDeleteSheetUndoChartChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
