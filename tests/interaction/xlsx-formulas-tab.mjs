// SPDX-License-Identifier: MIT
/**
 * xlsx F4 and the Formulas tab (#1262): F4 cycles the reference at the caret in the cell editor and in the formula bar, F4
 * outside editing repeats the last format action, the Formulas tab has Excel's groups in order, Insert Function (Shift+F3)
 * filters as you type and inserts `=NAME(` with the caret inside, Trace Precedents selects the cells a formula reads, and
 * Show Formulas swaps values for formulas. Real keys and clicks against the xlsx demo (Chromium by default).
 * Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-formulas-tab.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil } from './lib.mjs';
import { workbook, open, goTo, waitEditor, waitBar, step, TIMEOUT } from './xlsx-formula-entry.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));

const sr = () => document.querySelector('nitro-xlsx').shadowRoot;
const waitCell = (page, ref, want) => step(`${ref} shows ${want}`, pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.textContent.trim() ?? '', ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} text` }));
const waitSelection = (page, test, label) => step(`selection is ${label}`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, test, { timeout: TIMEOUT, label: `selection ${label}` }));
const bold = (page, ref) => page.evaluate((r) => {
	const cell = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
	return !!cell && [cell, ...cell.querySelectorAll('*')].some((n) => Number(getComputedStyle(n).fontWeight) >= 600);
}, ref);
const waitBold = (page, ref, want) => step(`${ref} bold is ${want}`, pollUntil(page, (r) => {
	const cell = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
	return !!cell && [cell, ...cell.querySelectorAll('*')].some((n) => Number(getComputedStyle(n).fontWeight) >= 600);
}, ref, (b) => b === want, { timeout: TIMEOUT, label: `${ref} bold` }));

/** Commit `=SUM(A1:A3)` into D5 and `=A1+B1` into D6, leaving D5 selected. */
const seedFormulas = async (page) => {
	await goTo(page, 'D5');
	await page.keyboard.type('=SUM(A1:A3)');
	await page.keyboard.press('Enter');
	await waitCell(page, 'D5', '6');
	await page.keyboard.type('=A1+B1');
	await page.keyboard.press('Enter');
	await waitCell(page, 'D6', '11');
	await goTo(page, 'D5');
};

const openFormulasTab = async (page) => {
	await page.locator('button[role=tab][data-t="Formulas"]').click();
	await step('Formulas tab selected', page.locator('button[role=tab][data-t="Formulas"][aria-selected=true]').waitFor({ state: 'visible', timeout: TIMEOUT }));
};

const CHECKS = [
	{
		id: 'xlsx.f4-cycles-the-reference-in-the-cell-editor',
		// Catches: F4 doing nothing while editing, cycling in the wrong order (A1, $A$1, A$1, $A1, A1), moving the caret off the
		// reference so the next F4 hits another one, or cycling a reference the caret is not on.
		fn: async (page) => {
			await goTo(page, 'D5');
			await page.keyboard.type('=A1+B1');
			await waitEditor(page, '=A1+B1');
			for (const want of ['=A1+$B$1', '=A1+B$1', '=A1+$B1', '=A1+B1']) {
				await page.keyboard.press('F4');
				await waitEditor(page, want);
			}
			// The caret stayed after the reference: typing carries on from there and F4 acts on what was typed.
			await page.keyboard.type('+A1');
			await waitEditor(page, '=A1+B1+A1');
			await page.keyboard.press('F4');
			await waitEditor(page, '=A1+B1+$A$1');
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.f4-cycles-the-reference-in-the-formula-bar',
		// Catches: F4 working in the cell editor but not when the formula is edited in the formula bar, or the bar and cell
		// editor disagreeing afterwards; and the first characters typed straight after a click on the bar being lost while the
		// edit is still starting (on Chromium the CPU is throttled here to look like a slow machine).
		fn: async (page) => {
			await goTo(page, 'D5');
			// The Name Box hands focus back to the sheet a moment after it moved the selection; a press before that is the
			// Name Box's business, not the formula bar's.
			await step('focus left the Name Box', page.waitForFunction(() => !document.querySelector('nitro-xlsx').shadowRoot.activeElement?.classList.contains('xfb-name'), null, { timeout: TIMEOUT, polling: 'raf' }));
			// CDP exists only in Chromium; the other engines run the same steps unthrottled.
			const cdp = page.context().browser().browserType().name() === 'chromium' ? await page.context().newCDPSession(page) : null;
			await cdp?.send('Emulation.setCPUThrottlingRate', { rate: 20 });
			await page.locator('.xfb-field').click();
			await page.keyboard.type('=A1');
			await cdp?.send('Emulation.setCPUThrottlingRate', { rate: 1 });
			await waitBar(page, '=A1');
			await page.keyboard.press('F4');
			await waitBar(page, '=$A$1');
			await page.keyboard.press('F4');
			await waitBar(page, '=A$1');
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.f4-repeats-the-last-format-action',
		// Catches: F4 outside editing doing nothing, repeating on the old cell instead of the current selection, or a repeat that
		// needs more than one Undo to take back.
		fn: async (page) => {
			await goTo(page, 'A1');
			await page.keyboard.press('Control+b');
			await waitBold(page, 'A1', true);
			await goTo(page, 'A2');
			await page.keyboard.press('F4');
			await waitBold(page, 'A2', true);
			if (await bold(page, 'A3')) return 'A3 turned bold without being the target';
			await page.keyboard.press('Control+z');
			await waitBold(page, 'A2', false);
			if (!(await bold(page, 'A1'))) return 'one Undo of the repeat also undid the original bold';
			return null;
		},
	},
	{
		id: 'xlsx.formulas-tab-has-excels-groups-in-order',
		// Catches: the Formulas tab missing, its groups in the wrong order, or a group present without its working buttons.
		fn: async (page) => {
			await openFormulasTab(page);
			const tabs = (await page.locator('button[role=tab][data-t]').evaluateAll((l) => l.map((t) => t.dataset.t)));
			if (tabs.indexOf('Page Layout') !== tabs.indexOf('Insert') + 1 || tabs.indexOf('Formulas') !== tabs.indexOf('Page Layout') + 1 || tabs.indexOf('Data') !== tabs.indexOf('Formulas') + 1) return `tab order ${tabs.join()}`;
			const groups = await page.locator('.rbn .gl').evaluateAll((l) => l.filter((g) => g.offsetParent).map((g) => g.textContent.trim()));
			const want = 'Function Library,Defined Names,Formula Auditing,Calculation';
			if (groups.join() !== want) return `groups ${groups.join()}, want ${want}`;
			for (const id of ['formulas.insert-function', 'formulas.name-manager', 'formulas.define-name', 'formulas.trace-precedents', 'formulas.trace-dependents', 'formulas.remove-arrows', 'formulas.show-formulas', 'formulas.evaluate', 'formulas.calculate-now']) {
				if ((await page.getByTestId(`ribbon-command-${id}`).locator('visible=true').count()) !== 1) return `no visible ${id} button`;
			}
			return null;
		},
	},
	{
		id: 'xlsx.insert-function-search-then-enter-inserts-with-caret-inside',
		// Catches: Insert Function not filtering as you type, Enter not inserting the function, the text landing outside the
		// cell editor, or the caret left after the parenthesis so the arguments cannot be typed.
		fn: async (page) => {
			await goTo(page, 'D5');
			await page.keyboard.press('Shift+F3');
			const search = page.getByTestId('insert-function-search');
			await search.waitFor({ state: 'visible', timeout: TIMEOUT });
			await page.keyboard.type('sumsq');
			await step('list is filtered', pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[data-testid=insert-function-option]')].map((o) => o.dataset.name), null, (n) => n.length > 0 && n.length < 6 && n.includes('SUMSQ'), { timeout: TIMEOUT, label: 'filtered function list' }));
			await page.keyboard.press('Enter');
			await waitEditor(page, '=SUMSQ(');
			await page.keyboard.type('A1');
			await waitEditor(page, '=SUMSQ(A1');
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.insert-function-cancels-with-escape',
		// Catches: Esc leaving the dialog open or inserting anyway, and Shift+F3 and the Formulas tab button not reaching the dialog.
		fn: async (page) => {
			await goTo(page, 'D5');
			await openFormulasTab(page);
			await page.getByTestId('ribbon-command-formulas.insert-function').locator('visible=true').click();
			await page.getByTestId('insert-function-search').waitFor({ state: 'visible', timeout: TIMEOUT });
			await page.keyboard.press('Escape');
			await step('dialog closed', page.getByTestId('insert-function-search').waitFor({ state: 'hidden', timeout: TIMEOUT }));
			await waitCell(page, 'D5', '');
			return null;
		},
	},
	{
		id: 'xlsx.ctrl-bracket-selects-the-cells-a-formula-reads',
		// Catches: Ctrl+[ selecting nothing, the formula cell itself, or only part of what the formula reads.
		fn: async (page) => {
			await seedFormulas(page);
			await goTo(page, 'D6');
			await page.keyboard.press('Control+[');
			await waitSelection(page, (s) => s.includes('A1') && s.includes('B1') && !s.includes('D6'), 'A1 and B1');
			await goTo(page, 'A1');
			await page.keyboard.press('Control+]');
			await waitSelection(page, (s) => s.includes('D5') && s.includes('D6'), 'D5 and D6');
			return null;
		},
	},
	{
		id: 'xlsx.trace-arrows-are-drawn-and-taken-away',
		// Catches: Trace Precedents that draws nothing or moves the selection, says nothing when there is nothing to trace, and
		// arrows Remove Arrows leaves behind.
		fn: async (page) => {
			const arrows = (want, label) => step(label, pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-trace line').length, null, want, { timeout: TIMEOUT, label }));
			const press = (id) => page.getByTestId(`ribbon-command-${id}`).locator('visible=true').click();
			await seedFormulas(page);
			await goTo(page, 'D6');
			await openFormulasTab(page);
			await press('formulas.trace-precedents');
			await arrows((n) => n === 2, 'an arrow from A1 and one from B1');
			await waitSelection(page, (s) => s === 'D6', 'D6 stays selected');
			if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, 'trace-arrows.png') });
			await press('formulas.trace-precedents');
			await page.getByTestId('name-box-alert-text').filter({ hasText: 'arrows are all drawn already' }).waitFor({ timeout: TIMEOUT });
			await page.getByTestId('name-box-alert-ok').click();
			await press('formulas.remove-arrows');
			await arrows((n) => n === 0, 'the arrows are gone');
			return null;
		},
	},
	{
		id: 'xlsx.evaluate-formula-goes-part-by-part',
		// Catches: a dialog that shows only the end result, underlines nothing, or changes the cell.
		fn: async (page) => {
			await seedFormulas(page);
			await goTo(page, 'D6');
			await openFormulasTab(page);
			await page.getByTestId('ribbon-command-formulas.evaluate').locator('visible=true').click();
			const box = page.getByTestId('ef-formula');
			await step('the first part is underlined', box.locator('u').filter({ hasText: /^A1$/ }).waitFor({ timeout: TIMEOUT }));
			const next = page.getByTestId('ef-next');
			for (let i = 0; i < 10 && (await next.textContent()) === 'Evaluate'; i++) {
				const was = await box.innerHTML();
				await page.keyboard.press('Enter');
				await step('the next part', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=ef-formula]').innerHTML, null, (h) => h !== was, { timeout: TIMEOUT, label: 'formula' }));
			}
			if ((await box.locator('u').count()) || !/^-?[\d.]+$/.test(await box.textContent())) return `ends as ${await box.innerHTML()}`;
			await page.keyboard.press('Escape');
			await box.waitFor({ state: 'detached', timeout: TIMEOUT });
			await waitCell(page, 'D5', '6');
			return null;
		},
	},
	{
		id: 'xlsx.show-formulas-toggles-the-cells',
		// Catches: Show Formulas not switching cells to their formula text, the button not showing pressed, or a second press
		// not bringing the values back.
		fn: async (page) => {
			await seedFormulas(page);
			await openFormulasTab(page);
			const button = page.getByTestId('ribbon-command-formulas.show-formulas').locator('visible=true');
			await button.click();
			await waitCell(page, 'D5', '=SUM(A1:A3)');
			await step('button pressed', page.locator('[data-testid="ribbon-command-formulas.show-formulas"][aria-pressed=true]').locator('visible=true').waitFor({ timeout: TIMEOUT }));
			await button.click();
			await waitCell(page, 'D5', '6');
			return null;
		},
	},
];

export async function runXlsxFormulasTabChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1400, height: 800 } });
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
	const summary = `xlsx formulas tab: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFormulasTabChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
