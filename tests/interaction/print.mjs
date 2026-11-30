// SPDX-License-Identifier: MIT
/**
 * File > Print / Ctrl+P gate (#559), run from tests/selection/run.mjs. Real keyboard and menu events against the
 * full demos; the PDF checks print the page the way the browser would (print media, page.pdf) and read the PDF back.
 * Each check names the bug it catches. Chromium only: page.pdf is Chromium-only.
 */
import { join, dirname } from 'node:path';
import { readFileSync } from 'node:fs';
import { crc32 } from 'node:zlib';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const TAG = { xlsx: 'nitro-xlsx', docx: 'nitro-docx', pptx: 'nitro-pptx' };
const CHROME_WORDS = ['Save a copy', 'Quick access', 'Ribbon', 'Slide thumbnails', 'Search this', 'Zoom out', 'Print opens your browser'];

const state = (page) =>
	page.evaluate(() => {
		const h = document.querySelector('nitro-print');
		const sr = h && h.shadowRoot;
		return {
			open: !!h,
			sheets: sr ? [...sr.querySelectorAll('.sheet')].map((s) => ({ paper: s.dataset.paper, filled: s.children.length })) : [],
			printed: window.__printed | 0,
		};
	});


/** A minimal stored-zip .docx of `n` pages (one line and a hard page break each); no fixture file to keep in sync. */
function docxOfPages(n) {
	const body = Array.from({ length: n }, (_, i) => `<w:p><w:r><w:t>Print test page ${i + 1}</w:t></w:r></w:p>` + (i < n - 1 ? '<w:p><w:r><w:br w:type="page"/></w:r></w:p>' : '')).join('');
	const files = {
		'[Content_Types].xml': '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>',
		'_rels/.rels': '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>',
		'word/document.xml': `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>${body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr></w:body></w:document>`,
	};
	const parts = [];
	const central = [];
	let off = 0;
	for (const [name, text] of Object.entries(files)) {
		const nm = Buffer.from(name);
		const data = Buffer.from(text);
		const h = Buffer.alloc(30);
		h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt32LE(crc32(data), 14);
		h.writeUInt32LE(data.length, 18); h.writeUInt32LE(data.length, 22); h.writeUInt16LE(nm.length, 26);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt32LE(crc32(data), 16);
		c.writeUInt32LE(data.length, 20); c.writeUInt32LE(data.length, 24); c.writeUInt16LE(nm.length, 28); c.writeUInt32LE(off, 42);
		parts.push(h, nm, data);
		central.push(c, nm);
		off += 30 + nm.length + data.length;
	}
	const cd = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(3, 8); end.writeUInt16LE(3, 10); end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(off, 16);
	return Buffer.concat([...parts, cd, end]);
}

async function loadBytes(page, fmt, file, raw) {
	const bytes = [...(raw || readFileSync(join(ROOT, file)))];
	await page.evaluate(
		async ([tag, arr, name]) => {
			const el = document.querySelector(tag);
			await el.loadBuffer(new Uint8Array(arr), name);
		},
		[TAG[fmt], bytes, file.split('/').pop()],
	);
	await page.waitForTimeout(1500);
}

async function stubPrint(page) {
	await page.evaluate(() => {
		window.__printed = 0;
		window.print = () => { window.__printed++; };
	});
}

async function openPrint(page, fmt) {
	await page.locator(TAG[fmt]).first().click({ position: { x: 420, y: 320 } });
	await page.keyboard.press('Control+p');
	await page.waitForSelector('nitro-print');
}

/** Print to PDF the way the browser does, then read the page count, size and text back. */
async function pdfOf(page) {
	await page.evaluate(() => window.dispatchEvent(new Event('beforeprint')));
	await page.emulateMedia({ media: 'print' });
	const buf = await page.pdf({ preferCSSPageSize: true });
	await page.emulateMedia({ media: 'screen' });
	const pdfjs = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/pdfjs-dist/legacy/build/pdf.mjs')).href);
	const doc = await pdfjs.getDocument({ data: new Uint8Array(buf), useSystemFonts: true }).promise;
	const pages = [];
	let text = '';
	for (let i = 1; i <= doc.numPages; i++) {
		const p = await doc.getPage(i);
		const [, , w, h] = p.view;
		pages.push([Math.round(w), Math.round(h)]);
		text += (await p.getTextContent()).items.map((t) => t.str).join(' ') + '\n';
	}
	return { n: doc.numPages, pages, text };
}

const setRange = async (page, v) => {
	await page.locator('nitro-print [data-testid=print-range]').fill(v);
	await page.waitForTimeout(150);
};

const CHECKS = [
	...['docx', 'pptx', 'xlsx'].map((fmt) => ({
		id: `print.${fmt}.menu-and-ctrl-p-open-the-view`,
		fmt,
		// Catches: File has no Print and Ctrl+P does nothing ("unsupported edit op file.print") or opens the browser's own print of the chrome.
		fn: async (page) => {
			await stubPrint(page);
			await page.getByRole('button', { name: 'File', exact: true }).first().click();
			const item = page.getByRole('menuitem', { name: /^Print/ });
			if (!(await item.count())) return 'File menu has no Print…';
			await item.click();
			await page.waitForSelector('nitro-print', { timeout: 5000 });
			let s = await state(page);
			if (!s.sheets.length) return 'File > Print opened no pages';
			await page.keyboard.press('Escape');
			if ((await state(page)).open) return 'Escape did not close the print view';
			await openPrint(page, fmt);
			s = await state(page);
			if (!s.open || !s.sheets.length) return 'Ctrl+P did not open the print view';
			if (s.printed) return 'Ctrl+P reached the browser print before the view';
			await page.locator('nitro-print [data-testid=print-submit]').click();
			if ((await state(page)).printed !== 1) return 'Print did not open the browser print dialog once';
			return '';
		},
	})),
	{
		id: 'print.docx.50-pages-is-clean-pdf',
		fmt: 'docx',
		// Catches: the PDF contains the toolbar/ribbon/status bar, a page is lost, or all 50 pages are materialized in the preview at once.
		fn: async (page) => {
			await loadBytes(page, 'docx', 'print-50.docx', docxOfPages(50));
			// Errors while the deck replaces the demo's sample (its thumbnail pane) are not print's.
			const errors = [];
			page.on('pageerror', (e) => errors.push(String(e)));
			await stubPrint(page);
			await openPrint(page, 'docx');
			let s = await state(page);
			if (s.sheets.length !== 50) return `expected 50 sheets, got ${s.sheets.length}`;
			const live = s.sheets.filter((x) => x.filled).length;
			if (live > 20) return `${live} of 50 pages materialized in the preview before printing`;
			const pdf = await pdfOf(page);
			if (pdf.n !== 50) return `PDF has ${pdf.n} pages, expected 50`;
			if (new Set(pdf.pages.map((p) => p.join('x'))).size !== 1 || pdf.pages[0][0] !== 612) return `PDF page size ${pdf.pages[0]}`;
			const chrome = CHROME_WORDS.filter((w) => pdf.text.includes(w));
			if (chrome.length) return `app chrome in the PDF: ${chrome}`;
			if (!/\S{3}/.test(pdf.text)) return 'PDF pages are empty';
			if (errors.length) return `page errors: ${errors[0]}`;
			return '';
		},
	},
	{
		id: 'print.pptx.30-slides-clean-pdf',
		fmt: 'pptx',
		// Catches: slides after the first are blank in print (only the visible slide is painted), or slides keep the 4:3 letter size instead of the deck's own.
		fn: async (page) => {
			await loadBytes(page, 'pptx', 'fixtures/generated/pptx/slides_50.pptx');
			// Errors while the deck replaces the demo's sample (its thumbnail pane) are not print's.
			const errors = [];
			page.on('pageerror', (e) => errors.push(String(e)));
			await stubPrint(page);
			await openPrint(page, 'pptx');
			await page.waitForFunction(() => document.querySelectorAll('nitro-print').length === 1);
			await setRange(page, '1-30');
			const s = await state(page);
			if (s.sheets.length !== 30) return `range 1-30 gave ${s.sheets.length} sheets`;
			const pdf = await pdfOf(page);
			if (pdf.n !== 30) return `PDF has ${pdf.n} pages, expected 30`;
			if (pdf.pages.some((p) => p[0] !== 960 || p[1] !== 540)) return `slide PDF page size ${pdf.pages[0]}`;
			const chrome = CHROME_WORDS.filter((w) => pdf.text.includes(w));
			if (chrome.length) return `app chrome in the PDF: ${chrome}`;
			const blank = await page.evaluate(() => [...document.querySelector('nitro-print').shadowRoot.querySelectorAll('.sheet')].filter((s) => !s.firstChild || !s.firstChild.firstChild).length);
			if (blank) return `${blank} slides are blank`;
			if (errors.length) return `page errors: ${errors[0]}`;
			return '';
		},
	},
	{
		id: 'print.pptx.leaves-the-live-viewer-alone',
		fmt: 'pptx',
		// Catches: collecting the slides for print steps the live viewer to another slide or drops its text-input focus.
		fn: async (page) => {
			const active = () => page.evaluate(async () => (await document.querySelector('nitro-pptx').shellAction('ui')).ui.tabs.findIndex((t) => t.active));
			await page.evaluate(() => document.querySelector('nitro-pptx').shellAction('sheet', '2'));
			await page.waitForTimeout(500);
			await page.evaluate(() => document.querySelector('nitro-pptx').print());
			await page.waitForSelector('nitro-print');
			await page.waitForTimeout(500);
			const after = await active();
			return after === 2 ? '' : `active slide ${after}, expected 2`;
		},
	},
	{
		id: 'print.options-change-the-sheets',
		fmt: 'docx',
		// Catches: paper size, orientation, scale or an invalid range are cosmetic (no effect on the printed sheets) or leave Print enabled.
		fn: async (page) => {
			await stubPrint(page);
			await openPrint(page, 'docx');
			const sel = (n) => page.locator(`nitro-print [data-testid=${n}]`);
			await sel('print-paper').selectOption('a4');
			let s = await state(page);
			if (s.sheets[0].paper !== '794x1123') return `A4 gave ${s.sheets[0].paper}`;
			await sel('print-orientation').selectOption('landscape');
			s = await state(page);
			if (s.sheets[0].paper !== '1123x794') return `landscape gave ${s.sheets[0].paper}`;
			await setRange(page, '9-3');
			if (!(await sel('print-submit').isDisabled())) return 'an invalid range left Print enabled';
			await setRange(page, '');
			if (await sel('print-submit').isDisabled()) return 'clearing the range left Print disabled';
			return '';
		},
	},
	{
		id: 'print.xlsx.fit-and-gridlines',
		fmt: 'xlsx',
		// Catches: Excel's fit-sheet-on-one-page and gridlines options do nothing.
		fn: async (page) => {
			await stubPrint(page);
			await openPrint(page, 'xlsx');
			const lines = () => page.evaluate(() => document.querySelector('nitro-print').shadowRoot.querySelectorAll('.xg-lines').length);
			const before = (await state(page)).sheets.length;
			await page.locator('nitro-print [data-testid=print-scale]').fill('300');
			await page.waitForTimeout(200);
			const big = (await state(page)).sheets.length;
			if (big <= before) return `scale 300% gave ${big} sheets (was ${before})`;
			await page.locator('nitro-print [data-testid=print-fit]').check();
			await page.waitForTimeout(200);
			const fit = (await state(page)).sheets.length;
			const sheetCount = await page.evaluate(async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.tabs.length);
			if (fit !== sheetCount) return `fit gave ${fit} sheets for ${sheetCount} workbook sheets`;
			if (!(await lines())) return 'no gridlines by default';
			await page.locator('nitro-print [data-testid=print-gridlines]').uncheck();
			await page.waitForTimeout(200);
			if (await lines()) return 'gridlines still printed when unchecked';
			return '';
		},
	},
	{
		id: 'print.direct-call-and-cleanup',
		fmt: 'docx',
		// Catches: el.print({preview:false}) does not reach the browser print dialog, or leaves the print layer in the page afterwards.
		fn: async (page) => {
			await page.evaluate(() => {
				window.__printed = 0;
				window.print = () => { window.__printed++; setTimeout(() => window.dispatchEvent(new Event('afterprint')), 0); };
			});
			await page.evaluate(() => document.querySelector('nitro-docx').print({ preview: false }));
			const s = await state(page);
			if (s.printed !== 1) return `window.print called ${s.printed} times`;
			if (s.open) return 'print layer left in the page after the print dialog';
			return '';
		},
	},
];

export async function runPrintChecks() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.PRINT_ONLY || '';
	try {
		const browser = await pw.chromium.launch();
		try {
			for (const c of CHECKS.filter((x) => x.id.includes(only))) {
				const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
				const page = await context.newPage();
				if (process.env.PRINT_DEBUG) { page.on('console', (m) => console.log('console:', m.text())); page.on('pageerror', (e) => console.log('pageerror:', String(e).slice(0, 300))); }
				let msg;
				try {
					await openDemo(page, server.url, c.fmt);
					msg = await c.fn(page);
				} catch (e) {
					msg = `error: ${String(e.message || e).split('\n')[0]}`;
				}
				rows.push({ case: `${c.id}@chromium`, ok: !msg, detail: msg || '' });
				await context.close();
			}
		} finally {
			await browser.close();
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `print: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPrintChecks();
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
