// SPDX-License-Identifier: MIT
/**
 * The Page Layout tab of the xlsx editor (#1262). It sits between Insert and Formulas and sets the page up for printing:
 * Margins, Orientation, Size, Print Area and Print Titles, Scale to Fit (Width, Height, Scale) and the print switches for
 * gridlines and headings. Every choice is one engine edit (one undo step) that reaches the saved file in schema order next
 * to what the sheet already had, a reopened file shows the same choices, and a value the engine refuses is reported to the
 * host (`nitro-error`) and changes nothing.
 * Real mouse and keys against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-page-layout.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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
const num = (ref, v) => `<c r="${ref}"><v>${v}</v></c>`;

/** One sheet, "Data Sheet" (a name that needs quoting in a reference), with a pageSetup that carries an attribute nothing here sets. */
const workbook = () => {
	const rows = [1, 2, 3, 4, 5, 6].map((r) => `<row r="${r}">${num(`A${r}`, r)}${num(`B${r}`, r * 2)}${num(`C${r}`, r * 3)}</row>`);
	const sheet = `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/><pageSetup paperSize="1" horizontalDpi="600"/></worksheet>`;
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data Sheet" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`],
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

const opened = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			const a1 = el.shadowRoot.querySelector('[data-testid="cell-A1"]');
			return !!el.document && !el.document._eR && !!a1 && a1.textContent.trim() === '1';
		},
		null,
		{ timeout: TIMEOUT, polling: 'raf' },
	);

/** The demo with this test's workbook loaded as an editor, on the Page Layout tab. */
const open = async (page, base, bytes = workbook()) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'page.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('workbook opens', opened(page));
	await page.evaluate(() => {
		window.__nitroErrors = [];
		document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__nitroErrors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
	});
	await page.locator('button[role=tab][data-t="Page Layout"]').click();
	await step('Page Layout tab selected', page.locator('button[role=tab][data-t="Page Layout"][aria-selected=true]').waitFor({ state: 'visible', timeout: TIMEOUT }));
};

const cell = (page, ref) => page.getByTestId(`cell-${ref}`);
const BTN = (page, id) => page.getByTestId(`ribbon-command-${id}`).locator('visible=true');

/** The setup the engine reports for the active sheet: what every control on the tab is drawn from. */
const setup = (page) =>
	page.evaluate(() => {
		const raw = document.querySelector('nitro-xlsx')._ch?.querySelector('.t button[aria-current="true"]')?.dataset.pl;
		return raw ? JSON.parse(raw) : null;
	});
const waitSetup = (page, test, label) => step(`setup: ${label}`, pollUntil(page, () => {
	const raw = document.querySelector('nitro-xlsx')._ch?.querySelector('.t button[aria-current="true"]')?.dataset.pl;
	return raw ? JSON.parse(raw) : null;
}, null, (s) => !!s && test(s), { timeout: TIMEOUT, label }));

/** Open a menu on the tab and pick one entry. */
const pick = async (page, menu, id) => {
	await BTN(page, menu).click();
	await page.getByTestId(`ribbon-command-${id}`).locator('visible=true').click();
};
/** Open a menu and read which entries are checked (and which are disabled), then close it. */
const looks = async (page, menu) => {
	await BTN(page, menu).click();
	const items = page.locator('.dm [role^=menuitem]').locator('visible=true');
	await step(`${menu} menu is open`, items.first().waitFor({ state: 'visible', timeout: TIMEOUT }));
	const rows = await items.evaluateAll((l) => l.map((b) => ({ id: b.dataset.testid.replace('ribbon-command-', ''), on: b.getAttribute('aria-checked'), off: b.disabled })));
	await page.keyboard.press('Escape');
	await step(`${menu} menu closes`, items.first().waitFor({ state: 'hidden', timeout: TIMEOUT }));
	return rows;
};
const checked = (rows) => rows.filter((r) => r.on === 'true').map((r) => r.id).join();

const selectRange = async (page, from, to) => {
	await cell(page, from).click();
	await cell(page, to).click({ modifiers: ['Shift'] });
	await step(`${from}:${to} is the selection`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === `${from}:${to}`, { timeout: TIMEOUT, label: `selection ${from}:${to}` }));
};

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const sheetXml = (entries) => entries['xl/worksheets/sheet1.xml']().toString('utf8');
const bookXml = (entries) => entries['xl/workbook.xml']().toString('utf8');

const CHECKS = [
	{
		id: 'xlsx.page-layout-tab-sits-between-insert-and-formulas-with-excels-groups',
		// Catches: the tab missing, in the wrong place, or a group without its working controls.
		fn: async (page) => {
			const tabs = await page.locator('button[role=tab][data-t]').evaluateAll((l) => l.map((t) => t.dataset.t));
			if (tabs.indexOf('Page Layout') !== tabs.indexOf('Insert') + 1 || tabs.indexOf('Formulas') !== tabs.indexOf('Page Layout') + 1) return `tab order ${tabs.join()}`;
			const groups = await page.locator('[role=group].rg').evaluateAll((l) => l.filter((g) => g.offsetParent).map((g) => g.getAttribute('aria-label')));
			if (groups.join() !== 'Page Setup,Scale to Fit,Sheet Options,Print') return `groups are ${groups.join()}`;
			for (const id of ['margins', 'orientation', 'size', 'print-area', 'page.print-titles-dialog', 'width', 'height', 'page.scale', 'page.gridlines-print', 'page.headings-print', 'page.gridlines-view', 'page.headings-view', 'page.print']) {
				if ((await BTN(page, id).count()) !== 1) return `no visible ${id} control`;
			}
			const s = await setup(page);
			if (!s || s.o !== 'p' || s.p !== 1 || s.m !== 'normal' || s.s !== 100 || s.fw !== 0 || s.fh !== 0) return `a plain sheet reports ${JSON.stringify(s)}`;
			const sizes = await looks(page, 'size');
			if (sizes.map((r) => r.id).join() !== 'page.size:1,page.size:5,page.size:9,page.size:8,page.size:3' || checked(sizes) !== 'page.size:1') return `size menu ${JSON.stringify(sizes)}`;
			const area = await looks(page, 'print-area');
			if (!area.find((r) => r.id === 'page.print-area-clear')?.off) return 'Clear Print Area is live on a sheet without one';
			return null;
		},
	},
	{
		id: 'xlsx.page-layout-choices-reach-the-saved-file-in-schema-order-and-reopen-checked',
		// Catches: a choice that never reaches the file, a pageSetup that loses what it already held (horizontalDpi) or is
		// written before the margins, Fit to 1 page wide leaving the page count tall unset (it must be "automatic": 0), a
		// print area or titles without the sheet scope or the quotes around "Data Sheet", Print Gridlines saved as a headings
		// flag, and a reopened file whose controls show the defaults instead of the saved setup.
		fn: async (page, server) => {
			await pick(page, 'orientation', 'page.orientation:landscape');
			await pick(page, 'size', 'page.size:9');
			await pick(page, 'margins', 'page.margins:narrow');
			await pick(page, 'width', 'page.fit-width:1');
			await BTN(page, 'page.gridlines-print').click();
			await selectRange(page, 'A1', 'C4');
			await pick(page, 'print-area', 'page.print-area-set');
			await BTN(page, 'page.print-titles-dialog').click();
			const rows = page.getByTestId('print-titles-rows');
			await step('the Print Titles box opens', rows.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await rows.fill('$1:$2');
			await page.getByTestId('print-titles-ok').click();
			await step('the Print Titles box closes', rows.waitFor({ state: 'hidden', timeout: TIMEOUT }));
			await waitSetup(page, (s) => s.o === 'l' && s.p === 9 && s.m === 'narrow' && s.fw === 1 && s.gp === true && s.pa === true && s.pt === '$1:$2', 'every choice is reported');
			const entries = await saved(page);
			const xml = sheetXml(entries);
			const want = [
				'<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>',
				'<printOptions gridLines="1"/>',
				'<pageMargins left="0.25" right="0.25" top="0.75" bottom="0.75" header="0.3" footer="0.3"/>',
				'<pageSetup paperSize="9" horizontalDpi="600" orientation="landscape" fitToHeight="0"/>',
			];
			for (const w of want) if (!xml.includes(w)) return `the saved sheet lacks ${w}: ${xml}`;
			const at = ['<sheetData', '<printOptions', '<pageMargins', '<pageSetup'].map((t) => xml.indexOf(t));
			if (at.some((n, i) => n < 0 || (i && n < at[i - 1]))) return `the saved elements are out of order: ${at.join()}`;
			const book = bookXml(entries);
			if (!book.includes('<definedName name="_xlnm.Print_Area" localSheetId="0">\'Data Sheet\'!$A$1:$C$4</definedName>')) return `no scoped print area: ${book}`;
			if (!book.includes('<definedName name="_xlnm.Print_Titles" localSheetId="0">\'Data Sheet\'!$1:$2</definedName>')) return `no scoped print titles: ${book}`;

			const bytes = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			const second = await page.context().newPage();
			await open(second, server.url, Buffer.from(bytes));
			await waitSetup(second, (s) => s.o === 'l' && s.pa === true, 'the reopened file reports its setup');
			const lookups = {
				orientation: ['page.orientation:landscape'],
				size: ['page.size:9'],
				margins: ['page.margins:narrow'],
				width: ['page.fit-width:1'],
				height: ['page.fit-height:0'],
			};
			for (const [menu, on] of Object.entries(lookups)) {
				const got = checked(await looks(second, menu));
				if (got !== on.join()) return `after reopen the ${menu} menu checks ${got}, want ${on}`;
			}
			const area = await looks(second, 'print-area');
			if (area.find((r) => r.id === 'page.print-area-clear')?.off !== false) return 'after reopen Clear Print Area is off';
			for (const [id, want] of [['page.gridlines-print', 'true'], ['page.headings-print', 'false']]) {
				const got = await BTN(second, id).getAttribute('aria-checked');
				if (got !== want) return `after reopen ${id} is aria-checked=${got}, want ${want}`;
			}
			if (!(await BTN(second, 'page.scale').isDisabled())) return 'the Scale box is live while the sheet is fit to one page wide';
			await BTN(second, 'page.print-titles-dialog').click();
			const box = second.getByTestId('print-titles-rows');
			await step('the Print Titles box opens with the saved rows', box.waitFor({ state: 'visible', timeout: TIMEOUT }));
			const shown = await box.inputValue();
			if (shown !== '$1:$2') return `the Print Titles box shows "${shown}", want $1:$2`;
			await second.getByTestId('print-titles-cancel').click();
			return null;
		},
	},
	{
		id: 'xlsx.page-layout-scale-and-fit-exclude-each-other-and-clear-removes-the-print-area',
		// Catches: a typed Scale kept while fit-to-page stays on (the printout would ignore it), Fit to 1 page leaving the
		// Scale box live, going back to Automatic leaving fitToPage on, and Clear Print Area leaving the name in the file.
		fn: async (page) => {
			const box = BTN(page, 'page.scale');
			await box.fill('80%');
			await box.press('Enter');
			await waitSetup(page, (s) => s.s === 80, 'scale is 80');
			let xml = sheetXml(await saved(page));
			if (!/<pageSetup [^>]*scale="80"/.test(xml) || /fitToPage/.test(xml)) return `scale 80 saved as ${xml}`;
			await pick(page, 'height', 'page.fit-height:1');
			await waitSetup(page, (s) => s.fh === 1, 'fit one page tall');
			xml = sheetXml(await saved(page));
			if (!/<pageSetUpPr fitToPage="1"\/>/.test(xml) || !/fitToWidth="0"/.test(xml)) return `fit one page tall saved as ${xml}`;
			await step('the Scale box turns off', pollUntil(page, () => document.querySelector('[data-testid="ribbon-command-page.scale"]').disabled, null, (d) => d === true, { timeout: TIMEOUT, label: 'scale disabled' }));
			await pick(page, 'height', 'page.fit-height:0');
			await waitSetup(page, (s) => s.fh === 0 && s.fw === 0, 'both Automatic');
			xml = sheetXml(await saved(page));
			// Both Automatic prints at the sheet's own scale again (as Excel does), so the 80 typed before is back in force.
			if (/fitToPage/.test(xml) || !/<pageSetup [^>]*scale="80"/.test(xml)) return `both Automatic saved as ${xml}`;
			await selectRange(page, 'A1', 'B2');
			await pick(page, 'print-area', 'page.print-area-set');
			await waitSetup(page, (s) => s.pa === true, 'print area is set');
			await pick(page, 'print-area', 'page.print-area-clear');
			await waitSetup(page, (s) => s.pa === false, 'print area is cleared');
			const book = bookXml(await saved(page));
			if (/Print_Area/.test(book)) return `Clear Print Area left the name: ${book}`;
			return null;
		},
	},
	{
		id: 'xlsx.page-layout-choice-is-one-undo-step',
		// Catches: a choice taking more than one Ctrl+Z, one Ctrl+Z also undoing the choice before it, and an undone choice
		// still in the saved file.
		fn: async (page) => {
			await pick(page, 'orientation', 'page.orientation:landscape');
			await waitSetup(page, (s) => s.o === 'l', 'landscape');
			await BTN(page, 'page.gridlines-print').click();
			await waitSetup(page, (s) => s.gp === true, 'gridlines print on');
			await cell(page, 'A1').click();
			await page.keyboard.press('Control+z');
			await waitSetup(page, (s) => s.gp === false && s.o === 'l', 'one undo takes only Print Gridlines back');
			let xml = sheetXml(await saved(page));
			if (/gridLines/.test(xml) || !/orientation="landscape"/.test(xml)) return `after one undo the sheet is ${xml}`;
			await page.keyboard.press('Control+z');
			await waitSetup(page, (s) => s.o === 'p', 'the second undo takes the orientation back');
			xml = sheetXml(await saved(page));
			if (/orientation/.test(xml)) return `after two undos the sheet still has an orientation: ${xml}`;
			return null;
		},
	},
	{
		id: 'xlsx.page-layout-refusals-reach-the-host-and-change-nothing',
		// Catches: a Scale outside 10 to 400 clamped or written, a refusal swallowed instead of reaching nitro-error, Print
		// Titles that are columns accepted, and a refusal closing the Print Titles box without saying why.
		fn: async (page) => {
			const box = BTN(page, 'page.scale');
			await box.fill('500');
			await box.press('Enter');
			await step('the engine refusal reaches the host', pollUntil(page, () => window.__nitroErrors.slice(), null, (e) => e.some((m) => /page_scale_invalid/.test(m)), { timeout: TIMEOUT, label: 'nitro-error page_scale_invalid' }));
			await step('the box shows the old value again', pollUntil(page, () => document.querySelector('[data-testid="ribbon-command-page.scale"]').value, null, (v) => v === '100%', { timeout: TIMEOUT, label: 'scale box value' }));
			await BTN(page, 'page.print-titles-dialog').click();
			const rows = page.getByTestId('print-titles-rows');
			await step('the Print Titles box opens', rows.waitFor({ state: 'visible', timeout: TIMEOUT }));
			await rows.fill('A:B');
			await page.getByTestId('print-titles-ok').click();
			await step('the box says why', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="print-titles-error"]').textContent, null, (t) => /row/i.test(t), { timeout: TIMEOUT, label: 'refusal text' }));
			if (!(await rows.isVisible())) return 'the Print Titles box closed on a refusal';
			await page.getByTestId('print-titles-cancel').click();
			await step('the box closes', rows.waitFor({ state: 'hidden', timeout: TIMEOUT }));
			const xml = sheetXml(await saved(page));
			const book = bookXml(await saved(page));
			if (/scale=/.test(xml) || /Print_Titles/.test(book)) return `a refused value was written: ${xml} ${book}`;
			// The refusal is the expected outcome here: take it out so the harness does not read it as a failure.
			await page.evaluate(() => window.__nitroErrors.splice(0));
			return null;
		},
	},
];

export async function runXlsxPageLayoutChecks(browserNames) {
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
						const errors = await page.evaluate(() => window.__nitroErrors.slice());
						if (!msg && errors.length) msg = `nitro-error: ${errors.join(' | ')}`;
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
	const summary = `xlsx page layout: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxPageLayoutChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
