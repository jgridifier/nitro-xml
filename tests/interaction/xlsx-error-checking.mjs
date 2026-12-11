// SPDX-License-Identifier: MIT
/**
 * xlsx error checking as Excel does it (#1262). A flagged active cell (a number stored as text, a formula that differs
 * from the two around it, an error value) gets a "!" smart tag beside it; its menu names the error, offers the fix where
 * there is one, Ignore Error and Edit in Formula Bar, and opens by mouse and by Alt+Shift+F10. Convert to Number turns
 * every flagged text number of the selection into a number as one undo step. Ignore Error is saved as `<ignoredErrors>`
 * beside the ones the file already had, and a reopened file honours both. Right-aligned text that overflows is clipped
 * by a non-empty neighbour instead of painting over it.
 * Real mouse and keys against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-error-checking.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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
const LONG = 'a long right aligned text that cannot fit its cell';
const str = (ref, text, s = 0) => `<c r="${ref}"${s ? ` s="${s}"` : ''} t="inlineStr"><is><t>${text}</t></is></c>`;
const num = (ref, v) => `<c r="${ref}"><v>${v}</v></c>`;
const fml = (ref, f, v) => `<c r="${ref}"><f>${f}</f><v>${v}</v></c>`;

/**
 * A1 "123", A2 "45.5" with a quote prefix, A3 "abc" (not a number), A4 "99" (the file already ignores it), A5 "7" in a
 * Text-formatted cell: A1, A2 and A5 are numbers stored as text. C3 is the odd formula out of column C; D1 divides by
 * zero. E8 holds text and F8, right aligned, a text too long for it; F9 is the same with an empty neighbour E9.
 */
const workbook = () => {
	const rows = [
		`<row r="1">${str('A1', '123')}${num('B1', 1)}${fml('C1', 'B1*2', 2)}<c r="D1" t="e"><f>1/0</f><v>#DIV/0!</v></c></row>`,
		`<row r="2">${str('A2', '45.5', 1)}${num('B2', 2)}${fml('C2', 'B2*2', 4)}</row>`,
		`<row r="3">${str('A3', 'abc')}${num('B3', 3)}${fml('C3', 'B3+1', 4)}</row>`,
		`<row r="4">${str('A4', '99')}${num('B4', 4)}${fml('C4', 'B4*2', 8)}</row>`,
		`<row r="5">${str('A5', '7', 2)}${num('B5', 5)}${fml('C5', 'B5*2', 10)}</row>`,
		`<row r="8">${str('E8', 'left')}${str('F8', LONG, 3)}</row>`,
		`<row r="9">${str('F9', LONG, 3)}</row>`,
	];
	const sheet = `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData><ignoredErrors><ignoredError sqref="A4" numberStoredAsText="1"/></ignoredErrors></worksheet>`;
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="4"><xf/><xf quotePrefix="1"/><xf numFmtId="49" applyNumberFormat="1"/><xf applyAlignment="1"><alignment horizontal="right"/></xf></cellXfs></styleSheet>`],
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
			return !!el.document && !el.document._eR && !!a1 && a1.textContent.trim() === '123';
		},
		null,
		{ timeout: TIMEOUT, polling: 'raf' },
	);

/** The demo with this test's workbook loaded as an editor. */
const open = async (page, base, bytes = workbook()) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'errors.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('workbook opens', opened(page));
	await page.evaluate(() => {
		window.__nitroErrors = [];
		document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__nitroErrors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
	});
};

const cell = (page, ref) => page.getByTestId(`cell-${ref}`);
const tag = (page) => page.getByTestId('error-smart-tag');
const menuItem = (page, label) => page.getByTestId('error-menu-item').filter({ hasText: new RegExp(`^${label}$`) });

/** Cells whose green triangle is painted. */
const marks = (page) =>
	inEl(page, 'xlsx', (el, sr) =>
		[...sr.querySelectorAll('[data-testid^="cell-"]')]
			.filter((c) => c.querySelector('.xg-er'))
			.map((c) => c.dataset.testid.slice(5))
			.sort()
			.join(),
	);
const waitMarks = (page, want, label) => pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[data-testid^="cell-"]')].filter((c) => c.querySelector('.xg-er')).map((c) => c.dataset.testid.slice(5)).sort().join(), null, (s) => s === want, { timeout: TIMEOUT, label });

const selectCell = async (page, ref) => {
	await cell(page, ref).click();
	await step(`${ref} is the selection`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};
/** What the engine says flags the active cell. */
const flagOf = (page) => inEl(page, 'xlsx', (el) => el.shellAction('host-error-check'));

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const sheetXmlOf = (entries) => entries['xl/worksheets/sheet1.xml']().toString('utf8');
const cellTag = (xml, ref) => new RegExp(`<c r="${ref}"[^>]*?(?:/>|>[\\s\\S]*?</c>)`).exec(xml)?.[0] ?? null;
/** The `<xf>` of cell style index `s` in a saved styles part. */
const xfOf = (styles, s) => (/<cellXfs[^>]*>([\s\S]*?)<\/cellXfs>/.exec(styles)?.[1].match(/<xf\b[^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g) ?? [])[s] ?? null;
const styleOf = (tagText) => +(/\bs="(\d+)"/.exec(tagText)?.[1] ?? 0);

const CHECKS = [
	{
		id: 'xlsx.smart-tag-names-the-error-and-opens-by-mouse-and-keyboard',
		// Catches: no "!" button on a flagged cell, a menu without the error's name or a fix, a menu offering a dead Help or
		// Options entry, Alt+Shift+F10 doing nothing, the tag showing on an unflagged cell, and an error value's heading
		// not naming the error.
		fn: async (page) => {
			// The error menu and tip exist from the start but must not answer a role query while closed: the notes test
			// reads the open cell menu as the first `[role=menu]` of the shadow root and got this empty one.
			await step('the error menu is attached', pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="error-menu"]'), null, (v) => v, { timeout: TIMEOUT, label: 'error menu attached' }));
			const roles = () => page.evaluate(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[role=menu], [role=tooltip][data-testid="error-tip"]')].map((n) => `${n.getAttribute('role')}:${n.dataset.testid}`));
			const before = await roles();
			if (before.length) return `before any flagged cell is visited the shadow root has ${before.join(',')}`;
			await selectCell(page, 'A1');
			await step('the smart tag shows beside A1', tag(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await tag(page).hover();
			const tip = await step('hovering shows the description', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="error-tip"]').innerText, null, (t) => /Number Stored as Text/.test(t), { timeout: TIMEOUT, label: 'tip text' }));
			if (!/formatted as text|apostrophe/i.test(tip)) return `the tip says only: ${tip}`;
			await tag(page).click();
			await step('the menu opens by mouse', page.getByTestId('error-menu').waitFor({ state: 'visible', timeout: TIMEOUT }));
			const open = await roles();
			if (open.join() !== 'menu:error-menu') return `with the error menu open the menu/tooltip roles are ${open.join(',')}, want menu:error-menu`;
			const heading = await page.getByTestId('error-menu-heading').innerText();
			if (heading !== 'Number Stored as Text') return `menu heading is "${heading}"`;
			const items = await page.getByTestId('error-menu-item').allInnerTexts();
			if (items.join('|') !== 'Convert to Number|Ignore Error|Edit in Formula Bar') return `menu items are ${items.join('|')}`;
			await page.keyboard.press('Escape');
			await step('Escape closes the menu', page.getByTestId('error-menu').waitFor({ state: 'hidden', timeout: TIMEOUT }));
			const closed = await roles();
			if (closed.length) return `after the menu closes the shadow root still has ${closed.join(',')}`;
			await page.keyboard.press('Alt+Shift+F10');
			await step('Alt+Shift+F10 opens the menu', page.getByTestId('error-menu').waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.keyboard.press('Escape');
			await selectCell(page, 'A3');
			await step('an unflagged cell has no tag', tag(page).waitFor({ state: 'hidden', timeout: TIMEOUT }));
			await selectCell(page, 'D1');
			await step('the smart tag shows beside D1', tag(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await tag(page).click();
			await step('the error value menu opens', page.getByTestId('error-menu').waitFor({ state: 'visible', timeout: TIMEOUT }));
			const errHeading = await page.getByTestId('error-menu-heading').innerText();
			if (errHeading !== 'Divide by Zero Error') return `#DIV/0! heading is "${errHeading}"`;
			const errItems = await page.getByTestId('error-menu-item').allInnerTexts();
			if (errItems.join('|') !== 'Ignore Error|Edit in Formula Bar') return `error value menu items are ${errItems.join('|')}`;
			return null;
		},
	},
	{
		id: 'xlsx.convert-to-number-on-a-selection-is-one-undo-step',
		// Catches: Convert to Number touching only the active cell, converting a cell that is not flagged (the text "abc", the
		// ignored A4), keeping the quote prefix or the Text format so the cell stays text, saving the number as a string, and
		// one Ctrl+Z not putting every cell back.
		fn: async (page) => {
			if ((await marks(page)) !== 'A1,A2,A5,C3,D1') return `flagged cells at open are ${await marks(page)}, want A1,A2,A5,C3,D1`;
			await cell(page, 'A1').click();
			await cell(page, 'A5').click({ modifiers: ['Shift'] });
			await step('A1:A5 is selected', pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === 'A1:A5', { timeout: TIMEOUT, label: 'selection A1:A5' }));
			await tag(page).click();
			await menuItem(page, 'Convert to Number').click();
			await step('the text numbers become numbers', waitMarks(page, 'C3,D1', 'only C3 and D1 stay flagged'));
			const entries = await saved(page);
			const xml = sheetXmlOf(entries);
			const want = { A1: '123', A2: '45.5', A5: '7' };
			for (const [ref, v] of Object.entries(want)) {
				const t = cellTag(xml, ref);
				if (!t || /\bt="/.test(t.split('>')[0]) || !new RegExp(`<v>${v}</v>`).test(t)) return `${ref} saved as ${t}, want the number ${v}`;
			}
			for (const ref of ['A3', 'A4']) {
				const t = cellTag(xml, ref);
				if (!t || !/\bt="(s|inlineStr|str)"/.test(t)) return `${ref} was not flagged and must stay text, saved as ${t}`;
			}
			const styles = entries['xl/styles.xml']().toString('utf8');
			for (const ref of ['A2', 'A5']) {
				const xf = xfOf(styles, styleOf(cellTag(xml, ref)));
				if (xf && /quotePrefix="1"/.test(xf)) return `${ref} still has its quote prefix: ${xf}`;
				if (xf && /numFmtId="49"/.test(xf)) return `${ref} is still Text formatted: ${xf}`;
			}
			await page.keyboard.press('Control+z');
			await step('one undo puts all three back', waitMarks(page, 'A1,A2,A5,C3,D1', 'A1, A2 and A5 flagged again'));
			const back = cellTag(sheetXmlOf(await saved(page)), 'A1');
			if (!back || !/\bt="(s|inlineStr|str)"/.test(back)) return `after undo A1 is saved as ${back}, want text`;
			return null;
		},
	},
	{
		id: 'xlsx.ignore-error-is-saved-beside-the-existing-ones-and-honoured-on-reopen',
		// Catches: Ignore Error leaving the triangle, not reaching the saved file as <ignoredErrors>, dropping the ignored
		// range the file already had, a reopened file flagging an ignored cell again, and one cell's Ignore hiding its
		// neighbours.
		fn: async (page, server) => {
			await selectCell(page, 'A1');
			await tag(page).click();
			await menuItem(page, 'Ignore Error').click();
			await step('A1 is no longer flagged', waitMarks(page, 'A2,A5,C3,D1', 'A1 unmarked, A2 and A5 still marked'));
			const flag = await flagOf(page);
			if (flag.finding !== null) return `the engine still flags A1: ${JSON.stringify(flag)}`;
			const entries = await saved(page);
			const xml = sheetXmlOf(entries);
			const block = /<ignoredErrors>[\s\S]*?<\/ignoredErrors>/.exec(xml)?.[0];
			if (!block) return 'the saved sheet has no <ignoredErrors>';
			const ranges = [...block.matchAll(/<ignoredError sqref="([^"]+)" numberStoredAsText="1"\/>/g)].flatMap((m) => m[1].split(' ')).sort().join();
			if (ranges !== 'A1,A4') return `saved ignoredErrors cover ${ranges}: ${block}`;
			const bytes = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			const second = await page.context().newPage();
			await open(second, server.url, Buffer.from(bytes));
			await step('the reopened file flags what is still flagged', waitMarks(second, 'A2,A5,C3,D1', 'A2, A5, C3 and D1 marked'));
			await cell(second, 'A1').click();
			await step('A1 is not flagged after reopen', pollUntil(second, async () => (await document.querySelector('nitro-xlsx').shellAction('host-error-check')).finding, null, (f) => f === null, { timeout: TIMEOUT, label: 'A1 unflagged' }));
			return null;
		},
	},
	{
		id: 'xlsx.copy-formula-from-above-fixes-an-inconsistent-formula',
		// Catches: no smart tag on the formula that differs from the two around it, the menu missing Copy Formula from Above,
		// the fix copying the neighbour's text instead of moving it to the cell (B2*2 pasted unmoved), and the fix not
		// clearing the flag.
		fn: async (page) => {
			await selectCell(page, 'C3');
			await tag(page).click();
			const heading = await page.getByTestId('error-menu-heading').innerText();
			if (heading !== 'Inconsistent Formula') return `menu heading is "${heading}"`;
			const items = await page.getByTestId('error-menu-item').allInnerTexts();
			if (items.join('|') !== 'Copy Formula from Above|Ignore Error|Edit in Formula Bar') return `menu items are ${items.join('|')}`;
			await menuItem(page, 'Copy Formula from Above').click();
			await step('C3 is no longer flagged', waitMarks(page, 'A1,A2,A5,D1', 'C3 unmarked'));
			const xml = sheetXmlOf(await saved(page));
			const t = cellTag(xml, 'C3');
			if (!t || !/<f>B3\*2<\/f>/.test(t)) return `C3 saved as ${t}, want the formula B3*2`;
			await page.keyboard.press('Control+z');
			await step('one undo brings the old formula back', waitMarks(page, 'A1,A2,A5,C3,D1', 'C3 flagged again'));
			return null;
		},
	},
	{
		id: 'xlsx.right-aligned-overflow-stops-at-a-non-empty-neighbour',
		// Catches: right-aligned text that does not fit painting over the text of the non-empty cell on its left (Excel clips
		// it at the neighbour) and, as the control, the same text no longer running over an empty neighbour.
		fn: async (page) => {
			const top = (ref) =>
				page.evaluate((r) => {
					const sr = document.querySelector('nitro-xlsx').shadowRoot;
					const c = sr.querySelector(`[data-testid="cell-${r}"]`);
					const b = c.getBoundingClientRect();
					const hit = sr.elementsFromPoint(b.left + b.width / 2, b.top + b.height / 2).find((n) => n.closest && n.closest('[data-testid^="cell-"]'));
					return hit ? hit.closest('[data-testid^="cell-"]').dataset.testid : null;
				}, ref);
			const f8 = await top('E8');
			if (f8 !== 'cell-E8') return `the middle of E8 ("left") is covered by ${f8}`;
			const spill = await page.evaluate(() => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				const left = (r) => sr.querySelector(`[data-testid="cell-${r}"]`).getBoundingClientRect().left;
				const box = (r) => sr.querySelector(`[data-testid="cell-${r}"] .xg-t`).getBoundingClientRect().left;
				return { f8: left('F8') - box('F8'), f9: left('F9') - box('F9') };
			});
			if (spill.f9 < 5) return `with an empty neighbour F9's text should run left of its cell, it runs ${spill.f9}px`;
			return null;
		},
	},
];

export async function runXlsxErrorCheckingChecks(browserNames) {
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
	const summary = `xlsx error checking: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxErrorCheckingChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
