// SPDX-License-Identifier: MIT
/**
 * Screen-reader gate: what assistive tech gets from the Word, Excel and PowerPoint editors, asserted on the
 * accessibility tree (Playwright `ariaSnapshot`, CDP `Accessibility.getFullAXTree`) and on the one polite live
 * region (`[data-nx-sr-live]`) after real key presses. Chromium only: the tree is read the way a screen reader
 * reads it, and WebKit / Firefox expose different role names for the same markup. State waits only
 * (page.waitForFunction with synchronous predicates, locator waits); no fixed sleeps.
 *
 * Catches: a grid that lists only its painted window or paints cells without grid roles and 1-based sheet indices;
 * a cell move that is silent, speaks every key of a held repeat, or reads a stale value; headings, lists, tables and
 * pictures that reach the tree as bare text; a slide without its "n of m, title" name; a decorative shape or a page
 * break read as content; a caret move or selection in Word that says nothing; a ribbon, dialog, menu, notice or
 * icon button a screen reader cannot name or leave.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { readFileSync, mkdirSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import { deflateRawSync } from 'node:zlib';
import { loadBrowserType, ROOT, A11Y } from './host.mjs';
import { startServer } from '../interaction/server.mjs';
import { zipEntries } from '../interaction/lib.mjs';

const T = 60_000;
const LIVE = '[data-nx-sr-live]';

// ---- fixtures: real corpus files, plus one docx built here so decorative images and page breaks are covered ----

const crcTable = (() => {
	const t = new Uint32Array(256);
	for (let n = 0; n < 256; n++) {
		let c = n;
		for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
		t[n] = c >>> 0;
	}
	return t;
})();
const crc32 = (buf) => {
	let c = 0xffffffff;
	for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};

/** Minimal zip writer (deflate): entries are [name, Buffer]. */
function zip(entries) {
	const out = [];
	const central = [];
	let offset = 0;
	for (const [name, data] of entries) {
		const raw = Buffer.from(name);
		const packed = deflateRawSync(data);
		const h = Buffer.alloc(30);
		h.writeUInt32LE(0x04034b50, 0);
		h.writeUInt16LE(20, 4);
		h.writeUInt16LE(8, 8);
		h.writeUInt32LE(crc32(data), 14);
		h.writeUInt32LE(packed.length, 18);
		h.writeUInt32LE(data.length, 22);
		h.writeUInt16LE(raw.length, 26);
		out.push(h, raw, packed);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0);
		c.writeUInt16LE(20, 4);
		c.writeUInt16LE(20, 6);
		c.writeUInt16LE(8, 10);
		c.writeUInt32LE(crc32(data), 16);
		c.writeUInt32LE(packed.length, 20);
		c.writeUInt32LE(data.length, 24);
		c.writeUInt16LE(raw.length, 28);
		c.writeUInt32LE(offset, 42);
		central.push(c, raw);
		offset += 30 + raw.length + packed.length;
	}
	const cd = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(entries.length, 8);
	end.writeUInt16LE(entries.length, 10);
	end.writeUInt32LE(cd.length, 12);
	end.writeUInt32LE(offset, 16);
	return Buffer.concat([...out, cd, end]);
}

const PNG_1X1 = Buffer.from(
	'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==',
	'base64',
);

const picture = (id, docPrAttrs, docPrChildren = '') => `<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="952500" cy="952500"/><wp:docPr id="${id}" name="Picture ${id}"${docPrAttrs}>${docPrChildren}</wp:docPr><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="0" name="p.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rIdA11y"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>`;

/** notes.docx (Title, Heading 1, bullets, table) plus two pictures (one described, one decorative) and a page break. */
function docxWithPictures() {
	const z = zipEntries(readFileSync(join(ROOT, 'demo/samples/notes.docx')));
	const entries = [];
	for (const name of Object.keys(z)) {
		let data = z[name]();
		if (name === 'word/document.xml') {
			const decorative =
				'<a:extLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:ext uri="{C183D7F6-B498-43B3-948B-1728B52AA6E4}"><a16:decorative xmlns:a16="http://schemas.microsoft.com/office/drawing/2017/decorative" val="1"/></a:ext></a:extLst>';
			const extra =
				picture(101, ' descr="Bar chart of Q3 revenue"') +
				picture(102, '', decorative) +
				'<w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>After the break</w:t></w:r></w:p>';
			const xml = data.toString('utf8');
			const at = xml.lastIndexOf('<w:sectPr');
			if (at < 0) throw new Error('notes.docx has no sectPr to insert before');
			data = Buffer.from(xml.slice(0, at) + extra + xml.slice(at));
		}
		if (name === 'word/_rels/document.xml.rels') {
			data = Buffer.from(
				data
					.toString('utf8')
					.replace('</Relationships>', '<Relationship Id="rIdA11y" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/a11y.png"/></Relationships>'),
			);
		}
		if (name === '[Content_Types].xml' && !/Extension="png"/i.test(data.toString('utf8'))) {
			data = Buffer.from(data.toString('utf8').replace('<Override', '<Default Extension="png" ContentType="image/png"/><Override'));
		}
		entries.push([name, data]);
	}
	entries.push(['word/media/a11y.png', PNG_1X1]);
	return zip(entries);
}

const FIXTURES = {
	xlsx: 'fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx',
	pptxTitled: 'fixtures/upstream/pptx/d64f9e91a815_embedded-assets-sample.pptx',
	pptxImages: 'fixtures/upstream/pptx/7cc22f8e5927_accessibility-images.pptx',
};

const MIME = { '.xlsx': 'application/octet-stream', '.docx': 'application/octet-stream', '.pptx': 'application/octet-stream' };

/** The demo server plus `/fixtures/<repo path>` and `/gen/pictures.docx`. */
export async function startSrServer() {
	const demo = await startServer();
	const generated = docxWithPictures();
	const server = http.createServer((req, rsp) => {
		const path = decodeURIComponent(new URL(req.url, 'http://x').pathname);
		if (path === '/gen/pictures.docx') {
			rsp.writeHead(200, { 'content-type': MIME['.docx'] }).end(generated);
			return;
		}
		if (path.startsWith('/fixtures/')) {
			const file = join(ROOT, path.slice(1));
			if (!file.startsWith(join(ROOT, 'fixtures'))) {
				rsp.writeHead(403).end('forbidden');
				return;
			}
			try {
				rsp.writeHead(200, { 'content-type': 'application/octet-stream' }).end(readFileSync(file));
			} catch (e) {
				rsp.writeHead(404).end(String(e.message));
			}
			return;
		}
		// Everything else is the demo: proxy by path to its own server.
		const up = http.request(`${demo.url.replace(/\/demo$/, '')}${path}${new URL(req.url, 'http://x').search}`, (r) => {
			rsp.writeHead(r.statusCode || 502, r.headers);
			r.pipe(rsp);
		});
		up.on('error', (e) => rsp.writeHead(502).end(String(e.message)));
		up.end();
	});
	await new Promise((res) => server.listen(0, '127.0.0.1', res));
	const base = `http://127.0.0.1:${server.address().port}`;
	return { base, close: () => (server.close(), demo.close()) };
}

// ---- page helpers ----

const TAG = { xlsx: 'nitro-xlsx', docx: 'nitro-docx', pptx: 'nitro-pptx' };

/** Open the full demo (ribbon, status bar) on its sample. */
async function openFull(browser, base, fmt) {
	const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
	const page = await ctx.newPage();
	await page.goto(`${base}/demo/${fmt}-full.html?theme=office`, { waitUntil: 'domcontentloaded' });
	await ready(page, fmt);
	return { ctx, page };
}

/** Open one file as a bare, editable element (what a host app embeds). */
export async function openBare(browser, base, fmt, path) {
	const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
	const page = await ctx.newPage();
	const src = `${base}${path}`;
	await page.goto(`${base}/demo/${fmt}-full.html?bare&readonly=false&theme=office&src=${encodeURIComponent(src)}`, {
		waitUntil: 'domcontentloaded',
	});
	await ready(page, fmt);
	return { ctx, page };
}

async function ready(page, fmt) {
	await page.waitForFunction(
		(tag) => {
			const el = document.querySelector(tag);
			const sr = el && el.shadowRoot;
			return !!(sr && el.document && sr.querySelector('.dve-print-line, .xg-c, [aria-roledescription=slide]'));
		},
		TAG[fmt],
		{ timeout: T, polling: 50 },
	);
}

/** Text of the live region, or '' before the first announcement. */
export const liveText = (page, fmt) =>
	page.evaluate(
		([tag, live]) => document.querySelector(tag).shadowRoot.querySelector(live)?.textContent ?? '',
		[TAG[fmt], LIVE],
	);

/** Wait for the live region to read something matching `re`; on timeout say what it read. */
export async function waitLive(page, fmt, re, timeout = 15_000) {
	try {
		await page.waitForFunction(
			([tag, live, src, flags]) => {
				const n = document.querySelector(tag).shadowRoot.querySelector(live);
				return !!n && new RegExp(src, flags).test(n.textContent.replace(/ /g, ' ').trim());
			},
			[TAG[fmt], LIVE, re.source, re.flags],
			{ timeout, polling: 50 },
		);
	} catch (e) {
		throw new Error(`live region never matched ${re}; it reads ${JSON.stringify(await liveText(page, fmt))}`);
	}
	return (await liveText(page, fmt)).replace(/ /g, ' ').trim();
}

/** Count text changes of the live region from now on (window.__srWrites). */
const countLiveWrites = (page, fmt) =>
	page.evaluate(
		([tag, live]) => {
			const n = document.querySelector(tag).shadowRoot.querySelector(live);
			window.__srWrites = 0;
			new MutationObserver((m) => (window.__srWrites += m.length)).observe(n, { childList: true, characterData: true, subtree: true });
		},
		[TAG[fmt], LIVE],
	);

/** The accessibility tree of the viewer; the inert one beside it only paints the slide pane's thumbnails. */
export const snap = (page, fmt) => page.locator(`${TAG[fmt]}:not([inert])`).ariaSnapshot();

// ---- result collection ----

function makeReport() {
	const lines = [];
	let ok = true;
	return {
		lines,
		get ok() {
			return ok;
		},
		check(name, pass, detail = '') {
			ok &&= !!pass;
			lines.push(`${pass ? 'OK  ' : 'FAIL'} ${name}${pass || !detail ? '' : ` -- ${detail}`}`);
			return !!pass;
		},
		/** Run one scenario; an exception is a failure of that scenario, reported with its message. */
		async scenario(name, fn) {
			try {
				await fn();
			} catch (e) {
				ok = false;
				lines.push(`FAIL ${name} -- ${String(e && e.message ? e.message : e).split('\n').slice(0, 6).join(' | ')}`);
			}
		},
	};
}

// ---- Excel ----

async function excel(browser, base, r) {
	const { ctx, page } = await openBare(browser, base, 'xlsx', `/${FIXTURES.xlsx}`);
	try {
		const grid = await page.evaluate(() => {
			const sr = document.querySelector('nitro-xlsx').shadowRoot;
			const root = sr.querySelector('[role=grid]');
			const cells = [...sr.querySelectorAll('[role=gridcell]')];
			const colNum = (s) => [...s].reduce((n, ch) => n * 26 + ch.charCodeAt(0) - 64, 0);
			const wrong = [];
			for (const c of cells) {
				const m = /^cell-([A-Z]+)(\d+)$/.exec(c.dataset.testid || '');
				const row = c.closest('[role=row]');
				if (!m || +c.getAttribute('aria-colindex') !== colNum(m[1]) || +c.getAttribute('aria-rowindex') !== +m[2] || !row || +row.getAttribute('aria-rowindex') !== +m[2]) {
					wrong.push(c.dataset.testid);
				}
			}
			return {
				label: root?.getAttribute('aria-label'),
				rowcount: root?.getAttribute('aria-rowcount'),
				colcount: root?.getAttribute('aria-colcount'),
				painted: sr.querySelectorAll('.xg-c').length,
				cells: cells.length,
				wrong,
			};
		});
		r.check('xlsx grid is role=grid "Spreadsheet grid"', grid.label === 'Spreadsheet grid', JSON.stringify(grid));
		r.check(
			'xlsx aria-rowcount/colcount cover the whole sheet, not the painted window',
			grid.rowcount === '1048576' && grid.colcount === '16384' && grid.painted < 5000,
			`rowcount=${grid.rowcount} colcount=${grid.colcount} painted=${grid.painted}`,
		);
		r.check(
			'xlsx every painted cell is a gridcell with 1-based sheet aria-rowindex/aria-colindex inside a row',
			grid.cells > 20 && grid.cells === grid.painted && grid.wrong.length === 0,
			`gridcells=${grid.cells} painted=${grid.painted} wrong=${grid.wrong.slice(0, 5)}`,
		);

		const tree = await snap(page, 'xlsx');
		r.check('xlsx ariaSnapshot: grid with column and row headers', /grid "Spreadsheet grid"/.test(tree) && /columnheader "A"/.test(tree) && /rowheader "1"/.test(tree), tree.slice(0, 300));
		r.check('xlsx sheet tabs are a tablist with the active tab selected', /tablist/.test(tree) && /tab "[^"]+" \[selected\]/.test(tree), tree.slice(0, 300));
		r.check('xlsx formula bar and name box are labelled textboxes', /textbox "Formula Bar"/.test(tree) && /textbox "Name Box"/.test(tree), tree.slice(0, 300));

		// Click the centre of the part of the cell a person can see. A merged cell across a freeze split has a DOM box wider
		// than its pane, and panes are `overflow:clip` (see tests/interaction/xlsx-grid-clip.mjs), so the centre of the
		// box itself can lie outside the pane where nothing can be clicked.
		const click = async (ref, down = 0.5) => {
			const cell = page.locator(`[data-testid="cell-${ref}"]`);
			const vis = await cell.evaluate((c, down) => {
				const b = c.getBoundingClientRect();
				const p = c.closest('.xg-q, .xg-hbox').getBoundingClientRect();
				const l = Math.max(b.left, p.left), t = Math.max(b.top, p.top);
				const rr = Math.min(b.right, p.right), bb = Math.min(b.bottom, p.bottom);
				return rr > l && bb > t ? { x: (l + rr) / 2 - b.left, y: t + (bb - t) * down - b.top } : null;
			}, down);
			if (!vis) throw new Error(`cell ${ref} has no visible part inside its grid pane`);
			await cell.click({ position: vis });
		};
		await click('A1');
		await page.keyboard.press('ArrowDown');
		const withComment = await waitLive(page, 'xlsx', /^A2, .+, comment: .+$/);
		r.check('xlsx move to a commented cell says "A2, <value>, comment: <the note\'s text>"', true, withComment);

		await countLiveWrites(page, 'xlsx');
		for (let i = 0; i < 3; i++) await page.keyboard.press('ArrowRight');
		await page.keyboard.press('ArrowUp');
		const formula = await waitLive(page, 'xlsx', /^D1\b/);
		await page.keyboard.press('ArrowDown');
		const withFormula = await waitLive(page, 'xlsx', /^D2, 3\.75, formula$/);
		r.check('xlsx move to a formula cell says reference, result, "formula"', true, `${formula} -> ${withFormula}`);
		const writes = await page.evaluate(() => window.__srWrites);
		r.check('xlsx key repeat does not storm: 5 key presses, at most 3 announcements', writes <= 3, `${writes} writes`);

		// Its second row: a press there made the covered cell A15 the active one, and it was read as blank.
		await click('A14', 0.8);
		const merged = await waitLive(page, 'xlsx', /^A14, .+, merged$/);
		r.check('xlsx merged cell says "merged"', true, merged);

		await click('D12');
		const err = await waitLive(page, 'xlsx', /^D12, #DIV\/0!, formula/);
		r.check('xlsx formula error cell reads its error value then "formula"', true, err);

		await click('A1');
		for (let i = 0; i < 2; i++) await page.keyboard.press('Shift+ArrowRight');
		for (let i = 0; i < 4; i++) await page.keyboard.press('Shift+ArrowDown');
		const range = await waitLive(page, 'xlsx', /^A1 to C5 selected$/);
		r.check('xlsx range selection says "A1 to C5 selected"', true, range);

		await click('E2');
		await page.keyboard.press('ArrowRight');
		const dv = await waitLive(page, 'xlsx', /Answer: Yes or No/);
		r.check('xlsx data-validation input message is announced with the cell', true, dv);

		const regions = await page.evaluate((tag) => document.querySelector(tag).shadowRoot.querySelectorAll('[data-nx-sr-live]').length, TAG.xlsx);
		r.check('xlsx exactly one announcement live region', regions === 1, `${regions}`);
	} finally {
		await ctx.close();
	}
}

// ---- Word ----

async function word(browser, base, r) {
	const { ctx, page } = await openBare(browser, base, 'docx', '/gen/pictures.docx');
	try {
		await page.waitForFunction(
			() => document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-page').length >= 2,
			undefined,
			{ timeout: T, polling: 50 },
		);
		// The region gets its role and name from a chunk that loads after the first paint; this waits for it.
		const doc = await page.locator('nitro-docx [role=document]').ariaSnapshot();
		const tree = await snap(page, 'docx');
		r.check('docx document region is labelled', /document "[^"]+\.docx"|document "pictures\.docx"/.test(tree), tree.slice(0, 200));
		r.check('docx Heading 1 is a heading with level 1', /heading "What we shipped" \[level=1\]/.test(tree), tree.slice(0, 600));
		r.check('docx bullet paragraphs are a list of listitems', /- list:\s*\n\s*- listitem[^\n]*\n\s*- listitem[^\n]*\n\s*- listitem/.test(tree), tree.slice(0, 900));
		r.check('docx table has table, row and cell roles', /- table:/.test(tree) && /- row/.test(tree) && /cell "Metric"/.test(tree), tree.slice(0, 900));
		r.check('docx described picture is an image named from docPr@descr', /img "Bar chart of Q3 revenue"/.test(tree), tree.slice(0, 900));
		const imgs = (tree.match(/- img\b/g) || []).length;
		r.check('docx decorative picture is hidden (only the described one is exposed)', imgs === 1, `${imgs} images in tree`);
		r.check('docx pages are labelled groups; the page break is not read', /group "Page 1 of \d+"/.test(doc) && /group "Page 2 of \d+"/.test(doc) && /After the break/.test(doc) && !/\f|page break/i.test(doc), doc.slice(0, 200));

		// Caret speech: click into a paragraph, then navigate like Word with NVDA/JAWS.
		const para = page.locator('.dve-print-line', { hasText: 'This sample document was written' }).first();
		await para.click();
		await page.keyboard.press('Home');
		const line = await waitLive(page, 'docx', /^This sample document\b/);
		r.check('docx Home reads the line', true, line);
		await page.keyboard.press('ArrowRight');
		const ch = await waitLive(page, 'docx', /^h$/);
		r.check('docx ArrowRight reads the character at the caret', true, ch);
		for (let i = 0; i < 3; i++) await page.keyboard.press('Shift+ArrowRight');
		const sel = await waitLive(page, 'docx', /^his selected$/);
		r.check('docx Shift+ArrowRight reads the selected text', true, sel);
		await countLiveWrites(page, 'docx');
		for (let i = 0; i < 6; i++) await page.keyboard.press('ArrowDown');
		await waitLive(page, 'docx', /\S/);
		const writes = await page.evaluate(() => window.__srWrites);
		r.check('docx held ArrowDown does not storm (6 presses, at most 3 announcements)', writes <= 3, `${writes} writes`);
	} finally {
		await ctx.close();
	}
}

// ---- PowerPoint ----

async function powerpoint(browser, base, r) {
	{
		const { ctx, page } = await openBare(browser, base, 'pptx', `/${FIXTURES.pptxTitled}`);
		try {
			const label = (n) =>
				page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]')?.getAttribute('aria-label'));
			await page.waitForFunction(
				() => /^Slide 1 of 3/.test(document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]')?.getAttribute('aria-label') || ''),
				undefined,
				{ timeout: T, polling: 50 },
			);
			r.check('pptx slide 1 region is named "Slide 1 of 3, <title>"', /^Slide 1 of 3, \S/.test(await label()), await label());
			await page.evaluate(() => document.querySelector('nitro-pptx').setPosition({ slide: 2 }));
			await page.waitForFunction(
				() => /^Slide 3 of 3/.test(document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]')?.getAttribute('aria-label') || ''),
				undefined,
				{ timeout: T, polling: 50 },
			);
			r.check('pptx slide 3 region is named "Slide 3 of 3, Sample Slide 3"', (await label()) === 'Slide 3 of 3, Sample Slide 3', await label());
			const spoken = await waitLive(page, 'pptx', /^Slide 3 of 3, Sample Slide 3$/);
			r.check('pptx a slide change is announced with position and title', true, spoken);
			const tree = await snap(page, 'pptx');
			r.check('pptx ariaSnapshot exposes the slide as a region with its name', /region "Slide 3 of 3, Sample Slide 3"/.test(tree), tree.slice(0, 400));
			r.check('pptx text boxes expose their text', /Sample Slide 3/.test(tree) && /Consectetur adipiscing elit/.test(tree), tree.slice(0, 600));
		} finally {
			await ctx.close();
		}
	}
	{
		const { ctx, page } = await openBare(browser, base, 'pptx', `/${FIXTURES.pptxImages}`);
		try {
			const tree = await snap(page, 'pptx');
			r.check('pptx picture takes its alt text from cNvPr@descr', /img "A wireframe globe icon"/.test(tree), tree.slice(0, 400));
			const imgs = (tree.match(/- img\b/g) || []).length;
			const hidden = await page.evaluate(() =>
				[...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-element]')].map((n) => ({
					kind: n.getAttribute('data-pptx-kind'),
					hidden: n.getAttribute('aria-hidden') === 'true',
				})),
			);
			r.check(
				'pptx decorative picture is hidden from the tree',
				imgs === 1 && hidden.length === 2 && !hidden[0].hidden && hidden[1].hidden,
				`${imgs} images; ${JSON.stringify(hidden)}`,
			);
		} finally {
			await ctx.close();
		}
	}
	{
		// Reading order is spTree order (the DOM order); a filler rectangle is hidden. Sample deck slide 1: two text boxes and a rectangle.
		const { ctx, page } = await openBare(browser, base, 'pptx', '/demo/samples/deck.pptx');
		try {
			const tree = await snap(page, 'pptx');
			const at = (t) => tree.indexOf(t);
			r.check(
				'pptx shapes are read in spTree order',
				at('Nitro XML') >= 0 && at('Nitro XML') < at('Open Office files in the browser'),
				tree.slice(0, 400),
			);
			const rect = await page.evaluate(() =>
				document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-pptx-name="Rectangle 3"]')?.getAttribute('aria-hidden'),
			);
			r.check('pptx a text-less decorative rectangle is hidden from the tree', rect === 'true', String(rect));
		} finally {
			await ctx.close();
		}
	}
}

// ---- All apps: ribbon, dialogs, menus, notices, buttons ----

/** Buttons the browser's accessibility tree exposes without a name. */
async function unnamedButtons(page) {
	const client = await page.context().newCDPSession(page);
	await client.send('Accessibility.enable');
	const { nodes } = await client.send('Accessibility.getFullAXTree');
	await client.detach();
	return nodes
		.filter((n) => !n.ignored && n.role?.value === 'button' && !(n.name?.value || '').trim())
		.map((n) => n.backendDOMNodeId);
}

async function ribbon(browser, base, r, fmt) {
	const { ctx, page } = await openFull(browser, base, fmt);
	try {
		const info = await page.evaluate(() => {
			const tabs = [...document.querySelectorAll('.rib [role=tablist] [role=tab]')];
			const panel = document.querySelector('.rib [role=tabpanel]');
			const bar = panel && panel.querySelector('[role=toolbar]');
			return {
				tabs: tabs.length,
				selected: tabs.filter((t) => t.getAttribute('aria-selected') === 'true').length,
				stops: tabs.filter((t) => t.tabIndex === 0).length,
				toolbar: !!bar,
				toolbarName: bar && bar.getAttribute('aria-labelledby') && document.getElementById(bar.getAttribute('aria-labelledby'))?.textContent,
			};
		});
		r.check(
			`${fmt} ribbon is a tablist of tabs with one selected tab and one tab stop`,
			info.tabs >= 3 && info.selected === 1 && info.stops === 1,
			JSON.stringify(info),
		);
		r.check(`${fmt} ribbon tab panel holds a toolbar named by its tab`, info.toolbar && info.toolbarName === 'Home', JSON.stringify(info));
		await page.locator('.rib [role=tab][aria-selected=true]').focus();
		await page.keyboard.press('ArrowRight');
		await page.waitForFunction(
			() => document.querySelector('.rib [role=tab][aria-selected=true]')?.textContent !== 'Home',
			undefined,
			{ timeout: 10_000, polling: 50 },
		);
		const moved = await page.evaluate(() => {
			const tabs = [...document.querySelectorAll('.rib [role=tablist] [role=tab]')];
			return { stops: tabs.filter((t) => t.tabIndex === 0).length, selectedHasStop: document.querySelector('.rib [role=tab][aria-selected=true]').tabIndex === 0 };
		});
		r.check(`${fmt} ribbon ArrowRight moves selection and the roving tab stop together`, moved.stops === 1 && moved.selectedHasStop, JSON.stringify(moved));

		const nameless = await unnamedButtons(page);
		r.check(`${fmt} no button in the tree is unnamed (icon-only buttons have names)`, nameless.length === 0, `${nameless.length} unnamed`);
	} finally {
		await ctx.close();
	}
}

async function excelChrome(browser, base, r) {
	const { ctx, page } = await openFull(browser, base, 'xlsx');
	try {
		// Dialog: Conditional Formatting > Manage Rules opens a modal that names itself, traps Tab and gives focus back.
		await page.locator('[data-testid="ribbon-command-conditional-formatting"]').click();
		await page.getByRole('menuitem', { name: 'Manage Rules…', exact: true }).click();
		const dlg = page.locator('dialog[data-testid=cf-manager]');
		await dlg.waitFor({ state: 'visible', timeout: T });
		const info = await dlg.evaluate((d) => ({
			name: document.getElementById(d.getAttribute('aria-labelledby') || '')?.textContent || d.getRootNode().getElementById?.(d.getAttribute('aria-labelledby'))?.textContent || '',
			modal: d.matches(':modal'),
		}));
		r.check('xlsx dialog is modal and labelled', info.modal && info.name.length > 0, JSON.stringify(info));
		const inside = [];
		for (let i = 0; i < 12; i++) {
			await page.keyboard.press('Tab');
			inside.push(await page.evaluate(() => !!document.querySelector('nitro-xlsx').shadowRoot.activeElement?.closest('dialog')));
		}
		r.check('xlsx dialog traps focus: 12 Tab presses never leave it', inside.every(Boolean), inside.join());
		await page.keyboard.press('Escape');
		await dlg.waitFor({ state: 'detached', timeout: T });
		const back = await page.evaluate(() => {
			const a = document.querySelector('nitro-xlsx').shadowRoot.activeElement;
			return a ? `${a.tagName.toLowerCase()}.${a.className}` : 'none';
		});
		r.check('xlsx dialog closes on Escape and focus returns to the grid', /nxp|v$|^div\.v$|textarea/.test(back), back);

		// Context menu: right click a cell -> menu of menuitems, arrow keys, submenu with aria-haspopup/aria-expanded.
		await page.locator('[data-testid="cell-B2"]').click({ button: 'right' });
		const menu = page.locator('.nx-cx[role=menu]').first();
		await menu.waitFor({ state: 'visible', timeout: T });
		const shape = await menu.evaluate((m) => ({
			items: m.querySelectorAll('[role=menuitem]').length,
			sub: m.querySelectorAll('[role=menuitem][aria-haspopup=menu][aria-expanded=false]').length,
			named: !!m.getAttribute('aria-label'),
			focusIn: m.contains(m.getRootNode().activeElement),
		}));
		r.check('xlsx context menu is a labelled menu of menuitems with focus inside', shape.items > 3 && shape.named && shape.focusIn, JSON.stringify(shape));
		const before = await page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.activeElement?.textContent);
		await page.keyboard.press('ArrowDown');
		const after = await page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.activeElement?.textContent);
		r.check('xlsx context menu ArrowDown moves between items', before !== after, `${before} -> ${after}`);
		if (shape.sub > 0) {
			const trigger = menu.locator('[role=menuitem][aria-haspopup=menu]').first();
			await trigger.focus();
			await page.keyboard.press('ArrowRight');
			await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[role=menuitem][aria-expanded=true]'), undefined, { timeout: 10_000, polling: 50 });
			r.check('xlsx context submenu opens with aria-expanded=true on its trigger', true);
		} else {
			r.check('xlsx context menu has a submenu trigger with aria-haspopup=menu aria-expanded=false', false, 'none found');
		}
		await page.keyboard.press('Escape');
		await page.keyboard.press('Escape');
		await menu.waitFor({ state: 'detached', timeout: T }).catch(() => undefined);
	} finally {
		await ctx.close();
	}
}

async function wordChrome(browser, base, r) {
	const { ctx, page } = await openFull(browser, base, 'docx');
	try {
		const opener = page.locator('[data-wc]');
		await page.waitForFunction(() => document.querySelector('[data-wc]') && !document.querySelector('[data-wc]').hidden, undefined, { timeout: T, polling: 50 });
		await opener.focus();
		await opener.click();
		const dlg = page.locator('[role=dialog][aria-modal=true]');
		await dlg.waitFor({ state: 'visible', timeout: T });
		const name = await dlg.evaluate((d) => document.getElementById(d.getAttribute('aria-labelledby'))?.textContent || d.getRootNode().getElementById?.(d.getAttribute('aria-labelledby'))?.textContent || '');
		r.check('docx Word Count dialog is aria-modal with an accessible name', name.length > 0, name);
		const inside = [];
		for (let i = 0; i < 8; i++) {
			await page.keyboard.press('Tab');
			inside.push(await dlg.evaluate((d) => d.contains(d.getRootNode().activeElement)));
		}
		r.check('docx dialog traps focus: 8 Tab presses never leave it', inside.every(Boolean), inside.join());
		await page.keyboard.press('Escape');
		await dlg.waitFor({ state: 'detached', timeout: T });
		const restored = await opener.evaluate((b) => b.getRootNode().activeElement === b);
		r.check('docx dialog closes on Escape and focus returns to the opener', restored);
	} finally {
		await ctx.close();
	}
}

async function powerpointChrome(browser, base, r) {
	const { ctx, page } = await openFull(browser, base, 'pptx');
	try {
		await page.waitForFunction(() => document.querySelectorAll('.pl [role=option]').length >= 3, undefined, { timeout: T, polling: 50 });
		const rail = await page.evaluate(() => {
			const box = document.querySelector('.pl');
			const opts = [...box.querySelectorAll('[role=option]')];
			return {
				role: box.getAttribute('role'),
				label: box.getAttribute('aria-label'),
				selected: opts.map((o) => o.getAttribute('aria-selected')),
				stops: opts.filter((o) => o.tabIndex === 0).length,
			};
		});
		r.check(
			'pptx thumbnail rail is a labelled listbox with the current slide selected and one tab stop',
			rail.role === 'listbox' && rail.label === 'Slides' && rail.selected[0] === 'true' && rail.selected.slice(1).every((s) => s === 'false') && rail.stops === 1,
			JSON.stringify(rail),
		);
		const tree = await page.locator('.pl').ariaSnapshot();
		r.check('pptx ariaSnapshot reads the rail as options with the selected slide', /listbox "Slides"/.test(tree) && /option "Slide 1: [^"]*" \[selected\]/.test(tree), tree.slice(0, 300));
		await page.locator('.pl [role=option]').nth(1).click();
		await page.waitForFunction(() => document.querySelectorAll('.pl [role=option]')[1]?.getAttribute('aria-selected') === 'true', undefined, { timeout: 15_000, polling: 50 });
		r.check('pptx selecting a thumbnail moves aria-selected', true);

		// Slide show announces slide changes.
		await page.locator('nitro-pptx:not([inert])').evaluate((el) => el.startSlideShow({}));
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n')?.textContent, undefined, { timeout: T, polling: 50 });
		const first = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n').textContent);
		await page.keyboard.press('ArrowRight');
		await page.waitForFunction((was) => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n').textContent !== was, first, { timeout: 15_000, polling: 50 });
		const next = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n').textContent);
		const show = await page.evaluate(() => {
			const ov = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription="slide show"]');
			return { modal: ov?.getAttribute('aria-modal'), live: ov?.querySelector('.nxss-n')?.getAttribute('aria-live') };
		});
		r.check('pptx slide show announces each slide change ("Slide n of m") in a polite live region', /^Slide \d+ of \d+/.test(next) && next !== first && show.live === 'polite' && show.modal === 'true', `${first} -> ${next} ${JSON.stringify(show)}`);
		await page.keyboard.press('Escape');
	} finally {
		await ctx.close();
	}
}

/** A file that cannot open is announced (role=alert), for each format. */
async function notices(browser, base, r) {
	for (const fmt of ['xlsx', 'docx', 'pptx']) {
		const { ctx, page } = await openFull(browser, base, fmt);
		try {
			await page.evaluate(
				([tag, name]) => document.querySelector(tag).loadBuffer(new Uint8Array(64).buffer, name).catch(() => undefined),
				[TAG[fmt], `broken.${fmt}`],
			);
			await page.waitForFunction(
				(tag) => {
					const a = document.querySelector(tag).shadowRoot.querySelector('[role=alert]');
					return !!a && a.textContent.trim().length > 0;
				},
				TAG[fmt],
				{ timeout: T, polling: 50 },
			);
			const text = await page.evaluate((tag) => document.querySelector(tag).shadowRoot.querySelector('[role=alert]').textContent.trim(), TAG[fmt]);
			r.check(`${fmt} an unreadable file raises a role=alert notice`, text.length > 0, text);
		} finally {
			await ctx.close();
		}
	}
}

export async function runScreenReaderChecks() {
	const r = makeReport();
	const server = await startSrServer();
	const chromium = await loadBrowserType('chromium');
	const browser = await chromium.launch({ headless: true });
	try {
		await r.scenario('excel', () => excel(browser, server.base, r));
		await r.scenario('word', () => word(browser, server.base, r));
		await r.scenario('powerpoint', () => powerpoint(browser, server.base, r));
		for (const fmt of ['xlsx', 'docx', 'pptx']) await r.scenario(`${fmt} ribbon`, () => ribbon(browser, server.base, r, fmt));
		await r.scenario('excel chrome', () => excelChrome(browser, server.base, r));
		await r.scenario('word chrome', () => wordChrome(browser, server.base, r));
		await r.scenario('powerpoint chrome', () => powerpointChrome(browser, server.base, r));
		await r.scenario('notices', () => notices(browser, server.base, r));
	} finally {
		await browser.close();
		server.close();
	}
	mkdirSync(join(A11Y, 'out'), { recursive: true });
	writeFileSync(join(A11Y, 'out/screen-reader.txt'), r.lines.join('\n') + '\n');
	const failed = r.lines.filter((l) => l.startsWith('FAIL')).length;
	return {
		ok: r.ok,
		summary: [`screen-reader: ${r.ok ? 'PASS' : 'FAIL'} (${r.lines.length - failed}/${r.lines.length} checks, Chromium)`, ...r.lines.map((l) => `  ${l}`)].join('\n'),
	};
}

if (import.meta.url === pathToFileURL(process.argv[1] || '').href) {
	const res = await runScreenReaderChecks();
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
