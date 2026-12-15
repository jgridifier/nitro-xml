// SPDX-License-Identifier: MIT
/**
 * A chart sheet in a real browser (#889): its tab stays in the sheet tabs, selecting it shows the chart filling the
 * sheet view (no grid cells, no row or column headers), typing on it edits nothing, and going back to a worksheet
 * brings the grid back. Real fixture fixtures/real/xlsx/poi-WithChartSheet.xlsx (a stacked column chart on "Chart2").
 * Every wait is on page state, polled with a sync predicate.
 * Run: bun tests/interaction/xlsx-chart-sheet.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg;
 * NITRO_CHROME=/path/to/chrome picks a browser binary).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil, dirtyText } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const FILE = join(HERE, '../../fixtures/real/xlsx/poi-WithChartSheet.xlsx');

const loadBytes = (page, bytes, name) =>
	inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a.bytes).buffer, a.name); }, { bytes: [...bytes], name });

const CHECKS = [
	{
		id: 'xlsx.chart-sheet-shows-chart',
		// Catches: a chart sheet painting an empty grid (cells and headers, no chart), its chart not filling the sheet
		// view, typing on it dirtying the document, or its tab leaving the sheet tabs.
		fn: async (page) => {
			await loadBytes(page, readFileSync(FILE), 'chartsheet.xlsx');
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, (v) => v, { label: 'worksheet painted' });
			const tab = page.locator('.shbar .sheets [role=tab]', { hasText: /^Chart2$/ });
			if ((await tab.count()) !== 1) return `the Chart2 tab is in the sheet tabs ${await tab.count()} times, want 1`;
			await tab.click();
			const seen = await pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				const chart = sr.querySelector('.xg-chartsheet .xg-chart svg');
				const root = sr.querySelector('.xg-root');
				if (!chart || !root) return null;
				const c = chart.getBoundingClientRect(), r = root.getBoundingClientRect();
				return {
					w: c.width, h: c.height, rw: r.width, rh: r.height,
					shapes: chart.querySelectorAll('rect, path').length,
					cells: sr.querySelectorAll('.xg-c').length,
					headers: sr.querySelectorAll('.xg-hd').length,
				};
			}, null, (v) => !!v, { label: 'chart sheet painted' });
			if (seen.cells || seen.headers) return `a chart sheet paints ${seen.cells} cells and ${seen.headers} headers`;
			if (seen.shapes < 4) return `the chart holds ${seen.shapes} shapes, want its bars and axes`;
			if (Math.abs(seen.w - seen.rw) > 2 || Math.abs(seen.h - seen.rh) > 2) return `chart ${seen.w}x${seen.h} does not fill the sheet view ${seen.rw}x${seen.rh}`;
			// Catches: the refusal of a key typed on a chart sheet reaching nobody (a rejection nothing handles), or the refused key
			// marking the document changed (an error reply rejecting the unsaved-changes tracker's position read beside it).
			await page.evaluate(() => {
				window.__refusals = [];
				document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__refusals.push(`${e.detail.code}: ${e.detail.message}`));
			});
			await page.keyboard.type('x');
			await page.keyboard.press('Delete');
			await pollUntil(page, () => window.__refusals.length, null, (n) => n > 0, { label: 'the chart sheet refusal reported' });
			const codes = await page.evaluate(() => window.__refusals);
			// The public code of an engine refusal is edit_failed; the message names the refusal.
			if (!codes.some((c) => /chart sheet: it has no cells to change/.test(c))) return `typing on a chart sheet reported ${JSON.stringify(codes)}, want the chart sheet refusal`;
			if ((await dirtyText(page)) !== 'clean') return 'typing on a chart sheet dirtied the document';
			// Back on a worksheet the grid returns.
			await page.locator('.shbar .sheets [role=tab]').first().click();
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, (v) => v, { label: 'grid back' });
			return '';
		},
	},
	{
		id: 'xlsx.chart-sheet-delete-undo-chart-back',
		// Catches: Undo of Delete Sheet bringing a chart sheet back without its chart (the "chart (not shown)" frame) (#1118).
		fn: async (page) => {
			await loadBytes(page, readFileSync(FILE), 'chartsheet.xlsx');
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, (v) => v, { label: 'worksheet painted' });
			const tab = page.locator('.shbar .sheets [role=tab]', { hasText: /^Chart2$/ });
			await tab.click({ button: 'right' });
			await page.locator('.shm [role=menuitem]', { hasText: /^Delete/ }).click();
			await page.locator('.shc .shc-ok').click();
			await pollUntil(page, () => [...document.querySelectorAll('.shbar .sheets [role=tab]')].every((t) => t.textContent !== 'Chart2'), null, (v) => v, { label: 'chart sheet deleted' });
			await page.mouse.click(400, 300);
			await page.keyboard.press('Control+Z');
			await pollUntil(page, () => [...document.querySelectorAll('.shbar .sheets [role=tab]')].some((t) => t.textContent === 'Chart2'), null, (v) => v, { label: 'chart sheet back' });
			await tab.click();
			const shapes = await pollUntil(page, () => {
				const chart = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-chartsheet .xg-chart svg');
				return chart ? chart.querySelectorAll('rect, path').length : null;
			}, null, (v) => v !== null, { label: 'chart painted after undo' });
			if (shapes < 4) return `the restored chart holds ${shapes} shapes, want its bars and axes`;
			return '';
		},
	},
];

export async function runXlsxChartSheetChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch(name === 'chromium' ? { args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined } : {});
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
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
	const summary = `xlsx chart sheet: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxChartSheetChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
