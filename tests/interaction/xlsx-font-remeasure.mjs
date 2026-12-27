// SPDX-License-Identifier: MIT
/**
 * xlsx font re-measure (#1304), in a real browser: a web face registered as "Calibri" that finishes loading after the workbook
 * is open changes the advances the grid lays text out with. The host measures the page's Calibri again and sends the engine
 * the new table, so AutoFit Row Height counts the lines the grid now paints. A repeated `loadingdone` that changes nothing
 * sends nothing, and a burst of them shares one pass.
 * The face is built from the bytes of the installed Liberation Mono files (nothing is downloaded or vendored, and no `local()`,
 * which each engine matches by a different name): monospace advances differ plainly from Carlito's.
 * Two ways in: by URL (which raises `loadingdone` where the engine does) and from an ArrayBuffer (#1473, raises nothing).
 * Waits on state only: the page counts finished passes (`_nxFontAdvancesPasses`), tables sent (`_nxFontAdvancesSends`) and says
 * whether a pass is running (`_nxFontAdvancesBusy`).
 * Run: node tests/interaction/xlsx-font-remeasure.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { basename, join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';
const LONG = 'The quick brown fox jumps over the lazy dog and keeps running through the green field until the sun sets behind the hills far away from the village where everybody sleeps quietly tonight';
/** Excel's line for 11 pt Calibri: 15 pt, 20 px. */
const LINE_PX = 20;
/** Carlito sets LONG on 6 lines in the 30-character column; the monospace face needs plainly more. */
const CARLITO_LINES = 6;

/**
 * Column A is 30 characters wide; row 3 holds LONG wrapped at 15 pt by hand: the AutoFit target. Row 5 is the same, and is
 * AutoFit before the web font arrives.
 */
const book = () =>
	zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf applyAlignment="1"><alignment wrapText="1"/></xf></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS}><cols><col min="1" max="1" width="30" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>open</t></is></c></row><row r="3" ht="15" customHeight="1"><c r="A3" s="1" t="inlineStr"><is><t>${LONG}</t></is></c></row><row r="5" ht="15" customHeight="1"><c r="A5" s="1" t="inlineStr"><is><t>${LONG}</t></is></c></row></sheetData></worksheet>`],
	]);

/**
 * The installed Liberation Mono file for a fontconfig pattern. `fc-match` answers every pattern with some font, so the file's
 * name is checked: a machine without Liberation Mono fails here instead of testing another face.
 */
const fontBytes = (pattern, style) => {
	const file = execFileSync('fc-match', ['-f', '%{file}', pattern], { encoding: 'utf8' });
	if (!basename(file).startsWith(`LiberationMono-${style}.`)) throw new Error(`"${pattern}" is not installed on this machine (fc-match gave "${file}"); install fonts-liberation`);
	return readFileSync(file);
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
	await page.addInitScript(() => {
		window.__nitroErrors = [];
		// Which font events this engine raised, quoted when the new table is never sent.
		window.__fontEvents = { loading: 0, loadingdone: 0, loadingerror: 0 };
		for (const type of Object.keys(window.__fontEvents)) document.fonts.addEventListener(type, () => window.__fontEvents[type]++);
		document.addEventListener('nitro-error', (e) => window.__nitroErrors.push(String(e.detail?.message ?? e.detail?.code ?? e.detail)), true);
	});
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'remeasure.xlsx', mimeType: 'application/octet-stream', buffer: book() });
	await step('workbook opens', page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-A1"]')?.textContent.trim() === 'open', null, { timeout: TIMEOUT, polling: 'raf' }));
	await step('the opened document is ready', page.waitForFunction(() => { const d = document.querySelector('nitro-xlsx').document; return !!d && !d._eR; }, null, { timeout: TIMEOUT, polling: 'raf' }));
};

const counts = (page) => page.evaluate(() => { const el = document.querySelector('nitro-xlsx'); return { passes: el._nxFontAdvancesPasses || 0, sends: el._nxFontAdvancesSends || 0 }; });
const waitCounts = (page, label, key, above) =>
	step(label, page.waitForFunction(([k, n]) => (document.querySelector('nitro-xlsx')[k] || 0) > n, [key, above], { timeout: TIMEOUT, polling: 'raf' }));
/** What the page saw of the font change: events, probe reports, passes, sends and whether the last measured table was new. */
const diagnostics = (page) =>
	page.evaluate(() => {
		const el = document.querySelector('nitro-xlsx');
		return JSON.stringify({
			events: window.__fontEvents,
			faces: [...document.fonts].filter((f) => /calibri/i.test(f.family)).map((f) => `${f.weight}:${f.status}`),
			fontsSize: document.fonts.size,
			probeResizes: el._nxFontAdvancesResizes || 0,
			passes: el._nxFontAdvancesPasses || 0,
			sends: el._nxFontAdvancesSends || 0,
			lastTableDiffered: el._nxFontAdvancesDiffered ?? null,
			errors: window.__nitroErrors,
		});
	});
/** Two animation frames: whatever the page queued for the next frame has run. */
const frames = (page) => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
const fire = (page, n) => page.evaluate((times) => { for (let i = 0; i < times; i++) document.fonts.dispatchEvent(new Event('loadingdone')); }, n);

const rowHeight = (page, row) =>
	inEl(page, 'xlsx', (el, sr, i) => Math.round([...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => h.textContent.trim() === String(i)).getBoundingClientRect().height), row);
const paintedLines = (page, ref) =>
	inEl(
		page,
		'xlsx',
		(el, sr, r) => {
			const t = sr.querySelector(`[data-testid="cell-${r}"] .xg-t`);
			const range = document.createRange();
			range.selectNodeContents(t.querySelector('.xg-tx') || t);
			return new Set([...range.getClientRects()].filter((q) => q.width > 0).map((q) => Math.round(q.top))).size;
		},
		ref,
	);

const CHECKS = [
	{
		id: 'xlsx.a-web-face-loaded-after-open-is-measured-again',
		source: 'url',
		// Catches: the engine keeping the advances measured before a web "Calibri" finished loading, so AutoFit Row Height
		// counts the lines of the old face (6) while the grid paints the new face's (9 or more); a repeated or burst
		// `loadingdone` sending the table again or measuring once per event.
	},
	{
		id: 'xlsx.a-face-built-from-a-buffer-and-added-after-open-is-measured-again',
		source: 'buffer',
		// Catches: a face that is already loaded when it joins `document.fonts` (#1473) raising no font event, so the engine
		// keeps the old face's advances.
	},
];

const remeasures = async (page, source) => {
			// The open's own first paint sends the table for the font the page started with; the face loads after that has settled.
			await step('the open is painted and measured', page.waitForFunction(() => { const el = document.querySelector('nitro-xlsx'); return !!el.document._fp && (el._nxFontAdvancesSends || 0) > 0 && !el._nxFontAdvancesBusy; }, null, { timeout: TIMEOUT, polling: 'raf' }));
			// Row 5 is fitted now, with the font the page has: it must follow the web font without another AutoFit (#1316).
			await page.evaluate(() => document.querySelector('nitro-xlsx').document.applyEdit(JSON.stringify({ command: 'autoFitRowHeight', sheet: 0, rows: [4] })));
			await step('row 5 is fitted before the face loads', page.waitForFunction(() => { const h = [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => x.textContent.trim() === '5'); return !!h && h.getBoundingClientRect().height > 60; }, null, { timeout: TIMEOUT, polling: 'raf' }));
			const early = await rowHeight(page, 5);
			const before = await counts(page);
			const sources = [['400', 'Liberation Mono', 'Regular'], ['700', 'Liberation Mono:bold', 'Bold']].map(([weight, pattern, style]) => ({ weight, name: pattern, base64: fontBytes(pattern, style).toString('base64') }));
			await step('the web face loads', page.evaluate(async ([list, from]) => {
				// Registered as the grid's "Calibri", loaded after the document is open. Monospace: its advances are plainly wider.
				// `url`: as a web font arrives (a `blob:` URL, so no network and no `local()`). `buffer`: the bytes themselves.
				const bytes = list.map(({ base64 }) => Uint8Array.from(atob(base64), (c) => c.charCodeAt(0)));
				const urls = from === 'url' ? bytes.map((b) => URL.createObjectURL(new Blob([b], { type: 'font/ttf' }))) : [];
				const faces = list.map(({ weight }, i) => new FontFace('Calibri', from === 'url' ? `url("${urls[i]}")` : bytes[i].buffer, { weight }));
				for (const f of faces) document.fonts.add(f);
				const results = await Promise.allSettled(faces.map((f) => f.load()));
				for (const u of urls) URL.revokeObjectURL(u);
				faces.forEach((f, i) => {
					if (f.status !== 'loaded') throw new Error(`the font "${list[i].name}" did not load (face status ${f.status}${results[i].status === 'rejected' ? `: ${results[i].reason}` : ''})`);
				});
				// The face must really differ from the fallback: in a monospace face "iiii" and "mmmm" are equally wide.
				const probe = document.createElement('span');
				probe.style.cssText = 'position:absolute;visibility:hidden;white-space:pre;font:16px Calibri';
				document.body.append(probe);
				const widthOf = (t) => { probe.textContent = t; return probe.getBoundingClientRect().width; };
				const [narrow, wide] = [widthOf('iiii'), widthOf('mmmm')];
				probe.remove();
				if (narrow !== wide) throw new Error(`"Calibri" is not the monospace face after load (iiii ${narrow}px, mmmm ${wide}px)`);
			}, [sources, source]));
			try {
				await waitCounts(page, 'the new face\'s table is sent', '_nxFontAdvancesSends', before.sends);
			} catch (e) {
				throw new Error(`${e.message} ${await diagnostics(page)}`);
			}
			await step('row 5 follows the face', page.waitForFunction((was) => { const h = [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => x.textContent.trim() === '5'); return !!h && Math.round(h.getBoundingClientRect().height) > was; }, early, { timeout: TIMEOUT, polling: 'raf' }));
			const lines5 = await paintedLines(page, 'A5');
			if (Math.abs((await rowHeight(page, 5)) - lines5 * LINE_PX) > 1) return `row 5, fitted before the face loaded, is ${await rowHeight(page, 5)}px for ${lines5} painted lines`;

			const rowBtn = await inEl(page, 'xlsx', (el, sr) => { const r = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => h.textContent.trim() === '3').getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
			await page.mouse.click(rowBtn.x, rowBtn.y);
			await page.getByTestId('ribbon-command-cells.format').locator('visible=true').click();
			await page.locator('.dm:not([hidden])').getByTestId('ribbon-command-format.autofit-rows').click();
			await step('AutoFit grows row 3', page.waitForFunction(() => { const h = [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => x.textContent.trim() === '3'); return h.getBoundingClientRect().height > 20 * 1.5; }, null, { timeout: TIMEOUT, polling: 'raf' }));
			const lines = await paintedLines(page, 'A3');
			const h = await rowHeight(page, 3);
			if (lines <= CARLITO_LINES) return `the monospace face paints ${lines} lines, the fixture wants more than ${CARLITO_LINES}`;
			if (Math.abs(h - lines * LINE_PX) > 1) return `row 3 is ${h}px for ${lines} painted lines, want ${lines * LINE_PX}px ${await diagnostics(page)}`;

			// A loadingdone that changes nothing sends nothing, and a burst of them is one pass.
			const unfired = await counts(page); // read before firing: the pass may run on the very next frame
			await fire(page, 1);
			await waitCounts(page, 'the draining pass finishes', '_nxFontAdvancesPasses', unfired.passes);
			await frames(page);
			const settled = await counts(page);
			await fire(page, 3);
			await waitCounts(page, 'the burst is measured', '_nxFontAdvancesPasses', settled.passes);
			await frames(page);
			const after = await counts(page);
			if (after.sends !== settled.sends) return `an unchanged table was sent again: ${settled.sends} -> ${after.sends} sends`;
			if (after.passes !== settled.passes + 1) return `3 loadingdone events in a burst ran ${after.passes - settled.passes} passes, want 1`;
			const errors = await page.evaluate(() => window.__nitroErrors);
			return errors.length ? `nitro-error raised: ${JSON.stringify(errors)}` : null;
};

export async function runXlsxFontRemeasureChecks(browserNames) {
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
						msg = await remeasures(page, c.source);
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
	const summary = `xlsx font remeasure: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFontRemeasureChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
