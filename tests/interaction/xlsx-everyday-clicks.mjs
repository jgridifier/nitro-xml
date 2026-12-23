// SPDX-License-Identifier: MIT
/**
 * xlsx everyday mouse use on the built xlsx-full demo (Chromium by default), driven only by real mouse and keyboard
 * events (`page.mouse.move/down/up` at element box coordinates, never `element.click()` or a dispatched event): the
 * clicks, header selections and drags after a row or column is hidden land on what is drawn (#1187).
 * Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-everyday-clicks.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

/** One sheet: a header row (Item, Qty, Total, Note) over nine rows of `r<n>`, 10n, 100n, `n<n>`. */
const workbook = () => {
	const text = (ref, s) => `<c r="${ref}" t="inlineStr"><is><t>${s}</t></is></c>`;
	const rows = [`<row r="1">${text('A1', 'Item')}${text('B1', 'Qty')}${text('C1', 'Total')}${text('D1', 'Note')}</row>`];
	for (let r = 2; r <= 10; r++) {
		rows.push(`<row r="${r}">${text(`A${r}`, `r${r}`)}<c r="B${r}"><v>${r * 10}</v></c><c r="C${r}"><v>${r * 100}</v></c>${text(`D${r}`, `n${r}`)}</row>`);
	}
	const sheet = `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData></worksheet>`;
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', sheet],
	]);
};

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

/** The demo with this test's workbook open, an editor. */
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('editor is up', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.xfb-name') && el._nxCtxMenu && el._nxGridSel);
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'clicks.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', page.waitForFunction(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		return [...sr.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim()).join() === 'Data' && !!sr.querySelector('[data-testid="cell-D10"]')
			// The "Opening…" skeleton covers the grid and takes every pointer event until the load is done.
			&& !sr.querySelector('.sk[data-state="loading"]');
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
};

/** Box of the drawn header of row or column `index` (0-based), null when none is drawn (hidden). */
const headerBox = (page, kind, index) =>
	page.evaluate(([k, i]) => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const h = [...sr.querySelectorAll(k === 'col' ? '.xg-hdr-col .xg-hd' : '.xg-hdr-row .xg-hd')].find((x) => Number(x.dataset.index) === i);
		if (!h) return null;
		const r = h.getBoundingClientRect();
		return { x: r.x, y: r.y, width: r.width, height: r.height };
	}, [kind, index]);
const mid = (b) => ({ x: b.x + b.width / 2, y: b.y + b.height / 2 });
const need = (b, what) => {
	if (!b) throw new Error(`${what} is not drawn`);
	return mid(b);
};
/** Where the cell at column `col`, row `row` is drawn: under its column header, beside its row header. */
const cellPoint = async (page, col, row) => {
	const c = need(await headerBox(page, 'col', col), `column ${col} header`);
	const r = need(await headerBox(page, 'row', row), `row ${row} header`);
	return { x: c.x, y: r.y };
};

/** A real left press and release at `p` (Shift held when asked), pointer moved there first. */
const press = async (page, p, { shift = false } = {}) => {
	if (shift) await page.keyboard.down('Shift');
	await page.mouse.move(p.x, p.y);
	await page.mouse.down();
	await page.mouse.up();
	if (shift) await page.keyboard.up('Shift');
};
const drag = async (page, from, to) => {
	await page.mouse.move(from.x, from.y);
	await page.mouse.down();
	await page.mouse.move(to.x, to.y, { steps: 6 });
	await page.mouse.up();
};

const selection = (page) => inEl(page, 'xlsx', async (el) => (await el.shellAction('ui')).ui.selection);
const waitSelection = (page, want) =>
	pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === want, { timeout: TIMEOUT, label: `selection is ${want}` });
const waitBox = (page, want) =>
	pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name')?.value.trim() ?? null, null, (s) => s === want, { timeout: TIMEOUT, label: `Name Box reads ${want}` });
const waitCell = (page, ref, want) =>
	pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.textContent ?? null, ref, (t) => t === want, { timeout: TIMEOUT, label: `cell ${ref} reads ${want}` });

/** Right-click the header and read the menu: which rows it has and whether each is disabled. */
const headerMenu = async (page, kind, index) => {
	const p = need(await headerBox(page, kind, index), `${kind} ${index} header`);
	await page.mouse.move(p.x, p.y);
	await page.mouse.down({ button: 'right' });
	await page.mouse.up({ button: 'right' });
	return pollUntil(page, () => {
		const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-cx');
		if (!m) return null;
		return [...m.querySelectorAll('[role=menuitem]')].map((b) => {
			const r = b.getBoundingClientRect();
			return { label: b.textContent, disabled: b.getAttribute('aria-disabled') === 'true', x: r.x + r.width / 2, y: r.y + r.height / 2 };
		});
	}, null, (rows) => !!rows && rows.length > 0, { timeout: TIMEOUT, label: `${kind} header menu` });
};
const pickMenu = async (page, rows, label) => {
	const row = rows.find((r) => r.label === label);
	if (!row) throw new Error(`no ${label} in the menu: ${rows.map((r) => r.label)}`);
	await page.mouse.move(row.x, row.y);
	await page.mouse.down();
	await page.mouse.up();
};
const closeMenu = async (page) => {
	await page.keyboard.press('Escape');
	await step('menu closes', pollUntil(page, () => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-cx'), null, (gone) => gone, { timeout: TIMEOUT, label: 'menu closed' }));
};
/** Hide the row or column the header menu is opened on, and wait for it to stop being drawn. */
const hide = async (page, kind, index) => {
	await pickMenu(page, await headerMenu(page, kind, index), 'Hide');
	await step(`${kind} ${index} is hidden`, pollUntil(page, ([k, i]) => ![...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll(k === 'col' ? '.xg-hdr-col .xg-hd' : '.xg-hdr-row .xg-hd')].some((h) => Number(h.dataset.index) === i), [kind, index], (gone) => gone, { timeout: TIMEOUT, label: `${kind} ${index} header gone` }));
};

/** The range shades that show, by layer, and how many of them lie over the open cell editor. */
const shades = (page) =>
	inEl(page, 'xlsx', (el) => {
		const sr = el.shadowRoot;
		const shown = (q) => [...sr.querySelectorAll(q)].filter((x) => getComputedStyle(x).display !== 'none' && x.offsetWidth > 0);
		const edit = sr.querySelector('.xg-edit');
		const e = edit && edit.getBoundingClientRect();
		const hit = (x) => {
			const r = x.getBoundingClientRect();
			return r.left < e.right - 1 && r.right > e.left + 1 && r.top < e.bottom - 1 && r.bottom > e.top + 1;
		};
		return {
			engine: shown('.xg-overlay>.xg-shade').length,
			page: shown('.nx-sel-shade').length,
			// The page's layer lies above the whole grid; the engine's shade is a sibling below the editor.
			over: edit ? shown('.nx-sel-shade').filter(hit).length : null,
			wide: e ? e.width : 0,
		};
	});

const CHECKS = [
	{
		id: 'xlsx.nothing-is-asked-of-the-engine-while-nothing-happens',
		// Catches: a part of the page that asks the engine again on every answer (the outline did), which keeps a laptop busy,
		// holds back the unsaved-changes mark and fails with "document disposed" when the file is closed.
		fn: async (page) => {
			await page.evaluate(() => {
				window.__asked = [];
				const post = Worker.prototype.postMessage;
				Worker.prototype.postMessage = function (m, ...rest) {
					window.__asked.push((m && (m.va || m.op || m.type)) || '?');
					return post.call(this, m, ...rest);
				};
			});
			await press(page, await cellPoint(page, 5, 5));
			await page.keyboard.type('quiet');
			await page.keyboard.press('Enter');
			await step('the cell is in', waitCell(page, 'F6', 'quiet'));
			// Forty frames in a row with no message, once what the edit set off has settled.
			await pollUntil(page, async () => {
				window.__asked.length = 0;
				for (let i = 0; i < 40; i++) await new Promise((r) => requestAnimationFrame(r));
				return window.__asked.slice(0, 5);
			}, null, (seen) => seen.length === 0, { timeout: TIMEOUT, label: 'a quiet page' });
			return null;
		},
	},
	{
		id: 'xlsx.range-shade-is-drawn-once-and-under-the-cell-editor',
		// Catches: a selected range tinted twice, and its grey painted over the text while typing over the range.
		fn: async (page) => {
			await drag(page, await cellPoint(page, 1, 1), await cellPoint(page, 3, 4));
			await waitSelection(page, 'B2:D5');
			await pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				const n = (q) => [...sr.querySelectorAll(q)].filter((x) => getComputedStyle(x).display !== 'none' && x.offsetWidth > 0).length;
				return [n('.xg-overlay>.xg-shade') > 0, n('.nx-sel-shade') > 0];
			}, null, ([a, b]) => a !== b, { timeout: TIMEOUT, label: 'one layer draws the shade' });
			await page.keyboard.type('a text far wider than its cell');
			await step('editor grows', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit')?.offsetWidth ?? 0, null, (w) => w > 120, { timeout: TIMEOUT, label: 'wide editor' }));
			// The page's layer hands over to the engine's with the frame that opens the editor.
			let now = await shades(page);
			for (const end = Date.now() + TIMEOUT; (now.over !== 0 || now.engine === 0) && Date.now() < end; now = await shades(page)) await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
			if (now.over !== 0 || now.engine === 0) return `the shade lies over the text: ${JSON.stringify(now)}`;
			await page.keyboard.press('Escape');
			await step('the range stays selected', waitSelection(page, 'B2:D5'));
			return null;
		},
	},
	{
		id: 'xlsx.hidden-row-clicks-land-on-the-drawn-row',
		// Catches: after a row is hidden, a click on the row drawn below the gap selecting the hidden row (the cell labelled 4
		// opening A3), the "4" header selecting 3:3, Shift-click and drag over the headers selecting the wrong rows, and
		// Unhide staying disabled across the gap.
		fn: async (page) => {
			await hide(page, 'row', 2);
			await press(page, await cellPoint(page, 0, 3));
			await step('the cell labelled row 4 selects A4', waitBox(page, 'A4'));
			await page.keyboard.type('zz');
			await page.keyboard.press('Enter');
			await step('typing landed in A4', waitCell(page, 'A4', 'zz'));
			await press(page, need(await headerBox(page, 'row', 3), 'row 4 header'));
			await step('the 4 header selects row 4', waitSelection(page, '4:4'));
			await press(page, need(await headerBox(page, 'row', 5), 'row 6 header'), { shift: true });
			await step('Shift-click over the gap grows to 4:6', waitSelection(page, '4:6'));
			await press(page, need(await headerBox(page, 'row', 1), 'row 2 header'));
			await step('the 2 header selects row 2', waitSelection(page, '2:2'));
			await press(page, need(await headerBox(page, 'row', 3), 'row 4 header'), { shift: true });
			await step('Shift-click across the gap selects 2:4', waitSelection(page, '2:4'));
			const menu = await headerMenu(page, 'row', 1);
			if (menu.find((r) => r.label === 'Unhide')?.disabled !== false) return `Unhide is not enabled across the hidden row: ${JSON.stringify(menu)}`;
			await closeMenu(page);
			await drag(page, need(await headerBox(page, 'row', 4), 'row 5 header'), need(await headerBox(page, 'row', 6), 'row 7 header'));
			await step('a drag over the headers selects 5:7', waitSelection(page, '5:7'));
			await drag(page, await cellPoint(page, 0, 1), await cellPoint(page, 1, 3));
			await step('a drag over cells ends on the drawn row', waitSelection(page, 'A2:B4'));
			return null;
		},
	},
	{
		id: 'xlsx.hidden-column-clicks-land-on-the-drawn-column',
		// Catches: the same wrong mapping across a hidden column: the cell drawn right of the gap selecting the hidden column,
		// its header selecting the hidden one, Shift-click and drag selecting the wrong columns, Unhide staying disabled.
		fn: async (page) => {
			await hide(page, 'col', 2);
			await press(page, await cellPoint(page, 3, 1));
			await step('the cell under D selects D2', waitBox(page, 'D2'));
			await page.keyboard.type('zz');
			await page.keyboard.press('Enter');
			await step('typing landed in D2', waitCell(page, 'D2', 'zz'));
			await press(page, need(await headerBox(page, 'col', 3), 'column D header'));
			await step('the D header selects column D', waitSelection(page, 'D:D'));
			await press(page, need(await headerBox(page, 'col', 4), 'column E header'), { shift: true });
			await step('Shift-click grows to D:E', waitSelection(page, 'D:E'));
			await press(page, need(await headerBox(page, 'col', 1), 'column B header'));
			await step('the B header selects column B', waitSelection(page, 'B:B'));
			await press(page, need(await headerBox(page, 'col', 3), 'column D header'), { shift: true });
			await step('Shift-click across the gap selects B:D', waitSelection(page, 'B:D'));
			const menu = await headerMenu(page, 'col', 1);
			if (menu.find((r) => r.label === 'Unhide')?.disabled !== false) return `Unhide is not enabled across the hidden column: ${JSON.stringify(menu)}`;
			await closeMenu(page);
			await drag(page, need(await headerBox(page, 'col', 4), 'column E header'), need(await headerBox(page, 'col', 5), 'column F header'));
			await step('a drag over the headers selects E:F', waitSelection(page, 'E:F'));
			return null;
		},
	},
	{
		id: 'xlsx.filter-arrow-opens-on-a-real-click',
		// Catches: a filter arrow that opens for a scripted click and Alt+Down but not for a real press and release, because
		// the press repaints the grid and replaces the arrow, so the release and click land on the grid and never match it.
		fn: async (page) => {
			const menuOpen = (label) =>
				pollUntil(page, () => {
					const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-af-menu');
					return !!m && !m.hidden && !!m.querySelector('[data-testid="autofilter-value"]');
				}, null, (open) => open, { timeout: TIMEOUT, label });
			const menuClosed = (label) =>
				pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-af-menu').hidden, null, (shut) => shut, { timeout: TIMEOUT, label });
			const arrow = async (col) => {
				const b = await page.evaluate((c) => {
					const a = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`.xg-af[data-af-col="${c}"]`);
					if (!a) return null;
					const r = a.getBoundingClientRect();
					return { x: r.x, y: r.y, width: r.width, height: r.height };
				}, col);
				return need(b, `filter arrow ${col}`);
			};
			await press(page, await cellPoint(page, 0, 1));
			await step('A2 is selected', waitBox(page, 'A2'));
			await page.keyboard.press('Control+Shift+L');
			await step('filter arrows appear', pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-af'), null, (on) => on, { timeout: TIMEOUT, label: 'arrows drawn' }));
			await press(page, await arrow(1));
			await step('a real click on the arrow opens the menu', menuOpen('menu open after a click'));
			await press(page, await arrow(1));
			await step('a second click on the same arrow closes it', menuClosed('menu closed after a second click'));
			await press(page, await arrow(0));
			await step('a click on another arrow opens its menu', menuOpen('menu open on the first column'));
			await page.keyboard.press('Escape');
			await step('Escape closes it', menuClosed('menu closed by Escape'));
			await press(page, await cellPoint(page, 0, 0));
			await page.keyboard.press('Alt+ArrowDown');
			await step('Alt+Down still opens the menu', menuOpen('menu open by Alt+Down'));
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.typed-formula-carries-no-stale-mark',
		// Catches: a formula just typed (and one reading an edited cell) showing the orange "Stale formula" corner until the
		// file is saved and reopened, though the engine has calculated it: the mark is for values nothing recalculated.
		fn: async (page) => {
			const marks = () => page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-stale-mark').length);
			await press(page, await cellPoint(page, 5, 11));
			await step('F12 is selected', waitBox(page, 'F12'));
			await page.keyboard.type('=1+1');
			await page.keyboard.press('Enter');
			await step('the formula is calculated', waitCell(page, 'F12', '2'));
			await press(page, await cellPoint(page, 5, 12));
			await page.keyboard.type('=B2*2');
			await page.keyboard.press('Enter');
			await step('a formula reading a number is calculated', waitCell(page, 'F13', '40'));
			await press(page, await cellPoint(page, 1, 1));
			await page.keyboard.type('50');
			await page.keyboard.press('Enter');
			await step('editing B2 recalculates its reader', waitCell(page, 'F13', '100'));
			const n = await marks();
			if (n !== 0) return `${n} cells carry a stale mark after typed and dependent formulas were calculated`;
			return null;
		},
	},
];

export async function runXlsxEverydayClicksChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						msg = await c.fn(page, server);
						if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, `${c.id}.png`) });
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
	const summary = `xlsx everyday clicks: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxEverydayClicksChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
