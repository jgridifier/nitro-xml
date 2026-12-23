// SPDX-License-Identifier: MIT
/**
 * A commit made while the calculation engine is still being built (#606), in a real browser on the demo shell: the
 * committed cell paints at once, the status bar shows "Calculating (n%)" once the wait passes a second and clears when
 * the build is done, and the formulas that read the cell then hold the values a full recalculation gives. Every wait is
 * on page state (a synchronous waitForFunction), never a fixed delay.
 *
 * Not dependent on the machine: the status only shows once a build has outlasted the second after the commit, so the
 * workbook is sized from the build rate measured on this machine. A run whose build was shorter than MIN_BUILD_MS is
 * not judged (it could not have shown the status); it only measures, and the workbook is resized for the next run.
 * CDP CPU throttling was tried and does not do this: it slows the page's main thread, not the engine's worker.
 * Run: node tests/interaction/xlsx-calc-progress.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, trackErrors } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 120_000;
/** First size tried, then resized from the build time measured. */
const START_ROWS = 100_000;
const MAX_ROWS = 600_000;
/** A build shorter than this after the commit cannot be relied on to have shown the status (it waits one second). */
const MIN_BUILD_MS = 2500;
/** What the next size aims for, so that a machine of any speed lands well past MIN_BUILD_MS. */
const TARGET_BUILD_MS = 4000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const REL = 'http://schemas.openxmlformats.org/package/2006/relationships';
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

/** A: the row number, B: A x 2, C: B + 1, D: the sum of A:C, E: D + 1, F: E x 2, G: F - A, over `ROWS` rows: enough formulas that building the engine takes seconds. */
function bigWorkbook(ROWS) {
	const rows = [];
	for (let r = 1; r <= ROWS; r++) {
		const b = r * 2;
		const c = b + 1;
		const d = r + b + c;
		rows.push(
			`<row r="${r}"><c r="A${r}"><v>${r}</v></c><c r="B${r}"><f>A${r}*2</f><v>${b}</v></c><c r="C${r}"><f>B${r}+1</f><v>${c}</v></c><c r="D${r}"><f>SUM(A${r}:C${r})</f><v>${d}</v></c><c r="E${r}"><f>D${r}+1</f><v>${d + 1}</v></c><c r="F${r}"><f>E${r}*2</f><v>${(d + 1) * 2}</v></c><c r="G${r}"><f>F${r}-A${r}</f><v>${(d + 1) * 2 - r}</v></c></row>`,
		);
	}
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${OD}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="${REL}"><Relationship Id="rId1" Type="${OD}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData></worksheet>`],
	]);
}

const el = (page, fn, arg) => inEl(page, 'xlsx', fn, arg);
const cellText = (page, ref) => el(page, (e, sr, r) => sr.querySelector(`[data-testid=cell-${r}]`)?.textContent ?? null, ref);

/**
 * What a timed-out wait needs to say: the cells as painted, the engine's own values for them (the worker's read-only
 * cell channel, so a value calculated but never repainted shows as such), the status bar and the errors seen.
 */
const diag = (page) =>
	page
		.evaluate(async () => {
			const el = document.querySelector('nitro-xlsx');
			const sr = el.shadowRoot;
			const painted = ['A2', 'B2', 'C2', 'D2', 'E2'].map((r) => sr.querySelector(`[data-testid=cell-${r}]`)?.textContent ?? null);
			const s = document.querySelector('[data-calc]');
			const d = el.document;
			let engine = 'no worker';
			if (d && d._worker && typeof d._request === 'function') {
				const read = d._request('cell-text', () => d._worker.postMessage({ type: 'cell-text', sheet: 0, range: 'A2:E2' })).then((m) => m.result);
				engine = await Promise.race([read, new Promise((r) => setTimeout(() => r('no answer in 5 s (worker busy)'), 5000))]);
			}
			return { painted, engine, status: s ? { hidden: s.hidden, text: s.textContent } : null, editReady: d ? !d._eR : null, warming: d ? !!d._editWarming : null, errors: window.__nxErrs || [] };
		})
		.then((x) => JSON.stringify(x), (e) => `diag unavailable: ${e.message}`);

/** `page.waitForFunction`, but a timeout says which wait it was, after how long, and what the page held then. */
async function waitFor(page, label, fn, polling) {
	const t0 = Date.now();
	try {
		await page.waitForFunction(fn, undefined, { timeout: T, polling });
	} catch (e) {
		throw new Error(`${label}: not met after ${Date.now() - t0} ms; ${await diag(page)} (${String(e.message || e).split('\n')[0]})`);
	}
}

/** One run on a fresh page: commit A2 while the engine builds, and return how long the build took after the commit and whether the status showed. */
async function oneRun(page, rows) {
	const bytes = bigWorkbook(rows);
	await el(page, async (e, sr, arr) => e.loadBuffer(new Uint8Array(arr).buffer, 'big.xlsx'), [...bytes]);
	await waitFor(page, `${rows} rows: A2 painted after the open`, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A2]'), 50);
	// The status can come and go between two polls on a short build: record it from the page itself.
	await page.evaluate(() => {
		window.__sawCalcStatus = false;
		new MutationObserver(() => {
			const s = document.querySelector('[data-calc]');
			if (s && !s.hidden && /^Calculating \(\d+%\)$/.test(s.textContent)) window.__sawCalcStatus = true;
		}).observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
	});
	await page.locator('nitro-xlsx [data-testid=cell-A2], [data-testid=cell-A2]').first().click();
	await page.keyboard.type('7');
	await page.keyboard.press('Enter');
	const committed = Date.now();
	// The committed cell paints at once, long before the build is done.
	await waitFor(page, `${rows} rows: A2 shows the committed 7`, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A2]')?.textContent === '7', 20);
	// Done: B2 = A2 x 2, C2 = B2 + 1, D2 = A2 + B2 + C2, E2 = D2 + 1.
	await waitFor(page, `${rows} rows: D2 shows the recalculated 36`, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-D2]')?.textContent === '36', 20);
	const buildMs = Date.now() - committed;
	const sawStatus = await page.evaluate(() => window.__sawCalcStatus);
	const got = [await cellText(page, 'A2'), await cellText(page, 'B2'), await cellText(page, 'C2'), await cellText(page, 'D2'), await cellText(page, 'E2')];
	await waitFor(page, `${rows} rows: the status bar clears after the build`, () => { const s = document.querySelector('[data-calc]'); return !s || s.hidden; }, 50);
	return { buildMs, sawStatus, got: got.join(',') };
}

const CHECKS = [
	{
		id: 'xlsx.calc-progress.commit-before-build-paints-then-dependents-land',
		// Catches: a commit made while the engine is still being built freezing until the build is done, the status bar never saying so, the status staying on after the build, or the formulas that read the cell keeping their old values once the build finished.
		async fn(page, context, newPage) {
			let rows = START_ROWS;
			for (let attempt = 0; attempt < 4; attempt++) {
				const run = await oneRun(page, rows);
				// Wrong values are wrong at any size.
				if (run.got !== '7,14,15,36,37') return `after the build: A2..E2 are ${run.got}, wanted 7,14,15,36,37 (${rows} rows)`;
				if (run.buildMs >= MIN_BUILD_MS) {
					return run.sawStatus ? null : `the build took ${run.buildMs} ms after the commit (${rows} rows) and the status bar never showed "Calculating (n%)"`;
				}
				if (rows >= MAX_ROWS) return `the build of ${rows} rows took ${run.buildMs} ms, under the ${MIN_BUILD_MS} ms needed to judge the status: raise MAX_ROWS`;
				rows = Math.min(MAX_ROWS, Math.ceil((rows * TARGET_BUILD_MS) / Math.max(run.buildMs, 50)));
				page = await newPage();
			}
			return `the workbook could not be sized to a build of ${MIN_BUILD_MS} ms or more`;
		},
	},
];

export async function runCalcProgressChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					// A resize needs a fresh page: the engine of the one it replaces has already been built.
					const newPage = async () => {
						const next = await context.newPage();
						await trackErrors(next);
						await openDemo(next, server.url, 'xlsx');
						return next;
					};
					let msg;
					try {
						await trackErrors(page);
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page, context, newPage);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 12).join('\n')}`;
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
	return { ok: bad.length === 0, rows, summary: `xlsx calc progress: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runCalcProgressChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
