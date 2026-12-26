// SPDX-License-Identifier: MIT
/**
 * xlsx editing core (#1260): editing cells feels like Excel. The formula bar follows every move of the active cell
 * (Ctrl+arrows, Ctrl+Home, Ctrl+End); the in-cell editor widens while typing; Ctrl+Enter enters into the whole selection as
 * one undo step; Enter and Tab move inside a multi-cell selection and keep it; the Name Box shows the active cell of a
 * selection. Real keys against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-editing-core.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

/** One sheet: a text column A1:A5 (A1 "Region"), the far corner D5 "last" (Ctrl+End), and room below and right to type into. */
const workbook = () => {
	const text = (r, t) => `<c r="${r}" t="inlineStr"><is><t>${t}</t></is></c>`;
	const sheet =
		`${XML}<worksheet ${NS}><sheetData>` +
		`<row r="1">${text('A1', 'Region')}</row>` +
		`<row r="2">${text('A2', 'North')}</row>` +
		`<row r="3">${text('A3', 'South')}</row>` +
		`<row r="4">${text('A4', 'East')}</row>` +
		`<row r="5">${text('A5', 'West')}${text('D5', 'last')}</row>` +
		'</sheetData></worksheet>';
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

const ready = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);

/** The demo with this test's workbook loaded as an editor. */
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'core.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!el.shadowRoot.querySelector('[data-testid="cell-A5"]') && el.shadowRoot.querySelector('.xfb-field')?.textContent === 'Region';
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
};

/** The formula bar's text and the Name Box's text, read together so they describe one moment. */
const observeBar = () => {
	const sr = document.querySelector('nitro-xlsx').shadowRoot;
	return { bar: sr.querySelector('.xfb-field')?.textContent ?? null, name: sr.querySelector('.xfb-name')?.value.trim() ?? null, errors: window.__errors.slice() };
};
const waitBar = (page, want, label) =>
	step(label, pollUntil(page, observeBar, null, (s) => s.bar === want.bar && (want.name === undefined || s.name === want.name), { timeout: TIMEOUT, label }));

/** Walk to an empty cell (it has no element to click) with arrow keys from A1, leaving the keyboard focus on the grid. */
const goTo = async (page, ref, right, down) => {
	await page.getByTestId('cell-A1').click();
	for (let i = 0; i < right; i++) await page.keyboard.press('ArrowRight');
	for (let i = 0; i < down; i++) await page.keyboard.press('ArrowDown');
	await step(`active cell is ${ref}`, pollUntil(page, observeBar, null, (s) => s.name === ref, { timeout: TIMEOUT, label: `name ${ref}` }));
};

const CHECKS = [
	{
		id: 'xlsx.formula-bar-follows-ctrl-arrows-home-and-end',
		// Catches: the formula bar still showing the old cell's content after Ctrl+arrow, Ctrl+Home or Ctrl+End moved the active
		// cell (the Name Box updated, the bar did not).
		fn: async (page) => {
			await page.getByTestId('cell-A1').click();
			await waitBar(page, { bar: 'Region', name: 'A1' }, 'bar shows A1');
			await page.keyboard.press('Control+ArrowDown');
			await waitBar(page, { bar: 'West', name: 'A5' }, 'bar shows A5 after Ctrl+Down');
			await page.keyboard.press('Control+End');
			await waitBar(page, { bar: 'last', name: 'D5' }, 'bar shows D5 after Ctrl+End');
			await page.keyboard.press('Control+Home');
			await waitBar(page, { bar: 'Region', name: 'A1' }, 'bar shows A1 after Ctrl+Home');
			return null;
		},
	},
	{
		id: 'xlsx.formula-bar-follows-name-box-jump-and-enter',
		// Catches: the formula bar not refreshing after a jump that does not go through the arrow keys (Name Box) or after Enter.
		fn: async (page) => {
			const box = page.locator('nitro-xlsx .xfb-name');
			await box.fill('A3');
			await box.press('Enter');
			await waitBar(page, { bar: 'South', name: 'A3' }, 'bar shows A3 after a Name Box jump');
			await page.keyboard.press('Enter');
			await waitBar(page, { bar: 'East', name: 'A4' }, 'bar shows A4 after Enter');
			return null;
		},
	},
	{
		id: 'xlsx.editor-grows-over-neighbours-then-wraps-and-shrinks',
		// Catches: the in-cell editor staying as wide as its cell while typing (text scrolling inside a fixed box), running past the
		// grid's right edge instead of wrapping, or not shrinking back when the text is deleted.
		fn: async (page) => {
			await goTo(page, 'F8', 5, 7);
			const geometry = () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				const e = sr.querySelector('.xg-edit')?.getBoundingClientRect();				const root = sr.querySelector('.xg-root').getBoundingClientRect();
				const cell = sr.querySelector('[data-testid="cell-A1"]').getBoundingClientRect(); // default-sized, like F8
				return e ? { w: e.width, h: e.height, right: e.right, rootRight: root.right, cellW: cell.width, cellH: cell.height } : null;
			};
			await page.keyboard.type('abc def ghi jkl mno');
			await step('editor widens past its cell', pollUntil(page, geometry, null, (g) => g && g.w > g.cellW + 40 && g.h <= g.cellH + 2, { timeout: TIMEOUT, label: 'editor width' }));
			await page.keyboard.type(' pqr stu vwx yz '.repeat(14));
			await step('editor wraps at the grid edge', pollUntil(page, geometry, null, (g) => g && g.right <= g.rootRight + 1 && g.h > g.cellH * 1.5, { timeout: TIMEOUT, label: 'editor wrap' }));
			for (let i = 0; i < 'abc def ghi jkl mno'.length + ' pqr stu vwx yz '.length * 14 - 3; i++) await page.keyboard.press('Backspace');
			await step('editor shrinks back', pollUntil(page, geometry, null, (g) => g && g.w <= g.cellW + 2 && g.h <= g.cellH + 2, { timeout: TIMEOUT, label: 'editor shrink' }));
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.ctrl-enter-fills-the-selection-as-one-undo-step',
		// Catches: Ctrl+Enter entering only into the active cell (and moving down), copying one result instead of re-basing the
		// formula per cell, losing the selection, or needing one undo per cell.
		fn: async (page) => {
			await page.getByTestId('cell-A1').click();
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.type('=ROW()*10+COLUMN()');
			await page.keyboard.press('Control+Enter');
			await step('every cell holds its own result', pollUntil(page, async () => (await document.querySelector('nitro-xlsx').getRange('Data!A1:B3')).values.map((r) => r.join(',')).join(';'), null, (v) => v === '11,12;21,22;31,32', { timeout: TIMEOUT, label: 'A1:B3 values' }));
			await waitBar(page, { bar: '=ROW()*10+COLUMN()', name: 'A1' }, 'active cell stays A1');
			// The selection's address rides in data-sel (the loader's write) or data-addr (Rust's render); a re-render of the bar
			// carries only data-addr until the loader's next sync, so read both and wait on state, as the status bar does.
			await step('selection stays A1:B3 after Ctrl+Enter', pollUntil(page, () => { const d = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').dataset; return d.sel || d.addr; }, null, (s) => s === 'A1:B3', { timeout: TIMEOUT, label: 'selection A1:B3' }));
			await page.keyboard.press('Control+z');
			await step('one undo restores every cell', pollUntil(page, async () => (await document.querySelector('nitro-xlsx').getRange('Data!A1:B3')).values.map((r) => r.join(',')).join(';'), null, (v) => v === 'Region,;North,;South,', { timeout: TIMEOUT, label: 'undone values' }));
			// One selected cell: enter and stay (Enter alone would move down).
			await goTo(page, 'F2', 5, 1);
			await page.keyboard.type('7');
			await page.keyboard.press('Control+Enter');
			await waitBar(page, { bar: '7', name: 'F2' }, 'single cell: entered and stayed');
			return null;
		},
	},
	{
		id: 'xlsx.enter-and-tab-walk-inside-a-selection',
		// Catches: Enter or Tab leaving a multi-cell selection (collapsing it to one cell), or not wrapping at its edges, while
		// editing or not.
		fn: async (page) => {
			const read = () => ({ n: document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').value.trim(), sel: document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').dataset.sel });
			await page.getByTestId('cell-A1').click();
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Shift+ArrowDown');
			const walk = async (key, want) => {
				for (const w of want) {
					await page.keyboard.press(key);
					await step(`${key} -> ${w}`, pollUntil(page, read, null, (s) => s.n === w && s.sel === 'A1:B2', { timeout: TIMEOUT, label: `${key} ${w}` }));
				}
			};
			await walk('Enter', ['A2', 'B1', 'B2', 'A1']);
			await walk('Tab', ['B1', 'A2', 'B2', 'A1']);
			await walk('Shift+Enter', ['B2', 'B1', 'A2', 'A1']);
			await walk('Shift+Tab', ['B2', 'A2', 'B1', 'A1']);
			// While editing: the commit moves inside the selection too.
			await page.keyboard.type('q');
			await page.keyboard.press('Enter');
			await step('commit moved to A2 inside the selection', pollUntil(page, read, null, (s) => s.n === 'A2' && s.sel === 'A1:B2', { timeout: TIMEOUT, label: 'after editing Enter' }));
			return null;
		},
	},
	{
		id: 'xlsx.name-box-shows-the-active-cell',
		// Catches: the Name Box showing the range text for a multi-cell selection instead of the active cell, and the drag size
		// read-out ("3R x 2C") not appearing while dragging.
		fn: async (page) => {
			const a = await page.getByTestId('cell-A1').boundingBox();
			await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
			await page.mouse.down();
			// B3 is empty, so it has no element: reach it from A1's box (default-sized columns and rows).
			await page.mouse.move(a.x + a.width * 1.5, a.y + a.height * 2.5, { steps: 4 });
			await waitBar(page, { bar: 'Region', name: '3R x 2C' }, 'drag shows the size');
			await page.mouse.up();
			await waitBar(page, { bar: 'Region', name: 'A1' }, 'Name Box shows the active cell after the drag');
			await step('selection stays A1:B3 after the drag', pollUntil(page, () => { const d = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').dataset; return d.sel || d.addr; }, null, (s) => s === 'A1:B3', { timeout: TIMEOUT, label: 'selection A1:B3' }));
			return null;
		},
	},
	{
		id: 'xlsx.copied-cells-wear-dashes-and-enter-pastes-them-once',
		// Catches: Ctrl+C showing nothing on the copied cells, Enter moving down instead of pasting them, the dashes staying after
		// that paste (a second Enter would paste again), and Escape or typing leaving them there.
		fn: async (page) => {
			const marks = (n) => step(`${n} dashed outline(s)`, pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.nx-sel-copy').length, null, (k) => k === n, { timeout: TIMEOUT, label: 'copy marks' }));
			const text = (ref, want) => step(`${ref} holds ${want}`, pollUntil(page, (id) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="${id}"]`)?.textContent ?? null, `cell-${ref}`, (t) => t === want, { timeout: TIMEOUT, label: ref }));
			await page.getByTestId('cell-A1').click();
			await page.keyboard.press('Control+c');
			await marks(1);
			await page.keyboard.press('ArrowRight');
			await page.keyboard.press('Enter');
			await text('B1', 'Region');
			await marks(0);
			await page.keyboard.press('Enter');
			await waitBar(page, { bar: '', name: 'B2' }, 'the next Enter only moves down');
			await page.keyboard.press('Control+c');
			await marks(1);
			await page.keyboard.press('Escape');
			await marks(0);
			await page.keyboard.press('Control+c');
			await marks(1);
			await page.keyboard.type('x');
			await marks(0);
			await page.keyboard.press('Enter');
			await text('B2', 'x');
			return null;
		},
	},
	{
		id: 'xlsx.editing-keys-stay-in-the-cell-being-typed-in',
		// Catches: Ctrl+A right after typing selecting the whole sheet instead of the cell's text, so the next key landed beside the
		// old text (#1475), and the editor drawn in its own small font instead of the cell's.
		fn: async (page) => {
			await page.getByTestId('cell-A2').click();
			const font = await page.evaluate(() => getComputedStyle(document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-A2"] .xg-t')).fontSize);
			await page.keyboard.type('12345');
			await page.keyboard.press('Control+a');
			await page.keyboard.type('7');
			const now = await step('only the new text is left', pollUntil(page, () => {
				const e = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit');
				return e ? { text: e.textContent, font: getComputedStyle(e).fontSize } : null;
			}, null, (e) => e && e.text === '7', { timeout: TIMEOUT, label: 'editor text' }));
			// Catches: Ctrl+Left jumping to another cell, or doing nothing, instead of going back a word in the text.
			await page.keyboard.type(' two three');
			await page.keyboard.press('Control+ArrowLeft');
			await page.keyboard.type('x');
			await step('Ctrl+Left goes back a word', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit')?.textContent ?? null, null, (t) => t === '7 two xthree', { timeout: TIMEOUT, label: 'editor text' }));
			await page.keyboard.press('Escape');
			return now.font === font ? null : `the editor's font is ${now.font}, the cell's ${font}`;
		},
	},
	{
		id: 'xlsx.a-formula-excel-would-refuse-is-not-entered',
		// Catches: `=1+` or a call with arguments missing entered as a dead cell; the reason not said; Retry losing what was typed.
		fn: async (page) => {
			await goTo(page, 'B7', 1, 6);
			for (const [typed, reason] of [['=1+', 'problem with this formula'], ['=ROUND(2', 'too few arguments']]) {
				await page.keyboard.type(typed);
				await page.keyboard.press('Enter');
				const alert = page.getByTestId('validation-alert');
				await step(`${typed} is sent back`, alert.waitFor({ timeout: TIMEOUT }));
				const said = await alert.textContent();
				if (!said.includes(reason)) return `${typed}: the alert says ${said}`;
				await page.getByTestId('validation-retry').click();
				await step('the text is still there', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit')?.textContent ?? null, null, (t) => t === typed, { timeout: TIMEOUT, label: 'editor text' }));
				await page.keyboard.press('Escape');
				await waitBar(page, { bar: '', name: 'B7' }, 'nothing was entered');
			}
			return null;
		},
	},
	{
		id: 'xlsx.page-down-shows-the-next-screen-and-undo-goes-back-to-its-cell',
		// Catches: PageDown moving the cell cursor to the last visible row without turning the page, and Undo changing a cell that is
		// scrolled out of sight without going there.
		fn: async (page) => {
			await goTo(page, 'B2', 1, 1);
			await page.keyboard.type('here');
			await page.keyboard.press('Enter');
			const at = () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name')?.value.trim() ?? '';
			await page.keyboard.press('PageDown');
			await page.keyboard.press('PageDown');
			const down = await step('two screens down', pollUntil(page, at, null, (s) => Number(/\d+/.exec(s)?.[0]) > 30, { timeout: TIMEOUT, label: 'paged' }));
			await page.keyboard.press('Control+z');
			await waitBar(page, { bar: '', name: 'B2' }, `Undo goes back to B2 from ${down}`);
			return null;
		},
	},
];

export async function runXlsxEditingCoreChecks(browserNames) {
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
						msg = await c.fn(page);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 8).join(' | ')}`;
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
	const summary = `xlsx editing core: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxEditingCoreChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
