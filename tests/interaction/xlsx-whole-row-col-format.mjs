// SPDX-License-Identifier: MIT
/**
 * xlsx whole rows and columns format through row and column styles (#1114), like Excel: select column B, press Ctrl+B,
 * type into an empty B10 and it is bold; fill a whole row and the empty cells in it paint; one Undo takes either back;
 * the saved file carries `<col style>` and `<row s customFormat>`. Real mouse and keyboard against the xlsx demo
 * (Chromium by default). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/xlsx-whole-row-col-format.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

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
	await waitFor(page, (el, sr) => el.document && !el.document._eR && sr.querySelector('.xg-c') && sr.querySelectorAll('.xg-hdr-col .xg-hd').length > 4);
	await page.evaluate(() => {
		window.__errors = [];
		// Count finished chrome commands, so a keyboard shortcut's command can be waited for before the next click.
		window.__done = {};
		const shell = document.querySelector('nitro-xlsx');
		const act = shell.shellAction.bind(shell);
		shell.shellAction = (op, arg) => {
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

const headerPoint = (page, axis, index) =>
	inEl(page, 'xlsx', (el, sr, [ax, i]) => {
		const h = [...sr.querySelectorAll(`.xg-hdr-${ax} .xg-hd`)].find((x) => +x.dataset.index === i);
		if (!h) return null;
		const r = h.getBoundingClientRect();
		return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
	}, [axis, index]);

const cellPoint = async (page, col, row) => {
	const c = await headerPoint(page, 'col', col);
	const r = await headerPoint(page, 'row', row);
	return c && r ? { x: c.x, y: r.y } : null;
};

/** The painted cell under the centre of (col, row): its text, text weight and background. */
const cellAt = (page, col, row) =>
	inEl(page, 'xlsx', (el, sr, [c, r]) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!hc || !hr) return null;
		const a = hc.getBoundingClientRect();
		const b = hr.getBoundingClientRect();
		const cell = sr.elementsFromPoint(a.x + a.width / 2, b.y + b.height / 2).find((n) => n.classList && n.classList.contains('xg-c'));
		if (!cell) return null;
		const tx = cell.querySelector('.xg-tx') || cell;
		const bg = cell.style.backgroundColor || '';
		return { text: (cell.textContent || '').trim(), weight: +getComputedStyle(tx).fontWeight, bg: bg.startsWith('var(') ? '' : bg };
	}, [col, row]);

/** Poll until the painted cell at (col, row) satisfies `ok`; a miss says what was last painted. */
const waitCell = (page, col, row, label, ok) =>
	step(label, pollUntil(page, ([c, r]) => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!hc || !hr) return null;
		const a = hc.getBoundingClientRect();
		const b = hr.getBoundingClientRect();
		const cell = sr.elementsFromPoint(a.x + a.width / 2, b.y + b.height / 2).find((n) => n.classList && n.classList.contains('xg-c'));
		if (!cell) return null;
		const tx = cell.querySelector('.xg-tx') || cell;
		const bg = cell.style.backgroundColor || '';
		return { text: (cell.textContent || '').trim(), weight: +getComputedStyle(tx).fontWeight, bg: bg.startsWith('var(') ? '' : bg };
	}, [col, row], (v) => !!v && ok(v), { timeout: TIMEOUT, label }));

const waitSelection = (page, ref) =>
	pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` });

/** The click that picked a cell has put the focus back in the document (keys go there). */
const waitFocus = (page) =>
	step('focus in the document', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const a = document.activeElement;
		return !!a && (a === el || el.contains(a) || (el._v && el._v.contains(a)));
	}, null, { timeout: TIMEOUT, polling: 'raf' }));

const clickHeader = async (page, axis, index, ref) => {
	const p = await headerPoint(page, axis, index);
	await page.mouse.click(p.x, p.y);
	await waitSelection(page, ref);
	await waitFocus(page);
};

const clickCell = async (page, col, row, ref) => {
	const p = await cellPoint(page, col, row);
	await page.mouse.click(p.x, p.y);
	await waitSelection(page, ref);
	await waitFocus(page);
};

const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const text = (z, name) => (z[name] ? z[name]().toString('utf8') : null);
const xfs = (z) => [...(/<cellXfs[^>]*>([\s\S]*?)<\/cellXfs>/.exec(text(z, 'xl/styles.xml'))?.[1] ?? '').matchAll(/<xf\b[^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g)].map((m) => m[0]);
const fonts = (z) => [...(/<fonts[^>]*>([\s\S]*?)<\/fonts>/.exec(text(z, 'xl/styles.xml'))?.[1] ?? '').matchAll(/<font>[\s\S]*?<\/font>/g)].map((m) => m[0]);
const fills = (z) => [...(/<fills[^>]*>([\s\S]*?)<\/fills>/.exec(text(z, 'xl/styles.xml'))?.[1] ?? '').matchAll(/<fill>[\s\S]*?<\/fill>/g)].map((m) => m[0]);
const attr = (tag, name) => new RegExp(`\\b${name}="(\\d+)"`).exec(tag ?? '')?.[1];
const isBold = (z, styleId) => {
	const xf = xfs(z)[+styleId];
	return !!xf && /<b\b/.test(fonts(z)[+attr(xf, 'fontId')] ?? '');
};
const hasFill = (z, styleId) => {
	const xf = xfs(z)[+styleId];
	return !!xf && /patternType="solid"/.test(fills(z)[+attr(xf, 'fillId')] ?? '');
};

/** Resolve once `n` runs of chrome command `id` have finished. */
const waitDone = (page, id, n) =>
	step(`command ${id} finished`, page.waitForFunction(([c, k]) => window.__done[c] >= k, [id, n], { timeout: TIMEOUT, polling: 'raf' }));

const errors = (page) => page.evaluate(() => window.__errors.slice());

const CHECKS = [
	{
		id: 'xlsx.column-bold-reaches-existing-empty-and-later-typed-cells',
		// Catches: Ctrl+B on a whole column restyling only the active cell (or refusing), leaving an empty cell in the column
		// plain so text typed into it later is not bold, a column style missing from the saved file, and a format that
		// needs more than one Undo.
		fn: async (page) => {
			// The demo sheet holds data in A1:T50: column V is empty all the way down.
			await clickHeader(page, 'col', 21, 'V:V');
			await page.keyboard.press('Control+b');
			await waitDone(page, 'home.bold', 1);
			await clickCell(page, 21, 9, 'V10');
			await page.keyboard.type('hello');
			await page.keyboard.press('Enter');
			await waitCell(page, 21, 9, 'V10 shows the typed text in bold', (c) => c.text === 'hello' && c.weight >= 600);
			// Column B holds data: its stored cells take the format too, and column C stays plain.
			await clickHeader(page, 'col', 1, 'B:B');
			await page.keyboard.press('Control+b');
			await waitDone(page, 'home.bold', 2);
			await waitCell(page, 1, 1, 'B2 (stored) turns bold', (c) => c.weight >= 600);
			if ((await cellAt(page, 2, 1)).weight >= 600) return 'C2 outside the column turned bold';
			const z = zipEntries(await saved(page));
			const sheet = text(z, 'xl/worksheets/sheet1.xml');
			for (const n of [2, 22]) {
				const col = (sheet.match(/<col [^>]*>/g) ?? []).find((c) => new RegExp(`min="${n}"`).test(c) && new RegExp(`max="${n}"`).test(c));
				if (!col || attr(col, 'style') === undefined || !isBold(z, attr(col, 'style'))) return `saved column ${n} has no bold style: ${(sheet.match(/<cols>[\s\S]*?<\/cols>/) ?? [''])[0]}`;
			}
			const v10 = /<c r="V10"[^>]*>/.exec(sheet)?.[0];
			if (!v10 || !isBold(z, attr(v10, 's'))) return `saved V10 is not bold: ${v10}`;
			const c2 = /<c r="C2"[^>]*>/.exec(sheet)?.[0];
			if (c2 && attr(c2, 's') !== undefined && isBold(z, attr(c2, 's'))) return `saved C2 is bold: ${c2}`;
			// One Undo takes the column B format back (the last edit), whole.
			await page.keyboard.press('Control+z');
			await waitCell(page, 1, 1, 'B2 plain again after one Undo', (c) => c.weight < 600);
			const errs = await errors(page);
			if (errs.length) return `errors raised: ${JSON.stringify(errs)}`;
			return null;
		},
	},
	{
		id: 'xlsx.row-fill-paints-empty-cells-and-is-one-undo-step',
		// Catches: a row fill painting only the cells that hold data (empty cells in the row stay white), the fill missing
		// from `<row s customFormat>` in the saved file, and a fill that needs more than one Undo.
		fn: async (page) => {
			await clickHeader(page, 'row', 4, '5:5');
			await page.getByTestId('ribbon-command-home.fill-color').locator('visible=true').click();
			// Row 5 holds data in A..T; far to the right and in row 6 nothing is stored.
			await waitCell(page, 0, 4, 'A5 (stored) is filled', (c) => c.bg !== '');
			const far = 24;
			await waitCell(page, far, 4, `empty ${far}:5 is filled`, (c) => c.bg !== '');
			const below = await cellAt(page, far, 5);
			// An unstyled empty cell paints no element at all.
			if (below && below.bg !== '') return `row 6 was filled too (${below.bg})`;
			const z = zipEntries(await saved(page));
			const row = (text(z, 'xl/worksheets/sheet1.xml').match(/<row [^>]*>/g) ?? []).find((r) => /\br="5"/.test(r));
			if (!row || !/customFormat="1"/.test(row) || !hasFill(z, attr(row, 's'))) return `saved row 5 carries no filled row style: ${row}`;
			await page.keyboard.press('Control+z');
			await waitCell(page, 0, 4, 'A5 is plain after one Undo', (c) => c.bg === '');
			if ((await cellAt(page, far, 4))?.bg) return 'the empty cell in the row kept its fill after one Undo';
			const errs = await errors(page);
			if (errs.length) return `errors raised: ${JSON.stringify(errs)}`;
			return null;
		},
	},
];

export async function runXlsxWholeRowColFormatChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1920, height: 1000 } });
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
	const summary = `xlsx whole row/column format: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxWholeRowColFormatChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
