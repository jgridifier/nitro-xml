// SPDX-License-Identifier: MIT
/**
 * Focused xlsx-viewer visual pass for soft corpus fixtures (#150 follow-up).
 * Usage: bun parity/visual/run-xlsx-soft.mjs [substring...]
 * Default: all currently informational real-xlsx corpus cases.
 */
import { mkdirSync, writeFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { readyCases } from './registry.mjs';
import { startVisualServer } from './server.mjs';
import { prepareAll } from './prepare.mjs';
import { comparePngBuffers } from './compare.mjs';
import { pinHarnessClock } from './clock.mjs';

const VISUAL = dirname(fileURLToPath(import.meta.url));
const OUT = join(VISUAL, 'out');
const FILTERS = process.argv.slice(2);

function hostUrl(base, c, side) {
	const q = new URLSearchParams({
		side,
		id: c.id,
		fixture: `/repo/${c.fixture}`,
		width: String(c.width || 800),
		height: String(c.height || 480),
	});
	return `${base}/pages/xlsx-viewer.html?${q}`;
}

async function shot(browser, base, c, side, dpr) {
	const maxAttempts = 4;
	let lastErr;
	for (let attempt = 1; attempt <= maxAttempts; attempt++) {
		const context = await browser.newContext({
			viewport: { width: c.width || 800, height: c.height || 480 },
			deviceScaleFactor: dpr,
		});
		try {
			await pinHarnessClock(context);
			const page = await context.newPage();
			await page.goto(hostUrl(base, c, side), { waitUntil: 'networkidle', timeout: 180_000 });
			await page.waitForFunction(
				() => {
					const el = document.getElementById('stage');
					return el && (el.dataset.ready === '1' || el.dataset.ready === 'err');
				},
				null,
				{ timeout: 180_000 },
			);
			const ready = await page.evaluate(() => document.getElementById('stage')?.dataset.ready);
			if (ready !== '1') {
				const body = await page.evaluate(() =>
					document.getElementById('stage')?.textContent?.slice(0, 400),
				);
				throw new Error(`host not ready: ${body || page.title()}`);
			}
			const png = await page.locator('#stage').screenshot({ type: 'png' });
			await context.close();
			return png;
		} catch (e) {
			await context.close().catch(() => {});
			lastErr = e;
			const msg = String(e && e.message ? e.message : e);
			// Measure-batch race (tests/a11y/keyboard.mjs): retry, do not fail soft on flake.
			if (attempt < maxAttempts && /expected \d+ widths, got \d+/.test(msg)) continue;
			throw e;
		}
	}
	throw lastErr;
}

async function printRaster(browser, base, c, side) {
	const maxAttempts = 4;
	let lastErr;
	for (let attempt = 1; attempt <= maxAttempts; attempt++) {
		const context = await browser.newContext({
			viewport: { width: c.width || 800, height: c.height || 480 },
			deviceScaleFactor: 1,
		});
		try {
			await pinHarnessClock(context);
			const page = await context.newPage();
			await page.goto(hostUrl(base, c, side), { waitUntil: 'networkidle', timeout: 180_000 });
			await page.waitForFunction(
				() => {
					const el = document.getElementById('stage');
					return el && (el.dataset.ready === '1' || el.dataset.ready === 'err');
				},
				null,
				{ timeout: 180_000 },
			);
			const ready = await page.evaluate(() => document.getElementById('stage')?.dataset.ready);
			if (ready !== '1') {
				const body = await page.evaluate(() =>
					document.getElementById('stage')?.textContent?.slice(0, 400),
				);
				throw new Error(`print host not ready: ${body || page.title()}`);
			}
			await page.emulateMedia({ media: 'print' });
			const pdf = await page.pdf({
				width: `${c.width || 800}px`,
				height: `${c.height || 480}px`,
				printBackground: true,
				margin: { top: '0', right: '0', bottom: '0', left: '0' },
			});
			const pdfRel = `/out/pdfs/soft-${c.id}-${side}.pdf`;
			writeFileSync(join(OUT, 'pdfs', `soft-${c.id}-${side}.pdf`), pdf);
			await context.close();

			const ctx2 = await browser.newContext({
				viewport: { width: 1200, height: 900 },
				deviceScaleFactor: 1,
			});
			try {
				const p2 = await ctx2.newPage();
				await p2.goto(`${base}/pages/pdf-raster.html?src=${encodeURIComponent(pdfRel)}`, {
					waitUntil: 'networkidle',
				});
				await p2.waitForFunction(
					() => {
						const el = document.getElementById('c');
						return el && (el.dataset.ready === '1' || el.dataset.ready === 'err');
					},
					null,
					{ timeout: 60_000 },
				);
				return await p2.locator('#c').screenshot({ type: 'png' });
			} finally {
				await ctx2.close();
			}
		} catch (e) {
			await context.close().catch(() => {});
			lastErr = e;
			const msg = String(e && e.message ? e.message : e);
			if (attempt < maxAttempts && /expected \d+ widths, got \d+/.test(msg)) continue;
			throw e;
		}
	}
	throw lastErr;
}

const corpus = readyCases().filter(
	(c) => c.kind === 'xlsx-viewer' && c.informational && (c.fixture || '').startsWith('fixtures/real/xlsx/'),
);
const needles = FILTERS.length ? FILTERS : null;
const cases = needles
	? readyCases().filter(
			(c) =>
				c.kind === 'xlsx-viewer' &&
				needles.some((n) => c.id.includes(n) || (c.fixture || '').includes(n)),
		)
	: corpus;

mkdirSync(join(OUT, 'pdfs'), { recursive: true });
mkdirSync(join(OUT, 'diffs'), { recursive: true });
await prepareAll();
const server = await startVisualServer();
const browser = await chromium.launch({ headless: true, args: ['--disable-lcd-text'] });
const rows = [];

for (const c of cases) {
	const thr = c.threshold ?? 0.001;
	const row = { id: c.id, fixture: c.fixture, dpr1: null, dpr2: null, print: null, pass: false, err: null };
	try {
		for (const dpr of [1, 2]) {
			const ts = await shot(browser, server.url, c, 'ts', dpr);
			const rust = await shot(browser, server.url, c, 'rust', dpr);
			const cmp = comparePngBuffers(ts, rust, {
				format: 'xlsx',
				threshold: thr,
				diffPath: join(OUT, 'diffs', `${c.id}-soft-dpr${dpr}.png`),
			});
			row[`dpr${dpr}`] = cmp.ratio * 100;
		}
		const tsP = await printRaster(browser, server.url, c, 'ts');
		const rustP = await printRaster(browser, server.url, c, 'rust');
		const cmpP = comparePngBuffers(tsP, rustP, {
			format: 'xlsx',
			threshold: thr,
			diffPath: join(OUT, 'diffs', `${c.id}-soft-print.png`),
		});
		row.print = cmpP.ratio * 100;
		row.pass = [row.dpr1, row.dpr2, row.print].every((v) => v != null && v <= thr * 100);
	} catch (e) {
		row.err = String(e && e.message ? e.message : e).slice(0, 240);
	}
	rows.push(row);
	console.log(JSON.stringify(row));
}

await browser.close();
await server.close();

const measured = rows.filter((r) => !r.err);
const modeStats = (key) => {
	const vals = measured.map((r) => r[key]).filter((v) => v != null).sort((a, b) => a - b);
	if (!vals.length) return { n: 0, pass: 0, median: null, worst: null, worstId: null };
	const mid = vals[Math.floor(vals.length / 2)];
	const worst = vals[vals.length - 1];
	const worstId = measured.find((r) => r[key] === worst)?.id ?? null;
	return {
		n: vals.length,
		pass: vals.filter((v) => v <= 0.1).length,
		median: mid,
		worst,
		worstId,
	};
};

const summary = {
	cases: rows.length,
	errors: rows.filter((r) => r.err).map((r) => r.id),
	dpr1: modeStats('dpr1'),
	dpr2: modeStats('dpr2'),
	print: modeStats('print'),
	allModesPass: rows.filter((r) => r.pass).map((r) => r.id),
	rows,
};
writeFileSync(join(OUT, 'xlsx-soft-corpus.json'), JSON.stringify(summary, null, 2));
console.log('--- summary ---');
console.log(
	JSON.stringify(
		{
			dpr1: summary.dpr1,
			dpr2: summary.dpr2,
			print: summary.print,
			allModesPass: summary.allModesPass,
			errors: summary.errors,
		},
		null,
		2,
	),
);
