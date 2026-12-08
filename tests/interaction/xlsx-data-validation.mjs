// SPDX-License-Identifier: MIT
/**
 * Data > Data Validation… (#606) in a real browser: Excel's Data Validation dialog sets a list or a number rule on the
 * selection, nothing applies until OK (Cancel discards), the rule is live at once (the dropdown arrow and Alt+Down pick,
 * the Stop alert refuses a bad entry with the dialog's own message), OK is one undo step, a refused setting keeps the
 * dialog open with the engine's wording, Clear All removes the rule, and a save reopens with the same rule.
 * Real mouse and keyboard against the xlsx demo. Every wait is on page state (a polling loop), never a fixed delay.
 * Run: node tests/interaction/xlsx-data-validation.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, zipEntries } from './lib.mjs';
import { fixture } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;
const tid = (id) => `[data-testid=${id}]`;
const DLG = tid('dv-dialog');
const el = (page, fn, arg) => inEl(page, 'xlsx', fn, arg);

/** Poll `fn` until it returns a truthy value; a timeout names what was last seen. */
async function until(page, what, fn) {
	const deadline = Date.now() + T;
	let seen;
	let failure = '';
	for (;;) {
		// A probe may throw while the page is between states; keep the last failure so a timeout reports it.
		seen = await fn().catch((e) => {
			failure = String(e.message || e).split('\n')[0];
			return null;
		});
		if (seen) return seen;
		if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}${failure ? `; last probe error: ${failure}` : ''}`);
		await new Promise((r) => setTimeout(r, 50));
	}
}
async function load(page, bytes) {
	await el(page, async (e, sr, arr) => e.loadBuffer(new Uint8Array(arr).buffer, 'dv.xlsx'), [...bytes]);
	await until(page, 'the grid', () => el(page, (e, sr) => !!sr.querySelector('[data-testid=cell-A1]')));
}
const cell = (page, ref) => el(page, (e, sr, r) => sr.querySelector(`[data-testid=cell-${r}]`)?.textContent ?? null, ref);
const pick = (page, ref) => page.locator(tid(`cell-${ref}`)).click();
async function openDialog(page) {
	await page.getByRole('tab', { name: 'Data', exact: true }).click();
	await page.locator('[data-testid="ribbon-command-data.validation"]').click();
	await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
}
/** The dialog closes; if it stays, the engine's refusal is the failure. */
async function closed(page) {
	const deadline = Date.now() + T;
	for (;;) {
		if (!(await page.locator(DLG).count())) return;
		const e = await el(page, (x, sr) => sr.querySelector('[data-testid=dv-error]')?.textContent ?? '');
		if (e) throw new Error(`the dialog stayed open: ${e}`);
		if (Date.now() > deadline) throw new Error('the dialog did not close');
		await new Promise((r) => setTimeout(r, 50));
	}
}
const savedBytes = async (page) => Buffer.from(await el(page, async (e) => Array.from(await e.save())));
const savedSheet = async (page) => zipEntries(await savedBytes(page))['xl/worksheets/sheet1.xml']().toString('utf8');
const focusInGrid = (page) =>
	el(page, (e, sr) => {
		const a = sr.activeElement;
		return !!a && !a.closest('dialog');
	});
const alertBox = (page) => page.locator(tid('validation-alert'));
const arrow = (page) => page.locator('.nx-dv-btn');

const CHECKS = [
	{
		id: 'xlsx.data-validation.list-rule-live-after-ok-and-cancel-discards',
		// Catches: a dialog that applies before OK, a rule that is not live until a reload (no arrow, no Alt+Down pick, no Stop alert),
		// the dialog's own error message ignored, an OK that is not one undo step, and focus lost from the grid.
		async fn(page) {
			await load(page, fixture());
			await pick(page, 'B2');
			await openDialog(page);
			const named = await page.getByRole('dialog', { name: 'Data Validation' }).count();
			if (!named) return 'the dialog has no accessible name';
			for (let i = 0; i < 30; i++) {
				await page.keyboard.press('Tab');
				if (!(await el(page, (e, sr) => !!sr.activeElement?.closest('dialog')))) return `Tab ${i + 1} left the dialog`;
			}
			// Cancel after choosing a rule leaves the sheet alone.
			await page.locator(tid('dv-allow')).selectOption('list');
			await page.locator(tid('dv-f1')).fill('Red,Green,Blue');
			await page.locator(tid('dv-applies')).fill('B2:B4');
			await page.locator(tid('dv-cancel')).click();
			await closed(page);
			if ((await savedSheet(page)).includes('<dataValidation')) return 'Cancel changed the sheet';
			if (!(await focusInGrid(page))) return 'focus did not return to the grid after Cancel';

			await openDialog(page);
			await page.locator(tid('dv-allow')).selectOption('list');
			await page.locator(tid('dv-f1')).fill('Red,Green,Blue');
			await page.locator(tid('dv-applies')).fill('B2:B4');
			await page.getByRole('tab', { name: 'Error Alert' }).click();
			await page.locator(tid('dv-error-title')).fill('Colour');
			await page.locator(tid('dv-error-message')).fill('Pick red, green or blue.');
			await page.locator(tid('dv-ok')).click();
			await closed(page);
			if (!(await focusInGrid(page))) return 'focus did not return to the grid after OK';
			await until(page, 'the dropdown arrow on B2', () => arrow(page).isVisible());

			await page.keyboard.press('Alt+ArrowDown');
			const items = await until(page, 'the list', () => el(page, (e, sr) => { const o = [...sr.querySelectorAll('.nx-dv-list [role=option]')].map((x) => x.textContent); return o.length ? o : null; }));
			if (items.join() !== 'Red,Green,Blue') return `list items: ${items}`;
			await page.keyboard.press('ArrowDown');
			await page.keyboard.press('Enter');
			await until(page, 'the picked value', async () => (await cell(page, 'B2')) === 'Green');

			await pick(page, 'B3');
			await page.keyboard.type('Purple');
			await page.keyboard.press('Enter');
			await alertBox(page).waitFor({ state: 'visible', timeout: T });
			const text = await alertBox(page).innerText();
			if (!/Colour/.test(text) || !/Pick red, green or blue\./.test(text)) return `alert wording: ${text}`;
			await page.locator(tid('validation-cancel')).click();
			await until(page, 'the alert gone', async () => !(await alertBox(page).isVisible()));
			if ((await cell(page, 'B3')) === 'Purple') return 'the refused value was committed';

			const sheet = await savedSheet(page);
			if (!/<dataValidation [^>]*type="list"[^>]*sqref="B2:B4"><formula1>"Red,Green,Blue"<\/formula1>/.test(sheet)) return `saved rule: ${sheet.slice(sheet.indexOf('<dataValidations'), sheet.indexOf('<dataValidations') + 400)}`;
			// One undo step takes the rule away (the typed pick is its own step, so undo it first).
			await pick(page, 'B2');
			await page.keyboard.press('Control+z');
			await page.keyboard.press('Control+z');
			await until(page, 'the rule undone', async () => !(await savedSheet(page)).includes('<dataValidation'));
			return null;
		},
	},
	{
		id: 'xlsx.data-validation.refusals-stay-open-clear-all-and-save-reopen',
		// Catches: a minimum above the maximum or a list over 255 characters reaching the sheet, a refusal that closes the dialog,
		// the dialog not showing an existing rule, Clear All + OK leaving the rule, and a saved rule that does not reopen.
		async fn(page) {
			await load(page, fixture());
			await pick(page, 'A2');
			await openDialog(page);
			await page.locator(tid('dv-allow')).selectOption('whole');
			await page.locator(tid('dv-applies')).fill('A1:A3');
			await page.locator(tid('dv-f1')).fill('9');
			await page.locator(tid('dv-f2')).fill('3');
			await page.locator(tid('dv-ok')).click();
			await until(page, 'the refusal', async () => /minimum/i.test(await page.locator(tid('dv-error')).innerText()));
			if (!(await page.locator(DLG).isVisible())) return 'a refused setting closed the dialog';
			await page.locator(tid('dv-allow')).selectOption('list');
			await page.locator(tid('dv-f1')).fill('x,'.repeat(130));
			await page.locator(tid('dv-ok')).click();
			await until(page, 'the 255 refusal', async () => /255/.test(await page.locator(tid('dv-error')).innerText()));
			await page.locator(tid('dv-allow')).selectOption('whole');
			await page.locator(tid('dv-f1')).fill('1');
			await page.locator(tid('dv-f2')).fill('5');
			await page.getByRole('tab', { name: 'Error Alert' }).click();
			await page.locator(tid('dv-error-message')).fill('One to five.');
			await page.locator(tid('dv-ok')).click();
			await closed(page);
			const sheet = await savedSheet(page);
			if (!/type="whole"[^>]*sqref="A1:A3"><formula1>1<\/formula1><formula2>5<\/formula2>/.test(sheet)) return `saved rule: ${sheet.slice(sheet.indexOf('<dataValidations'), sheet.indexOf('<dataValidations') + 400)}`;

			// A saved file reopens with the rule, the dialog shows it, and the Stop alert enforces it.
			await load(page, await savedBytes(page));
			await pick(page, 'A2');
			await page.keyboard.type('9');
			await page.keyboard.press('Enter');
			await alertBox(page).waitFor({ state: 'visible', timeout: T });
			if (!/One to five\./.test(await alertBox(page).innerText())) return `reopened alert: ${await alertBox(page).innerText()}`;
			await page.locator(tid('validation-cancel')).click();
			await until(page, 'the alert gone', async () => !(await alertBox(page).isVisible()));
			await pick(page, 'A2');
			await openDialog(page);
			const shown = await page.evaluate(() => {
				const d = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=dv-dialog]');
				const v = (id) => d.querySelector(`[data-testid=${id}]`).value;
				return [v('dv-allow'), v('dv-operator'), v('dv-f1'), v('dv-f2'), v('dv-error-message')].join('|');
			});
			if (shown !== 'whole|between|1|5|One to five.') return `the dialog shows: ${shown}`;
			await page.locator(tid('dv-clear')).click();
			await page.locator(tid('dv-all')).check();
			await page.locator(tid('dv-ok')).click();
			await closed(page);
			if ((await savedSheet(page)).includes('<dataValidation')) return 'Clear All + OK left the rule';
			return null;
		},
	},
	{
		id: 'xlsx.data-validation.any-value-input-message-shows-and-survives-save',
		// Catches: "Any value" dropping its input message (Excel's in-sheet help text), the message not showing beside the selected cell,
		// not being the cell's accessible description, refusing what is typed, and a saved type="none" or lost message after reopen.
		async fn(page) {
			await load(page, fixture());
			await pick(page, 'A2');
			await openDialog(page);
			await page.locator(tid('dv-applies')).fill('A2:A3');
			await page.getByRole('tab', { name: 'Input Message' }).click();
			await page.locator(tid('dv-input-title')).fill('Count');
			await page.locator(tid('dv-input-message')).fill('Type how many.');
			await page.locator(tid('dv-ok')).click();
			await closed(page);
			const tip = page.locator('.nx-dv-tip');
			await until(page, 'the input message', async () => (await tip.isVisible()) && /Count/.test(await tip.innerText()) && /Type how many\./.test(await tip.innerText()));
			const described = await el(page, (e, sr) => {
				const t = e._nxpTa;
				const id = t && t.getAttribute('aria-describedby');
				return id ? sr.getElementById ? sr.getElementById(id)?.textContent : sr.querySelector('#' + id)?.textContent : null;
			});
			if (!/Type how many\./.test(described || '')) return `the cell has no description: ${described}`;
			await pick(page, 'A5');
			await until(page, 'the message hidden away from A2:A3', async () => !(await tip.isVisible()));
			await pick(page, 'A3');
			await until(page, 'the message on A3', () => tip.isVisible());
			await page.keyboard.type('anything');
			await page.keyboard.press('Enter');
			await until(page, 'the typed value', async () => (await cell(page, 'A3')) === 'anything');
			if (await alertBox(page).isVisible()) return 'an any-value cell refused an entry';
			const sheet = await savedSheet(page);
			const dv = sheet.slice(sheet.indexOf('<dataValidation '), sheet.indexOf('</dataValidations>'));
			if (!/promptTitle="Count" prompt="Type how many\." sqref="A2:A3"/.test(dv) || /type=/.test(dv)) return `saved rule: ${dv}`;
			await load(page, await savedBytes(page));
			await pick(page, 'A2');
			await until(page, 'the message after reopen', async () => (await tip.isVisible()) && /Type how many\./.test(await tip.innerText()));
			// With no message at all, "Any value" is no rule.
			await openDialog(page);
			await page.locator(tid('dv-clear')).click();
			await page.locator(tid('dv-all')).check();
			await page.locator(tid('dv-ok')).click();
			await closed(page);
			if ((await savedSheet(page)).includes('<dataValidation')) return 'Any value with no message left a rule';
			return null;
		},
	},
];

export async function runDataValidationChecks(browserNames) {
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
						msg = `error: ${String(e.message || e).split('\n').slice(0, 12).join('\n')} @${(String(e.stack).match(/xlsx-data-validation\.mjs:(\d+)/) || [])[1] ?? '?'}`;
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
	return { ok: bad.length === 0, rows, summary: `xlsx data validation: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runDataValidationChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
