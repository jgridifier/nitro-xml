// SPDX-License-Identifier: MIT
/**
 * xlsx Go To Special (#1126): reached from Go To's Special… (F5) and from Home > Find & Select, with the kind of cell as a radio
 * group (the Numbers / Text / Logicals / Errors boxes live only for Constants and Formulas). The matches become a multi-range
 * selection, the first match active; none says "No cells were found." and keeps the selection; Esc cancels and focus
 * returns to the grid; `el.goToSpecial()` refuses what it does not know. Real keyboard and mouse against the xlsx demo
 * (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-go-to-special.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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

/**
 * `Data`: numbers A1, B1, A2, A5, text D1, a formula B2; its used range is A1:D5. `Many`: a number on every other row
 * (A1, A3, ... A2003), which is more separate areas than a selection can carry.
 */
const workbook = () => {
	const data =
		'<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="D1" t="inlineStr"><is><t>txt</t></is></c></row>' +
		'<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f>A2*2</f><v>6</v></c></row>' +
		'<row r="5"><c r="A5"><v>5</v></c></row>';
	const many = [];
	for (let r = 1; r <= 2003; r += 2) many.push(`<row r="${r}"><c r="A${r}"><v>${r}</v></c></row>`);
	const sheet = (rows) => `${XML}<worksheet ${NS}><sheetData>${rows}</sheetData></worksheet>`;
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/><sheet name="Many" sheetId="2" r:id="rId2"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', sheet(data)],
		['xl/worksheets/sheet2.xml', sheet(many.join(''))],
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

const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'special.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const tabs = [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim());
		return tabs.join() === 'Data,Many' && !!el.shadowRoot.querySelector('.xfb-name');
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
	await step('Data is active', waitState(page, (s) => s.sheet === 'Data'));
	// Focus the grid, where F5 is heard.
	await page.getByTestId('cell-A1').click();
	await step('A1 is selected', waitState(page, (s) => s.selection === 'A1'));
};

const waitState = (page, ok) => pollUntil(page, async () => {
	const el = document.querySelector('nitro-xlsx');
	const ui = (await el.shellAction('ui')).ui;
	const sr = el.shadowRoot;
	const alert = sr.querySelector('[data-testid="name-box-alert-text"]');
	return {
		selection: ui.selection, sheet: (ui.tabs.find((t) => t.active) || {}).name,
		box: (sr.querySelector('.xfb-name') || {}).value,
		alert: alert ? alert.textContent : null, errors: window.__errors,
	};
}, null, ok, { timeout: TIMEOUT, label: 'selection and sheet' });
const state = (page) => inEl(page, 'xlsx', async (el) => {
	const ui = (await el.shellAction('ui')).ui;
	return { selection: ui.selection, sheet: (ui.tabs.find((t) => t.active) || {}).name };
});
const waitBox = (page, text) => pollUntil(page, async () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').value.trim(), null, (t) => t === text, { timeout: TIMEOUT, label: `Name Box reads ${text}` });
/** The active cell as `getSelection()` reports it. */
const anchor = (page) => inEl(page, 'xlsx', async (el) => (await el.getSelection()).anchor);
/** Focus is back on the grid (its viewport or its input proxy) and outside any dialog. */
const gridFocused = (page) => pollUntil(page, async () => {
	const el = document.querySelector('nitro-xlsx');
	const sr = el.shadowRoot;
	const a = sr.activeElement;
	return { inDialog: !!(a && a.closest && a.closest('dialog')), grid: !!a && (a === sr.querySelector('.v') || a === el._nxpTa), at: a ? `${a.tagName}.${a.className}` : null };
}, null, (o) => o.grid && !o.inDialog, { timeout: TIMEOUT, label: 'focus on the grid' });

const DLG = 'goto-special-dialog';
/** F5, then Special…: the Go To Special dialog is up and Go To is gone. */
const openSpecial = async (page) => {
	await page.keyboard.press('F5');
	await step('Go To opens', page.getByTestId('goto-dialog').waitFor({ state: 'visible', timeout: TIMEOUT }));
	await page.getByTestId('goto-special').click();
	await step('Go To Special opens', page.getByTestId(DLG).waitFor({ state: 'visible', timeout: TIMEOUT }));
	await step('Go To closes', page.getByTestId('goto-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
};
const accept = async (page) => {
	await page.getByTestId('gs-ok').click();
	await step('Go To Special closes', page.getByTestId(DLG).waitFor({ state: 'detached', timeout: TIMEOUT }));
};
const goToSpecial = (page, spec) => inEl(page, 'xlsx', (el, sr, s) => el.goToSpecial(s).then((ranges) => ({ ranges }), (e) => ({ code: e.code, message: e.message })), spec);

const CHECKS = [
	{
		id: 'xlsx.go-to-special.special-opens-from-go-to-and-esc-returns-focus',
		// Catches: no Special… button on Go To, a dialog whose Constants / Formulas boxes stay live for the other kinds, arrow keys
		// that do not move the radio group, and Esc that leaves focus in a dismissed dialog or moves the selection.
		fn: async (page) => {
			await openSpecial(page);
			if (!(await page.getByTestId('gs-constants').isChecked())) return 'Constants is not the first choice';
			if (!(await page.getByTestId('gs-numbers').isEnabled())) return 'the Numbers box is off for Constants';
			await page.keyboard.press('ArrowDown');
			await page.keyboard.press('ArrowDown');
			await step('two arrow keys reach Blanks', pollUntil(page, async () => { const sr = document.querySelector('nitro-xlsx').shadowRoot; const c = sr.querySelector('[name=gs-type]:checked'); const a = sr.activeElement; return { checked: c && c.value, focus: a ? `${a.tagName}.${a.className}.${a.value}` : null }; }, null, (o) => o.checked === 'blanks', { timeout: TIMEOUT, label: 'radio group' }));
			await step('the value boxes switch off for Blanks', pollUntil(page, async () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=gs-numbers]').matches(':disabled'), null, (d) => d === true, { timeout: TIMEOUT, label: 'Numbers disabled' }));
			await page.keyboard.press('Escape');
			await step('Esc closes it', page.getByTestId(DLG).waitFor({ state: 'detached', timeout: TIMEOUT }));
			await step('focus returns to the grid', gridFocused(page));
			const s = await state(page);
			if (s.selection !== 'A1') return `Esc moved the selection to ${s.selection}`;
			return null;
		},
	},
	{
		id: 'xlsx.go-to-special.blanks-select-the-gaps-of-the-used-range',
		// Catches: Blanks searching one cell instead of the used range, gaps not joined into rectangles (or joined across a
		// filled cell), a selection that is not the whole list, and an active cell that is not the first match.
		fn: async (page) => {
			await openSpecial(page);
			await page.getByTestId('gs-blanks').check();
			await accept(page);
			const want = 'C1,C2:D2,A3:D4,B5:D5';
			await step('the blanks are selected', waitState(page, (s) => s.selection === want));
			await step('the Name Box lists them', waitBox(page, want));
			const a = await anchor(page);
			if (a !== 'C1') return `the active cell is ${a}, not the first match C1`;
			await step('focus returns to the grid', gridFocused(page));
			return null;
		},
	},
	{
		id: 'xlsx.go-to-special.constants-with-only-numbers',
		// Catches: the type boxes ignored (text and formulas picked along with the numbers).
		fn: async (page) => {
			await openSpecial(page);
			for (const k of ['text', 'logicals', 'errors']) await page.getByTestId(`gs-${k}`).uncheck();
			await accept(page);
			await step('the numbers are selected', waitState(page, (s) => s.selection === 'A1:B1,A2,A5'));
			await step('the Name Box lists them', waitBox(page, 'A1:B1,A2,A5'));
			return null;
		},
	},
	{
		id: 'xlsx.go-to-special.current-region-from-the-ribbon-command',
		// Catches: the Find & Select > Go To Special command not opening the dialog, and a region that jumps the blank column to D1
		// or the blank rows to A5.
		fn: async (page) => {
			await page.getByTestId('cell-B2').click();
			await step('B2 is selected', waitState(page, (s) => s.selection === 'B2'));
			// The command Home > Find & Select > Go To Special sends (the demo ribbon has no Find & Select menu to click).
			await inEl(page, 'xlsx', (el) => { void el.shellAction('cmd', 'home.go-to-special'); });
			await step('Go To Special opens', page.getByTestId(DLG).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.getByTestId('gs-currentRegion').check();
			await page.keyboard.press('Enter');
			await step('Enter takes OK', page.getByTestId(DLG).waitFor({ state: 'detached', timeout: TIMEOUT }));
			await step('the region is selected', waitState(page, (s) => s.selection === 'A1:B2'));
			return null;
		},
	},
	{
		id: 'xlsx.go-to-special.no-cells-found-keeps-the-selection',
		// Catches: an empty match clearing or moving the selection, or no message ("No cells were found.").
		fn: async (page) => {
			await openSpecial(page);
			await page.getByTestId('gs-formulas').check();
			for (const k of ['numbers', 'text', 'logicals']) await page.getByTestId(`gs-${k}`).uncheck();
			await page.getByTestId('gs-ok').click();
			await step('the message shows', pollUntil(page, async () => (document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=name-box-alert-text]') || {}).textContent || null, null, (t) => t === 'No cells were found.', { timeout: TIMEOUT, label: 'alert text' }));
			await page.getByTestId('name-box-alert-ok').click();
			await step('the message closes', page.getByTestId('name-box-alert').waitFor({ state: 'detached', timeout: TIMEOUT }));
			await step('focus returns to the grid', gridFocused(page));
			const s = await state(page);
			if (s.selection !== 'A1') return `the selection became ${s.selection}`;
			return null;
		},
	},
	{
		id: 'xlsx.go-to-special.host-api-and-refusals',
		// Catches: el.goToSpecial defaulting an unknown type, taking `values` for a type that has none, a flag that is not a
		// boolean, or every type off; truncating a result of too many areas instead of refusing it; and a refusal that moves
		// the selection.
		fn: async (page) => {
			const ok = await goToSpecial(page, { type: 'formulas' });
			if (JSON.stringify(ok.ranges) !== '["B2"]') return `formulas gave ${JSON.stringify(ok)}`;
			await step('B2 is selected', waitState(page, (s) => s.selection === 'B2'));
			const last = await goToSpecial(page, { type: 'lastCell' });
			if (JSON.stringify(last.ranges) !== '["D5"]') return `lastCell gave ${JSON.stringify(last)}`;
			const bad = [
				[{ type: 'nonsense' }, 'bad_argument'],
				[undefined, 'bad_argument'],
				[{ type: 'blanks', values: { numbers: true } }, 'bad_argument'],
				[{ type: 'constants', values: { numbers: 'yes' } }, 'bad_argument'],
				[{ type: 'constants', values: { numbers: false, text: false, logicals: false, errors: false } }, 'bad_argument'],
				[{ type: 'constants', extra: 1 }, 'bad_argument'],
				[{ type: 'formulas', values: { errors: true, numbers: false, text: false, logicals: false } }, 'no_cells'],
			];
			for (const [spec, code] of bad) {
				const r = await goToSpecial(page, spec);
				if (r.code !== code) return `${JSON.stringify(spec)} gave ${JSON.stringify(r)}, wanted ${code}`;
			}
			const none = await goToSpecial(page, { type: 'formulas', values: { errors: true, numbers: false, text: false, logicals: false } });
			if (none.message !== 'No cells were found.') return `no_cells says ${none.message}`;
			await inEl(page, 'xlsx', (el) => el.goTo('Many!A1'));
			await step('on Many', waitState(page, (s) => s.sheet === 'Many' && s.selection === 'A1'));
			const many = await goToSpecial(page, { type: 'constants' });
			if (many.code !== 'too_many_areas') return `1002 separate cells gave ${JSON.stringify(many).slice(0, 120)}`;
			const s = await state(page);
			if (s.sheet !== 'Many' || s.selection !== 'A1') return `a refusal moved the selection to ${s.selection}`;
			return null;
		},
	},
];

export async function runXlsxGoToSpecialChecks(browserNames) {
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
	const summary = `xlsx go to special: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxGoToSpecialChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
