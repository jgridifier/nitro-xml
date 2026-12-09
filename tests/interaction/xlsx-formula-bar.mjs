// SPDX-License-Identifier: MIT
/**
 * xlsx formula bar, Name Box and Number format box follow the active cell (#1204, #1196): the bar shows the active cell's input
 * after undo, redo and a delete; a sheet switch updates the bar and the Name Box; Ctrl+S saves with focus on a sheet tab and writes
 * the sheet that is showing as `activeTab`; the Number format box on Home names the active cell's format. Real keys and clicks
 * against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-formula-bar.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

/** What each sheet holds, by address: the bar must show exactly this for the active cell. */
const CONTENT = {
	One: { A1: '5', B3: 'b3-one' },
	Two: { A1: 'two-a1', C3: 'two-c3' },
};

/**
 * Two sheets. "One": A1 = 5, A2 = 3.5 as Currency, A3 = a date, B3 text. "Two": A1 and C3 text. `activeTab` is where the file opens
 * (the sheet carrying tabSelected), so a save can be told apart from the one the user left showing.
 */
const workbook = (activeTab) => {
	// Sheet "Two" was saved with its cursor on C3: switching to it must land there, not on A1.
	const view = (i) => {
		const tabSelected = i === activeTab ? ' tabSelected="1"' : '';
		const cursor = i === 1 ? '<selection activeCell="C3" sqref="C3"/>' : '';
		return tabSelected || cursor ? `<sheetViews><sheetView${tabSelected} workbookViewId="0">${cursor}</sheetView></sheetViews>` : '';
	};
	const text = (r, t) => `<c r="${r}" t="inlineStr"><is><t>${t}</t></is></c>`;
	const one =
		`${XML}<worksheet ${NS}>${view(0)}<sheetData>` +
		`<row r="1"><c r="A1"><v>5</v></c></row>` +
		`<row r="2"><c r="A2" s="1"><v>3.5</v></c></row>` +
		`<row r="3"><c r="A3" s="2"><v>45000</v></c>${text('B3', 'b3-one')}</row>` +
		'</sheetData></worksheet>';
	const two =
		`${XML}<worksheet ${NS}>${view(1)}<sheetData>` +
		`<row r="1">${text('A1', 'two-a1')}</row>` +
		`<row r="3">${text('C3', 'two-c3')}</row>` +
		'</sheetData></worksheet>';
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><bookViews><workbookView activeTab="${activeTab}"/></bookViews><sheets><sheet name="One" sheetId="1" r:id="rId1"/><sheet name="Two" sheetId="2" r:id="rId2"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><numFmts count="1"><numFmt numFmtId="164" formatCode="&quot;$&quot;#,##0.00"/></numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="3"><xf/><xf numFmtId="164" applyNumberFormat="1"/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', one],
		['xl/worksheets/sheet2.xml', two],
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

/** The demo with this test's workbook loaded as an editor; every `nitro-save` is kept in `window.__saves`. */
const open = async (page, base, activeTab) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		window.__saves = [];
		const el = document.querySelector('nitro-xlsx');
		el.addEventListener('error', (e) => window.__errors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
		el.addEventListener('nitro-save', (e) => window.__saves.push(Array.from(e.detail)));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'bar.xlsx', mimeType: 'application/octet-stream', buffer: workbook(activeTab) });
	await step('workbook opens', page.waitForFunction((tab) => {
		const el = document.querySelector('nitro-xlsx');
		const tabs = [...document.querySelectorAll('.shbar .sheets [role=tab]')];
		const names = tabs.map((t) => t.textContent.trim()).join();
		return names === 'One,Two' && tabs[tab].getAttribute('aria-current') === 'true' && !!el.shadowRoot.querySelector('[data-testid^="cell-"]');
	}, activeTab, { timeout: TIMEOUT, polling: 'raf' }));
};

/** The formula bar's text and the Name Box's text, read together so they describe one moment. */
const observeBar = () => {
	const sr = document.querySelector('nitro-xlsx').shadowRoot;
	const field = sr.querySelector('.xfb-field');
	const name = sr.querySelector('.xfb-name');
	return { bar: field ? field.textContent : null, name: name ? name.value : null, errors: window.__errors.slice() };
};
const waitBar = (page, want, label) =>
	step(label, pollUntil(page, observeBar, null, (s) => s.bar === want.bar && (want.name === undefined || s.name === want.name), { timeout: TIMEOUT, label }));

const goTo = async (page, ref) => {
	await page.locator('.xfb-name').click();
	await page.keyboard.type(ref);
	await page.keyboard.press('Enter');
	await step(`selection is ${ref}`, pollUntil(page, observeBar, null, (s) => s.name === ref, { timeout: TIMEOUT, label: `name box ${ref}` }));
	// Keys typed next go to the sheet only once the Name Box has handed focus back.
	await step('focus is back on the sheet', page.waitForFunction(() => !document.querySelector('nitro-xlsx').shadowRoot.activeElement?.classList.contains('xfb-name'), null, { timeout: TIMEOUT, polling: 'raf' }));
};

const tab = (page, name) => page.locator('.shbar .sheets [role=tab]', { hasText: new RegExp(`^${name}$`) });
const clickTab = async (page, name) => {
	await tab(page, name).click();
	await step(`${name} is the active tab`, page.waitForFunction((n) => {
		const t = [...document.querySelectorAll('.shbar .sheets [role=tab]')].find((b) => b.textContent.trim() === n);
		return !!t && t.getAttribute('aria-current') === 'true';
	}, name, { timeout: TIMEOUT, polling: 'raf' }));
};

/** The workbook.xml of the first `nitro-save`, once it has arrived. */
const savedWorkbook = async (page, count = 1) => {
	await step('nitro-save arrives', pollUntil(page, () => window.__saves.length, null, (n) => n >= count, { timeout: TIMEOUT, label: 'nitro-save' }));
	const bytes = await page.evaluate((i) => window.__saves[i], count - 1);
	return zipEntries(Buffer.from(bytes))['xl/workbook.xml']().toString('utf8');
};

const CHECKS = [
	{
		id: 'xlsx.formula-bar-follows-undo-redo-and-delete',
		activeTab: 0,
		// Catches: the formula bar still showing the old content after Ctrl+Z / Ctrl+Y / Delete until the cell is selected again.
		fn: async (page) => {
			await goTo(page, 'B1');
			await page.keyboard.type('=A1*10');
			await page.keyboard.press('Enter');
			await goTo(page, 'B1');
			await waitBar(page, { bar: '=A1*10', name: 'B1' }, 'bar shows the typed formula');
			await page.keyboard.press('Control+z');
			await waitBar(page, { bar: '', name: 'B1' }, 'bar is empty after undo');
			await page.keyboard.press('Control+y');
			await waitBar(page, { bar: '=A1*10', name: 'B1' }, 'bar shows the formula after redo');
			await page.keyboard.press('Delete');
			await waitBar(page, { bar: '', name: 'B1' }, 'bar is empty after Delete');
			await page.keyboard.press('Control+z');
			await waitBar(page, { bar: '=A1*10', name: 'B1' }, 'bar shows the formula after undoing the Delete');
			return null;
		},
	},
	{
		id: 'xlsx.sheet-switch-updates-formula-bar-and-name-box',
		activeTab: 0,
		// Catches: the formula bar and Name Box keeping the previous sheet's active cell after a sheet tab click.
		fn: async (page) => {
			await goTo(page, 'B3');
			await waitBar(page, { bar: 'b3-one', name: 'B3' }, 'bar shows B3 of One');
			await clickTab(page, 'Two');
			const seen = await step('bar follows the switch', pollUntil(page, observeBar, null, (s) => s.name !== null && s.bar === (CONTENT.Two[s.name] ?? ''), { timeout: TIMEOUT, label: 'bar of Two' }));
			const sel = await inEl(page, 'xlsx', async (el) => (await el.shellAction('ui')).ui.selection);
			if (seen.name !== 'C3' || seen.bar !== 'two-c3') return `Two was saved on C3 but the Name Box shows ${seen.name} and the bar "${seen.bar}"`;
			if (seen.name !== sel) return `Name Box shows ${seen.name} but the selection is ${sel}`;
			if (seen.bar !== (CONTENT.Two[sel] ?? '')) return `bar shows "${seen.bar}" for ${sel} of Two`;
			await clickTab(page, 'One');
			const back = await step('bar follows the switch back', pollUntil(page, observeBar, null, (s) => s.name !== null && s.bar === (CONTENT.One[s.name] ?? ''), { timeout: TIMEOUT, label: 'bar of One' }));
			const sel2 = await inEl(page, 'xlsx', async (el) => (await el.shellAction('ui')).ui.selection);
			if (back.name !== sel2) return `Name Box shows ${back.name} but the selection is ${sel2}`;
			return null;
		},
	},
	{
		id: 'xlsx.ctrl-s-saves-from-a-sheet-tab',
		activeTab: 0,
		// Catches: Ctrl+S doing nothing while focus is on a sheet tab (it worked only after a cell was clicked).
		fn: async (page) => {
			await clickTab(page, 'Two');
			await page.keyboard.press('Control+s');
			await savedWorkbook(page);
			// Focus on a tab by keyboard, as a Tab-key user has it.
			await tab(page, 'One').focus();
			const onTab = await page.evaluate(() => document.activeElement?.getAttribute('role') ?? null);
			if (onTab !== 'tab') return `focus is on role ${onTab}, want the sheet tab`;
			await page.keyboard.press('Control+s');
			await savedWorkbook(page, 2);
			return null;
		},
	},
	{
		id: 'xlsx.save-writes-the-sheet-that-is-showing',
		activeTab: 1,
		// Catches: a save writing the activeTab the file opened with (or the sheet last added) instead of the sheet showing, so the
		// file reopens on the wrong sheet.
		fn: async (page) => {
			await clickTab(page, 'One');
			await goTo(page, 'D1');
			await page.keyboard.type('edit');
			await page.keyboard.press('Enter');
			await clickTab(page, 'One');
			await page.keyboard.press('Control+s');
			const first = await savedWorkbook(page);
			const tabOf = (xml) => /activeTab="(\d+)"/.exec(xml)?.[1] ?? '0';
			if (tabOf(first) !== '0') return `saved with One showing, activeTab is ${tabOf(first)}`;
			await clickTab(page, 'Two');
			await page.keyboard.press('Control+s');
			const second = await savedWorkbook(page, 2);
			if (tabOf(second) !== '1') return `saved with Two showing, activeTab is ${tabOf(second)}`;
			return null;
		},
	},
	{
		id: 'xlsx.number-format-box-follows-the-active-cell',
		activeTab: 0,
		// Catches: the Number format box on Home always reading "Number format" instead of the active cell's format.
		fn: async (page) => {
			const box = (want, label) =>
				step(label, pollUntil(page, () => document.querySelector('[data-testid="ribbon-command-number-format"] span')?.textContent ?? null, null, (t) => t === want, { timeout: TIMEOUT, label }));
			await goTo(page, 'A1');
			await box('General', 'General cell');
			await goTo(page, 'A2');
			await box('Currency', 'Currency cell');
			await goTo(page, 'A3');
			await box('Date', 'Date cell');
			await clickTab(page, 'Two');
			await box('General', 'General cell on the other sheet');
			return null;
		},
	},
];

export async function runXlsxFormulaBarChecks(browserNames) {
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
						await open(page, server.url, c.activeTab);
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
	const summary = `xlsx formula bar: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFormulaBarChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
