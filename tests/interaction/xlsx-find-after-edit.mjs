// SPDX-License-Identifier: MIT
/**
 * xlsx Find and hyperlinks read the workbook as edited (#1264), against the xlsx demo with a real mouse and keyboard:
 *  - a value typed into a cell and filled down is found by the header search box, every copy of it;
 *  - a value that was deleted is no longer found;
 *  - a hyperlink that an edit moved (Insert Row) opens from the cell it moved to.
 * The search box drives the engine's `search`; the link click drives `hyperlink-at`: both used to re-parse the file as
 * opened once an edit session existed. (Ctrl+F opens the Find dialog, which reads the edit host and was never affected.)
 * Chromium by default (SELECTION_BROWSERS=...). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-find-after-edit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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
const PKG = 'http://schemas.openxmlformats.org/package/2006/relationships';
const LINK = 'https://example.com/as-opened';

const text = (ref, s) => `<c r="${ref}" t="inlineStr"><is><t>${s}</t></is></c>`;
/** Sheet "Find": A1 `a`, B1 `link` (an external hyperlink on B1), and room in column D for the typed value. */
const workbook = () =>
	zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="${PKG}"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Find" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="${PKG}"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`],
		['xl/worksheets/_rels/sheet1.xml.rels', `${XML}<Relationships xmlns="${PKG}"><Relationship Id="rId1" Type="${REL}/hyperlink" Target="${LINK}" TargetMode="External"/></Relationships>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS} xmlns:r="${REL}"><cols><col min="1" max="5" width="18" customWidth="1"/></cols><sheetData><row r="1">${text('A1', 'a')}${text('B1', 'link')}</row></sheetData><hyperlinks><hyperlink ref="B1" r:id="rId1"/></hyperlinks></worksheet>`],
	]);

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('viewer is up', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.xfb-name'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.evaluate(() => {
		window.__errors = [];
		window.__links = [];
		const el = document.querySelector('nitro-xlsx');
		el.addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
		el.addEventListener('nitro-hyperlink', (e) => window.__links.push(e.detail.href));
	});
	await page.locator('input[type=file]').setInputFiles({ name: 'find.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', pollUntil(page, () => {
		const el = document.querySelector('nitro-xlsx');
		return [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim()).join();
	}, null, (t) => t === 'Find', { timeout: TIMEOUT, label: 'sheet tabs' }));
	await step('the workbook is painted', waitCell(page, 'A1', 'a'));
	// Catches: an edit sent while the opened workbook is still parsing (`edit_not_ready`, "still loading"): the wait above was for the
	// sample the page opened with, and this file is a second document whose editing unlocks later (slow WebKit).
	await step('editing is unlocked on the opened workbook', page.waitForFunction(() => !document.querySelector('nitro-xlsx').document._eR, null, { timeout: 60_000, polling: 'raf' }));
};

const geom = (page) =>
	page.evaluate(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const m = (s, a, b) => [...sr.querySelectorAll(s)].map((e) => { const r = e.getBoundingClientRect(); return [r[a], r[b]]; });
		return { cols: m('.xg-hdr-col .xg-hd', 'x', 'width'), rows: m('.xg-hdr-row .xg-hd', 'y', 'height') };
	});
const COL = (ref) => ref.charCodeAt(0) - 65;
const point = (g, ref) => {
	const c = COL(ref);
	const r = Number(ref.slice(1)) - 1;
	return { x: g.cols[c][0] + g.cols[c][1] / 2, y: g.rows[r][0] + g.rows[r][1] / 2 };
};
const waitCell = (page, ref, want) =>
	pollUntil(page, (r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid=cell-${r}]`); return n ? n.textContent.trim() : ''; }, ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} shows "${want}"` });
const waitSelection = (page, want) =>
	pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === want, { timeout: TIMEOUT, label: `selection is ${want}` });
const select = async (page, g, ref) => {
	const p = point(g, ref);
	await page.mouse.click(p.x, p.y);
	await step(`${ref} is selected`, waitSelection(page, ref));
};
/** Type `s` into `ref` and commit it with Enter. */
const enter = async (page, g, ref, s) => {
	await select(page, g, ref);
	await page.keyboard.type(s);
	await page.keyboard.press('Enter');
	await step(`${ref} shows ${s}`, waitCell(page, ref, s));
};
/** Fill D1 down to D3 with Ctrl+D, as a person does. */
const fillDown = async (page, g) => {
	await select(page, g, 'D1');
	await page.keyboard.press('Shift+ArrowDown');
	await page.keyboard.press('Shift+ArrowDown');
	await step('D1:D3 is selected', waitSelection(page, 'D1:D3'));
	await page.keyboard.press('Control+d');
	await step('D3 is filled', waitCell(page, 'D3', 'zebra'));
};
/** Type `q` into the header search box (a real input event each time) and wait for the engine's match count to settle on `want`. */
const searchFor = async (page, q, want) => {
	const box = page.getByRole('searchbox', { name: 'Search in document' });
	await box.fill('');
	await box.fill(q);
	await step(`"${q}" has ${want} matches`, pollUntil(page, async (query) => {
		const f = (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.find;
		return { query: f.query, count: f.count };
	}, q, (f) => f.query === q && f.count === want, { timeout: TIMEOUT, label: `find count for ${q}` }));
};
const noFailures = async (page) => {
	const failed = await page.evaluate(() => window.__errors);
	return failed.length ? `errors ${JSON.stringify(failed)}` : null;
};

const CHECKS = [
	{
		id: 'xlsx.find.finds-a-typed-value-and-every-filled-copy',
		// Catches: Find reading the file as opened once an edit session exists, so a value typed and filled down in the session is
		// found nowhere (or once, where it was typed) instead of on every copy.
		fn: async (page) => {
			const g = await geom(page);
			await enter(page, g, 'D1', 'zebra');
			await fillDown(page, g);
			await searchFor(page, 'zebra', 3);
			return noFailures(page);
		},
	},
	{
		id: 'xlsx.find.does-not-find-a-deleted-value',
		// Catches: Find still listing a cell whose text was deleted in the session (it read the file as opened, where the text
		// is still there).
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A1');
			await page.keyboard.press('Delete');
			await step('A1 is empty', waitCell(page, 'A1', ''));
			// A1 held the only "a" in the sheet.
			await searchFor(page, 'a', 0);
			return noFailures(page);
		},
	},
	{
		id: 'xlsx.link.opens-from-the-cell-an-edit-moved-it-to',
		// Catches: the hyperlink lookup reading the sheet as opened, so a link moved by Insert Row opens nothing from its new cell
		// (the lookup found no link there) and still opens from the empty cell it left.
		fn: async (page) => {
			await page.evaluate(() => document.querySelector('nitro-xlsx').document.applyEdit(JSON.stringify({ command: 'insertRows', sheet: 0, at: 0, count: 1 })));
			await step('the link text moved to B2', waitCell(page, 'B2', 'link'));
			const g = await geom(page);
			const p = point(g, 'B2');
			await page.mouse.click(p.x, p.y);
			await step('the link opens', pollUntil(page, () => window.__links.slice(), null, (l) => l.length >= 1, { timeout: TIMEOUT, label: 'a nitro-hyperlink event' }));
			const links = await page.evaluate(() => window.__links);
			if (links.length !== 1 || links[0] !== 'https://example.com/as-opened') return `the link opened ${JSON.stringify(links)}`;
			return noFailures(page);
		},
	},
];

export async function runXlsxFindAfterEditChecks(browserNames) {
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
	const summary = `xlsx find after edit: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFindAfterEditChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
