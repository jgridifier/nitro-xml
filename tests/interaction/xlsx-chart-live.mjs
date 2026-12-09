// SPDX-License-Identifier: MIT
/**
 * An xlsx chart follows the cells it reads (#1110): typing a new value into a referenced cell redraws the chart,
 * and Undo brings the old chart back. Real fixture fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx (the
 * cached "Sales by region" column chart on the "Second" sheet, series over B2:B5 and C2:C5 of the same sheet), real
 * mouse and keyboard. Every wait is on page state, polled with a sync predicate.
 * A second check does the same for a chart title given as a cell reference (#1164): fixtures/real/xlsx/
 * poi-dataValidationTableRange.xlsx, whose title reads 'County Ranking'!$B$7.
 * Run: bun tests/interaction/xlsx-chart-live.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg;
 * NITRO_CHROME=/path/to/chrome picks a browser binary).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const FILE = join(HERE, '../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx');

const TITLED = join(HERE, '../../fixtures/real/xlsx/poi-dataValidationTableRange.xlsx');
const loadBytes = (page, bytes, name) =>
	inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a.bytes).buffer, a.name); }, { bytes: [...bytes], name });

/** The chart's drawn SVG markup, or null while it is not on screen. */
const chartMarkup = (page) =>
	page.evaluate(() => {
		const svg = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-chart svg');
		return svg ? svg.outerHTML : null;
	});

/** The chart markup once it has not changed for `still` animation frames (text probes can repaint it after first paint). */
const settledMarkup = async (page, label, still = 15) => {
	let last = await chartMarkup(page);
	for (let same = 0, i = 0; i < 1200; i++) {
		await page.evaluate(() => new Promise(requestAnimationFrame));
		const now = await chartMarkup(page);
		same = now === last ? same + 1 : 0;
		last = now;
		if (same >= still && now) return now;
	}
	throw new Error(`the chart markup never settled (${label})`);
};

const cellCentre = (page, col, row) =>
	inEl(page, 'xlsx', (el, sr, [c, r]) => {
		const h = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const v = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!h || !v) return null;
		const a = h.getBoundingClientRect();
		const b = v.getBoundingClientRect();
		return { x: a.x + a.width / 2, y: b.y + b.height / 2 };
	}, [col, row]);

const CHECKS = [
	{
		id: 'xlsx.chart-follows-edited-cell-and-undo',
		// Catches: a chart that keeps drawing its cached values after a cell it reads is typed over, and one that does
		// not go back to them on Undo.
		fn: async (page) => {
			await loadBytes(page, readFileSync(FILE), 'excel-features.xlsx');
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, (v) => v, { label: 'worksheet painted' });
			await page.locator('.shbar .sheets [role=tab]', { hasText: /^Second$/ }).click();
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-chart svg'), null, (v) => v, { label: 'chart painted on Second' });
			const first = await settledMarkup(page, 'first paint');
			// B2 is column 1, row 1 (zero based): the first value of the "Sales" series.
			const at = await cellCentre(page, 1, 1);
			if (!at) return 'B2 is not on screen';
			await page.mouse.click(at.x, at.y);
			await page.keyboard.type('900');
			await page.keyboard.press('Enter');
			// Wait for the typed value to reach the drawn chart: its value axis now runs past 900.
			const axis = (svg) => [...svg.matchAll(/<text[^>]*>([^<]*)</g)].map((m) => m[1]).join(',');
			let now = await chartMarkup(page);
			for (let i = 0; i < 1200 && !/(^|,)900(,|$)/.test(axis(now || '')); i++) {
				await page.evaluate(() => new Promise(requestAnimationFrame));
				now = await chartMarkup(page);
			}
			if (!/(^|,)900(,|$)/.test(axis(now || ''))) return `typing 900 into B2 did not redraw the chart: ${axis(now || '')}`;
			await page.keyboard.press('Control+Z');
			// Undo re-activates the sheet the document opened on (the chart leaves the screen): wait for that, then go back.
			await pollUntil(page, () => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-chart svg'), null, (v) => v, { label: 'undo applied' });
			await page.locator('.shbar .sheets [role=tab]', { hasText: /^Second$/ }).click();
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-chart svg'), null, (v) => v, { label: 'chart back on Second' });
			let back = await chartMarkup(page);
			for (let i = 0; i < 1200 && /(^|,)900(,|$)/.test(axis(back || '')); i++) {
				await page.evaluate(() => new Promise(requestAnimationFrame));
				back = await chartMarkup(page);
			}
			back = await settledMarkup(page, 'after undo');
			if (back !== first) return 'Undo did not bring the original chart back';
			return '';
		},
	},
	{
		id: 'xlsx.chart-title-follows-edited-cell',
		// Catches: a chart title given as a cell reference that keeps its cached text after that cell is typed over.
		fn: async (page) => {
			await loadBytes(page, readFileSync(TITLED), 'title-ref.xlsx');
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-chart svg'), null, (v) => v, { label: 'chart painted' });
			const titleText = (svg) => [...(svg || '').matchAll(/<text[^>]*>([^<]*)</g)].map((m) => m[1]).join(' ');
			await settledMarkup(page, 'first paint');
			// B7 is column 1, row 6 (zero based): the cell the title reads.
			const at = await cellCentre(page, 1, 6);
			if (!at) return 'B7 is not on screen';
			await page.mouse.click(at.x, at.y);
			await page.keyboard.type('Renamed county chart');
			await page.keyboard.press('Enter');
			await pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-chart svg text')].some((t) => t.textContent.includes('Renamed county chart')), null, (v) => v, { label: 'title redrawn from B7' });
			return '';
		},
	},
];

export async function runXlsxChartLiveChecks(browserNames) {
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
	const summary = `xlsx chart live: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxChartLiveChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
