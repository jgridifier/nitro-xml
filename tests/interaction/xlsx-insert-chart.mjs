// SPDX-License-Identifier: MIT
/**
 * xlsx Insert > Charts (#606): Insert Chart builds a real chart from the selected range, lets it be selected, moved,
 * resized and deleted with undo/redo, saves chart/drawing parts that reopen and paint, and refuses an empty or
 * all-text selection with a message and a coded `error` event. Real mouse and keyboard against the xlsx demo
 * (Chromium by default). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/xlsx-insert-chart.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, uiState, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

/** Resolve once `fn` (run in the page with the element and its shadow root) returns something truthy. */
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
	await waitFor(page, (el, sr) => el.document && sr.querySelector('.xg-c') && sr.querySelectorAll('.xg-hdr-col .xg-hd').length > 4);
	// The editor chrome (ribbon etc.) lays out after the grid paints and shifts the grid down; measure only once it has height.
	await waitFor(page, (el, sr) => (sr.querySelector('.chrome')?.getBoundingClientRect().height ?? 0) > 0);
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

/** Select A1:D6 with the mouse (click A1, shift+click D6). */
const selectRange = async (page, c0, r0, c1, r1, ref) => {
	const a = await cellCentre(page, c0, r0);
	await page.mouse.click(a.x, a.y);
	await page.keyboard.down('Shift');
	const b = await cellCentre(page, c1, r1); // measured right before its own click
	await page.mouse.click(b.x, b.y);
	await page.keyboard.up('Shift');
	await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` });
};

/** Select `ref` through the host `select` action and wait until the engine reports it. */
const selectRef = async (page, ref) => {
	await inEl(page, 'xlsx', (el, sr, r) => el.shellAction('select', r), ref);
	await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` });
};

const charts = (page) =>
	inEl(page, 'xlsx', (el, sr) =>
		[...sr.querySelectorAll('.xg-chart')].map((c) => {
			const r = c.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height, selected: c.classList.contains('xg-obj-sel'), svg: !!c.querySelector('svg'), label: c.getAttribute('aria-label') };
		}),
	);
const chartCount = (page) => charts(page).then((c) => c.length);
const waitCharts = (page, n) => step(`waiting for ${n} chart(s)`, waitFor(page, (el, sr, want) => sr.querySelectorAll('.xg-chart').length === want, n));

/**
 * A new chart lands right of the data of its rows (the demo's rows run to column T), so scroll it into the window
 * before the pointer is aimed at it; resolves once the whole chart is inside the window.
 */
const revealChart = async (page) => {
	const [c] = await charts(page);
	const pos = await inEl(page, 'xlsx', (el) => el.getPosition());
	await inEl(page, 'xlsx', (el, sr, left) => el.setPosition({ scrollLeft: left }), Math.max(0, pos.scrollLeft + c.x - 300));
	await step('chart scrolled into view', waitFor(page, (el, sr) => {
		const r = sr.querySelector('.xg-chart')?.getBoundingClientRect();
		return !!r && r.x >= 0 && r.right <= window.innerWidth;
	}));
};

const insertChart = async (page, label) => {
	await page.getByTestId('ribbon-tab-insert').click();
	await page.getByTestId('ribbon-command-insert-chart').click();
	await page.getByRole('menuitem', { name: label, exact: true }).click();
};

const saved = async (page) => {
	const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
	return Buffer.from(arr);
};
const text = (z, name) => (z[name] ? z[name]().toString('utf8') : null);

const drag = async (page, from, to) => {
	await page.mouse.move(from.x, from.y);
	await page.mouse.down();
	await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 3 });
	await page.mouse.move(to.x, to.y, { steps: 3 });
	await page.mouse.up();
};

const waitChart = (page, label, pred, arg) =>
	step(label, waitFor(page, (el, sr, a) => {
		const c = sr.querySelector('.xg-chart');
		if (!c) return false;
		const r = c.getBoundingClientRect();
		return new Function('r', 'sel', 'a', `return (${a.pred})(r, sel, a.arg)`)({ x: r.x, y: r.y, w: r.width, h: r.height }, c.classList.contains('xg-obj-sel'), a) || false;
	}, { pred: pred.toString(), arg }));

const CHECKS = [
	{
		id: 'xlsx.insert-chart-each-type-selected-one-undo',
		// Catches: a missing Insert tab or gallery entry, a chart that does not paint or is not selected after insert,
		// a chart type that writes the wrong plot, and an insert that is more than one undo step.
		fn: async (page) => {
			const tabs = await page.getByRole('tab').allInnerTexts();
			const order = tabs.map((t) => t.trim()).filter((t) => ['Home', 'Insert', 'View'].includes(t));
			if (order.join() !== 'Home,Insert,View') return `tab order ${order.join()}, want Home,Insert,View`;
			await selectRange(page, 0, 0, 3, 5, 'A1:D6');
			const kinds = [['Column', '<c:barDir val="col"/>'], ['Bar', '<c:barDir val="bar"/>'], ['Line', '<c:lineChart>'], ['Pie', '<c:pieChart>']];
			for (const [label, marker] of kinds) {
				await insertChart(page, label);
				await waitCharts(page, 1);
				const [c] = await charts(page);
				if (!c.svg) return `${label}: chart object has no painted svg`;
				if (!c.selected) return `${label}: the inserted chart is not selected`;
				const z = zipEntries(await saved(page));
				const xml = text(z, 'xl/charts/chart1.xml');
				if (!xml || !xml.includes(marker)) return `${label}: saved chart1.xml lacks ${marker}`;
				if (!xml.includes('<c:legend>')) return `${label}: saved chart has no legend`;
				await page.keyboard.press('Control+z');
				await waitCharts(page, 0);
			}
			return null;
		},
	},
	{
		id: 'xlsx.chart-move-resize-delete-undo-redo',
		// Catches: a chart that cannot be moved or resized with the pointer, a drag that is more than one undo step,
		// a click that does not select it (and a cell click that does not deselect it), Delete clearing the cell
		// instead of the chart, Delete not undoable or redoable, and a deleted chart still written on save.
		fn: async (page) => {
			await selectRange(page, 0, 0, 3, 5, 'A1:D6');
			await insertChart(page, 'Column');
			await waitCharts(page, 1);
			await revealChart(page);
			const [c0] = await charts(page);
			// Move by the body.
			await drag(page, { x: c0.x + c0.w / 2, y: c0.y + c0.h / 3 }, { x: c0.x + c0.w / 2 + 90, y: c0.y + c0.h / 3 + 40 });
			const moved = await waitChart(page, 'moved', (r, sel, a) => Math.abs(r.x - a.x0 - 90) <= 6 && Math.abs(r.y - a.y0 - 40) <= 6, { x0: c0.x, y0: c0.y });
			if (Math.abs(moved.w - c0.w) > 2 || Math.abs(moved.h - c0.h) > 2) return `a move changed the size ${c0.w}x${c0.h} -> ${moved.w}x${moved.h}`;
			// Resize by the bottom-right grip.
			const [m] = await charts(page);
			await drag(page, { x: m.x + m.w - 3, y: m.y + m.h - 3 }, { x: m.x + m.w + 60, y: m.y + m.h + 30 });
			await waitChart(page, 'resized', (r, sel, a) => Math.abs(r.w - a.w0 - 60) <= 6 && Math.abs(r.h - a.h0 - 30) <= 6, { w0: m.w, h0: m.h });
			// One undo step each: resize, then move.
			await page.keyboard.press('Control+z');
			await waitChart(page, 'undo resize', (r, sel, a) => Math.abs(r.w - a.w) <= 2, { w: m.w });
			await page.keyboard.press('Control+z');
			await waitChart(page, 'undo move', (r, sel, a) => Math.abs(r.x - a.x) <= 2 && Math.abs(r.y - a.y) <= 2, { x: c0.x, y: c0.y });
			await page.keyboard.press('Control+y');
			await waitChart(page, 'redo move', (r, sel, a) => Math.abs(r.x - a.x) <= 6, { x: m.x });
			// A cell click deselects; a chart click selects.
			// The grid is scrolled to the chart: click the first column still in view.
			const first = await inEl(page, 'xlsx', (el, sr) => {
				const edge = sr.querySelector('.xg-hdr-row').getBoundingClientRect().right;
				return Math.min(...[...sr.querySelectorAll('.xg-hdr-col .xg-hd')].filter((h) => h.getBoundingClientRect().x > edge + 2).map((h) => +h.dataset.index));
			});
			const cell = await cellCentre(page, first, 12);
			await page.mouse.click(cell.x, cell.y);
			await waitChart(page, 'cell click deselects', (r, sel) => !sel);
			const [n] = await charts(page);
			await page.mouse.click(n.x + n.w / 2, n.y + n.h / 3);
			await waitChart(page, 'chart click selects', (r, sel) => sel);
			// Delete removes the chart (and not the cell under the outline), as one undo step.
			const before = (await uiState(page, 'xlsx')).selection;
			await page.keyboard.press('Delete');
			await waitCharts(page, 0);
			if ((await uiState(page, 'xlsx')).selection !== before) return 'Delete on a chart moved the cell selection';
			const z = zipEntries(await saved(page));
			if (Object.keys(z).some((k) => k.startsWith('xl/charts/'))) return 'a deleted chart was still saved';
			await page.keyboard.press('Control+z');
			await waitCharts(page, 1);
			await page.keyboard.press('Control+y');
			await waitCharts(page, 0);
			return null;
		},
	},
	{
		id: 'xlsx.chart-save-reopen-follows-cells',
		// Catches: a saved chart that Excel cannot reach (no drawing/chart part or content type, wrong relationship), a chart that
		// does not paint again when the saved file is reopened, and a chart cache that does not follow a source-cell edit.
		fn: async (page) => {
			await selectRange(page, 0, 0, 3, 5, 'A1:D6');
			await insertChart(page, 'Line');
			await waitCharts(page, 1);
			const before = await charts(page).then((c) => c[0].svg && c[0]);
			// Edit a source cell by typing: the painted chart is rebuilt from the cells.
			const b2 = await cellCentre(page, 1, 1);
			await page.mouse.click(b2.x, b2.y);
			await page.keyboard.type('777');
			await page.keyboard.press('Enter');
			// Poll the saved parts (state, not time) until the typed value reaches the chart cache.
			let bytes = await saved(page);
			for (let i = 0; i < 600 && !text(zipEntries(bytes), 'xl/charts/chart1.xml')?.includes('<c:v>777</c:v>'); i++) {
				await page.evaluate(() => new Promise(requestAnimationFrame));
				bytes = await saved(page);
			}
			const z = zipEntries(bytes);
			const names = Object.keys(z);
			const chart = text(z, 'xl/charts/chart1.xml');
			if (!chart || !chart.includes('<c:v>777</c:v>')) return 'saved chart cache does not have the edited 777';
			if (!names.some((n) => /^xl\/drawings\/drawing\d+\.xml$/.test(n))) return 'no drawing part saved';
			const ct = text(z, '[Content_Types].xml');
			if (!ct.includes('/xl/charts/chart1.xml') || !/drawingml\.chart\+xml/.test(ct)) return 'chart content type missing';
			const rels = names.filter((n) => /^xl\/drawings\/_rels\//.test(n)).map((n) => text(z, n)).join('');
			if (!/relationships\/chart"/.test(rels)) return 'drawing has no chart relationship';
			// Reopen the saved bytes: the chart paints from the saved part.
			await page.evaluate(async (arr) => { await document.querySelector('nitro-xlsx').reload(new Uint8Array(arr), { name: 'chart.xlsx' }); }, [...bytes]);
			await waitCharts(page, 1);
			const [again] = await charts(page);
			if (!again.svg) return 'the reopened chart did not paint';
			if (!before) return 'first chart did not paint';
			return null;
		},
	},
	{
		id: 'xlsx.insert-chart-refuses-empty-and-text-only',
		// Catches: Insert Chart on an empty selection or an all-text range charting nothing silently (no message, no coded
		// `error` event), or inserting an empty chart object.
		fn: async (page) => {
			// The empty block sits off screen, so both refusals select through the host `select` action, never the mouse.
			const cases = [
				['AE31:AF32', 'chart_empty_selection'],
				['A2:A5', 'chart_no_numeric_series'],
			];
			for (const [ref, code] of cases) {
				await selectRef(page, ref);
				await insertChart(page, 'Column');
				const err = await page.waitForFunction((want) => window.__errors.find((e) => e.code === want) || false, code, { timeout: TIMEOUT, polling: 'raf' }).then((h) => h.jsonValue());
				if (!err.message) return `${code}: error has no message`;
				const box = await waitFor(page, (el, sr) => sr.querySelector('.nx-cs-dlg')?.textContent || false);
				if (!box.includes('Insert Chart')) return `${code}: no message box for the person (${box})`;
				await inEl(page, 'xlsx', (el, sr) => sr.querySelector('.nx-cs-dlg button[data-ok]').click());
				await waitFor(page, (el, sr) => !sr.querySelector('.nx-cs-dlg'));
				if ((await chartCount(page)) !== 0) return `${code}: a chart was inserted anyway`;
			}
			return null;
		},
	},
];

export async function runXlsxInsertChartChecks(browserNames) {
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
	const summary = `xlsx insert chart: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxInsertChartChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
