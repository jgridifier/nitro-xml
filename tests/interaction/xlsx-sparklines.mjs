// SPDX-License-Identifier: MIT
/**
 * Sparklines (#1466): made from the selected numbers, drawn inside their cells, redrawn when a number changes, and changed
 * from the Sparkline tab.
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-sparklines.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { pathToFileURL } from 'node:url';
import { pollUntil } from './lib.mjs';
import { geom, num, open, runChecks, select, snap, step, text, waitSelection } from './xlsx-data-tools.mjs';

const TIMEOUT = 15_000;

/** B2:D3, two rows of three numbers. */
const ROWS = [
	[text('A1', 'Region'), text('B1', 'Jan'), text('C1', 'Feb'), text('D1', 'Mar')],
	[text('A2', 'East'), num('B2', 1), num('C2', 5), num('D2', 3)],
	[text('A3', 'West'), num('B3', 4), num('C3', 2), num('D3', 6)],
];

const cmd = (page, id) => page.locator(`[data-testid="ribbon-command-${id}"]`).locator('visible=true').first();
const tab = (page, name) => page.getByRole('tab', { name, exact: true });
/** The drawing in a cell, once `want` holds for it. */
const drawn = (page, ref, want, label) =>
	step(label, pollUntil(page, (id) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${id}"] svg.xg-spk`)?.innerHTML || '', ref, want, { timeout: TIMEOUT, label }));

const CHECKS = [
	{
		id: 'xlsx.sparklines.insert-change-and-clear',
		// Catches: a dialog that starts empty for a selection, sparklines that are not drawn, are drawn outside their cell or stay
		// the same when a number changes, and a tab whose buttons do nothing.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'B2');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Shift+ArrowRight');
			await step('B2:D3 is selected', waitSelection(page, 'B2:D3'));
			await tab(page, 'Insert').click();
			await cmd(page, 'insert.sparkline-line').click();
			const ranges = [await page.getByTestId('sparkline-data').inputValue(), await page.getByTestId('sparkline-location').inputValue()].join(' ');
			if (ranges !== 'B2:D3 E2:E3') return `the dialog starts with ${ranges}`;
			await page.getByTestId('sparkline-location').fill('E2:E5');
			await page.keyboard.press('Enter');
			await step('the reason shows', page.getByTestId('sparkline-error').filter({ hasText: '4 sparklines need data' }).waitFor({ timeout: TIMEOUT }));
			await page.getByTestId('sparkline-location').fill('E2:E3');
			await page.keyboard.press('Enter');
			let line = '';
			await drawn(page, 'E2', (h) => (line = h).includes('<path'), 'a line in E2');
			await drawn(page, 'E3', (h) => h.includes('<path') && h !== line, 'another in E3');
			const inside = await page.evaluate(() => {
				const cell = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-E2"]');
				const [a, b] = [cell, cell.querySelector('svg.xg-spk path')].map((n) => n.getBoundingClientRect());
				return b.width > a.width / 2 && b.left >= a.left && b.right <= a.right && b.top >= a.top && b.bottom <= a.bottom;
			});
			if (!inside) return 'the line does not fit its cell';
			await snap(page, 'sparklines');

			await select(page, g, 'D2');
			await page.keyboard.type('20');
			await page.keyboard.press('Enter');
			await drawn(page, 'E2', (h) => h.includes('<path') && h !== line, 'the line follows the number');

			await select(page, g, 'E3');
			await tab(page, 'Sparkline').click();
			// Catches: Edit Data that starts empty, or that forgets the look of the group.
			await cmd(page, 'sparkline.edit-data').click();
			const now = [await page.getByTestId('sparkline-data').inputValue(), await page.getByTestId('sparkline-location').inputValue()].join(' ');
			if (now !== 'Trend!B2:D3 E2:E3') return `Edit Data starts with ${now}`;
			await page.getByTestId('sparkline-location').fill('F2:F3');
			await page.keyboard.press('Enter');
			await drawn(page, 'F3', (h) => h.includes('<path'), 'the lines moved to F');
			await drawn(page, 'E3', (h) => h === '', 'and left E');
			await page.keyboard.press('Control+z');
			await drawn(page, 'E3', (h) => h.includes('<path'), 'Undo brings them back');
			await tab(page, 'Sparkline').click();

			await cmd(page, 'sparkline.kind=column').click();
			await drawn(page, 'E2', (h) => (h.match(/<rect/g) || []).length === 3, 'three columns, in the whole group');
			await cmd(page, 'sparkline.high').click();
			await step('High Point is ticked', pollUntil(page, () => document.querySelector('.ox [data-testid="ribbon-command-sparkline.high"]')?.getAttribute('aria-checked'), null, (v) => v === 'true', { timeout: TIMEOUT, label: 'High Point' }));
			await drawn(page, 'E3', (h) => new Set([...h.matchAll(/fill="([^"]+)"/g)].map((m) => m[1])).size === 2, 'the highest has its own colour');
			await page.keyboard.press('Control+z');
			await page.keyboard.press('Control+z');
			await drawn(page, 'E3', (h) => h.includes('<path'), 'Undo gives the lines back');
			await cmd(page, 'clear').click();
			await page.getByRole('menuitem', { name: 'Clear Sparkline Group' }).click();
			await drawn(page, 'E2', (h) => h === '', 'the group is gone');
			await step('and its tab', tab(page, 'Sparkline').waitFor({ state: 'detached', timeout: TIMEOUT }));
			return null;
		},
	},
];

export const runXlsxSparklinesChecks = (browserNames) => runChecks(browserNames, 'xlsx sparklines', CHECKS, (page, base) => open(page, base, 'Trend', ROWS, 'Region'));

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxSparklinesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
