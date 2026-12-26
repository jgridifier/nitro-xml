// SPDX-License-Identifier: MIT
// PDF export (browser print path and @nitro-xml/node/convert). Chromium only here; WebKit and Firefox have no
// headless PDF API, so they are not part of this stage.
//
// For a multi-section docx (one landscape section), an xlsx with a print area and a frozen pane, and a pptx with
// hidden slides: convert with `toPdf`, then check page count, each page's size in points, the text in the PDF
// (what must be there, and what must not: viewer chrome, cells outside the print area, hidden slides), and
// pixel-compare the rasterised first page with the on-screen render of the same page under the visual gate's own
// thresholds. Typed refusals (unsupported file, hostile-file limit, empty sheet, unsupported print area, timeout)
// are checked too. Waits are state based; nothing here sleeps.
import { createServer } from 'node:http';
import { mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { PNG } from '../../parity/visual/node_modules/pngjs/lib/png.js';
import { comparePngBuffers } from '../../parity/visual/compare.mjs';
import { PPTX_TILE_GUARD, THRESHOLDS } from '../../parity/visual/thresholds.mjs';
import { zipEntries } from '../interaction/lib.mjs';
import { printAreaXlsx, zip } from './fixtures.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const OUT = join(HERE, 'out');
const VISUAL = join(ROOT, 'parity/visual');
const NITRO = join(ROOT, 'packages/nitro-xml');
mkdirSync(OUT, { recursive: true });

const { chromium } = createRequire(join(VISUAL, 'package.json'))('playwright');
const { toPdf, PdfConvertError } = await import(pathToFileURL(join(ROOT, 'packages/nitro-xml-node/dist/convert.js')).href);
const pdfjs = await import(pathToFileURL(join(VISUAL, 'node_modules/pdfjs-dist/legacy/build/pdf.mjs')).href);
const { createCanvas } = await import(pathToFileURL(join(VISUAL, 'node_modules/@napi-rs/canvas/index.js')).href);

const PT_TOL = 0.5; // Chromium rounds page boxes to device pixels: 405 pt comes out as 404.88
const failures = [];
const log = [];
const check = (name, ok, detail = '') => {
	log.push(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail ? ` (${detail})` : ''}`);
	if (!ok) failures.push(`${name}${detail ? `: ${detail}` : ''}`);
};

// ---------- PDF reading ----------
async function readPdf(bytes) {
	const doc = await pdfjs.getDocument({ data: new Uint8Array(bytes), disableFontFace: true, useSystemFonts: false }).promise;
	const pages = [];
	for (let i = 1; i <= doc.numPages; i++) {
		const p = await doc.getPage(i);
		const v = p.getViewport({ scale: 1 });
		const t = await p.getTextContent();
		pages.push({ w: v.width, h: v.height, items: t.items.map((x) => x.str.trim()).filter(Boolean) });
	}
	return { doc, pages, text: pages.map((p) => p.items.join(' ')).join('\n') };
}

/** Rasterise page `n` at CSS pixels (96 dpi) to a PNG buffer. */
async function raster(doc, n) {
	const page = await doc.getPage(n);
	const vp = page.getViewport({ scale: 96 / 72 });
	const c = createCanvas(Math.round(vp.width), Math.round(vp.height));
	await page.render({ canvasContext: c.getContext('2d'), viewport: vp }).promise;
	return c.toBuffer('image/png');
}

function cropToCommon(a, b) {
	const [A, B] = [PNG.sync.read(a), PNG.sync.read(b)];
	const w = Math.min(A.width, B.width);
	const h = Math.min(A.height, B.height);
	const cut = (img) => {
		const out = new PNG({ width: w, height: h });
		PNG.bitblt(img, out, 0, 0, w, h, 0, 0);
		return PNG.sync.write(out);
	};
	return { a: cut(A), b: cut(B), drop: [A.width - w, A.height - h, B.width - w, B.height - h] };
}

// ---------- on-screen render of the same page ----------
const MIME = { '.js': 'text/javascript', '.wasm': 'application/wasm', '.html': 'text/html' };
function screenServer(files) {
	const server = createServer((q, r) => {
		const u = new URL(q.url, 'http://x');
		if (u.pathname === '/') {
			r.setHeader('content-type', 'text/html');
			return r.end(`<!doctype html><body style="margin:0"><script type="module">
import * as L from '/nitro-xml/loader/index.js';
window.nxOpen = async (tag, name) => {
  await L.initCore({ fontSource: false });
  L['defineNitro' + tag[0].toUpperCase() + tag.slice(1)]();
  const el = document.createElement('nitro-' + tag);
  el.setAttribute('readonly', '');
  el.style.cssText = 'display:block;width:1400px;height:900px';
  document.body.append(el);
  window.el = el;
  await el.loadBuffer(await (await fetch('/doc/' + name)).arrayBuffer(), name);
};
</script>`);
		}
		if (u.pathname.startsWith('/doc/')) return r.end(files[decodeURIComponent(u.pathname.slice(5))]);
		const p = normalize(join(NITRO, u.pathname.replace('/nitro-xml/', '')));
		if (!p.startsWith(NITRO)) return ((r.statusCode = 403), r.end());
		try {
			statSync(p);
			r.setHeader('content-type', MIME[extname(p)] || 'application/octet-stream');
			r.end(readFileSync(p));
		} catch {
			r.statusCode = 404;
			r.end('not found');
		}
	});
	return new Promise((ok) => server.listen(0, '127.0.0.1', () => ok({ server, base: `http://127.0.0.1:${server.address().port}` })));
}

/** PNG of the first printed page as the browser shows it on screen (print surface forced visible, docx at 100%). */
async function screenshotFirstPage(browser, base, tag, name, selector) {
	const ctx = await browser.newContext({ viewport: { width: 1500, height: 1000 }, deviceScaleFactor: 1 });
	try {
		const page = await ctx.newPage();
		await page.goto(`${base}/`);
		await page.evaluate(([t, n]) => window.nxOpen(t, n), [tag, name]);
		if (tag === 'docx') await page.evaluate(() => window.el.shellAction('zoom-set', '100'));
		await page.evaluate(() => window.el.whenPrintReady());
		// Show the print surface alone, as the first thing in the page.
		await page.evaluate(() => {
			const sr = window.el.shadowRoot;
			const s = sr.querySelector('.nxp-surface');
			if (!s) return;
			for (const c of sr.children) if (c !== s && c.tagName !== 'STYLE') c.style.display = 'none';
			s.style.display = 'block';
			window.el.style.cssText = 'display:block';
		});
		return await page.locator(selector).first().screenshot({ animations: 'disabled' });
	} finally {
		await ctx.close();
	}
}

const sizeIs = (p, w, h) => Math.abs(p.w - w) <= PT_TOL && Math.abs(p.h - h) <= PT_TOL;
const sizes = (pages) => pages.map((p) => `${p.w.toFixed(1)}x${p.h.toFixed(1)}`).join(' ');

async function pixelCompare(label, doc, shot, format, extra = {}) {
	const png = await raster(doc, 1);
	const c = cropToCommon(png, shot);
	check(`${label}: raster and screen sizes within 2px`, c.drop.every((d) => d <= 2), c.drop.join(','));
	const r = comparePngBuffers(c.a, c.b, { format, diffPath: join(OUT, `${label}-diff.png`), ...extra });
	writeFileSync(join(OUT, `${label}-pdf.png`), c.a);
	writeFileSync(join(OUT, `${label}-screen.png`), c.b);
	check(
		`${label}: first page matches the on-screen render`,
		r.ok && (r.worstTile === undefined || r.worstTile <= r.tileLimit),
		`${(r.ratio * 100).toFixed(3)}% of pixels differ, limit ${(THRESHOLDS[format] * 100).toFixed(1)}%${r.worstTile === undefined ? '' : `, worst tile ${(r.worstTile * 100).toFixed(1)}% of ${(r.tileLimit * 100).toFixed(1)}%`}`,
	);
}

/** Rows of the raster where a line crosses most of the page (a printed gridline). */
function gridlineRows(pngBuf) {
	const img = PNG.sync.read(pngBuf);
	let rows = 0;
	for (let y = 0; y < img.height; y++) {
		let ink = 0;
		let tot = 0;
		for (let x = 60; x < img.width - 60; x++) {
			const i = (y * img.width + x) * 4;
			tot++;
			if (img.data[i] < 250 || img.data[i + 1] < 250 || img.data[i + 2] < 250) ink++;
		}
		if (ink > tot * 0.6) rows++;
	}
	return rows;
}

// ---------- the cases ----------
// A PDF carries unhinted, grayscale-antialiased outlines. On-screen text follows the host's fontconfig, and a stock CI
// runner hints (slightly) while some dev machines do not, so the same page differs from its PDF by glyph-edge pixels
// on one host and not on another (xlsx 0.15%, pptx 1.4% on a runner; 0.06% and 0.02% here). Pin the rasteriser to what
// a PDF is: this Chromium sees the host's fontconfig plus one override, and the limits stay as they are.
const fontConf = join(OUT, 'fonts-unhinted.conf');
writeFileSync(
	fontConf,
	`<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd"><fontconfig><include ignore_missing="yes">/etc/fonts/fonts.conf</include><match target="pattern"><edit name="antialias" mode="assign"><bool>true</bool></edit><edit name="hinting" mode="assign"><bool>false</bool></edit><edit name="hintstyle" mode="assign"><const>hintnone</const></edit><edit name="autohint" mode="assign"><bool>false</bool></edit><edit name="rgba" mode="assign"><const>none</const></edit><edit name="lcdfilter" mode="assign"><const>lcdnone</const></edit></match></fontconfig>`,
);
// Faces the page loads itself (Calibri's stand-in, calibri-fit.js) do not go through fontconfig: headless Chromium hints them by this flag.
const browser = await chromium.launch({ env: { ...process.env, FONTCONFIG_FILE: fontConf }, args: ['--font-render-hinting=none'] });
const opts = { browser, nitroXmlDir: NITRO };
const docx = readFileSync(join(ROOT, 'fixtures/real/docx/python-docx-sct-section-props.docx'));
const pptx = readFileSync(join(ROOT, 'fixtures/real/pptx/poi-60810.pptx'));
const xlsx = printAreaXlsx();
const files = { 'sections.docx': docx, 'deck.pptx': pptx, 'sheet.xlsx': xlsx };
const { server, base } = await screenServer(files);
const refusal = async (name, bytes, code, o = {}) => {
	try {
		await toPdf(bytes, { ...opts, ...o });
		check(name, false, 'resolved with a PDF; expected a refusal');
	} catch (e) {
		check(name, e instanceof PdfConvertError && e.code === code, `code ${e && e.code}: ${e && e.message}`);
	}
};

try {
	// docx: one printed page per laid-out page, each at its own section's size
	{
		const pdf = await toPdf(docx, opts);
		writeFileSync(join(OUT, 'sections.pdf'), pdf);
		const { doc, pages, text } = await readPdf(pdf);
		check('docx: 4 pages (one per laid-out page)', pages.length === 4, `${pages.length}`);
		check('docx: page 1 is the landscape section (792x612 pt), pages 2-4 portrait Letter', pages.length === 4 && sizeIs(pages[0], 792, 612) && pages.slice(1).every((p) => sizeIs(p, 612, 792)), sizes(pages));
		for (const n of [1, 2, 3, 4, 5]) check(`docx: text "Section ${n} paragraph." is in the PDF`, text.includes(`Section ${n} paragraph.`));
		check('docx: no viewer chrome (ribbon, zoom, diagnostics)', !/Diagnostics|Find|Copy|\d+ ?%/.test(text), text.slice(0, 120));
		await pixelCompare('docx', doc, await screenshotFirstPage(browser, base, 'docx', 'sections.docx', 'nitro-docx >> .dve-print-page'), 'docx');
	}
	// xlsx: the print area, every row, in A4 landscape, down then over
	{
		const pdf = await toPdf(xlsx, opts);
		writeFileSync(join(OUT, 'sheet.pdf'), pdf);
		const { doc, pages, text } = await readPdf(pdf);
		check('xlsx: 4 pages (2 down x 2 over)', pages.length === 4, `${pages.length}`);
		check('xlsx: A4 landscape (842x595 pt)', pages.every((p) => sizeIs(p, 841.89, 595.28)), sizes(pages));
		const col1 = pages.map((p) => p.items.filter((t) => /^r\d+c1$/.test(t)).map((t) => +t.slice(1, -2)));
		const rowsOf = (i) => `${col1[i][0]}..${col1[i].at(-1)}`;
		const all = col1.flat();
		const want = Array.from({ length: 68 }, (_, i) => i + 3);
		check('xlsx: every row 3..70 of the area printed exactly once, rows 3-7 and column B behind the frozen panes included', JSON.stringify([...all].sort((a, b) => a - b)) === JSON.stringify(want), `${all.length} labels`);
		check('xlsx: pages go down, then over (rows 3.. then 37.., then the same rows again)', col1[0]?.[0] === 3 && col1[1]?.[0] === 37 && col1[2].length === 0 && col1[3].length === 0, `${rowsOf(0)} | ${rowsOf(1)}`);
		check('xlsx: the last column (Q, 616 in row 6) is on a later page, not page 1', !pages[0].items.includes('616') && pages[2].items.includes('616'), '');
		check('xlsx: nothing outside the print area', !text.includes('OUTSIDE') && !pages.some((p) => p.items.includes('A')), '');
		await pixelCompare('xlsx', doc, await screenshotFirstPage(browser, base, 'xlsx', 'sheet.xlsx', 'nitro-xlsx >> .nxp-page'), 'xlsx');
		check('xlsx: printOptions gridLines prints grid lines', gridlineRows(await raster(doc, 1)) >= 25, `${gridlineRows(await raster(doc, 1))} line rows`);
		// default off
		const plain = await readPdf(await toPdf(printAreaXlsx({ gridLines: false }), opts));
		check('xlsx: no printOptions, no grid lines and no headings', gridlineRows(await raster(plain.doc, 1)) === 0 && !plain.pages[0].items.includes('B'), `${gridlineRows(await raster(plain.doc, 1))} line rows`);
		const heads = await readPdf(await toPdf(printAreaXlsx({ gridLines: false, headings: true }), opts));
		check('xlsx: printOptions headings prints column letters', ['B', 'C', 'L'].every((l) => heads.pages[0].items.includes(l)), heads.pages[0].items.slice(0, 6).join(','));
	}
	// pptx: one page per visible slide at the deck's size
	{
		const pdf = await toPdf(pptx, opts);
		writeFileSync(join(OUT, 'deck.pdf'), pdf);
		const { doc, pages, text } = await readPdf(pdf);
		const parts = zipEntries(pptx);
		const slides = Object.keys(parts).filter((n) => /^ppt\/slides\/slide\d+\.xml$/.test(n));
		const hidden = slides.filter((n) => /<p:sld [^>]*\bshow="0"/.test(parts[n]().toString('utf8')));
		check('pptx: the fixture has hidden slides', hidden.length === 3, `${hidden.length} of ${slides.length}`);
		check('pptx: one page per visible slide', pages.length === slides.length - hidden.length, `${pages.length} pages, ${slides.length} slides, ${hidden.length} hidden`);
		check('pptx: every page is the slide size (720x405 pt, 16:9)', pages.every((p) => sizeIs(p, 720, 405)), sizes(pages.slice(0, 3)));
		check('pptx: slide 1 text is in the PDF', /TODAY.S SESSION/i.test(pages[0]?.items.join(' ')));
		const hiddenText = ['Readiness Definitions', 'Appendices'];
		check('pptx: hidden slides are not printed', hiddenText.every((t) => !text.toLowerCase().includes(t.toLowerCase())), '');
		check('pptx: no rail, notes or overlays (page text is slide text only)', !/Diagnostics|Click to add notes|Slide 1 of/i.test(text), '');
		await pixelCompare('pptx', doc, await screenshotFirstPage(browser, base, 'pptx', 'deck.pptx', 'nitro-pptx >> .nxp-page'), 'pptx', { tileGuard: PPTX_TILE_GUARD });
	}
	// typed refusals: never a partial PDF
	await refusal('refusal: not an OOXML file', new Uint8Array([1, 2, 3, 4]), 'unsupported_format');
	await refusal('refusal: hostile-file limit (25 MiB part declared)', readFileSync(join(ROOT, 'fixtures/fuzz/zip/docx-document-over-25mib.zip')), 'over_limit', { format: 'docx' });
	await refusal('refusal: a sheet with nothing on it', zip([...Object.entries({
		'[Content_Types].xml': '<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>',
		'_rels/.rels': '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>',
		'xl/workbook.xml': '<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>',
		'xl/_rels/workbook.xml.rels': '<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>',
		'xl/worksheets/sheet1.xml': '<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>',
	})]), 'print_empty');
	await refusal('refusal: a print area made of several ranges', readFileSync(join(ROOT, 'fixtures/generated/xlsx/structure_first_edit.xlsx')), 'print_area_unsupported');
	// The conversion server is private to the conversion: the document is only reachable under its secret path.
	{
		let probe = null;
		const watched = {
			newPage: async () => {
				const page = await browser.newPage();
				const goto = page.goto.bind(page);
				page.goto = async (url, o) => {
					const origin = new URL(url).origin;
					const get = async (path) => (await fetch(origin + path)).status;
					probe = { bare: [await get('/doc'), await get('/'), await get('/nitro-xml/index.js')], token: await get(`${new URL(url).pathname}doc`), wrongToken: await get('/AAAA/doc') };
					return goto(url, o);
				};
				return page;
			},
		};
		await toPdf(docx, { ...opts, browser: watched });
		check('toPdf: /doc, / and the loader are 404 without the per-conversion token', !!probe && probe.bare.every((c) => c === 404) && probe.wrongToken === 404, JSON.stringify(probe));
		check('toPdf: the document is served under the token', probe?.token === 200, JSON.stringify(probe));
	}
	await refusal('refusal: timeout', docx, 'timeout', { timeoutMs: 1 });
} finally {
	server.close();
	await browser.close();
	const summary = `${log.join('\n')}\n\n${failures.length ? `FAIL: ${failures.length} check(s)` : 'PASS'}\n`;
	writeFileSync(join(OUT, 'pdf-export-summary.txt'), summary);
	console.log(summary);
}
process.exit(failures.length ? 1 : 0);
