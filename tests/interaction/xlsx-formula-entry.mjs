// SPDX-License-Identifier: MIT
/**
 * xlsx formula entry (#1195), as Excel does it: references in a formula being typed take Excel's colours (in the cell, in the
 * formula bar, and as outlines on the grid), arrows and clicks point at cells while a reference is expected and F2 hands the
 * arrows back to the caret, Enter closes the parentheses a formula left open, and Alt+= opens the SUM for editing with the
 * proposed range pointed at instead of committing it. Real keys against the xlsx demo (Chromium by default).
 * Waits on state only: nothing here sleeps. Set FORMULA_ENTRY_SHOTS=<dir> to save a screenshot of the coloured references.
 * Run: node tests/interaction/xlsx-formula-entry.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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

const BLUE = 'rgb(0, 0, 255)';
const RED = 'rgb(255, 0, 0)';

/** One sheet: A1:A3 are 1, 2, 3 and B1 is 10, so A4 sits under a run of numbers. */
const workbook = () => {
	const sheet =
		`${XML}<worksheet ${NS}><sheetData>` +
		'<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>10</v></c></row>' +
		'<row r="2"><c r="A2"><v>2</v></c></row>' +
		'<row r="3"><c r="A3"><v>3</v></c></row>' +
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
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'entry.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const tabs = [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim());
		const a3 = el.shadowRoot.querySelector('[data-testid="cell-A3"]');
		return tabs.join() === 'Data' && !!a3 && a3.textContent.includes('3');
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
};

const nameBox = (page) => page.locator('.xfb-name');
const goTo = async (page, ref) => {
	await nameBox(page).click();
	await page.keyboard.type(ref);
	await page.keyboard.press('Enter');
	await step(`selection is ${ref}`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};

/** The in-cell editor's text, and the formula bar's. */
const editorText = (page) => page.evaluate(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'));
const waitEditor = (page, want) => step(`editor holds ${want}`, pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'), null, (t) => t === want, { timeout: TIMEOUT, label: `editor text ${want}` }));
const waitBar = (page, want) => step(`formula bar holds ${want}`, pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-field').textContent, null, (t) => t === want, { timeout: TIMEOUT, label: `formula bar text ${want}` }));
const waitCell = (page, ref, want) => step(`${ref} shows ${want}`, pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.textContent.trim() ?? '', ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} text` }));

/** Colours of the references painted in the cell editor, the formula bar and the grid outlines. */
const colours = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const color = (n) => getComputedStyle(n).color;
		const inCell = [...sr.querySelectorAll('.xg-edit .xg-edit-ref')].map((n) => ({ text: n.textContent, color: color(n) }));
		const inBar = [...sr.querySelectorAll('.xfb-field [class^="xfb-r"]')].map((n) => ({ text: n.textContent, color: color(n) }));
		const boxes = [...sr.querySelectorAll('.xg-ref')].map((n) => {
			const b = n.getBoundingClientRect();
			return { color: getComputedStyle(n).borderTopColor, left: Math.round(b.left), top: Math.round(b.top), width: Math.round(b.width), height: Math.round(b.height) };
		});
		const rectOf = (ref) => {
			const b = sr.querySelector(`[data-testid="cell-${ref}"]`)?.getBoundingClientRect();
			return b ? { left: Math.round(b.left), top: Math.round(b.top), width: Math.round(b.width), height: Math.round(b.height) } : null;
		};
		return { inCell, inBar, boxes, a1: rectOf('A1'), b1: rectOf('B1') };
	});

const sameRect = (box, cell) => !!box && !!cell && ['left', 'top', 'width', 'height'].every((k) => Math.abs(box[k] - cell[k]) <= 2);

const CHECKS = [
	{
		id: 'xlsx.formula-references-take-excel-colours',
		// Catches: references in a formula being typed staying black in the cell or the formula bar, a repeated reference getting a
		// new colour, and the referenced cells not being outlined on the grid in the colour of their text.
		fn: async (page) => {
			await goTo(page, 'D5');
			await page.keyboard.type('=A1+B1+A1');
			await waitEditor(page, '=A1+B1+A1');
			await step('references are coloured', pollUntil(page, () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				return { cell: sr.querySelectorAll('.xg-edit .xg-edit-ref').length, bar: sr.querySelectorAll('.xfb-field [class^="xfb-r"]').length, boxes: sr.querySelectorAll('.xg-ref').length };
			}, null, (s) => s.cell === 3 && s.bar === 3 && s.boxes >= 2, { timeout: TIMEOUT, label: 'coloured runs and outlines' }));
			const got = await colours(page);
			const want = [BLUE, RED, BLUE];
			const cell = got.inCell.map((r) => r.color);
			const bar = got.inBar.map((r) => r.color);
			if (cell.join() !== want.join()) return `cell editor colours ${cell.join(' ')}, want ${want.join(' ')}`;
			if (bar.join() !== want.join()) return `formula bar colours ${bar.join(' ')}, want ${want.join(' ')}`;
			if (got.inCell.map((r) => r.text).join() !== 'A1,B1,A1') return `cell editor colours the wrong text: ${JSON.stringify(got.inCell)}`;
			const a1 = got.boxes.filter((b) => b.color === BLUE);
			const b1 = got.boxes.filter((b) => b.color === RED);
			if (!a1.length || !a1.every((b) => sameRect(b, got.a1))) return `A1 outline is ${JSON.stringify(a1)}, want the cell at ${JSON.stringify(got.a1)}`;
			if (!b1.length || !b1.every((b) => sameRect(b, got.b1))) return `B1 outline is ${JSON.stringify(b1)}, want the cell at ${JSON.stringify(got.b1)}`;
			if (process.env.FORMULA_ENTRY_SHOTS) await page.screenshot({ path: join(process.env.FORMULA_ENTRY_SHOTS, 'formula-colours.png') });
			return null;
		},
	},
	{
		id: 'xlsx.arrows-point-in-enter-mode-and-f2-gives-them-to-the-caret',
		// Catches: arrows doing nothing mid-formula, pointing past an operand or in F2 Edit mode (where they must move the caret),
		// Shift+Arrow not growing the pointed reference, and F2 not switching back.
		fn: async (page) => {
			await goTo(page, 'D5');
			await page.keyboard.type('=');
			// The editor must be open before the arrow: the keys travel by two paths and an early arrow would move the cell.
			await waitEditor(page, '=');
			await page.keyboard.press('ArrowDown');
			await waitEditor(page, '=D6');
			await page.keyboard.press('ArrowRight');
			await waitEditor(page, '=E6');
			await page.keyboard.press('Shift+ArrowDown');
			await waitEditor(page, '=E6:E7');
			await page.keyboard.press('ArrowLeft');
			await waitEditor(page, '=D7');
			await page.keyboard.press('F2');
			await page.keyboard.press('ArrowLeft');
			await page.keyboard.type('9');
			await waitEditor(page, '=D97');
			await page.keyboard.press('ArrowRight');
			await page.keyboard.press('ArrowDown');
			await page.keyboard.type('0');
			await waitEditor(page, '=D970');
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.an-arrow-enters-what-was-typed',
		// Catches: 5 then Right leaving 5 in an open editor (Excel enters it and goes right), the next value typed at once going to the
		// cell before, a second quick arrow lost, a finished formula not entered, or `=` then an arrow no longer pointing.
		fn: async (page) => {
			await goTo(page, 'D5');
			for (const k of ['5', 'ArrowRight', '6', 'ArrowDown', 'ArrowDown', '7', 'ArrowLeft']) await page.keyboard.press(k);
			await waitCell(page, 'D5', '5');
			await waitCell(page, 'E5', '6');
			await waitCell(page, 'E7', '7');
			await page.keyboard.type('=D5*2');
			await page.keyboard.press('ArrowDown');
			await waitCell(page, 'D7', '10');
			await page.keyboard.press('=');
			await page.keyboard.press('ArrowUp');
			await waitEditor(page, '=D7');
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.enter-closes-open-parentheses',
		// Catches: `=SUM(A1:A3` committing as typed and showing #NAME? instead of Excel's `=SUM(A1:A3)` with its result 6.
		fn: async (page) => {
			await goTo(page, 'D5');
			await page.keyboard.type('=SUM(A1:A3');
			await waitEditor(page, '=SUM(A1:A3');
			await page.keyboard.press('Enter');
			await waitCell(page, 'D5', '6');
			await goTo(page, 'D5');
			await waitBar(page, '=SUM(A1:A3)');
			return null;
		},
	},
	{
		id: 'xlsx.alt-equals-opens-the-sum-for-editing',
		// Catches: Alt+= writing the total at once (Excel shows `=SUM(A1:A3)` in edit mode so the range can be changed), the proposed
		// range not being coloured and outlined, and Enter then not committing it.
		fn: async (page) => {
			await goTo(page, 'A4');
			await page.keyboard.press('Alt+=');
			await waitEditor(page, '=SUM(A1:A3)');
			await waitBar(page, '=SUM(A1:A3)');
			await step('proposed range is outlined', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-ref').length, null, (n) => n === 1, { timeout: TIMEOUT, label: 'one outline' }));
			const got = await colours(page);
			if (got.inCell.map((r) => r.text).join() !== 'A1:A3' || got.inCell[0].color !== BLUE) return `proposed range is painted ${JSON.stringify(got.inCell)}`;
			if (got.boxes[0].color !== BLUE) return `outline is ${got.boxes[0].color}`;
			if ((await editorText(page)) !== '=SUM(A1:A3)') return 'editor lost the formula';
			// The pointed range moves with the arrows, as Excel's does.
			await page.keyboard.press('ArrowUp');
			await waitEditor(page, '=SUM(A2)');
			await page.keyboard.press('Escape');
			await step('Escape leaves A4 empty', waitCell(page, 'A4', ''));
			await goTo(page, 'A4');
			await page.keyboard.press('Alt+=');
			await waitEditor(page, '=SUM(A1:A3)');
			await page.keyboard.press('Enter');
			await waitCell(page, 'A4', '6');
			return null;
		},
	},
];

export { workbook, open, goTo, waitEditor, waitBar, step, colours, TIMEOUT, BLUE, RED };

export async function runXlsxFormulaEntryChecks(browserNames) {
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
						msg = await c.fn(page);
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
	const summary = `xlsx formula entry: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFormulaEntryChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
