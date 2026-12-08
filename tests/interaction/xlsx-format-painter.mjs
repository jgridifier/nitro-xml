// SPDX-License-Identifier: MIT
/**
 * xlsx Format Painter (#589): Home > Clipboard copies the cell style of the selection and paints it, tiled like Excel,
 * over the next click or drag; click paints once, double-click stays on until Esc or a second click, Ctrl+Shift+C /
 * Ctrl+Shift+V copy and paste formatting, whole rows and columns carry their height and width, a paint that would cut a
 * merged range in two is refused with a message, and each paint is one undo step. Real mouse and keyboard against the
 * xlsx demo (Chromium by default). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/xlsx-format-painter.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const BUTTON = 'ribbon-command-home.format-painter';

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
	await waitFor(page, (el, sr) => el.document && !el.document._eR && sr.querySelector('.xg-c') && sr.querySelectorAll('.xg-hdr-col .xg-hd').length > 4);
	await page.evaluate(() => {
		window.__errors = [];
		// Count finished chrome commands, so a test can wait for a keyboard shortcut's command to land.
		window.__done = {};
		const el = document.querySelector('nitro-xlsx');
		const act = el.shellAction.bind(el);
		el.shellAction = (op, arg) => {
			const p = act(op, arg);
			if (op === 'cmd') {
				const note = () => { window.__done[arg] = (window.__done[arg] || 0) + 1; };
				p.then(note, note);
			}
			return p;
		};
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
};

const RED = { type: 'pattern', pattern: 'solid', fgColor: { rgb: 'FFFF0000' } };
const GREEN = { type: 'pattern', pattern: 'solid', fgColor: { rgb: 'FF00B050' } };

/** A host edit (the public `applyEdit`), resolved once the engine has taken it. */
const edit = (page, spec) => inEl(page, 'xlsx', (el, sr, s) => el.document.applyEdit(JSON.stringify(s)), spec);

const cellEl = (page, col, row) =>
	inEl(page, 'xlsx', (el, sr, [c, r]) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!hc || !hr) return null;
		const a = hc.getBoundingClientRect();
		const b = hr.getBoundingClientRect();
		return { x: a.x + a.width / 2, y: b.y + b.height / 2 };
	}, [col, row]);

/** The cell's painted background, read from the grid at the pixel under its centre. */
const fillAt = (page, col, row) =>
	inEl(page, 'xlsx', (el, sr, [c, r]) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!hc || !hr) return null;
		const a = hc.getBoundingClientRect();
		const b = hr.getBoundingClientRect();
		const cells = sr.elementsFromPoint(a.x + a.width / 2, b.y + b.height / 2).filter((n) => n.classList && n.classList.contains('xg-c'));
		if (!cells.length) return null;
		const bg = cells[0].style.backgroundColor || '';
		return bg.startsWith('var(') ? '' : bg;
	}, [col, row]);

const rgb = { red: 'rgb(255, 0, 0)', green: 'rgb(0, 176, 80)', none: '' };

const waitFill = (page, col, row, want) =>
	step(`cell ${String.fromCharCode(65 + col)}${row + 1} fill ${want || 'none'}`, waitFor(page, (el, sr, a) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === a.c);
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === a.r);
		if (!hc || !hr) return false;
		const p = hc.getBoundingClientRect();
		const q = hr.getBoundingClientRect();
		const cell = sr.elementsFromPoint(p.x + p.width / 2, q.y + q.height / 2).find((n) => n.classList && n.classList.contains('xg-c'));
		return cell && (cell.style.backgroundColor || '') === a.want;
	}, { c: col, r: row, want }));

const selectRange = async (page, c0, r0, c1, r1, ref) => {
	const a = await cellEl(page, c0, r0);
	const b = await cellEl(page, c1, r1);
	await page.mouse.move(a.x, a.y);
	await page.mouse.down();
	await page.mouse.move((a.x + b.x) / 2, (a.y + b.y) / 2, { steps: 2 });
	await page.mouse.move(b.x, b.y, { steps: 2 });
	await page.mouse.up();
	await waitSelection(page, ref);
};

const waitSelection = (page, ref) =>
	pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` });

/** The click that picked a cell has put the focus back in the document (keys go there). */
const waitFocus = (page) =>
	step('focus in the document', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const a = document.activeElement;
		return !!a && (a === el || el.contains(a) || (el._v && el._v.contains(a)));
	}, null, { timeout: TIMEOUT, polling: 'raf' }));

const clickCell = async (page, col, row, ref) => {
	const p = await cellEl(page, col, row);
	await page.mouse.click(p.x, p.y);
	await waitSelection(page, ref);
	await waitFocus(page);
};

/** The brush state as the person sees it: the button's aria-pressed and the viewer's brush cursor. */
const brush = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const b = document.querySelector('[data-testid="ribbon-command-home.format-painter"]');
		const cell = sr.querySelector('.xg-c');
		return { pressed: b && b.getAttribute('aria-pressed'), mode: el.getAttribute('data-painter'), cursor: cell ? getComputedStyle(cell).cursor : '' };
	});
const waitBrush = (page, pressed) =>
	step(`brush ${pressed ? 'armed' : 'off'}`, page.waitForFunction(
		(want) => document.querySelector('[data-testid="ribbon-command-home.format-painter"]')?.getAttribute('aria-pressed') === want,
		String(pressed),
		{ timeout: TIMEOUT, polling: 'raf' },
	));

const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const text = (z, name) => (z[name] ? z[name]().toString('utf8') : null);
/** The `<xf>` a saved cell uses, with its fill resolved, or null when the cell has no style. */
const xfOf = (z, ref) => {
	const sheet = text(z, 'xl/worksheets/sheet1.xml');
	const styles = text(z, 'xl/styles.xml');
	const cell = new RegExp(`<c r="${ref}"([^>]*?)/?>`).exec(sheet);
	if (!cell) return null;
	const s = /\bs="(\d+)"/.exec(cell[1]);
	if (!s) return null;
	const xfs = [...(/<cellXfs[^>]*>([\s\S]*?)<\/cellXfs>/.exec(styles)?.[1] ?? '').matchAll(/<xf\b[^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g)].map((m) => m[0]);
	const xf = xfs[+s[1]];
	const fillId = /fillId="(\d+)"/.exec(xf ?? '');
	const fills = [...(/<fills[^>]*>([\s\S]*?)<\/fills>/.exec(styles)?.[1] ?? '').matchAll(/<fill>[\s\S]*?<\/fill>/g)].map((m) => m[0]);
	return `${xf} ${fillId ? fills[+fillId[1]] : ''}`;
};
const colourOf = (xf) => (xf && xf.includes('FFFF0000') ? 'red' : xf && xf.includes('FF00B050') ? 'green' : 'none');

/** A12 red, B13 green, A13 and B12 left plain: a 2x2 block with a pattern to tile. */
const makeSource = async (page) => {
	await edit(page, { command: 'applyStyle', sheet: 0, range: 'A12', patch: { fill: RED } });
	await edit(page, { command: 'applyStyle', sheet: 0, range: 'B13', patch: { fill: GREEN } });
	await waitFill(page, 0, 11, rgb.red);
	await waitFill(page, 1, 12, rgb.green);
};

const errors = (page) => page.evaluate(() => window.__errors.slice());
const message = (page) =>
	page.evaluate(() => {
		const m = document.querySelector('[data-testid="painter-message"]');
		return m && !m.hidden ? m.textContent : null;
	});
const waitMessage = (page, re) =>
	step(`message ${re}`, page.waitForFunction(
		(source) => {
			const m = document.querySelector('[data-testid="painter-message"]');
			return !!m && !m.hidden && new RegExp(source, 'i').test(m.textContent);
		},
		re.source,
		{ timeout: TIMEOUT, polling: 'raf' },
	));

const CHECKS = [
	{
		id: 'xlsx.paint-once-tiles-the-block-and-is-one-undo-step',
		// Catches: a 2x2 source painted onto 4x4 not repeating (or painting one block), the brush staying on after one
		// paint, a second click painting again, a missing brush cursor or aria-pressed, the button pressed with
		// nothing copied, and a paint that needs more than one Undo.
		fn: async (page) => {
			await makeSource(page);
			await selectRange(page, 0, 11, 1, 12, 'A12:B13');
			await page.getByTestId(BUTTON).locator('visible=true').click();
			await waitBrush(page, true);
			const armed = await brush(page);
			if (armed.mode !== 'once') return `armed mode is ${armed.mode}, want once`;
			if (!armed.cursor.includes('url(')) return `armed cursor is ${armed.cursor}, want the brush image`;
			await selectRange(page, 3, 14, 6, 17, 'D15:G18');
			await waitBrush(page, false);
			if ((await brush(page)).mode !== null) return 'the brush mode attribute stayed after one paint';
			// Tile: (row, col) takes the source cell at (row-14, col-3) mod 2.
			for (const [c, r, want] of [[3, 14, 'red'], [4, 14, 'none'], [5, 14, 'red'], [3, 15, 'none'], [4, 15, 'green'], [6, 15, 'green'], [3, 16, 'red'], [6, 17, 'green']]) {
				await waitFill(page, c, r, rgb[want]);
			}
			const z = zipEntries(await saved(page));
			for (const [ref, want] of [['D15', 'red'], ['E16', 'green'], ['F17', 'red'], ['G18', 'green'], ['E15', 'none']]) {
				const got = colourOf(xfOf(z, ref));
				if (got !== want) return `saved ${ref} is ${got}, want ${want}`;
			}
			// One click on the cell after the paint paints nothing: the brush was spent.
			await clickCell(page, 9, 20, 'J21');
			if ((await fillAt(page, 9, 20)) !== rgb.none) return 'a second click painted after a single paint';
			// One Undo takes the whole 4x4 paint back.
			await page.keyboard.press('Control+z');
			for (const [c, r] of [[3, 14], [4, 15], [5, 16], [6, 17]]) await waitFill(page, c, r, rgb.none);
			if ((await fillAt(page, 0, 11)) !== rgb.red) return 'Undo took back more than the paint (the source lost its fill)';
			return null;
		},
	},
	{
		id: 'xlsx.double-click-sticks-until-escape-or-second-click',
		// Catches: a double-click that paints once and stops, Esc leaving the brush armed or the focus on the ribbon,
		// the button not cancelling the brush, and a paint after the brush is off.
		fn: async (page) => {
			await makeSource(page);
			await clickCell(page, 0, 11, 'A12');
			await page.getByTestId(BUTTON).locator('visible=true').dblclick();
			await waitFor(page, (el) => el.getAttribute('data-painter') === 'sticky');
			await clickCell(page, 4, 14, 'E15');
			await waitFill(page, 4, 14, rgb.red);
			await clickCell(page, 6, 16, 'G17');
			await waitFill(page, 6, 16, rgb.red);
			if ((await brush(page)).pressed !== 'true') return 'the sticky brush turned off after a paint';
			await page.keyboard.press('Escape');
			await waitBrush(page, false);
			const focused = await page.evaluate(() => document.activeElement === document.querySelector('nitro-xlsx'));
			if (!focused) return 'Esc left the focus outside the document';
			await clickCell(page, 8, 14, 'I15');
			if ((await fillAt(page, 8, 14)) !== rgb.none) return 'a click painted after Esc';
			// The button again: armed, then cancelled by a second press.
			await clickCell(page, 0, 11, 'A12');
			await page.getByTestId(BUTTON).locator('visible=true').dblclick();
			await waitFor(page, (el) => el.getAttribute('data-painter') === 'sticky');
			await page.getByTestId(BUTTON).locator('visible=true').click();
			await waitBrush(page, false);
			await clickCell(page, 8, 16, 'I17');
			if ((await fillAt(page, 8, 16)) !== rgb.none) return 'a click painted after the button cancelled the brush';
			return null;
		},
	},
	{
		id: 'xlsx.ctrl-shift-c-v-copy-and-paste-formatting',
		// Catches: Ctrl+Shift+C / Ctrl+Shift+V not wired (or arming the brush), pasting onto a different range than the
		// selection, and Ctrl+Shift+V with nothing copied failing silently instead of saying so.
		fn: async (page) => {
			await makeSource(page);
			await clickCell(page, 4, 14, 'E15');
			await page.keyboard.press('Control+Shift+V');
			await waitMessage(page, /copy formatting first/i);
			const errs = await errors(page);
			if (!errs.some((e) => e.code === 'painter_nothing_copied')) return `no painter_nothing_copied error event: ${JSON.stringify(errs)}`;
			await clickCell(page, 0, 11, 'A12');
			await page.keyboard.press('Control+Shift+C');
			await step('copy command finished', page.waitForFunction(() => window.__done['home.format-copy'] >= 1, null, { timeout: TIMEOUT, polling: 'raf' }).catch(async (e) => { throw new Error(e.message.split('\n')[0] + ' ' + JSON.stringify(await page.evaluate(() => ({ done: window.__done, active: document.activeElement && document.activeElement.localName, errs: window.__errors })))); }));
			await clickCell(page, 4, 14, 'E15');
			if ((await fillAt(page, 4, 14)) === rgb.red) return `copying formatting painted by itself: ${await fillAt(page, 4, 14)} ${JSON.stringify(await brush(page))}`;
			await page.keyboard.press('Control+Shift+V');
			await waitFill(page, 4, 14, rgb.red);
			if ((await brush(page)).pressed === 'true') return 'Ctrl+Shift+C armed the brush';
			await selectRange(page, 6, 14, 7, 15, 'G15:H16');
			await page.keyboard.press('Control+Shift+V');
			await waitFill(page, 6, 14, rgb.red);
			return null;
		},
	},
	{
		id: 'xlsx.whole-rows-and-columns-carry-height-and-width',
		// Catches: row heights and column widths dropped when whole rows or columns are painted, a whole-row source
		// painted onto cells, and a stale target cell keeping its old fill under the new row format.
		fn: async (page) => {
			await edit(page, { command: 'setRowHeight', sheet: 0, rows: [11], height: 40 });
			await edit(page, { command: 'setColumnWidth', sheet: 0, cols: [11], width: 24 });
			const rowHeader = async (n) => inEl(page, 'xlsx', (el, sr, i) => {
				const h = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === i);
				if (!h) return null;
				const r = h.getBoundingClientRect();
				return { x: r.x + r.width / 2, y: r.y + r.height / 2, h: r.height };
			}, n);
			const colHeader = async (n) => inEl(page, 'xlsx', (el, sr, i) => {
				const h = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === i);
				if (!h) return null;
				const r = h.getBoundingClientRect();
				return { x: r.x + r.width / 2, y: r.y + r.height / 2, w: r.width };
			}, n);
			await step('row 12 is tall', waitFor(page, (el, sr) => {
				const h = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === 11);
				return h && h.getBoundingClientRect().height > 30;
			}));
			const tall = (await rowHeader(11)).h;
			const plain = (await rowHeader(13)).h;
			if (!(tall > plain + 10)) return `row 12 (${tall}px) is not taller than row 14 (${plain}px)`;
			let p = await rowHeader(11);
			await page.mouse.click(p.x, p.y);
			await waitSelection(page, '12:12');
			await page.getByTestId(BUTTON).locator('visible=true').click();
			await waitBrush(page, true);
			p = await rowHeader(13);
			await page.mouse.click(p.x, p.y);
			await waitBrush(page, false);
			await step('row 14 takes the height', waitFor(page, (el, sr, min) => {
				const h = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === 13);
				return h && h.getBoundingClientRect().height > min;
			}, plain + 10));
			let z = zipEntries(await saved(page));
			const sheet = text(z, 'xl/worksheets/sheet1.xml');
			const row14 = /<row r="14"[^>]*>/.exec(sheet)?.[0] ?? '';
			if (!/ht="40"/.test(row14) || !/customHeight="1"/.test(row14)) return `saved row 14 lacks the copied height: ${row14}`;
			// Columns: L is 24 wide; paint it onto N.
			p = await colHeader(11);
			await page.mouse.click(p.x, p.y);
			await waitSelection(page, 'L:L');
			await page.getByTestId(BUTTON).locator('visible=true').click();
			await waitBrush(page, true);
			p = await colHeader(13);
			await page.mouse.click(p.x, p.y);
			await waitBrush(page, false);
			await step('column N takes the width', waitFor(page, (el, sr) => {
				const h = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === 13);
				return h && h.getBoundingClientRect().width > 100;
			}));
			z = zipEntries(await saved(page));
			const cols = text(z, 'xl/worksheets/sheet1.xml').match(/<col [^>]*>/g) ?? [];
			const n = cols.find((c) => /min="14"/.test(c));
			if (!n || !/width="24/.test(n)) return `saved column N lacks the copied width: ${cols.join('')} msg=${await message(page)} errs=${JSON.stringify(await errors(page))}`;
			// A row source onto cells is refused, and says so.
			p = await rowHeader(11);
			await page.mouse.click(p.x, p.y);
			await waitSelection(page, '12:12');
			await page.getByTestId(BUTTON).locator('visible=true').click();
			await waitBrush(page, true);
			await clickCell(page, 2, 20, 'C21');
			await waitMessage(page, /whole rows/i);
			if (!(await errors(page)).some((e) => e.code === 'painter_shape_mismatch')) return 'no painter_shape_mismatch error event';
			return null;
		},
	},
	{
		id: 'xlsx.paint-over-part-of-a-merge-is-refused',
		// Catches: a paint that cuts a merged range in two or paints half of it, a refusal with no message or no coded
		// error event, a refused paint that still changes cells or takes an undo step, and the brush staying armed.
		fn: async (page) => {
			await makeSource(page);
			await edit(page, { command: 'mergeCells', sheet: 0, range: 'D15:E16', confirm: true });
			await selectRange(page, 0, 11, 1, 12, 'A12:B13');
			await page.getByTestId(BUTTON).locator('visible=true').click();
			await waitBrush(page, true);
			const before = colourOf(xfOf(zipEntries(await saved(page)), 'C15'));
			// A single cell takes the copied block's size (2x2): C15:D16 would cut the merge D15:E16.
			await clickCell(page, 2, 14, 'C15');
			await waitMessage(page, /merged/i);
			if (!(await errors(page)).some((e) => e.code === 'painter_merge_overlap')) return 'no painter_merge_overlap error event';
			await waitBrush(page, false);
			if ((await fillAt(page, 2, 14)) !== rgb.none || (await fillAt(page, 3, 14)) !== rgb.none) return `a refused paint still changed cells: ${await fillAt(page, 2, 14)} | ${await fillAt(page, 3, 14)}`;
			const z = zipEntries(await saved(page));
			if (colourOf(xfOf(z, 'C15')) !== before) return 'the refused paint reached the saved file';
			// The refusal took no undo step: one Undo takes back the merge (the last real edit).
			if (!/<mergeCell ref="D15:E16"/.test(text(z, 'xl/worksheets/sheet1.xml'))) return 'the merge is missing before Undo';
			const cellWidth = (c, r) => waitFor(page, (el, sr, a) => {
				const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === a.c);
				const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === a.r);
				const p = hc.getBoundingClientRect();
				const q = hr.getBoundingClientRect();
				const cell = sr.elementsFromPoint(p.x + 5, q.y + 5).find((n) => n.classList && n.classList.contains('xg-c'));
				return cell ? cell.getBoundingClientRect().width : false;
			}, { c, r });
			if ((await cellWidth(3, 14)) < 100) return 'the merge is not wide before Undo';
			await page.keyboard.press('Control+z');
			await step('undo removes the merge', waitFor(page, (el, sr) => {
				const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === 3);
				const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === 14);
				const p = hc.getBoundingClientRect();
				const q = hr.getBoundingClientRect();
				const cell = sr.elementsFromPoint(p.x + 5, q.y + 5).find((n) => n.classList && n.classList.contains('xg-c'));
				return cell && cell.getBoundingClientRect().width < 100;
			}));
			// Redo brings the merge back; painting the whole merge is fine.
			await page.keyboard.press('Control+y');
			await step('redo restores the merge', waitFor(page, (el, sr) => {
				const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === 3);
				const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === 14);
				const p = hc.getBoundingClientRect();
				const q = hr.getBoundingClientRect();
				const cell = sr.elementsFromPoint(p.x + 5, q.y + 5).find((n) => n.classList && n.classList.contains('xg-c'));
				return cell && cell.getBoundingClientRect().width > 100;
			}));
			await clickCell(page, 0, 11, 'A12');
			await page.getByTestId(BUTTON).locator('visible=true').click();
			await waitBrush(page, true);
			const m = await cellEl(page, 3, 14);
			await page.mouse.click(m.x, m.y);
			await waitBrush(page, false);
			await waitFill(page, 3, 14, rgb.red);
			return null;
		},
	},
];

export async function runXlsxFormatPainterChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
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
	const summary = `xlsx format painter: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFormatPainterChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
