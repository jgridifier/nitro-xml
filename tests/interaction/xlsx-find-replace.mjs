// SPDX-License-Identifier: MIT
/**
 * xlsx Find & Replace (#542): Ctrl+F / Ctrl+H open Excel's dialog; Find Next steps through the matches in rows or
 * columns order, Find All lists them (click goes there), Within / Look in / Match case / Match entire cell contents
 * narrow them; Replace edits cell input (formula text when looking in formulas) and Replace All is one undo step with
 * a count; the scan of the 100k-cell sheet runs in the engine and stays quick. Real keyboard and mouse against the
 * xlsx demo (Chromium by default). Waits are on state, never on a fixed delay.
 * Run: node tests/interaction/xlsx-find-replace.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;
const DLG = '[data-testid=find-replace-dialog]';
const tid = (id) => `[data-testid=${id}]`;

/** Fixture cells, on rows the demo sheet leaves empty. `zqx` appears nowhere else. */
const CELLS = [
	['A101', 'zqx pie'],
	['B101', 'ZQX'],
	['A102', 'plain'],
	['B102', '="zqx"&"y"'],
	// rows vs columns order: A105, B105, A106 are rows order; A105, A106, B105 are columns order
	['A105', 'kk'],
	['B105', 'kk'],
	['A106', 'kk'],
];

const put = (page, cells) =>
	page.evaluate(async (list) => {
		const el = document.querySelector('nitro-xlsx');
		for (const [ref, text] of list) {
			const m = /^([A-Z]+)(\d+)$/.exec(ref);
			let col = 0;
			for (const ch of m[1]) col = col * 26 + ch.charCodeAt(0) - 64;
			await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: +m[2] - 1, col: col - 1, text }));
		}
	}, cells);
/** Formulas and values of one cell, from the host API. */
const peek = (page, ref) =>
	page.evaluate(async (r) => {
		const el = document.querySelector('nitro-xlsx');
		const g = await el.getRange(`Sheet1!${r}`, { formulas: true });
		return { formula: g.formulas[0][0], value: g.values[0][0] };
	}, ref);
const select = (page, ref) => inEl(page, 'xlsx', (el, sr, r) => el.shellAction('select', r), ref);
const selection = (page) => inEl(page, 'xlsx', async (el) => (await el.shellAction('ui')).ui.selection);
const waitSel = (page, ref) =>
	pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === ref, { timeout: T, label: `selection ${ref}` });
const waitStatus = (page, re) =>
	page.waitForFunction(
		(src) => new RegExp(src).test(document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=fr-status]')?.textContent ?? ''),
		re.source,
		{ timeout: T, polling: 50 },
	);
const statusText = (page) => page.locator(tid('fr-status')).textContent();
const statusCount = (page) => page.locator(tid('fr-status')).getAttribute('data-count');
const setField = async (page, id, text) => {
	const f = page.locator(tid(id));
	await f.fill(text);
};
const setOption = (page, id, value) => (value === true || value === false ? page.locator(tid(id)).setChecked(value) : page.locator(tid(id)).selectOption(value));
const opts = async (page, o) => {
	for (const [id, v] of Object.entries(o)) await setOption(page, id, v);
};
const hitRefs = (page) => page.locator(`${tid('fr-hit')}`).evaluateAll((rows) => rows.map((r) => r.dataset.ref));
const step = async (page, after) => {
	await page.locator(tid('fr-findNext')).click();
	await waitSel(page, after);
};
const errors = (page) => page.evaluate(() => window.__frErr);

async function start(page) {
	await page.evaluate(() => {
		window.__frErr = [];
		document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__frErr.push(`${e.detail.code}: ${e.detail.message}`));
	});
	await put(page, CELLS);
	await select(page, 'A1');
	await waitSel(page, 'A1');
	// the doc has the keyboard: Ctrl+F reaches the dialog from there
	await page.locator('nitro-xlsx').click({ position: { x: 600, y: 300 } });
	await select(page, 'A1');
}

const CHECKS = [
	{
		id: 'xlsx.find-replace.ctrl-f-opens-find-and-steps-through-matches',
		// Catches: Ctrl+F opening the browser bar or the old Rust bar, Find Next not selecting the match (or not wrapping),
		// the replace row showing on the Find tab, and Escape leaving the dialog open.
		async fn(page) {
			await start(page);
			await page.keyboard.press('Control+f');
			await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
			if ((await page.locator(tid('fr-tab-find')).getAttribute('aria-selected')) !== 'true') return 'Ctrl+F did not land on the Find tab';
			if (await page.locator(tid('fr-replace-with')).isVisible()) return 'the Replace with row shows on the Find tab';
			if (!(await page.locator(tid('fr-find-what')).evaluate((n) => n.getRootNode().activeElement === n))) return 'Find what is not focused';
			await setOption(page, 'fr-lookin', 'formulas');
			await page.keyboard.type('zqx');
			// rows order from A1: A101, B101, B102 (its formula text holds "zqx"), then round to A101
			await page.keyboard.press('Enter');
			await waitSel(page, 'A101');
			await page.keyboard.press('Enter');
			await waitSel(page, 'B101');
			await step(page, 'B102');
			await step(page, 'A101');
			const n = await statusCount(page);
			if (n !== '3') return `status count ${n}, want 3 (${await statusText(page)})`;
			// Shift+Enter is Find Previous only from a text field; after the Find Next click the focus is on that button
			// (where Enter just activates it), so return to the field first. From A101, Find Previous wraps to B102.
			await page.locator(tid('fr-find-what')).focus();
			await page.keyboard.press('Shift+Enter');
			await waitSel(page, 'B102');
			await page.keyboard.press('Escape');
			await page.locator(DLG).waitFor({ state: 'hidden', timeout: T });
			// the ribbon's Find button opens the dialog too; its search box keeps the find bar and never pulls the dialog up
			await page.locator('[data-testid=ribbon-command-find-open]').click();
			await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
			await page.keyboard.press('Escape');
			await page.locator(DLG).waitFor({ state: 'hidden', timeout: T });
			await page.locator('#ox-q').fill('zqx');
			await page.waitForFunction(() => /\d+ results?|\d+ of \d+/i.test(document.querySelector('nitro-xlsx').shadowRoot.querySelector('.fs')?.textContent ?? ''), null, { timeout: T });
			if (await page.locator(DLG).isVisible()) return 'typing in the ribbon search box opened the dialog';
			return '';
		},
	},
	{
		id: 'xlsx.find-replace.find-all-lists-and-click-goes-there',
		// Catches: Find All dropping hits, listing them in the wrong order for By Columns, or a click on a row not selecting the cell.
		async fn(page) {
			await start(page);
			await page.keyboard.press('Control+f');
			await setOption(page, 'fr-lookin', 'formulas');
			await setField(page, 'fr-find-what', 'zqx');
			await page.locator(tid('fr-findAll')).click();
			await page.locator(tid('fr-hit')).first().waitFor({ timeout: T });
			let refs = await hitRefs(page);
			if (refs.join() !== 'A101,B101,B102') return `Find All listed ${refs.join()}, want A101,B101,B102`;
			const listed = (want) =>
				page.waitForFunction(
					(w) => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[data-testid=fr-hit]')].map((r) => r.dataset.ref).join() === w,
					want,
					{ timeout: T },
				);
			await setField(page, 'fr-find-what', 'kk');
			await page.locator(tid('fr-findAll')).click();
			await listed('A105,B105,A106');
			await setOption(page, 'fr-order', 'columns');
			await page.locator(tid('fr-findAll')).click();
			await listed('A105,A106,B105');
			await page.locator(tid('fr-hit')).nth(2).click();
			await waitSel(page, 'B105');
			return '';
		},
	},
	{
		id: 'xlsx.find-replace.options-narrow-the-matches',
		// Catches: Match case / Match entire cell contents / Look in being ignored, Look in Values not seeing a formula's result,
		// and Within: Sheet reaching into another sheet.
		async fn(page) {
			await start(page);
			await page.evaluate(async () => {
				const el = document.querySelector('nitro-xlsx');
				await el.document.applyEdit(JSON.stringify({ command: 'addSheet', name: 'Other' }));
				await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 1, row: 0, col: 0, text: 'zqx on the other sheet' }));
				await el.shellAction('sheet', '0');
			});
			await page.keyboard.press('Control+f');
			await setOption(page, 'fr-lookin', 'formulas');
			await setField(page, 'fr-find-what', 'zqx');
			const count = async (action) => {
				await page.locator(tid(action)).click();
				await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=fr-status]').dataset.count !== undefined, null, { timeout: T });
				return statusCount(page);
			};
			const all = async () => {
				await page.locator(tid('fr-status')).evaluate((n) => n.removeAttribute('data-count'));
				return count('fr-findAll');
			};
			let n = await all();
			if (n !== '3') return `Within Sheet found ${n}, want 3`;
			await setOption(page, 'fr-within', 'workbook');
			n = await all();
			if (n !== '4') return `Within Workbook found ${n}, want 4`;
			await setOption(page, 'fr-within', 'sheet');
			await setOption(page, 'fr-match-case', true);
			n = await all();
			if (n !== '2') return `Match case found ${n}, want 2 (A101 and the formula)`;
			await setOption(page, 'fr-match-case', false);
			await setOption(page, 'fr-match-entire', true);
			n = await all();
			if (n !== '1') return `Match entire cell contents found ${n}, want 1 (B101 holds just ZQX)`;
			await setOption(page, 'fr-match-entire', false);
			await setField(page, 'fr-find-what', 'zqxy');
			if ((await all()) !== '0') return 'Look in Formulas found the formula result zqxy';
			await setOption(page, 'fr-lookin', 'values');
			n = await all();
			if (n !== '1') return `Look in Values found ${n} for the formula result zqxy, want 1`;
			return '';
		},
	},
	{
		id: 'xlsx.find-replace.replace-all-is-one-undo-step',
		// Catches: Replace All taking one undo per cell, no count, Values mode overwriting a formula with its result,
		// Formulas mode not editing the formula text, and Undo leaving cells replaced.
		async fn(page) {
			await start(page);
			await page.keyboard.press('Control+h');
			if ((await page.locator(tid('fr-tab-replace')).getAttribute('aria-selected')) !== 'true') return 'Ctrl+H did not land on the Replace tab';
			await setField(page, 'fr-find-what', 'zqx');
			await setField(page, 'fr-replace-with', 'pear');
			await setOption(page, 'fr-lookin', 'values');
			await setOption(page, 'fr-match-case', true);
			await page.locator(tid('fr-replaceAll')).click();
			await waitStatus(page, /All done/);
			if ((await statusCount(page)) !== '1') return `Values mode replaced ${await statusCount(page)}, want 1: ${await statusText(page)}`;
			if (!/left alone/.test(await statusText(page))) return 'the formula cell skipped in Values mode is not mentioned';
			if ((await peek(page, 'A101')).value !== 'pear pie') return 'A101 was not replaced';
			if ((await peek(page, 'B102')).formula !== '="zqx"&"y"') return 'Values mode changed the formula in B102';
			await setOption(page, 'fr-match-case', false);
			await setField(page, 'fr-find-what', 'ZQX');
			await setField(page, 'fr-replace-with', 'kiwi');
			await setOption(page, 'fr-lookin', 'formulas');
			await page.locator(tid('fr-replaceAll')).click();
			await waitStatus(page, /We made 2 replacements/);
			if ((await statusCount(page)) !== '2') return `Formulas mode count ${await statusCount(page)}`;
			const f = await peek(page, 'B102');
			if (f.formula !== '="kiwi"&"y"' || f.value !== 'kiwiy') return `B102 is ${JSON.stringify(f)}, want the formula text edited`;
			if ((await peek(page, 'B101')).value !== 'kiwi') return 'B101 was not replaced';
			await page.keyboard.press('Escape');
			await page.keyboard.press('Control+z');
			await pollUntil(page, async () => (await document.querySelector('nitro-xlsx').getRange('Sheet1!B101')).values[0][0], null, (v) => v === 'ZQX', { timeout: T, label: 'B101' });
			const b102 = await peek(page, 'B102');
			if (b102.formula !== '="zqx"&"y"') return `one Ctrl+Z left B102 as ${b102.formula}`;
			if ((await peek(page, 'A101')).value !== 'pear pie') return 'a second step was undone by the first Ctrl+Z';
			if ((await errors(page)).length) return `nitro-error: ${(await errors(page)).join('; ')}`;
			return '';
		},
	},
	{
		id: 'xlsx.find-replace.replace-one-then-move-on',
		// Catches: Replace replacing every match (it is Replace All then), or replacing without moving to the next match.
		async fn(page) {
			await start(page);
			await page.keyboard.press('Control+h');
			await setOption(page, 'fr-lookin', 'formulas');
			await setField(page, 'fr-find-what', 'kk');
			await setField(page, 'fr-replace-with', 'mm');
			await page.locator(tid('fr-replace-with')).press('Enter');
			await waitSel(page, 'A105');
			await page.locator(tid('fr-replace-with')).press('Enter');
			await pollUntil(page, async () => (await document.querySelector('nitro-xlsx').getRange('Sheet1!A105')).values[0][0], null, (v) => v === 'mm', { timeout: T, label: 'A105' });
			await waitSel(page, 'B105');
			if ((await peek(page, 'B105')).value !== 'kk') return 'B105 changed with the first Replace';
			return '';
		},
	},
	{
		id: 'xlsx.find-replace.large-sheet-stays-responsive',
		// Catches: the scan walking the DOM or the main thread (the page stalling on cells_100k_c.xlsx) and Find All
		// building a row per hit without a cap.
		async fn(page) {
			const b64 = readFileSync(join(HERE, '../../fixtures/generated/xlsx/cells_100k_c.xlsx')).toString('base64');
			await page.evaluate(async (s) => {
				const bin = atob(s);
				const bytes = new Uint8Array(bin.length);
				for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
				window.__frErr = [];
				const el = document.querySelector('nitro-xlsx');
				el.addEventListener('nitro-error', (e) => window.__frErr.push(`${e.detail.code}: ${e.detail.message}`));
				await el.loadBuffer(bytes.buffer, 'cells_100k_c.xlsx');
			}, b64);
			await page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, { timeout: 60_000 });
			await page.locator('nitro-xlsx').click({ position: { x: 600, y: 300 } });
			await page.keyboard.press('Control+f');
			await setOption(page, 'fr-lookin', 'values');
			await setField(page, 'fr-find-what', '1');
			// A ticker on the page: if the scan blocked the main thread it would stop counting.
			await page.evaluate(() => {
				window.__ticks = 0;
				window.__tick = setInterval(() => window.__ticks++, 10);
			});
			const t0 = Date.now();
			await page.locator(tid('fr-findAll')).click();
			await page.locator(tid('fr-hit')).first().waitFor({ timeout: 60_000 });
			const ms = Date.now() - t0;
			const total = Number(await statusCount(page));
			const rows = await page.locator(tid('fr-hit')).count();
			const ticks = await page.evaluate(() => (clearInterval(window.__tick), window.__ticks));
			if (!(total > 1000)) return `Find All counted only ${total} cells for "1" on 100k cells`;
			if (rows > 5000) return `Find All drew ${rows} rows`;
			if (ms > 20_000) return `Find All took ${ms} ms`;
			const t1 = Date.now();
			await page.locator(tid('fr-findNext')).click();
			await pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s !== 'A1', { timeout: 60_000, label: 'selection left A1' });
			const next = Date.now() - t1;
			console.log(`  large sheet: Find All ${ms} ms for ${total} cells (${ticks} ticks of 10 ms), Find Next ${next} ms`);
			if ((await errors(page)).length) return `nitro-error: ${(await errors(page)).join('; ')}`;
			return '';
		},
	},
];

export async function runXlsxFindReplaceChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.XLSXFR_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((x) => x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 3).join(' | ')}`;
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
	const summary = `xlsx find-replace: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFindReplaceChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
