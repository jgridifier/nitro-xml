// SPDX-License-Identifier: MIT
/**
 * xlsx formula colours, follow-ups to formula entry (#1195): whole-column and whole-row references (`A:A`, `2:2`) take a colour in
 * the cell and the formula bar and are outlined on the grid as a band clipped to the visible area, a reference to another sheet is
 * coloured but not outlined, and the bracket pair next to the caret is bold in the cell and the bar.
 * Real keys against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Set FORMULA_COLORS_SHOTS=<dir> to save a screenshot of the bands.
 * Run: node tests/interaction/xlsx-formula-colors.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil } from './lib.mjs';
import { open, goTo, waitEditor, step, colours, TIMEOUT, BLUE, RED } from './xlsx-formula-entry.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const PURPLE = 'rgb(112, 48, 160)';

/** Text of the bold spans in the cell editor and in the formula bar. */
const boldTexts = (page) =>
	page.evaluate(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const bold = (n) => n.textContent !== '' && getComputedStyle(n).fontWeight === '700';
		return {
			cell: [...sr.querySelectorAll('.xg-edit span')].filter(bold).map((n) => n.textContent).join(''),
			bar: [...sr.querySelectorAll('.xfb-field span')].filter(bold).map((n) => n.textContent).join(''),
		};
	});
const waitBold = (page, want) =>
	step(`bold brackets are ${JSON.stringify(want)}`, pollUntil(page, () => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const bold = (n) => n.textContent !== '' && getComputedStyle(n).fontWeight === '700';
		const cell = [...sr.querySelectorAll('.xg-edit span')].filter(bold).map((n) => n.textContent).join('');
		const bar = [...sr.querySelectorAll('.xfb-field span')].filter(bold).map((n) => n.textContent).join('');
		return `${cell}|${bar}`;
	}, null, (s) => s === `${want}|${want}`, { timeout: TIMEOUT, label: `bold ${want}` }));

const CHECKS = [
	{
		id: 'xlsx.whole-column-and-row-references-are-coloured-and-outlined-as-bands',
		// Catches: A:A and 2:2 left black, outlined as a million-row box, or drawn at the wrong column or row, and a reference to
		// another sheet getting an outline on this one.
		fn: async (page) => {
			await goTo(page, 'D5');
			await page.keyboard.type('=SUM(A:A,2:2)+Sheet2!C:C+"A:A"');
			await waitEditor(page, '=SUM(A:A,2:2)+Sheet2!C:C+"A:A"');
			await step('references are coloured', pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				return { cell: sr.querySelectorAll('.xg-edit .xg-edit-ref').length, bar: sr.querySelectorAll('.xfb-field [class^="xfb-r"]').length, boxes: sr.querySelectorAll('.xg-ref').length };
			}, null, (s) => s.cell === 3 && s.bar === 3 && s.boxes >= 2, { timeout: TIMEOUT, label: 'coloured runs and outlines' }));
			const got = await colours(page);
			const texts = got.inCell.map((r) => r.text).join();
			if (texts !== 'A:A,2:2,Sheet2!C:C') return `cell editor colours the wrong text: ${texts}`;
			const want = [BLUE, RED, PURPLE];
			if (got.inCell.map((r) => r.color).join() !== want.join()) return `cell colours ${got.inCell.map((r) => r.color).join(' ')}`;
			if (got.inBar.map((r) => r.color).join() !== want.join()) return `bar colours ${got.inBar.map((r) => r.color).join(' ')}`;
			if (got.boxes.some((b) => b.color === PURPLE)) return 'a reference to another sheet is outlined on this one';
			const column = got.boxes.filter((b) => b.color === BLUE);
			const row = got.boxes.filter((b) => b.color === RED);
			if (!column.length || !row.length) return `outlines are ${JSON.stringify(got.boxes)}`;
			const a1 = got.a1;
			const near = (x, y) => Math.abs(x - y) <= 2;
			if (!column.every((b) => near(b.left, a1.left) && near(b.width, a1.width) && near(b.top, a1.top))) return `column A outline is ${JSON.stringify(column)}, want x ${a1.left} w ${a1.width} from y ${a1.top}`;
			if (!column.every((b) => b.height >= 400 && b.height < 3000)) return `column band is not clipped to the view: ${JSON.stringify(column)}`;
			if (!row.every((b) => near(b.left, a1.left) && b.top > a1.top && b.top < a1.top + 2 * a1.height && b.height <= 2 * a1.height)) return `row 2 outline is ${JSON.stringify(row)}, want one row below y ${a1.top}`;
			if (!row.every((b) => b.width >= 600 && b.width < 4000)) return `row band is not clipped to the view: ${JSON.stringify(row)}`;
			if (process.env.FORMULA_COLORS_SHOTS) await page.screenshot({ path: join(process.env.FORMULA_COLORS_SHOTS, 'formula-bands.png') });
			return null;
		},
	},
	{
		id: 'xlsx.caret-next-to-a-bracket-bolds-the-pair',
		// Catches: no bracket bolding, bolding an unmatched bracket or the caret's neighbour only, bolding when the caret is not next
		// to a bracket, and the bar and the cell disagreeing.
		fn: async (page) => {
			await goTo(page, 'D5');
			await page.keyboard.type('=SUM(A1)');
			await waitEditor(page, '=SUM(A1)');
			await waitBold(page, '()');
			await page.keyboard.press('F2');
			await page.keyboard.press('ArrowLeft');
			await page.keyboard.press('ArrowLeft');
			// The caret sits between A and 1, next to no bracket.
			await waitBold(page, '');
			await page.keyboard.press('ArrowRight');
			await waitBold(page, '()');
			await page.keyboard.press('Home');
			for (let i = 0; i < 5; i++) await page.keyboard.press('ArrowRight');
			await waitBold(page, '()');
			await page.keyboard.press('Escape');
			// An unmatched bracket is left alone.
			await goTo(page, 'D6');
			await page.keyboard.type('=SUM(A1');
			await waitEditor(page, '=SUM(A1');
			await page.keyboard.press('F2');
			await page.keyboard.press('Home');
			for (let i = 0; i < 5; i++) await page.keyboard.press('ArrowRight');
			await step('caret moved past the bracket', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-field').textContent, null, (t) => t === '=SUM(A1', { timeout: TIMEOUT, label: 'bar text' }));
			const got = await boldTexts(page);
			if (got.cell !== '' || got.bar !== '') return `unmatched bracket is bold: ${JSON.stringify(got)}`;
			await page.keyboard.press('Escape');
			return null;
		},
	},
];

export async function runXlsxFormulaColorChecks(browserNames) {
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
						await open(page, server.url);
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
	const summary = `xlsx formula colours: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFormulaColorChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
