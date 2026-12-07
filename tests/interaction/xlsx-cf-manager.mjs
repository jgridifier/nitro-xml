// SPDX-License-Identifier: MIT
/**
 * Home > Conditional Formatting > Manage Rules… (#606) in a real browser: Excel's Rules Manager lists the sheet's rules,
 * edits, reorders, re-ranges and deletes them, applies nothing until Apply or OK (Cancel discards), each applied action
 * is an undo step, the grid repaints with the new rules, and a save reopens with the same list. Real mouse and keyboard
 * against the xlsx demo. Every wait is on page state (a synchronous waitForFunction), never a fixed delay.
 * Run: node tests/interaction/xlsx-cf-manager.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, zipEntries } from './lib.mjs';
import { fixture } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;

// Two rules over A1:A10: values above 5 in the red format (priority 1) and even numbers in the blue one (2).
const RULES =
	'<conditionalFormatting sqref="A1:A10"><cfRule type="cellIs" dxfId="0" priority="1" operator="greaterThan"><formula>5</formula></cfRule></conditionalFormatting>' +
	'<conditionalFormatting sqref="A1:A10"><cfRule type="expression" dxfId="1" priority="2"><formula>A1>3</formula></cfRule></conditionalFormatting>';
const RED = 'rgb(255, 199, 206)';
const BLUE = 'rgb(221, 235, 247)';
const NONE = 'rgba(0, 0, 0, 0)';

const tid = (id) => `[data-testid=${id}]`;
const DLG = tid('cf-manager');
const el = (page, fn, arg) => inEl(page, 'xlsx', fn, arg);

async function load(page, bytes) {
	await el(page, async (e, sr, arr) => e.loadBuffer(new Uint8Array(arr).buffer, 'cf.xlsx'), [...bytes]);
	await page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A1]'), undefined, { timeout: T, polling: 50 });
}
/** Fill of a cell as the grid paints it. */
const fill = (page, ref) =>
	el(
		page,
		(e, sr, r) => {
			const c = sr.querySelector(`[data-testid=cell-${r}]`);
			return c ? getComputedStyle(c).backgroundColor : null;
		},
		ref,
	);
/** Wait until the grid paints `ref` with fill `want`; a timeout says what it paints instead. */
async function waitFill(page, ref, want) {
	const deadline = Date.now() + T;
	let seen;
	for (;;) {
		seen = await fill(page, ref);
		if (seen === want) return;
		if (Date.now() > deadline) throw new Error(`fill of ${ref}: wanted ${want}, saw ${seen}`);
		await new Promise((r) => setTimeout(r, 50));
	}
}
async function openManager(page) {
	await page.locator(tid('ribbon-command-conditional-formatting')).click();
	await page.getByRole('menuitem', { name: 'Manage Rules…', exact: true }).click();
	await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
}
const rowTexts = (page) => page.locator(`${DLG} ${tid('cfm-row')}`).evaluateAll((rows) => rows.map((r) => `${r.cells[0].textContent} | ${r.querySelector('input.ap').value} | ${r.querySelector('input[type=checkbox]').checked}`));
/** Wait until the manager's rows read `want`; a timeout says what they read instead. */
async function waitRows(page, want) {
	const deadline = Date.now() + T;
	let seen;
	for (;;) {
		seen = await page
			.evaluate(() => {
				const d = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cf-manager]');
				if (!d) return null;
				return [...d.querySelectorAll('[data-testid=cfm-row]')].map((r) => `${r.cells[0].textContent} | ${r.querySelector('input.ap')?.value} | ${r.querySelector('input[type=checkbox]')?.checked}`);
			})
			.catch(() => null);
		if (JSON.stringify(seen) === JSON.stringify(want)) return;
		if (Date.now() > deadline) throw new Error(`rows: wanted ${JSON.stringify(want)}, saw ${JSON.stringify(seen)}`);
		await new Promise((r) => setTimeout(r, 50));
	}
}
const gone = (page) => page.locator(DLG).waitFor({ state: 'detached', timeout: T });
const selectRow = (page, n) => page.locator(`${DLG} ${tid('cfm-row')}`).nth(n).locator('td').first().click();
const savedSheet = async (page) => {
	const arr = await el(page, async (e) => Array.from(await e.save()));
	return zipEntries(Buffer.from(arr))['xl/worksheets/sheet1.xml']().toString('utf8');
};
const savedBytes = async (page) => Buffer.from(await el(page, async (e) => Array.from(await e.save())));
const focusInGrid = (page) =>
	el(page, (e, sr) => {
		const a = sr.activeElement;
		return !!a && !a.closest('dialog');
	});
const errors = (page) => page.evaluate(() => window.__cfErr);

const R1 = 'Cell Value > 5 | A1:A10 | false';
const R2 = 'Formula: =A1>3 | A1:A10 | false';

const CHECKS = [
	{
		id: 'xlsx.cf-manager.lists-the-rules-with-formats-and-focus-stays-inside',
		// Catches: a manager that lists nothing for the selection, shows no format swatch, lets Tab leave the modal, or loses the grid on close.
		async fn(page) {
			await load(page, fixture(RULES));
			await openManager(page);
			await waitRows(page, [R1, R2]);
			const sw = await page.locator(`${DLG} ${tid('cfm-row')} .sw`).evaluateAll((s) => s.map((x) => [getComputedStyle(x).backgroundColor, getComputedStyle(x).color]));
			if (sw[0][0] !== RED || sw[1][0] !== BLUE) return `swatches ${JSON.stringify(sw)}`;
			const named = await page.getByRole('dialog', { name: 'Conditional Formatting Rules Manager' }).count();
			if (!named) return 'the dialog has no accessible name';
			for (let i = 0; i < 20; i++) {
				await page.keyboard.press('Tab');
				if (!(await el(page, (e, sr) => !!sr.activeElement?.closest('dialog')))) return `Tab ${i + 1} left the dialog`;
			}
			await page.keyboard.press('Escape');
			await gone(page);
			if (!(await focusInGrid(page))) return 'focus did not return to the grid after Escape';
			return null;
		},
	},
	{
		id: 'xlsx.cf-manager.cancel-discards-and-apply-reorders-with-undo',
		// Catches: Move Up painting before Apply, Cancel keeping the change, an applied reorder that does not repaint, and an undo that needs more than one step.
		async fn(page) {
			await load(page, fixture(RULES));
			await waitFill(page, 'A8', RED);
			await openManager(page);
			await selectRow(page, 1);
			await page.locator(tid('cfm-up')).click();
			await waitRows(page, [R2, R1]);
			if ((await fill(page, 'A8')) !== RED) return 'the grid changed before Apply';
			await page.locator(tid('cfm-cancel')).click();
			await gone(page);
			if ((await fill(page, 'A8')) !== RED) return 'Cancel kept the change';
			await openManager(page);
			await waitRows(page, [R1, R2]);
			await selectRow(page, 1);
			await page.locator(tid('cfm-up')).click();
			await page.locator(tid('cfm-apply')).click();
			await waitFill(page, 'A8', BLUE); // the blue rule now outranks the red one on A8
			await waitRows(page, [R2, R1]);
			if (!(await page.locator(tid('cfm-apply')).isDisabled())) return 'Apply stays enabled with nothing left to apply';
			await page.locator(tid('cfm-ok')).click();
			await gone(page);
			await page.keyboard.press('Control+z');
			await waitFill(page, 'A8', RED);
			await page.keyboard.press('Control+Shift+z');
			await waitFill(page, 'A8', BLUE);
			return null;
		},
	},
	{
		id: 'xlsx.cf-manager.edit-range-stop-and-delete-then-save-and-reopen',
		// Catches: an edited value that is not what the grid and the saved file use, an "Applies to" change that moves other rules, a delete that leaves the rule painted, and a save that reopens with a different list.
		async fn(page) {
			await load(page, fixture(RULES));
			await page.evaluate(() => {
				window.__cfErr = [];
				document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__cfErr.push(`${e.detail.code}: ${e.detail.message}`));
			});
			await openManager(page);
			// Edit Rule… opens the New Rule form on the rule: 5 becomes 7.
			await selectRow(page, 0);
			await page.locator(tid('cfm-edit')).click();
			const v1 = page.locator(`${tid('cf-dialog')} ${tid('cf-value')}`);
			await v1.waitFor({ state: 'visible', timeout: T });
			if ((await v1.inputValue()) !== '5') return `Edit Rule did not prefill the value: ${await v1.inputValue()}`;
			await v1.fill('7');
			await page.locator(tid('cf-ok')).click();
			await waitRows(page, ['Cell Value > 7 | A1:A10 | false', R2]);
			// The second rule: range A1:A4 and Stop If True.
			await selectRow(page, 1);
			const ap = page.locator(`${DLG} ${tid('cfm-row')}`).nth(1).locator('input.ap');
			await ap.fill('A1:A4');
			await ap.press('Tab');
			await page.locator(`${DLG} ${tid('cfm-row')}`).nth(1).locator('input[type=checkbox]').check();
			await waitRows(page, ['Cell Value > 7 | A1:A10 | false', 'Formula: =A1>3 | A1:A4 | true']);
			await page.locator(tid('cfm-apply')).click();
			await waitFill(page, 'A6', NONE); // 6 is no longer above 7, and the blue rule now stops at A4
			await waitFill(page, 'A8', RED);
			await waitFill(page, 'A4', BLUE);
			const sheet = await savedSheet(page);
			if (!/sqref="A1:A4"><cfRule type="expression" dxfId="1" priority="2" stopIfTrue="1">/.test(sheet)) return `saved range or stop missing: ${sheet.slice(sheet.indexOf('<conditionalFormatting'))}`;
			// Delete the first rule, OK.
			await selectRow(page, 0);
			await page.locator(tid('cfm-delete')).click();
			await waitRows(page, ['Formula: =A1>3 | A1:A4 | true']);
			await page.locator(tid('cfm-ok')).click();
			await gone(page);
			await waitFill(page, 'A8', NONE);
			// Each manager session is one undo step: one Ctrl+Z puts the deleted rule back, a second reverts the edit, range and stop of the first Apply together.
			await page.keyboard.press('Control+z');
			await waitFill(page, 'A8', RED);
			await page.keyboard.press('Control+z');
			await waitFill(page, 'A6', RED);
			await waitFill(page, 'A8', RED);
			await page.keyboard.press('Control+Shift+z');
			await waitFill(page, 'A6', NONE);
			await page.keyboard.press('Control+Shift+z');
			await waitFill(page, 'A8', NONE);
			// The saved file reopens with what the manager showed.
			const bytes = await savedBytes(page);
			await load(page, bytes);
			await openManager(page);
			await waitRows(page, ['Formula: =A1>3 | A1:A4 | true']);
			await page.keyboard.press('Escape');
			await gone(page);
			const errs = await errors(page);
			return errs.length ? `errors: ${errs}` : null;
		},
	},
	{
		id: 'xlsx.cf-manager.selection-filter-new-rule-and-refusals',
		// Catches: "Current Selection" listing rules that do not touch the selection, a New Rule that is applied before Apply, a bad "Applies to" that is half applied, and an error with no message.
		async fn(page) {
			const rules = RULES + '<conditionalFormatting sqref="B1:B10"><cfRule type="containsText" dxfId="1" priority="3" operator="containsText" text="Open"><formula>NOT(ISERROR(SEARCH("Open",B1)))</formula></cfRule></conditionalFormatting>';
			await load(page, fixture(rules));
			await openManager(page); // selection A1
			await waitRows(page, [R1, R2]);
			await page.locator(tid('cfm-scope')).selectOption('sheet');
			await waitRows(page, [R1, R2, 'Cell Value contains "Open" | B1:B10 | false']);
			await page.locator(tid('cfm-scope')).selectOption('selection');
			await waitRows(page, [R1, R2]);
			// New Rule…: values below 3, in green, lands on top for the selection.
			await page.locator(tid('cfm-new')).click();
			await page.locator(`${tid('cf-dialog')} ${tid('cf-op')}`).selectOption('lessThan');
			await page.locator(`${tid('cf-dialog')} ${tid('cf-value')}`).fill('3');
			await page.locator(`${tid('cf-dialog')} ${tid('cf-style')}`).selectOption('green');
			await page.locator(tid('cf-ok')).click();
			await waitRows(page, ['Cell Value < 3 | A1 | false', R1, R2]);
			if ((await fill(page, 'A2')) !== NONE) return 'a new rule painted before Apply';
			const ap = page.locator(`${DLG} ${tid('cfm-row')}`).first().locator('input.ap');
			await ap.fill('A1:A3');
			await ap.press('Tab');
			await page.locator(tid('cfm-apply')).click();
			await waitFill(page, 'A2', 'rgb(198, 239, 206)');
			await waitRows(page, ['Cell Value < 3 | A1:A3 | false', R1, R2]);
			// Apply reloads the list from the engine when it finishes; typing before that would be overwritten.
			await page.waitForFunction(() => { const d = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cf-manager]'); return !!d && !d.querySelector('tr[data-pending]') && d.querySelector('[data-testid=cfm-apply]').disabled; }, undefined, { timeout: T, polling: 50 });
			// A range the engine refuses is shown and nothing is changed.
			const first = page.locator(`${DLG} ${tid('cfm-row')}`).nth(1).locator('input.ap');
			await first.fill('A1:Q');
			await first.press('Tab');
			await page.locator(tid('cfm-apply')).click();
			await page.waitForFunction(() => /not a valid range/.test(document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cfm-error]')?.textContent ?? ''), undefined, { timeout: T, polling: 50 });
			// Nothing was applied, and the working copy keeps the refused range for the user to fix.
			await waitRows(page, ['Cell Value < 3 | A1:A3 | false', 'Cell Value > 5 | A1:Q | false', R2]);
			if ((await fill(page, 'A9')) !== RED) return 'a refused Apply changed the grid';
			return null;
		},
	},
];

export async function runCfManagerChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || process.env.ONLY.split(',').some((s) => k.id.includes(s)))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 12).join('\n')} @${(String(e.stack).match(/xlsx-cf-manager\.mjs:(\d+)/) || [])[1] ?? '?'}`;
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
	return { ok: bad.length === 0, rows, summary: `xlsx cf manager: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runCfManagerChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
