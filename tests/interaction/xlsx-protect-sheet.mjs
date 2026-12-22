// SPDX-License-Identifier: MIT
/**
 * Protected sheets (#1466): Review > Protect Sheet with a password and one allowance, what the sheet then refuses and
 * takes, and Unprotect Sheet.
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-protect-sheet.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { pathToFileURL } from 'node:url';
import { pollUntil } from './lib.mjs';
import { geom, num, open, runChecks, select, shown, snap, step, text, waitCell } from './xlsx-data-tools.mjs';

const TIMEOUT = 15_000;

/** B2 is the input, C2 reads it. */
const ROWS = [
	[text('A1', 'Rate'), text('B1', 'Input'), text('C1', 'Double')],
	[text('A2', 'Growth'), num('B2', 5), '<c r="C2"><f>B2*2</f><v>10</v></c>'],
];

const cmd = (page, id) => page.locator(`[data-testid="ribbon-command-${id}"]`).locator('visible=true').first();
const tab = (page, name) => page.getByRole('tab', { name, exact: true });
const protectState = (page, want, label) =>
	step(label, pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-root').dataset.protect ?? '?', null, (v) => v === want, { timeout: TIMEOUT, label }));
const box = (page) => page.getByTestId('protected-refusal');
/** The message box says why, and OK closes it. */
const refused = async (page, label) => {
	await step(`${label}: says why`, box(page).filter({ hasText: 'on a protected sheet' }).waitFor({ timeout: TIMEOUT }));
	await page.getByTestId('pivot-refusal-ok').click();
	await step(`${label}: the box closes`, box(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
};
/** B2 unlocked with Home > Format > Lock Cell. */
const unlockB2 = async (page, g) => {
	await select(page, g, 'B2');
	await tab(page, 'Home').click();
	const menu = page.getByRole('button', { name: 'Format', exact: true }).locator('visible=true').first();
	await menu.click();
	const lock = page.getByRole('menuitemradio', { name: 'Lock Cell' });
	if ((await lock.getAttribute('aria-checked')) !== 'true') return 'Lock Cell is not ticked for a locked cell';
	await lock.click();
	await menu.click();
	await step('Lock Cell is off', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="ribbon-command-format.lock-cell"]')?.getAttribute('aria-checked'), null, (v) => v === 'false', { timeout: TIMEOUT, label: 'Lock Cell off' }));
	await page.keyboard.press('Escape');
	return null;
};

const CHECKS = [
	{
		id: 'xlsx.protect.locked-cells-refuse-and-inputs-take',
		// Catches: a Protect Sheet that protects nothing, a refused key that says nothing or changes the cell, an input cell that
		// is locked too, a button that does not turn into Unprotect, and an unprotect that takes a wrong password.
		fn: async (page) => {
			const g = await geom(page);
			const bad = await unlockB2(page, g);
			if (bad) return bad;
			await tab(page, 'Review').click();
			await cmd(page, 'review.protect-sheet').click();
			await page.getByTestId('protect-password').fill('open me');
			await page.getByTestId('protect-password-again').fill('open m');
			await snap(page, 'protect-sheet');
			await page.getByTestId('protect-sheet-ok').click();
			await step('two different passwords', page.getByTestId('protect-sheet-error').filter({ hasText: 'not the same' }).waitFor({ timeout: TIMEOUT }));
			await page.getByTestId('protect-password-again').fill('open me');
			await page.getByTestId('protect-sheet-ok').click();
			await protectState(page, '2', 'the sheet is protected');
			await step('the button turns', cmd(page, 'review.protect-sheet').filter({ hasText: 'Unprotect Sheet' }).waitFor({ timeout: TIMEOUT }));

			await select(page, g, 'C2');
			await page.keyboard.type('9');
			await refused(page, 'typing');
			await page.keyboard.press('Delete');
			await refused(page, 'Delete');
			await page.keyboard.press('Control+b');
			await refused(page, 'Bold');
			if ((await shown(page, 'C2')) !== '10') return `C2="${await shown(page, 'C2')}"`;
			await select(page, g, 'B2');
			await page.keyboard.type('7');
			await page.keyboard.press('Enter');
			await step('the input is taken and the formula follows', waitCell(page, 'C2', '14'));

			await cmd(page, 'review.protect-sheet').click();
			await page.getByTestId('unprotect-password').fill('Open me');
			await page.keyboard.press('Enter');
			await step('a wrong password', page.getByTestId('unprotect-sheet-error').filter({ hasText: 'not correct' }).waitFor({ timeout: TIMEOUT }));
			await page.getByTestId('unprotect-password').fill('open me');
			await page.keyboard.press('Enter');
			await protectState(page, '', 'the sheet is open again');
			await select(page, g, 'C2');
			await page.keyboard.type('9');
			await page.keyboard.press('Enter');
			await step('and takes an edit', waitCell(page, 'C2', '9'));
			return null;
		},
	},
	{
		id: 'xlsx.protect.allowances-and-undo',
		// Catches: a ticked allowance that is refused, a plain unprotect that asks for a password, and Undo that leaves the
		// sheet protected.
		fn: async (page) => {
			const g = await geom(page);
			await tab(page, 'Review').click();
			await cmd(page, 'review.protect-sheet').click();
			await page.getByTestId('protect-allow-formatCells').check();
			await page.getByTestId('protect-sheet-ok').click();
			await protectState(page, '1', 'the sheet is protected');
			await select(page, g, 'A2');
			await tab(page, 'Home').click();
			await cmd(page, 'home.bold').click();
			await step('Bold is allowed', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="ribbon-command-home.bold"]')?.getAttribute('aria-pressed'), null, (v) => v === 'true', { timeout: TIMEOUT, label: 'Bold' }));
			await page.keyboard.press('Delete');
			await refused(page, 'Delete');
			await page.keyboard.press('Control+z');
			await page.keyboard.press('Control+z');
			await protectState(page, '', 'Undo takes the protection off');
			await tab(page, 'Review').click();
			await cmd(page, 'review.protect-sheet').click();
			await page.getByTestId('protect-sheet-ok').click();
			await protectState(page, '1', 'protected again');
			await cmd(page, 'review.protect-sheet').click();
			await protectState(page, '', 'one press opens a sheet without a password');
			return null;
		},
	},
];

export const runXlsxProtectSheetChecks = (browserNames) => runChecks(browserNames, 'xlsx protect sheet', CHECKS, (page, base) => open(page, base, 'Model', ROWS, 'Rate'));

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxProtectSheetChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
