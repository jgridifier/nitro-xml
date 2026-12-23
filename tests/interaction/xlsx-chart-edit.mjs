// SPDX-License-Identifier: MIT
/**
 * xlsx chart editing (#606): a chart that was inserted can be changed from its right-click menu (type, source range,
 * title), and its series follow rows inserted inside the source range, all as undo steps that put the chart back
 * exactly. Real mouse and keyboard against the xlsx demo (Chromium by default). Waits on state only: every wait is
 * a poll of the engine's own saved parts or of the DOM, never a fixed delay.
 * Run: node tests/interaction/xlsx-chart-edit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const FRAMES = 900;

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
	// The editor chrome (formula bar) mounts after the grid first paints and pushes it down by its height; a click
	// aimed at header positions read before that lands one row short. Wait for it before measuring anything.
	await waitFor(
		page,
		(el, sr) =>
			el.document &&
			sr.querySelector('.xg-c') &&
			sr.querySelectorAll('.xg-hdr-col .xg-hd').length > 4 &&
			sr.querySelector('.chrome') &&
			sr.querySelector('.chrome').getBoundingClientRect().height > 0,
	);
	await page.evaluate(() => {
		window.__errors = [];
		window.__calls = [];
		const el = document.querySelector('nitro-xlsx');
		const inner = el.shellAction.bind(el);
		// Record every non-poll action, with the engine selection read just before it is sent.
		el.shellAction = async (op, arg) => {
			if (op === 'ui') return inner(op, arg);
			const before = ((await inner('ui')).ui || {}).selection;
			window.__calls.push({ op, arg, selectionBefore: before });
			return inner(op, arg);
		};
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

/**
 * Click the first cell, shift-click the last, and require the engine to report exactly `ref`. Each click is aimed at
 * geometry read immediately before it. The wait is a node-side loop: `waitForFunction` does not await an async
 * predicate (the returned Promise is truthy at once), so a wait written that way never waited.
 */
const selectRange = async (page, c0, r0, c1, r1, ref) => {
	const a = await cellCentre(page, c0, r0);
	await page.mouse.click(a.x, a.y);
	const b = await cellCentre(page, c1, r1);
	await page.keyboard.down('Shift');
	await page.mouse.click(b.x, b.y);
	await page.keyboard.up('Shift');
	const read = () => page.evaluate(async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui || {}).selection ?? '');
	let seen = await read();
	for (let i = 0; i < FRAMES && seen !== ref; i++) {
		await page.evaluate(() => new Promise(requestAnimationFrame));
		seen = await read();
	}
	if (seen !== ref) throw new Error(`select ${ref}: the engine selection is ${seen} (clicked ${JSON.stringify([a, b])})`);
};

const charts = (page) =>
	inEl(page, 'xlsx', (el, sr) =>
		[...sr.querySelectorAll('.xg-chart')].map((c) => {
			const r = c.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height, selected: c.classList.contains('xg-obj-sel'), svg: !!c.querySelector('svg') };
		}),
	);
const waitCharts = (page, n) => step(`waiting for ${n} chart(s)`, waitFor(page, (el, sr, want) => sr.querySelectorAll('.xg-chart').length === want, n));

const insertChart = async (page, label) => {
	await page.getByTestId('ribbon-tab-insert').click();
	await page.getByTestId('ribbon-command-insert-chart').click();
	await page.getByRole('menuitem', { name: label, exact: true }).click();
};

const saved = async (page) => {
	const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
	return Buffer.from(arr);
};
const chartPart = (bytes) => {
	const z = zipEntries(bytes);
	return z['xl/charts/chart1.xml'] ? z['xl/charts/chart1.xml']().toString('utf8') : null;
};
/** Poll the saved chart part (one rAF between looks) until `pred(xml)` holds; the last text is in the error. */
const waitSaved = async (page, label, pred) => {
	let xml = null;
	for (let i = 0; i < FRAMES; i++) {
		xml = chartPart(await saved(page));
		if (xml && pred(xml)) return xml;
		await page.evaluate(() => new Promise(requestAnimationFrame));
	}
	const diag = await page.evaluate(async () => {
		const el = document.querySelector('nitro-xlsx');
		const ui = (await el.shellAction('ui')).ui || {};
		return JSON.stringify({ selection: ui.selection, chart: ui.chart, errors: window.__errors, actions: window.__calls.slice(-4) });
	});
	throw new Error(`${label}: the saved chart never matched (last refs: ${xml ? refsOf(xml).join() : 'no chart part'}; engine state ${diag})`);
};
const refsOf = (xml) => [...xml.matchAll(/<c:f>([^<]*)<\/c:f>/g)].map((m) => m[1]);

/** Right-click the chart (it selects it first) and wait for its menu. */
const chartMenu = async (page) => {
	const [c] = await charts(page);
	await page.mouse.click(c.x + c.w / 2, c.y + c.h / 3, { button: 'right' });
	await step('chart menu', waitFor(page, (el, sr) => sr.querySelector('.nx-cx [data-id="chart-select-data"]')));
};
const pick = async (page, name) => {
	await page.getByRole('menuitem', { name, exact: true }).click();
};
const answer = async (page, testid, text) => {
	const input = page.getByTestId(testid);
	await input.waitFor({ timeout: TIMEOUT });
	await input.fill(text);
	await input.press('Enter');
	await step(`dialog closed (${testid})`, waitFor(page, (el, sr) => !sr.querySelector('.nx-cs-dlg')));
};
const undo = async (page) => {
	await inEl(page, 'xlsx', (el) => el.shellAction('cmd', 'edit.undo'));
};

const CHECKS = [
	{
		id: 'xlsx.chart-edit-type-range-title-and-rows-then-undo',
		// Catches: a chart menu that does not open on the selected chart, a type / range / title edit that is not an undo
		// step or is not in the saved part, a range edit that keeps series outside the new range, a row inserted inside
		// the source range that leaves the series on the old rows (or drops one), and an undo that does not put each
		// change back exactly.
		fn: async (page) => {
			await selectRange(page, 0, 0, 3, 5, 'A1:D6');
			await insertChart(page, 'Column');
			await waitCharts(page, 1);
			const first = await waitSaved(page, 'inserted', (x) => x.includes('<c:barDir val="col"/>') && /\$D\$6/.test(x));
			const sheet = refsOf(first)[0].split('!')[0];

			// Type: Column -> Line.
			await chartMenu(page);
			await pick(page, 'Change to Line Chart');
			const line = await waitSaved(page, 'line', (x) => x.includes('<c:lineChart>') && !x.includes('<c:barChart>'));
			if (refsOf(line).join() !== refsOf(first).join()) return 'a type change altered the series ranges';

			// Range: A1:D6 -> A1:C6 drops the third series.
			await chartMenu(page);
			await pick(page, 'Select Data…');
			await answer(page, 'chart-range-input', 'A1:C6');
			const narrowed = await waitSaved(page, 'range', (x) => !/\$D\$/.test(x));
			if (refsOf(narrowed).some((f) => f.includes('$D$'))) return `a series still reads column D: ${refsOf(narrowed).join()}`;
			const seriesBefore = (narrowed.match(/<c:ser>/g) || []).length;

			// Title.
			await chartMenu(page);
			await pick(page, 'Edit Title…');
			await answer(page, 'chart-title-input', 'Quarterly');
			await waitSaved(page, 'title', (x) => x.includes('<a:t>Quarterly</a:t>'));

			// A range that is not one is refused with its code, and the chart is unchanged.
			await chartMenu(page);
			await pick(page, 'Select Data…');
			await answer(page, 'chart-range-input', 'nope');
			await page.waitForFunction(() => window.__errors.some((e) => e.code === 'chart_bad_range'), null, { timeout: TIMEOUT, polling: 'raf' });
			if (refsOf(chartPart(await saved(page))).join() !== refsOf(narrowed).join()) return 'a refused range changed the chart';

			// A row inserted inside the source range (before row 3): every series covers one more row, 1..7.
			await inEl(page, 'xlsx', async (el) => {
				await el.document.applyEdit(JSON.stringify({ command: 'insertRows', sheet: 0, at: 2, count: 1 }));
				el._tick();
			});
			const grown = await waitSaved(page, 'insert row', (x) => /\$B\$1:\$B\$7/.test(x));
			const f = refsOf(grown);
			if (!f.includes(`${sheet}!$B$1:$B$7`) || !f.includes(`${sheet}!$C$1:$C$7`)) return `values did not expand to row 7: ${f.join()}`;
			if (!f.includes(`${sheet}!$A$1:$A$7`)) return `the categories did not expand to row 7: ${f.join()}`;
			if ((grown.match(/<c:ser>/g) || []).length !== seriesBefore) return 'a series was dropped by the row insert';
			const [after] = await charts(page);
			if (!after.svg) return 'the chart did not paint after the row insert';

			// Undo: the row, then the refused range left nothing to undo, so the title, the range, the type.
			await undo(page);
			await waitSaved(page, 'undo row', (x) => /\$B\$1:\$B\$6/.test(x) && !/\$B\$1:\$B\$7/.test(x));
			await undo(page);
			await waitSaved(page, 'undo title', (x) => !x.includes('Quarterly'));
			await undo(page);
			const wide = await waitSaved(page, 'undo range', (x) => /\$D\$6/.test(x));
			if (refsOf(wide).join() !== refsOf(first).join()) return 'undoing the range did not restore the series exactly';
			await undo(page);
			await waitSaved(page, 'undo type', (x) => x.includes('<c:barDir val="col"/>') && !x.includes('<c:lineChart>'));
			return null;
		},
	},
	{
		id: 'xlsx.chart-from-the-file-selects-moves-retitles-and-deletes',
		// Catches: a click on a chart that came with the file selecting the cell behind it, a drag that is lost on save, a menu
		// or a Delete key that does nothing for it, and an undo that does not bring it back.
		fn: async (page) => {
			const bytes = readFileSync(join(HERE, '../../fixtures/real/xlsx/poi-DataTableCities.xlsx'));
			await inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a).buffer, 'cities.xlsx'); }, [...bytes]);
			await waitCharts(page, 1);
			const [c] = await charts(page);
			const [x, y] = [c.x + c.w / 2, c.y + c.h / 3];
			await page.mouse.click(x, y);
			await step('the chart is selected', waitFor(page, (el, sr) => sr.querySelectorAll('.xg-chart.xg-obj-sel .xg-grip').length === 8));
			await step('Chart Design is offered', page.getByRole('tab', { name: 'Chart Design', exact: true }).waitFor({ timeout: TIMEOUT }));
			await page.mouse.move(x, y);
			await page.mouse.down();
			await page.mouse.move(x + 60, y + 25, { steps: 4 });
			await page.mouse.up();
			// A drag reaches the model on the frame after the release.
			const drawingOf = (z) => zipEntries(z)['xl/drawings/drawing1.xml']().toString('utf8');
			const moved = async (want) => {
				const end = Date.now() + TIMEOUT;
				do {
					if ((drawingOf(await saved(page)) !== drawingOf(bytes)) === want) return true;
					await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
				} while (Date.now() < end);
				return false;
			};
			if (!(await moved(true))) return 'the drag is not in the saved file';
			await chartMenu(page);
			await pick(page, 'Edit Title…');
			await answer(page, 'chart-title-input', 'Where they are');
			await waitSaved(page, 'title', (t) => t.includes('<a:t>Where they are</a:t>') && t.includes('<c:max val="180"/>'));
			await page.keyboard.press('Delete');
			await waitCharts(page, 0);
			if (chartPart(await saved(page))) return 'the deleted chart is still in the saved file';
			await undo(page);
			await waitCharts(page, 1);
			await undo(page);
			await undo(page);
			await waitSaved(page, 'undo title', (t) => !t.includes('Where they are'));
			if (!(await moved(false))) return 'undo left the chart where it was dragged';
			return null;
		},
	},
];

export async function runXlsxChartEditChecks(browserNames) {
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
	const summary = `xlsx chart edit: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxChartEditChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
