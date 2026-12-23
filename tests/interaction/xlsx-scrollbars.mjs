// SPDX-License-Identifier: MIT
/**
 * The grid's scrollbars and Ctrl+wheel zoom (#1261): dragging the thumb, the arrows, a press on the track, the row tip,
 * keys moving the thumb, focus staying on the sheet, and `scrollbars="hide"` (the negative control: no bars, and the grid
 * gets their room back).
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-scrollbars.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { pathToFileURL } from 'node:url';
import { inEl, pollUntil } from './lib.mjs';
import { geom, num, open, runChecks, select, snap, step, text, waitCell, waitSelection } from './xlsx-data-tools.mjs';

const TIMEOUT = 15_000;
/** 400 rows of a number, each one its row. */
const ROWS = Array.from({ length: 400 }, (_, i) => (i ? [num(`A${i + 1}`, i + 1)] : [text('A1', 'Row'), text('Z1', 'Last')]));

const bar = (page, id) => page.getByTestId(`scrollbar-${id}`);
const box = async (page, id) => {
	const b = await bar(page, id).boundingBox();
	if (!b) throw new Error(`no ${id}`);
	return b;
};
/** First row on show, from the headers on screen. */
const top = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const band = sr.querySelector('.xg-hbox-row').getBoundingClientRect();
		const on = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].filter((h) => h.getBoundingClientRect().bottom > band.top + 1).map((h) => +h.dataset.index + 1);
		return Math.min(...on);
	});
const waitTop = (page, want, label) => step(label, pollUntil(page, () => {
	const sr = document.querySelector('nitro-xlsx').shadowRoot;
	const band = sr.querySelector('.xg-hbox-row')?.getBoundingClientRect();
	if (!band) return -1;
	return Math.min(...[...sr.querySelectorAll('.xg-hdr-row .xg-hd')].filter((h) => h.getBoundingClientRect().bottom > band.top + 1).map((h) => +h.dataset.index + 1));
}, null, want, { timeout: TIMEOUT, label }));
const gridWidth = (page) => inEl(page, 'xlsx', (el, sr) => sr.querySelector('.v').getBoundingClientRect().width);

const CHECKS = [
	{
		id: 'xlsx.scrollbars.drag-arrows-and-track',
		// Catches: no bars, a thumb that moves without the sheet (or the other way round), a drag that cannot reach the last row,
		// no tip, a press that takes the selection or the keyboard from the sheet, and a track press that does nothing.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'B2');
			const [v, thumb] = [await box(page, 'vertical'), await box(page, 'vertical-thumb')];
			if (thumb.height < 20 || thumb.height > v.height / 2) return `the thumb is ${thumb.height}px of ${v.height}px`;
			await snap(page, 'scrollbars');
			const x = thumb.x + thumb.width / 2;
			await page.mouse.move(x, thumb.y + thumb.height / 2);
			await page.mouse.down();
			await page.mouse.move(x, v.y + v.height / 2, { steps: 5 });
			await waitTop(page, (n) => n > 100 && n < 300, 'half way down the bar is half way down the sheet');
			// The sheet and the tip both follow the last move; compare them in one look.
			await step('the tip names the row', pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				const band = sr.querySelector('.xg-hbox-row').getBoundingClientRect();
				const on = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].filter((h) => h.getBoundingClientRect().bottom > band.top + 1).map((h) => +h.dataset.index + 1);
				return [Math.min(...on), sr.querySelector('[data-testid=scrollbar-tip]')?.textContent];
			}, null, ([row, tip]) => tip === `Row: ${row}`, { timeout: TIMEOUT, label: 'tip' }));
			await snap(page, 'scrollbars-drag');
			await page.mouse.move(x, v.y + v.height + 60, { steps: 5 });
			await step('the end of the bar is the last row', waitCell(page, 'A400', '400'));
			await page.mouse.up();
			await step('the tip goes with the button', page.getByTestId('scrollbar-tip').waitFor({ state: 'detached', timeout: TIMEOUT }));

			const end = await top(page);
			// The first press only brings the cut-off row at the top whole.
			for (let i = 0; i < 3; i++) await page.mouse.click(x, v.y + 7);
			await waitTop(page, (n) => n < end && n >= end - 3, 'the arrow goes up by rows');
			const near = await top(page);
			await page.mouse.click(x, v.y + 20);
			await waitTop(page, (n) => n < near - 5, 'a press on the track goes up a screen');
			await step('the selection stayed', waitSelection(page, 'B2'));
			await page.keyboard.press('Control+Home');
			await step('the keyboard is still on the sheet', waitSelection(page, 'A1'));
			await step('and the thumb follows', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=scrollbar-vertical-thumb]').style.transform, null, (t) => t === 'translateY(14px)', { timeout: TIMEOUT, label: 'the thumb is at the top' }));

			const h = await box(page, 'horizontal');
			const ht = await box(page, 'horizontal-thumb');
			await page.mouse.move(ht.x + ht.width / 2, ht.y + 7);
			await page.mouse.down();
			await page.mouse.move(h.x + h.width + 60, ht.y + 7, { steps: 5 });
			await step('the other bar reaches the last column', waitCell(page, 'Z1', 'Last'));
			await page.mouse.up();
			return null;
		},
	},
	{
		id: 'xlsx.scrollbars.hide-and-ctrl-wheel',
		// Catches: bars that stay when the host turns them off, or leave a gap; a zoom that scrolls instead, goes by another step
		// or leaves the thumb's size as it was.
		fn: async (page) => {
			const wide = await gridWidth(page);
			const thumb = (await box(page, 'vertical-thumb')).height;
			const grid = await page.evaluate(() => { const r = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.v').getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; });
			await page.mouse.move(grid.x, grid.y);
			await page.keyboard.down('Control');
			await page.mouse.wheel(0, -100);
			await page.keyboard.up('Control');
			await step('one step in is 115%', pollUntil(page, () => document.querySelector('nitro-xlsx').document._position.zoom, null, (z) => Math.round(z) === 115, { timeout: TIMEOUT, label: 'zoom' }));
			await step('a smaller share of the sheet is a smaller thumb', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=scrollbar-vertical-thumb]').getBoundingClientRect().height, null, (n) => n < thumb, { timeout: TIMEOUT, label: 'thumb' }));
			if ((await top(page)) !== 1) return 'Ctrl+wheel scrolled the sheet';

			await page.evaluate(() => document.querySelector('nitro-xlsx').setAttribute('scrollbars', 'hide'));
			await step('the bars go', bar(page, 'vertical').waitFor({ state: 'hidden', timeout: TIMEOUT }));
			if ((await gridWidth(page)) !== wide + 14) return `the grid is ${await gridWidth(page)}px wide, was ${wide}px beside the bar`;
			await page.evaluate(() => document.querySelector('nitro-xlsx').removeAttribute('scrollbars'));
			await step('and come back', bar(page, 'vertical').waitFor({ state: 'visible', timeout: TIMEOUT }));
			return null;
		},
	},
];

export const runXlsxScrollbarsChecks = (browserNames) => runChecks(browserNames, 'xlsx scrollbars', CHECKS, (page, base) => open(page, base, 'Long', ROWS, 'Row'));

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxScrollbarsChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
