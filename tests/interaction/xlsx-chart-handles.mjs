// SPDX-License-Identifier: MIT
/**
 * xlsx charts behave like Excel's when inserted, selected, resized and scrolled (#1262, Charts): a new chart is Excel's
 * 5 in by 3 in, beside its source when that fits in the window and otherwise centred in it, always fully visible; a selected chart shows eight handles and each one resizes from
 * its own side (Shift on a corner keeps the proportions) with the saved anchor following and one Ctrl+Z per drag; the arrow
 * keys nudge it one pixel with one undo step per press; a chart of one series has no legend; and a chart across a freeze line
 * is painted in every pane it reaches, so its frozen part stays put while the rest scrolls. Real mouse, wheel and keyboard
 * against the xlsx demo (Chromium by default); geometry is read from the DOM, never from pixels. Waits on state only.
 * Run: bun tests/interaction/xlsx-chart-handles.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, uiState, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const FRAMES = 900;

/** Resolve once `fn` (run in the page with the element, its shadow root and `a`) returns something truthy. */
const waitFor = async (page, fn, arg) => {
	const src = fn.toString();
	const handle = await page.waitForFunction(
		([source, a]) => {
			const el = document.querySelector('nitro-xlsx');
			if (!el || !el.shadowRoot) return false;
			// eslint-disable-next-line no-new-func
			return new Function('el', 'sr', 'a', `return (${source})(el, el.shadowRoot, a)`)(el, el.shadowRoot, a) || false;
		},
		[src, arg],
		{ timeout: TIMEOUT, polling: 'raf' },
	);
	return handle.jsonValue();
};

/** Name the step a wait belongs to, so a timeout says which expectation never held. */
const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitFor(
		page,
		(el, sr) =>
			el.document &&
			!el.document._eR &&
			sr.querySelector('.xg-c') &&
			sr.querySelectorAll('.xg-hdr-col .xg-hd').length > 4 &&
			sr.querySelector('.chrome') &&
			sr.querySelector('.chrome').getBoundingClientRect().height > 0,
	);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
};

const cellCentre = (page, col, row) =>
	inEl(page, 'xlsx', (el, sr, [c, r]) => {
		const h = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const v = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!h || !v) return null;
		const a = h.getBoundingClientRect();
		const b = v.getBoundingClientRect();
		return { x: a.x + a.width / 2, y: b.y + b.height / 2 };
	}, [col, row]);

/** Wait (node side, one frame between looks) until `read()` satisfies `ok`; the last value is in the error. */
const until = async (page, label, read, ok) => {
	let seen;
	for (let i = 0; i < FRAMES; i++) {
		seen = await read();
		if (ok(seen)) return seen;
		await page.evaluate(() => new Promise(requestAnimationFrame));
	}
	throw new Error(`${label}: not met; last seen ${JSON.stringify(seen)}`);
};

const selection = async (page) => (await uiState(page, 'xlsx')).selection;

/** Click the first cell, shift-click the last, and wait for the engine to report exactly `ref`. */
const selectRange = async (page, c0, r0, c1, r1, ref) => {
	const a = await cellCentre(page, c0, r0);
	await page.mouse.click(a.x, a.y);
	const b = await cellCentre(page, c1, r1);
	await page.keyboard.down('Shift');
	await page.mouse.click(b.x, b.y);
	await page.keyboard.up('Shift');
	await until(page, `select ${ref}`, () => selection(page), (s) => s === ref);
};

/** Select `ref` through the host `select` action and wait until the engine reports it. */
const selectRef = async (page, ref) => {
	await inEl(page, 'xlsx', (el, sr, r) => el.shellAction('select', r), ref);
	await until(page, `select ${ref}`, () => selection(page), (s) => s === ref);
};

/** Type `rows` into the sheet from `(row, col)` through the engine, as a person pasting a block would. */
const fill = async (page, row, col, rows) => {
	await inEl(
		page,
		'xlsx',
		async (el, sr, a) => {
			for (const [r, line] of a.rows.entries()) {
				for (const [c, text] of line.entries()) {
					await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: a.row + r, col: a.col + c, text }));
				}
			}
			el._tick();
		},
		{ row, col, rows },
	);
};

const charts = (page) =>
	inEl(page, 'xlsx', (el, sr) =>
		[...sr.querySelectorAll('.xg-chart')].map((c) => {
			const r = c.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height, selected: c.classList.contains('xg-obj-sel') };
		}),
	);
const waitCharts = (page, n) => step(`waiting for ${n} chart(s)`, waitFor(page, (el, sr, want) => sr.querySelectorAll('.xg-chart').length === want, n));
const near = (a, b, tol = 1.5) => Math.abs(a - b) <= tol;

/** Wait until the first chart's rectangle satisfies `ok(rect)` and return it. */
const waitRect = (page, label, ok) =>
	until(page, label, async () => (await charts(page))[0], (r) => !!r && ok(r));

const insertChart = async (page, label) => {
	await page.getByTestId('ribbon-tab-insert').click();
	await page.getByTestId('ribbon-command-insert-chart').click();
	await page.getByRole('menuitem', { name: label, exact: true }).click();
};

/** The first chart's rectangle against the visible scrolling area of the grid (right of and below the headers). */
const againstGrid = (page, nth = 0) =>
	inEl(page, 'xlsx', (el, sr, n) => {
		const c = sr.querySelectorAll('.xg-chart')[n]?.getBoundingClientRect();
		const g = sr.querySelector('.xg-q-main')?.getBoundingClientRect();
		if (!c || !g) return null;
		return {
			inside: c.left >= g.left - 0.5 && c.top >= g.top - 0.5 && c.right <= g.right + 0.5 && c.bottom <= g.bottom + 0.5,
			offCentre: [c.left + c.width / 2 - (g.left + g.width / 2), c.top + c.height / 2 - (g.top + g.height / 2)],
		};
	}, nth);

const saved = async (page) => {
	const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
	return zipEntries(Buffer.from(arr));
};
const MARK = (tag) => new RegExp(`<xdr:${tag}>\\s*<xdr:col>(\\d+)</xdr:col>\\s*<xdr:colOff>(-?\\d+)</xdr:colOff>\\s*<xdr:row>(\\d+)</xdr:row>\\s*<xdr:rowOff>(-?\\d+)</xdr:rowOff>\\s*</xdr:${tag}>`);
/** `{from, to}` markers of the first anchor in the saved drawing, each `[col, colOff, row, rowOff]`. */
const savedAnchor = async (page) => {
	const z = await saved(page);
	const name = Object.keys(z).find((n) => /^xl\/drawings\/drawing\d+\.xml$/.test(n));
	if (!name) return null;
	const xml = z[name]().toString('utf8');
	const marker = (tag) => {
		const m = MARK(tag).exec(xml);
		return m ? m.slice(1).map(Number) : null;
	};
	return { from: marker('from'), to: marker('to') };
};
const key = (a) => JSON.stringify(a);
/** Wait until the saved anchor satisfies `ok`: a drag is committed to the model after the pointer is released. */
const anchorWhere = (page, label, ok) => until(page, label, () => savedAnchor(page), (a) => !!a && ok(a));
const savedChartXml = async (page, n = 1) => {
	const z = await saved(page);
	return z[`xl/charts/chart${n}.xml`] ? z[`xl/charts/chart${n}.xml`]().toString('utf8') : null;
};

const drag = async (page, from, to) => {
	await page.mouse.move(from.x, from.y);
	await page.mouse.down();
	await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 3 });
	await page.mouse.move(to.x, to.y, { steps: 3 });
	await page.mouse.up();
};

/** The centre of a selected chart's resize handle `name` (`nw`, `n`, `ne`, `e`, `se`, `s`, `sw`, `w`). */
const handleAt = async (page, name) => {
	const spot = await inEl(page, 'xlsx', (el, sr, n) => {
		const g = sr.querySelector(`.xg-chart.xg-obj-sel .xg-grip[data-handle="${n}"]`);
		if (!g) return null;
		const r = g.getBoundingClientRect();
		return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
	}, name);
	if (!spot) throw new Error(`no ${name} handle on the selected chart`);
	return spot;
};

const undo = async (page) => {
	await page.keyboard.press('Control+z');
};

const CHECKS = [
	{
		id: 'xlsx.chart-handles-resize-from-each-side-and-nudge-with-undo',
		// Catches: a new chart that is not beside its source (one blank column right, level with its top) when that fits in the
		// window, is not fully inside the visible grid, or is not Excel's 5 in by 3 in, a selected chart with other
		// than eight handles, a handle that moves the wrong edge, a Shift+corner drag that changes the proportions, a saved
		// twoCellAnchor that does not follow the drag, an arrow key that moves the cell cursor instead of the chart or resizes it,
		// and a drag or a keypress that is not exactly one undo step.
		fn: async (page) => {
			await selectRange(page, 0, 0, 3, 5, 'A1:D6');
			await insertChart(page, 'Column');
			await waitCharts(page, 1);
			// The box beside the source fits in the window: one blank column right of D (column F), level with row 1, 480 by 288 px.
			const placed = await savedAnchor(page);
			if (!placed || placed.from[0] !== 5 || placed.from[1] !== 0 || placed.from[2] !== 0) return `new chart anchored at ${JSON.stringify(placed?.from)}, want column F (5) at row 1`;
			const seen = await againstGrid(page);
			if (!seen.inside) return 'the new chart is not fully inside the visible grid right after the insert';
			const first = await waitRect(page, 'chart selected', (r) => r.selected);
			if (!near(first.w, 480, 2) || !near(first.h, 288, 2)) return `new chart is ${first.w}x${first.h}, want 480x288`;
			// A chart at the top of the grid has its top handles under the column headers: move it down one pace first.
			await drag(page, { x: first.x + first.w / 2, y: first.y + first.h / 3 }, { x: first.x + first.w / 2, y: first.y + first.h / 3 + 80 });
			const c0 = await waitRect(page, 'chart moved down', (r) => near(r.y, first.y + 80, 3) && near(r.x, first.x, 3));
			const a0 = await anchorWhere(page, 'saved after the move', (a) => key(a) !== key(placed));
			const names = await inEl(page, 'xlsx', (el, sr) =>
				[...sr.querySelectorAll('.xg-chart.xg-obj-sel .xg-grip')].map((g) => {
					const r = g.getBoundingClientRect();
					return r.width > 0 && r.height > 0 && r.x >= 0 && r.y >= 0 && r.right <= innerWidth && r.bottom <= innerHeight ? g.dataset.handle : `hidden:${g.dataset.handle}`;
				}),
			);
			if (names.slice().sort().join() !== 'e,n,ne,nw,s,se,sw,w') return `selected chart handles: ${names.join()}`;

			// Left edge: the right edge stays, the left moves 60 px out; the saved anchor's `to` is untouched.
			const w = await handleAt(page, 'w');
			await drag(page, w, { x: w.x - 60, y: w.y });
			const left = await waitRect(page, 'left edge drag', (r) => near(r.x, c0.x - 60, 3) && near(r.w, c0.w + 60, 3));
			if (!near(left.y, c0.y) || !near(left.h, c0.h)) return `the left handle changed the height or top: ${JSON.stringify(left)}`;
			const aLeft = await anchorWhere(page, 'saved after the left drag', (a) => key(a) !== key(a0));
			if (key(aLeft.to) !== key(a0.to) || key(aLeft.from) === key(a0.from)) return `left drag saved ${key(aLeft)}, was ${key(a0)}`;
			await undo(page);
			await waitRect(page, 'undo left edge', (r) => near(r.x, c0.x) && near(r.w, c0.w));
			await anchorWhere(page, 'one Ctrl+Z restores the saved anchor after the left-edge drag', (a) => key(a) === key(a0));

			// Top-left corner, inwards: the bottom-right corner stays.
			const nw = await handleAt(page, 'nw');
			await drag(page, nw, { x: nw.x + 40, y: nw.y + 30 });
			const corner = await waitRect(page, 'top-left drag', (r) => near(r.x, c0.x + 40, 3) && near(r.y, c0.y + 30, 3));
			if (!near(corner.w, c0.w - 40, 3) || !near(corner.h, c0.h - 30, 3)) return `the top-left handle left ${corner.w}x${corner.h}, want ${c0.w - 40}x${c0.h - 30}`;
			const aCorner = await anchorWhere(page, 'saved after the top-left drag', (a) => key(a) !== key(a0));
			if (key(aCorner.to) !== key(a0.to) || key(aCorner.from) === key(a0.from)) return `top-left drag saved ${key(aCorner)}`;
			await undo(page);
			await waitRect(page, 'undo top-left', (r) => near(r.x, c0.x) && near(r.y, c0.y) && near(r.w, c0.w));
			await anchorWhere(page, 'one Ctrl+Z restores the saved anchor after the corner drag', (a) => key(a) === key(a0));

			// Shift on a corner keeps the width : height ratio, from the opposite corner.
			const se = await handleAt(page, 'se');
			await page.keyboard.down('Shift');
			await drag(page, se, { x: se.x + 90, y: se.y });
			await page.keyboard.up('Shift');
			const kept = await waitRect(page, 'shift corner drag', (r) => r.w > c0.w + 60);
			if (Math.abs(kept.w / kept.h - c0.w / c0.h) > 0.01 || !near(kept.x, c0.x) || !near(kept.y, c0.y)) return `Shift+corner gave ${JSON.stringify(kept)}, want the ratio ${(c0.w / c0.h).toFixed(3)} from the same top-left`;
			await undo(page);
			await waitRect(page, 'undo shift resize', (r) => near(r.w, c0.w) && near(r.h, c0.h));

			// Arrow keys nudge the selected chart one pixel per press, one undo step each, and leave the cell cursor alone.
			await page.mouse.click(c0.x + c0.w / 2, c0.y + c0.h / 3);
			await waitRect(page, 'chart selected again', (r) => r.selected);
			const cell = await selection(page);
			await page.keyboard.press('ArrowRight');
			await waitRect(page, 'nudge 1', (r) => near(r.x, c0.x + 1, 0.4));
			await page.keyboard.press('ArrowRight');
			await waitRect(page, 'nudge 2', (r) => near(r.x, c0.x + 2, 0.4));
			await page.keyboard.press('ArrowDown');
			const nudged = await waitRect(page, 'nudge down', (r) => near(r.y, c0.y + 1, 0.4));
			if (!near(nudged.w, c0.w, 0.4) || !near(nudged.h, c0.h, 0.4)) return `a nudge changed the size: ${nudged.w}x${nudged.h}, was ${c0.w}x${c0.h}`;
			if ((await selection(page)) !== cell) return `an arrow on a selected chart moved the cell cursor to ${await selection(page)}`;
			await undo(page);
			await waitRect(page, 'undo nudge down', (r) => near(r.y, c0.y, 0.4) && near(r.x, c0.x + 2, 0.4));
			await undo(page);
			await waitRect(page, 'undo nudge 2', (r) => near(r.x, c0.x + 1, 0.4));
			await undo(page);
			await waitRect(page, 'undo nudge 1', (r) => near(r.x, c0.x, 0.4));
			await anchorWhere(page, 'undoing the nudges restores the saved anchor', (a) => key(a) === key(a0));
			const errors = await page.evaluate(() => window.__errors);
			if (errors.length) return `unexpected errors: ${JSON.stringify(errors)}`;
			return null;
		},
	},
	{
		id: 'xlsx.chart-new-chart-single-series-defaults-and-placement-beside-the-source',
		// Catches: a chart of one series carrying a legend (Excel's default has none, and titles the chart with the series name),
		// a chart of several series losing its legend, and a chart for an off-screen source that is not centred in, and fully
		// inside, the visible grid.
		fn: async (page) => {
			await fill(page, 50, 30, [['Region', 'Q1', 'Q2'], ['North', '5', '7'], ['South', '9', '4']]);
			await selectRef(page, 'AE51:AF53');
			await insertChart(page, 'Column');
			await waitCharts(page, 1);
			const one = await until(page, 'saved single-series chart', () => savedChartXml(page, 1), (x) => !!x);
			if (/<c:legend[ >]/.test(one)) return 'a chart of one series was saved with a legend';
			if (!one.includes('<a:t>Q1</a:t>') || !one.includes('<c:autoTitleDeleted val="0"/>')) return 'a chart of one series is not titled with its series name';
			// The source is far off screen, so the box beside it is not in view: the chart is centred in the visible grid, over whatever is there.
			const a = await savedAnchor(page);
			if (a.from[0] === 33) return 'the chart was placed beside an off-screen source instead of in the visible grid';
			const seen = await againstGrid(page);
			if (!seen.inside) return 'the new chart is not fully inside the visible grid right after the insert';
			if (Math.abs(seen.offCentre[0]) > 3 || Math.abs(seen.offCentre[1]) > 3) return `the chart is ${seen.offCentre} px off the centre of the visible grid`;
			await selectRef(page, 'AE51:AG53');
			await insertChart(page, 'Line');
			await waitCharts(page, 2);
			const two = await until(page, 'saved two-series chart', () => savedChartXml(page, 2), (x) => !!x);
			if (!two.includes('<c:legend>')) return 'a chart of two series lost its legend';
			return null;
		},
	},
	{
		id: 'xlsx.chart-across-the-freeze-line-is-painted-in-every-pane',
		// Catches: a chart across the freeze line clipped to the scrolling pane (its frozen part missing), a frozen part that
		// scrolls with the grid, a scrolling part that stays put, and a click on the frozen part not selecting the chart.
		fn: async (page) => {
			await selectRange(page, 0, 0, 3, 5, 'A1:D6');
			await insertChart(page, 'Column');
			await waitCharts(page, 1);
			// Put the chart over A1:C4's neighbourhood so the split at C4 runs through it.
			await inEl(page, 'xlsx', async (el) => {
				await el.document.applyEdit(JSON.stringify({ command: 'setChartBox', id: 1, x: 40, y: 10, w: 480, h: 288 }));
				el._tick();
			});
			await until(page, 'chart moved to the top-left', () => savedAnchor(page), (a) => a && a.from[0] === 0 && a.from[2] === 0 && a.from[3] > 0);
			// C4 lies under the chart now, so a click would select the chart: select the cell through the host.
			await selectRef(page, 'C4');
			await page.getByRole('tab', { name: 'View', exact: true }).click();
			await page.getByRole('button', { name: 'Freeze Panes', exact: true }).first().click();
			await page.getByRole('menuitem', { name: 'Freeze Panes', exact: true }).click();
			await step('freeze lines', waitFor(page, (el, sr) => sr.querySelector('.xg-freeze-v') && sr.querySelector('.xg-freeze-h')));
			const panes = () =>
				inEl(page, 'xlsx', (el, sr) => {
					const out = {};
					for (const q of ['corner', 'top', 'left', 'main']) {
						const pane = sr.querySelector(`.xg-q-${q}`);
						const chart = pane && pane.querySelector('.xg-chart');
						const r = chart && chart.getBoundingClientRect();
						const p = pane && pane.getBoundingClientRect();
						out[q] = r ? { x: r.x, y: r.y, w: r.width, h: r.height, pane: { x: p.x, y: p.y, w: p.width, h: p.height } } : null;
					}
					return out;
				});
			const before = await until(page, 'a copy of the chart in each pane', panes, (p) => p.corner && p.top && p.left && p.main);
			// Geometry, not pixels: a point inside the chart and inside each pane must hit the chart painted in that pane.
			const hits = (spots) =>
				inEl(page, 'xlsx', (el, sr, s) => Object.fromEntries(Object.entries(s).map(([q, [x, y]]) => [q, sr.elementsFromPoint(x, y).some((n) => n.classList.contains('xg-chart') && !!n.closest(`.xg-q-${q}`))])), spots);
			const inside = (p, dx, dy) => [p.pane.x + (dx < 0 ? p.pane.w + dx : dx), p.pane.y + (dy < 0 ? p.pane.h + dy : dy)];
			const spots = (p, d) => ({ corner: inside(p.corner, -10, -10), top: inside(p.top, d.top, -10), left: inside(p.left, -10, d.left), main: inside(p.main, d.main, d.main) });
			const open0 = await hits(spots(before, { top: 100, left: 100, main: 100 }));
			for (const [q, ok] of Object.entries(open0)) if (!ok) return `the chart is not painted under a point of the ${q} pane before scrolling`;
			await page.mouse.move(700, 480);
			await page.mouse.wheel(192, 160);
			await until(page, 'scrolled', () => inEl(page, 'xlsx', (el) => el.getPosition()), (p) => p.scrollLeft === 192 && p.scrollTop === 160);
			const after = await until(page, 'copies after the scroll', panes, (p) => p.corner && p.top && p.left && p.main && near(p.main.x, before.main.x - 192, 1));
			if (!near(after.corner.x, before.corner.x) || !near(after.corner.y, before.corner.y)) return `the frozen part moved with the scroll: ${JSON.stringify(before.corner)} -> ${JSON.stringify(after.corner)}`;
			if (!near(after.main.x, before.main.x - 192, 1) || !near(after.main.y, before.main.y - 160, 1)) return `the scrolling part did not follow the scroll: ${JSON.stringify(before.main)} -> ${JSON.stringify(after.main)}`;
			if (!near(after.top.x, before.top.x - 192, 1) || !near(after.top.y, before.top.y, 1)) return `the part in the frozen rows should scroll sideways only: ${JSON.stringify(before.top)} -> ${JSON.stringify(after.top)}`;
			if (!near(after.left.y, before.left.y - 160, 1) || !near(after.left.x, before.left.x, 1)) return `the part in the frozen columns should scroll down only: ${JSON.stringify(before.left)} -> ${JSON.stringify(after.left)}`;
			const scrolled = await hits(spots(after, { top: 20, left: 20, main: 20 }));
			for (const [q, ok] of Object.entries(scrolled)) if (!ok) return `after scrolling the chart is not painted under a point of the ${q} pane (clipped at the freeze line)`;
			// A click on the frozen part selects the chart in every pane.
			const [x, y] = inside(after.corner, -10, -10);
			await page.mouse.click(x, y);
			await step('chart selected in every pane', waitFor(page, (el, sr) => sr.querySelector('.xg-q-corner .xg-chart.xg-obj-sel') && sr.querySelector('.xg-q-main .xg-chart.xg-obj-sel')));
			return null;
		},
	},
	{
		id: 'xlsx.chart-new-chart-is-inside-the-visible-grid-at-a-zoom-other-than-100',
		// Catches: the visible area handed to the placement being read in screen pixels at a zoom other than 100%, so a chart
		// inserted at 150% lands partly or wholly outside the visible grid (the box is 480 by 288 sheet px, 720 by 432 on screen).
		fn: async (page) => {
			await inEl(page, 'xlsx', (el) => el.shellAction('zoom-set', '150'));
			await until(page, 'zoom 150', () => inEl(page, 'xlsx', (el) => el.document._position.zoom), (z) => z === 150);
			await selectRef(page, 'A1:D6');
			await insertChart(page, 'Column');
			await waitCharts(page, 1);
			const first = await againstGrid(page, 0);
			if (!first.inside) return 'at 150% the chart inserted beside A1:D6 is not fully inside the visible grid';
			const sizeNow = (await charts(page))[0];
			if (!near(sizeNow.w, 720, 2) || !near(sizeNow.h, 432, 2)) return `at 150% the chart is ${sizeNow.w} x ${sizeNow.h} px on screen, want 720 x 432 (480 x 288 sheet px)`;
			await fill(page, 50, 30, [['Region', 'Q1', 'Q2'], ['North', '5', '7'], ['South', '9', '4']]);
			await selectRef(page, 'AE51:AF53');
			await insertChart(page, 'Column');
			await waitCharts(page, 2);
			const second = await againstGrid(page, 1);
			if (!second.inside) return 'at 150% the chart inserted for an off-screen source is not fully inside the visible grid';
			if (Math.abs(second.offCentre[0]) > 3 || Math.abs(second.offCentre[1]) > 3) return `at 150% the chart is ${second.offCentre} px off the centre of the visible grid`;
			return null;
		},
	},
];

export async function runXlsxChartHandlesChecks(browserNames) {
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
						msg = await c.fn(page, server);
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
	const summary = `xlsx chart handles: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxChartHandlesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
