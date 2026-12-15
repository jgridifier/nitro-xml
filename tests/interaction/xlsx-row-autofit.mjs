// SPDX-License-Identifier: MIT
/**
 * xlsx row heights as Excel keeps them. An automatic row (no customHeight) grows to fit wrapped text typed into it and a
 * larger font, and a row the file sized by hand is left alone. Double-clicking a row-header border, and Home > Format >
 * AutoFit Row Height on several rows, fit each row to its content and make it automatic again (customHeight cleared), as
 * one undo step. The saved file writes `ht` without customHeight for an automatic row, and a reopened file keeps the
 * heights. A refused command from the chrome and from `execCommand` reaches nitro-error (#1278).
 * Real mouse and keys against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-row-autofit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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
const LONG = 'alpha beta gamma delta epsilon zeta eta theta iota kappa lambda';
const str = (ref, text, s = 0) => `<c r="${ref}"${s ? ` s="${s}"` : ''} t="inlineStr"><is><t>${text}</t></is></c>`;

/**
 * One sheet, default row height. A2 holds `x` (the font-size check). A3 is a wrapped, empty cell (typing). Rows 5 and 10 are
 * 60pt and 90pt by hand and hold a short text, rows 6, 9 and 14 are 15pt by hand and hold a long wrapped text: those rows are
 * the AutoFit targets. Row 12 is 15pt by hand and holds `x`: a font-size increase must leave it alone.
 */
const workbook = () => {
	const sheet =
		`${XML}<worksheet ${NS}><sheetData>` +
		`<row r="2">${str('A2', 'x')}</row>` +
		`<row r="3"><c r="A3" s="1"/></row>` +
		`<row r="5" ht="60" customHeight="1">${str('A5', 'short')}</row>` +
		`<row r="6" ht="15" customHeight="1">${str('A6', LONG, 1)}</row>` +
		`<row r="8" ht="60" customHeight="1">${str('A8', 'short')}</row>` +
		`<row r="9" ht="15" customHeight="1">${str('A9', LONG, 1)}</row>` +
		`<row r="10" ht="90" customHeight="1">${str('A10', 'x')}</row>` +
		`<row r="12" ht="15" customHeight="1">${str('A12', 'x')}</row>` +
		'</sheetData></worksheet>';
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf applyAlignment="1"><alignment wrapText="1"/></xf></cellXfs></styleSheet>`],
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
			const tabs = [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim());
			const a2 = el.shadowRoot.querySelector('[data-testid="cell-A2"]');
			return tabs.join() === 'Data' && !!a2 && a2.textContent.trim() === 'x';
		},
		null,
		{ timeout: TIMEOUT, polling: 'raf' },
	);

/** The demo with this test's workbook loaded as an editor. */
const open = async (page, base, bytes = workbook()) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__nitroErrors = [];
		document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__nitroErrors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'rows.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('workbook opens', opened(page));
};

/** Painted height in px of each row header, keyed by the row number shown. */
const rowHeights = (page) =>
	inEl(page, 'xlsx', (el, sr) => Object.fromEntries([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().height)])));
const waitRows = (page, ok, label) =>
	pollUntil(
		page,
		() => {
			const sr = document.querySelector('nitro-xlsx').shadowRoot;
			return Object.fromEntries([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => [h.textContent.trim(), Math.round(h.getBoundingClientRect().height)]));
		},
		null,
		ok,
		{ timeout: TIMEOUT, label },
	);

/** Where row `n` (1-based) is: the middle of its header and its bottom border. */
const rowHdr = (page, n) =>
	inEl(
		page,
		'xlsx',
		(el, sr, i) => {
			const hd = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === i);
			if (!hd) return null;
			const r = hd.getBoundingClientRect();
			return { x: r.left + r.width / 2, midY: r.top + r.height / 2, bottomY: r.bottom, height: r.height };
		},
		n - 1,
	);

const goTo = async (page, ref) => {
	await page.locator('.xfb-name').click();
	await page.keyboard.type(ref);
	await page.keyboard.press('Enter');
	await step(`selection is ${ref}`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const sheetXml = async (page) => (await saved(page))['xl/worksheets/sheet1.xml']().toString('utf8');
const rowTag = (xml, n) => new RegExp(`<row [^>]*\\br="${n}"[^>]*>`).exec(xml)?.[0] ?? null;
/** The `<row>` start tag of each row in `rows`, as a problem string when one is not automatic and `ht`-sized as wanted. */
const autoRowProblem = (xml, n, wantHt) => {
	const tag = rowTag(xml, n);
	if (!tag) return `saved sheet has no <row r="${n}">`;
	if (/customHeight/.test(tag)) return `row ${n} saved with customHeight: ${tag}`;
	if (wantHt && !/\bht="/.test(tag)) return `row ${n} saved without ht: ${tag}`;
	if (!wantHt && /\bht="/.test(tag)) return `row ${n} saved with an ht it should not have: ${tag}`;
	return null;
};

const CHECKS = [
	{
		id: 'xlsx.typed-wrapped-text-grows-an-automatic-row-and-survives-save',
		// Catches: wrapped text typed into an automatic row leaving it one line tall, the growth being a second undo step,
		// the height saved with customHeight (Excel would never re-fit it) or not saved, and a reopened file losing the height.
		fn: async (page, server) => {
			const before = (await rowHeights(page))['3'];
			await goTo(page, 'A3');
			await page.keyboard.type(LONG);
			await page.keyboard.press('Enter');
			const grown = await step('row 3 grows', waitRows(page, (s) => s['3'] > before + 20, 'row 3 taller'));
			const xml = await sheetXml(page);
			const problem = autoRowProblem(xml, 3, true);
			if (problem) return problem;
			const bytes = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			await page.keyboard.press('Control+z');
			await step('one undo takes text and height back', waitRows(page, (s) => s['3'] === before, 'row 3 back'));
			const second = await page.context().newPage();
			await open(second, server.url, Buffer.from(bytes));
			const again = await step('row 3 keeps its height', waitRows(second, (s) => s['3'] === grown['3'], 'row 3 as saved'));
			if (again['5'] !== 80) return `a hand-sized row changed on reopen: row 5 is ${again['5']}px, want 80`;
			return null;
		},
	},
	{
		id: 'xlsx.font-size-grows-an-automatic-row-and-leaves-a-hand-sized-one',
		// Catches: a larger font leaving the row too short for it, the growth not undoing with the font, and the same
		// increase overriding a row sized by hand.
		fn: async (page) => {
			const before = await rowHeights(page);
			const fontOf = () => parseFloat(getComputedStyle(document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-A12"] .xg-t')).fontSize);
			const was = await page.evaluate(fontOf);
			await goTo(page, 'A12');
			const grow = page.getByTestId('ribbon-command-home.grow-font').locator('visible=true');
			await grow.click();
			await step('A12 takes the larger font', pollUntil(page, fontOf, null, (s) => s > was + 0.5, { timeout: TIMEOUT, label: 'A12 font size' }));
			if ((await rowHeights(page))['12'] !== before['12']) return `hand-sized row 12 went from ${before['12']}px to ${(await rowHeights(page))['12']}px`;
			await goTo(page, 'A2');
			for (let i = 0; i < 3; i++) await grow.click();
			const big = await step('row 2 grows', waitRows(page, (s) => s['2'] >= 28, 'row 2 fits 16pt'));
			if (big['2'] > 40) return `row 2 is ${big['2']}px for a 16pt font`;
			const xml = await sheetXml(page);
			const problem = autoRowProblem(xml, 2, true);
			if (problem) return problem;
			await page.keyboard.press('Control+z');
			await step('one undo takes one step of growth back', waitRows(page, (s) => s['2'] < big['2'] && s['2'] > before['2'], 'row 2 one step smaller'));
			return null;
		},
	},
	{
		id: 'xlsx.row-border-double-click-fits-the-content',
		// Catches: a double-click that sets the 15pt default instead of fitting (a tall hand-sized row must shrink to its
		// text, a short one with wrapped text must grow), customHeight kept on the fitted row, and a second undo step.
		fn: async (page) => {
			const before = await rowHeights(page);
			if (before['5'] !== 80 || before['6'] !== 20) return `fixture rows are ${before['5']}px and ${before['6']}px, want 80 and 20`;
			const r5 = await rowHdr(page, 5);
			await page.mouse.move(r5.x, r5.bottomY - 2);
			await page.mouse.dblclick(r5.x, r5.bottomY - 2);
			await step('row 5 shrinks to one line', waitRows(page, (s) => s['5'] === 20, 'row 5 fitted'));
			const r6 = await rowHdr(page, 6);
			await page.mouse.move(r6.x, r6.bottomY - 2);
			await page.mouse.dblclick(r6.x, r6.bottomY - 2);
			const fitted = await step('row 6 grows to its wrapped text', waitRows(page, (s) => s['6'] > 40, 'row 6 fitted'));
			const xml = await sheetXml(page);
			const p5 = autoRowProblem(xml, 5, false);
			if (p5) return p5;
			const p6 = autoRowProblem(xml, 6, true);
			if (p6) return p6;
			await page.keyboard.press('Control+z');
			await step('one undo puts row 6 back', waitRows(page, (s) => s['6'] === 20 && s['5'] === 20, 'row 6 hand-sized again'));
			await page.keyboard.press('Control+z');
			await step('a second undo puts row 5 back', waitRows(page, (s) => s['5'] === 80, 'row 5 hand-sized again'));
			if (fitted['6'] > 400) return `row 6 is ${fitted['6']}px`;
			return null;
		},
	},
	{
		id: 'xlsx.format-menu-autofit-row-height-on-several-rows',
		// Catches: Home > Format > AutoFit Row Height doing nothing, fitting only the active row, leaving customHeight on the
		// fitted rows, and needing one Ctrl+Z per row.
		fn: async (page) => {
			const before = await rowHeights(page);
			if (before['8'] !== 80 || before['9'] !== 20 || before['10'] !== 120) return `fixture rows 8 to 10 are ${before['8']}, ${before['9']}, ${before['10']}px`;
			const a = await rowHdr(page, 8);
			const c = await rowHdr(page, 10);
			await page.mouse.click(a.x, a.midY);
			await page.keyboard.down('Shift');
			await page.mouse.click(c.x, c.midY);
			await page.keyboard.up('Shift');
			await step('rows 8:10 are selected', pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => /^(A?8:A?10|8:10|A8:XFD10)$/.test(s), { timeout: TIMEOUT, label: 'selection 8:10' }));
			// The Format menu entry runs this command; the menu itself is not on main yet.
			await page.evaluate(() => document.querySelector('nitro-xlsx').execCommand('format.autofit-rows'));
			const fitted = await step('rows 8 to 10 fit', waitRows(page, (s) => s['8'] === 20 && s['9'] > 40 && s['10'] === 20, 'rows fitted'));
			const xml = await sheetXml(page);
			for (const [n, ht] of [[8, false], [9, true], [10, false]]) {
				const problem = autoRowProblem(xml, n, ht);
				if (problem) return problem;
			}
			if (fitted['5'] !== before['5']) return `row 5, outside the selection, went from ${before['5']}px to ${fitted['5']}px`;
			await page.keyboard.press('Control+z');
			await step('one undo puts all three rows back', waitRows(page, (s) => s['8'] === 80 && s['9'] === 20 && s['10'] === 120, 'rows hand-sized again'));
			return null;
		},
	},
	{
		id: 'xlsx.refused-commands-reach-nitro-error',
		// Catches: a refused command from `execCommand` or from a click in the chrome rejecting with nobody listening, so the
		// host hears no nitro-error and the user is told nothing (#1278); and the refusal changing the workbook.
		fn: async (page) => {
			await goTo(page, 'A1');
			const count = () => page.evaluate(() => window.__nitroErrors.length);
			await page.evaluate(() => document.querySelector('nitro-xlsx').execCommand('home.fill-down'));
			await step('execCommand refusal is reported', pollUntil(page, () => window.__nitroErrors.length, null, (n) => n === 1, { timeout: TIMEOUT, label: 'one nitro-error' }));
			await page.evaluate(() => {
				const el = document.querySelector('nitro-xlsx');
				const b = document.createElement('button');
				b.dataset.a = 'cmd';
				b.dataset.g = 'home.fill-down';
				b.setAttribute('data-testid', 'refused-chrome-button');
				el._ch.appendChild(b);
				b.click();
			});
			await step('chrome click refusal is reported', pollUntil(page, () => window.__nitroErrors.length, null, (n) => n === 2, { timeout: TIMEOUT, label: 'two nitro-errors' }));
			const errors = await page.evaluate(() => window.__nitroErrors.slice());
			if (!errors.every((e) => /fill/i.test(e))) return `unexpected errors: ${errors.join(' | ')}`;
			if ((await count()) !== 2) return `${await count()} errors, want 2`;
			if (await inEl(page, 'xlsx', (el) => el.dirty)) return 'a refused command marked the workbook as changed';
			return null;
		},
	},
];

export async function runXlsxRowAutofitChecks(browserNames) {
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
	const summary = `xlsx row autofit: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxRowAutofitChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
