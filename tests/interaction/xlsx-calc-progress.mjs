// SPDX-License-Identifier: MIT
/**
 * A commit made while the calculation engine is still being built (#606), in a real browser on the demo shell: the
 * committed cell paints at once, the status bar shows "Calculating (n%)" once the wait passes a second and clears when
 * the build is done, and the formulas that read the cell then hold the values a full recalculation gives. Every wait is
 * on page state (a synchronous waitForFunction), never a fixed delay.
 * Run: node tests/interaction/xlsx-calc-progress.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 120_000;
const ROWS = 100_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const REL = 'http://schemas.openxmlformats.org/package/2006/relationships';
const OD = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

/** A: the row number, B: A x 2, C: B + 1, D: the sum of A:C, E: D + 1, F: E x 2, G: F - A, over ROWS rows: enough formulas that building the engine takes seconds. */
function bigWorkbook() {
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

const CHECKS = [
	{
		id: 'xlsx.calc-progress.commit-before-build-paints-then-dependents-land',
		// Catches: a commit made while the engine is still being built freezing until the build is done, the status bar never saying so, or the formulas that read the cell keeping their old values once the build finished.
		async fn(page) {
			const bytes = bigWorkbook();
			await el(page, async (e, sr, arr) => e.loadBuffer(new Uint8Array(arr).buffer, 'big.xlsx'), [...bytes]);
			await page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A2]'), undefined, { timeout: T, polling: 50 });
			await page.locator('nitro-xlsx [data-testid=cell-A2], [data-testid=cell-A2]').first().click();
			await page.keyboard.type('7');
			await page.keyboard.press('Enter');
			// The committed cell paints at once, long before the build is done.
			await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A2]')?.textContent === '7', undefined, { timeout: T, polling: 20 });
			const status = () => document.querySelector('[data-calc]');
			await page.waitForFunction(() => { const s = document.querySelector('[data-calc]'); return !!s && !s.hidden && /^Calculating \(\d+%\)$/.test(s.textContent); }, undefined, { timeout: T, polling: 20 });
			if ((await cellText(page, 'A2')) !== '7') return `the committed cell reads ${await cellText(page, 'A2')} while the build runs`;
			await page.waitForFunction(() => { const s = document.querySelector('[data-calc]'); return !!s && s.hidden; }, undefined, { timeout: T, polling: 50 });
			// Done: B2 = A2 x 2, C2 = B2 + 1, D2 = A2 + B2 + C2, E2 = D2 + 1.
			await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-D2]')?.textContent === '36', undefined, { timeout: T, polling: 50 });
			const got = [await cellText(page, 'B2'), await cellText(page, 'C2'), await cellText(page, 'D2'), await cellText(page, 'E2')];
			if (got.join(',') !== '14,15,36,37') return `dependents after the build: ${got.join(',')}, wanted 14,15,36,37`;
			return null;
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
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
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
