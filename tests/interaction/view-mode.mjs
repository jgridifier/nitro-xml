// SPDX-License-Identifier: MIT
/**
 * mode="view" (issue #935): one calm bar, no editor chrome, per-format navigation, the overflow menu, a
 * stable open (CLS < 0.01) and a keyboard order that matches the bar. Runs on the bare element
 * (demo/{docx,xlsx,pptx}-view.html?bare), the way a host app embeds it.
 *
 * Catches: editor chrome (ribbon, formatting buttons, formula bar) leaking into the viewer, a bar taller than
 * 40px, the page jumping when the document opens (late bar, late fit-to-width zoom, skeleton in flow), a
 * page counter that never follows the scroll, and `Open in editor` doing anything but fire the host event.
 *
 * Part 2 (find, Contents drawer, file name, theming, sizing) catches: a find count that disagrees with the
 * highlights or goes stale when typing outpaces the engine, Enter stepping past the first match, an accent-
 * or case-sensitive match, a xlsx hit on another sheet that never switches sheet or selects the cell, a pptx
 * hit that does not leave its slide, the Contents toggle showing for a document without headings, the active
 * section not following the scroll, a name that needs a host attribute although the URL has one, a token
 * outside 32..48px growing the bar, and a page or grid that does not re-fit when only its container resizes.
 */
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const require = createRequire(join(ROOT, 'parity/visual/package.json'));
const { chromium } = require('playwright');

const failures = [];
const check = (ok, msg) => {
	console.log(`  ${ok ? 'PASS' : 'FAIL'}: ${msg}`);
	if (!ok) failures.push(msg);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (fn, ms = 8000) => {
	let v;
	for (let t = 0; t < ms; t += 100) {
		v = await fn();
		if (v) return v;
		await sleep(100);
	}
	return v;
};

// A small .docx built in memory (stored zip): `paras` is [style | null, text]. Lets the find and Contents tests
// use real headings, accents and several pages without adding a fixture file.
const CRC = new Uint32Array(256).map((_, n) => {
	for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
	return n >>> 0;
});
const crc32 = (b) => ~b.reduce((c, x) => CRC[(c ^ x) & 255] ^ (c >>> 8), ~0) >>> 0;
function zipStore(files) {
	const enc = new TextEncoder();
	const out = [];
	const cen = [];
	let off = 0;
	for (const [name, str] of Object.entries(files)) {
		const nb = enc.encode(name);
		const d = enc.encode(str);
		const c = crc32(d);
		const h = new DataView(new ArrayBuffer(30));
		[[0, 0x04034b50, 4], [4, 20, 2], [14, c, 4], [18, d.length, 4], [22, d.length, 4], [26, nb.length, 2]].forEach(([o, v, n]) => (n === 4 ? h.setUint32(o, v, true) : h.setUint16(o, v, true)));
		const g = new DataView(new ArrayBuffer(46));
		[[0, 0x02014b50, 4], [4, 20, 2], [6, 20, 2], [16, c, 4], [20, d.length, 4], [24, d.length, 4], [28, nb.length, 2], [42, off, 4]].forEach(([o, v, n]) => (n === 4 ? g.setUint32(o, v, true) : g.setUint16(o, v, true)));
		out.push(new Uint8Array(h.buffer), nb, d);
		cen.push(new Uint8Array(g.buffer), nb);
		off += 30 + nb.length + d.length;
	}
	const n = Object.keys(files).length;
	const e = new DataView(new ArrayBuffer(22));
	e.setUint32(0, 0x06054b50, true);
	e.setUint16(8, n, true);
	e.setUint16(10, n, true);
	e.setUint32(12, cen.reduce((a, b) => a + b.length, 0), true);
	e.setUint32(16, off, true);
	return Buffer.concat([...out, ...cen, new Uint8Array(e.buffer)]);
}
const W = 'xmlns="http://schemas.openxmlformats.org/package/2006/relationships"';
const WML = 'http://schemas.openxmlformats.org/wordprocessingml/2006/main';
function mkDocx(paras, pg = [12240, 15840]) {
	const body = paras.map(([st, t]) => `<w:p>${st ? `<w:pPr><w:pStyle w:val="${st}"/></w:pPr>` : ''}<w:r><w:t xml:space="preserve">${t}</w:t></w:r></w:p>`).join('');
	const styles = ['Title', 'Heading1', 'Heading2', 'Heading3'].map((s, i) => `<w:style w:type="paragraph" w:styleId="${s}"><w:name w:val="${s}"/><w:rPr><w:b/><w:sz w:val="${[44, 32, 28, 24][i]}"/></w:rPr></w:style>`).join('');
	return zipStore({
		'[Content_Types].xml': '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>',
		'_rels/.rels': `<?xml version="1.0" encoding="UTF-8"?><Relationships ${W}><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`,
		'word/_rels/document.xml.rels': `<?xml version="1.0" encoding="UTF-8"?><Relationships ${W}><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`,
		'word/styles.xml': `<?xml version="1.0" encoding="UTF-8"?><w:styles xmlns:w="${WML}">${styles}</w:styles>`,
		'word/document.xml': `<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="${WML}"><w:body>${body}<w:sectPr><w:pgSz w:w="${pg[0]}" w:h="${pg[1]}"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr></w:body></w:document>`,
	});
}
const LOREM = 'Quarterly revenue grew while the cost of goods stayed flat. Café owners in São Paulo reported résumé-style growth in every region.';
/** Title, 6 chapters x 2 sections (+ a Heading 3), 4 paragraphs per section: 54 "Café owners", about 4 pages. */
function reportDocx() {
	const p = [['Title', 'Annual Report 2026']];
	for (let c = 1; c <= 6; c++) {
		p.push(['Heading1', `Chapter ${c}: ${['Overview', 'Revenue', 'Customers', 'Operations', 'People', 'Outlook'][c - 1]}`]);
		for (let s = 1; s <= 2; s++) {
			p.push(['Heading2', `${c}.${s} Section ${s}`]);
			for (let i = 0; i < 4; i++) p.push([null, `${LOREM} (${c}.${s}.${i})`]);
			if (s === 1) p.push(['Heading3', `${c}.${s}.1 Detail`], [null, LOREM]);
		}
	}
	return mkDocx(p);
}

const TAG = (f) => `nitro-${f}`;
const FIXTURE = {
	docx: join(ROOT, 'demo/samples/paged.docx'),
	xlsx: join(ROOT, 'fixtures/generated/xlsx/structure_first_edit.xlsx'),
	pptx: join(ROOT, 'demo/samples/deck.pptx'),
};
const PAINT = '.dve-print-line, .xg-c, [aria-roledescription=slide]';

/** Fresh page on the bare view demo. `fx` serves the fixture through a route so the demo server stays untouched. */
async function open(browser, base, fmt, { size = [1100, 720], query = '', fx = FIXTURE[fmt], ext = fx.split('.').pop(), name = `f.${ext}`, body = null, ctx = {}, attrs = null, style = '' } = {}) {
	const context = await browser.newContext({ viewport: { width: size[0], height: size[1] }, ...ctx });
	// Attributes / inline style the host would put on the element in its markup, set the moment it is created.
	await context.addInitScript(([attrs, style]) => {
		if (!attrs && !style) return;
		new MutationObserver((muts) => {
			for (const m of muts)
				for (const n of m.addedNodes) {
					if (!n.localName || !n.localName.startsWith('nitro-')) continue;
					for (const k in attrs || {}) n.setAttribute(k, attrs[k]);
					if (style) n.style.cssText += ';' + style;
				}
		}).observe(document, { childList: true, subtree: true });
	}, [attrs, style]);
	await context.addInitScript(() => {
		window.__cls = 0;
		window.__edit = 0;
		window.__errors = [];
		new PerformanceObserver((l) => {
			for (const e of l.getEntries()) if (!e.hadRecentInput) window.__cls += e.value;
		}).observe({ type: 'layout-shift', buffered: true });
		addEventListener('nitro-request-edit', () => window.__edit++);
		addEventListener('nitro-error', (e) => window.__errors.push(e.detail));
	});
	const page = await context.newPage();
	await page.route('**/_fx/*', (r) => r.fulfill({ body: body || readFileSync(fx), contentType: 'application/octet-stream' }));
	await page.goto(`${base}/${fmt}-view.html?bare&src=${encodeURIComponent(`${base}/_fx/${name}`)}${query}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	return page;
}
const painted = (page, fmt) =>
	page.waitForFunction(([tag, sel]) => !!document.querySelector(tag)?.shadowRoot?.querySelector(sel), [TAG(fmt), PAINT], { timeout: 60_000 });
/** Run `fn(el, sr, bar)` in the page. */
const inEl = (page, fmt, fn, arg) =>
	page.evaluate(
		([tag, src, a]) => {
			const el = document.querySelector(tag);
			// eslint-disable-next-line no-new-func
			return new Function('el', 'sr', 'bar', 'a', `return (${src})(el, sr, bar, a)`)(el, el.shadowRoot, el.shadowRoot.querySelector('.vw'), a);
		},
		[TAG(fmt), fn.toString(), arg],
	);
const text = (page, fmt, sel) => inEl(page, fmt, (el, sr, bar, s) => bar.querySelector(s)?.textContent?.trim() ?? null, sel);
const clickBar = (page, fmt, sel) => inEl(page, fmt, (el, sr, bar, s) => bar.querySelector(s).click(), sel);

async function openReady(browser, base, fmt, opts) {
	const page = await open(browser, base, fmt, opts);
	await painted(page, fmt);
	await sleep(1200); // fit, resize replay and the rail/footer wiring land asynchronously
	return page;
}

/** Tab through the bar and name each stop. */
async function tabOrder(page, fmt, max = 14) {
	await page.evaluate(() => document.activeElement?.blur());
	const seen = [];
	for (let i = 0; i < max; i++) {
		await page.keyboard.press('Tab');
		const s = await inEl(page, fmt, (el, sr) => {
			const a = sr.activeElement;
			if (!a) return null;
			const k = a.className?.baseVal ?? a.className;
			const label = a.matches('.vw-name') ? 'name' : a.matches('.vw-sel') ? 'sheets-select' : a.matches('[role=tab]') ? 'sheets-tab' : a.dataset?.a || (a.matches('.vw-mb') ? 'more' : k);
			return { label, fv: a.matches(':focus-visible'), inBar: !!a.closest('.vw') };
		});
		if (!s || !s.inBar) break;
		seen.push(s);
	}
	return seen;
}
const ORDER = {
	docx: ['name', 'zoom-out', 'fit', 'zoom-in', 'find', 'more'],
	xlsx: ['name', 'sheets-tab', 'zoom-out', 'fit', 'zoom-in', 'find', 'more'],
	// Previous is disabled on the first slide, so it is not a Tab stop yet.
	pptx: ['name', 'rail', 'next', 'zoom-out', 'fit', 'zoom-in', 'find', 'more'],
};

async function common(browser, base, fmt) {
	console.log(`\n== ${fmt} ==`);
	const q = '&file-name=Quarterly%20report%20with%20a%20very%20long%20name.' + fmt + '&view-actions=download,print,edit';
	const page = await openReady(browser, base, fmt, { query: q });
	try {
		const g = await inEl(page, fmt, (el, sr, bar) => {
			const r = bar.getBoundingClientRect();
			const bad = [...sr.querySelectorAll('.nx, .nx-b, .xve-ribbon, .xve-ribbon *')].length;
			// Every visible control must belong to the view bar (the hidden Rust chrome stays in the DOM, unseen).
			const loose = [...sr.querySelectorAll('button, input, select, [role=tab], [tabindex]')]
				.filter((e) => e.getClientRects().length && !e.closest('.vw, .vw-rail, .vw-msg') && !e.matches('.v'))
				.map((e) => e.className || e.tagName);
			return { h: r.height, top: r.top, bad, loose, readonly: el.readonly, mode: el.mode, bg: getComputedStyle(bar).backgroundColor, bb: getComputedStyle(bar).borderBottomWidth };
		});
		check(g.h <= 40 && g.h > 0, `bar is ${g.h}px tall (<= 40)`);
		check(g.bb === '1px', `bar has a 1px hairline bottom border (${g.bb})`);
		check(g.bad === 0, `no embedded toolbar or ribbon nodes in the DOM (${g.bad})`);
		check(g.loose.length === 0, `no visible control outside the view bar (${g.loose.join(',') || 'none'})`);
		check(g.readonly === true && g.mode === 'view', 'mode=view is read-only by default');
		check((await page.evaluate(() => window.__cls)) < 0.01, `layout shift during open (CLS ${(await page.evaluate(() => window.__cls)).toFixed(4)} < 0.01)`);

		const name = await text(page, fmt, '.vw-name');
		check(name && name.startsWith('Quarterly report'), `file name shown (${name})`);
		const nameCss = await inEl(page, fmt, (el, sr, bar) => {
			const n = bar.querySelector('.vw-name');
			const c = getComputedStyle(n);
			return { fs: c.fontSize, fw: c.fontWeight, to: c.textOverflow, ws: c.whiteSpace };
		});
		check(nameCss.fs === '13px' && +nameCss.fw >= 500 && nameCss.to === 'ellipsis', `file name is 13px medium, ellipsis (${JSON.stringify(nameCss)})`);

		// Quiet motion: only opacity may transition, and never longer than 150ms.
		const motion = await inEl(page, fmt, (el, sr, bar) =>
			[...bar.querySelectorAll('*'), bar, ...sr.querySelectorAll('.vw-menu, .vw-rail')]
				.map((e) => getComputedStyle(e))
				.filter((c) => c.transitionDuration.split(',').some((d) => parseFloat(d) > 0))
				.filter((c) => c.transitionProperty !== 'opacity' || c.transitionDuration.split(',').some((d) => parseFloat(d) > 0.15))
				.length);
		check(motion === 0, 'only opacity transitions, <= 150ms');

		// Hit targets on desktop.
		const small = await inEl(page, fmt, (el, sr, bar) =>
			[...bar.querySelectorAll('button')].filter((b) => b.getClientRects().length && (b.offsetWidth < 32 || b.offsetHeight < 32)).map((b) => b.dataset.a));
		check(small.length === 0, `desktop hit targets >= 32px (${small.join(',') || 'all ok'})`);

		// Keyboard: one pass in bar order, every stop shows a focus ring.
		const stops = await tabOrder(page, fmt);
		const labels = stops.map((s) => s.label);
		check(JSON.stringify(labels) === JSON.stringify(ORDER[fmt]), `Tab order ${labels.join(' > ')}`);
		check(stops.every((s) => s.fv), 'every Tab stop is :focus-visible');

		// Overflow: the configured actions, and Open in editor fires the host event and nothing else.
		await clickBar(page, fmt, '.vw-mb');
		const items = await inEl(page, fmt, (el, sr, bar) => [...bar.querySelectorAll('.vw-menu [role=menuitem]')].filter((b) => b.offsetParent).map((b) => b.textContent.trim()));
		check(JSON.stringify(items) === JSON.stringify(['Download', 'Open in editor']), `overflow items ${JSON.stringify(items)} (print omitted: no print path yet)`);
		const dl = page.waitForEvent('download', { timeout: 10_000 });
		await inEl(page, fmt, (el, sr, bar) => bar.querySelector('[data-a=download]').click());
		const d = await dl.catch((e) => e);
		check(d && d.suggestedFilename, `Download saves a file (${d && d.suggestedFilename ? d.suggestedFilename() : d})`);
		await clickBar(page, fmt, '.vw-mb');
		const before = await page.evaluate(() => window.__edit);
		await inEl(page, fmt, (el, sr, bar) => bar.querySelector('[data-a=edit]').click());
		check((await page.evaluate(() => window.__edit)) === before + 1, 'Open in editor fires nitro-request-edit once (bubbles, composed)');
		check((await inEl(page, fmt, (el) => el.readonly)) === true, 'Open in editor changed nothing else (still read-only)');
		const closed = await inEl(page, fmt, (el, sr, bar) => !bar.querySelector('.vw-menu').hasAttribute('data-open'));
		check(closed, 'menu closes after a choice');
		return page;
	} catch (e) {
		await page.context().close();
		throw e;
	}
}

/** One sheet, one slide, one page: nothing to navigate, so the bar shows no navigation. */
async function single(browser, base) {
	console.log('\n== single-item documents ==');
	const cases = {
		docx: [join(ROOT, 'demo/samples/notes.docx'), (b) => !b.querySelector('[data-pos]').textContent],
		xlsx: [join(ROOT, 'demo/samples/sample.xlsx'), (b) => [...b.querySelectorAll('.vw-seg, .vw-sel')].every((e) => !e.getClientRects().length)],
		pptx: [join(ROOT, 'demo/samples/4x3.pptx'), (b) => [...b.querySelectorAll('[data-pos], [data-a=prev], [data-a=next]')].every((e) => !e.getClientRects().length)],
	};
	for (const [fmt, [fx, none]] of Object.entries(cases)) {
		const page = await openReady(browser, base, fmt, { fx });
		try {
			check(await inEl(page, fmt, (el, sr, bar, f) => new Function('b', `return (${f})(b)`)(bar), none.toString()), `${fmt}: no navigation for a single page, sheet or slide`);
		} finally {
			await page.context().close();
		}
	}
}

async function defaults(browser, base) {
	const page = await openReady(browser, base, 'docx', {});
	try {
		await clickBar(page, 'docx', '.vw-mb');
		const items = await inEl(page, 'docx', (el, sr, bar) => [...bar.querySelectorAll('.vw-menu [role=menuitem]')].filter((b) => b.offsetParent).map((b) => b.textContent.trim()));
		check(JSON.stringify(items) === JSON.stringify(['Download']), `default view-actions -> ${JSON.stringify(items)}`);
		check((await text(page, 'docx', '.vw-name')) === 'f.docx', 'no file-name attribute: the name comes from the src URL (f.docx)');
	} finally {
		await page.context().close();
	}
}

async function docx(page, fmt = 'docx') {
	check((await text(page, fmt, '[data-pos]')) === 'Page 1 of 2', `docx counter at open (${await text(page, fmt, '[data-pos]')})`);
	const z0 = await inEl(page, fmt, (el, sr) => {
		const p = sr.querySelector('.dve-print-page').getBoundingClientRect();
		const d = sr.querySelector('.dom').getBoundingClientRect();
		return { w: p.width, l: p.left - d.left, r: d.right - p.right, gap: sr.querySelectorAll('.dve-print-page')[1].getBoundingClientRect().top - p.bottom };
	});
	check(z0.l >= 20 && Math.abs(z0.l - z0.r) <= 16 + 2, `pages open fitted to width (${z0.l.toFixed(0)}px / ${z0.r.toFixed(0)}px desk either side)`);
	check(z0.w <= 816.5, `fit-width is capped at 100%: a wide pane centres the page (${z0.w.toFixed(0)}px)`);
	check(Math.abs(z0.gap - 24) <= 1, `24px between pages (${z0.gap.toFixed(1)}px)`);
	await inEl(page, fmt, (el, sr) => { const d = sr.querySelector('.dom'); d.scrollTop = d.scrollHeight; });
	check(await until(async () => (await text(page, fmt, '[data-pos]')) === 'Page 2 of 2'), 'counter follows the scroll to page 2');
	await inEl(page, fmt, (el, sr) => { sr.querySelector('.dom').scrollTop = 0; });
	check(await until(async () => (await text(page, fmt, '[data-pos]')) === 'Page 1 of 2'), 'counter follows the scroll back to page 1');
	// Fit toggles width <-> page.
	const w = () => inEl(page, fmt, (el, sr) => sr.querySelector('.dve-print-page').getBoundingClientRect().width);
	const wide = await w();
	await clickBar(page, fmt, '[data-a=fit]');
	check(await until(async () => (await w()) < wide - 20), 'Fit toggles to fit-page (page gets smaller)');
	await clickBar(page, fmt, '[data-a=fit]');
	check(await until(async () => Math.abs((await w()) - wide) < 2), 'Fit toggles back to fit-width');
	// Find expands inline, Escape collapses and returns focus.
	await clickBar(page, fmt, '[data-a=find]');
	check(await inEl(page, fmt, (el, sr, bar) => !bar.querySelector('.vw-qw').hidden && sr.activeElement === bar.querySelector('.vw-q')), 'find expands into an inline field with focus');
	await page.keyboard.type('paragraph');
	await page.keyboard.press('Escape');
	check(await inEl(page, fmt, (el, sr, bar) => bar.querySelector('.vw-qw').hidden && sr.activeElement === bar.querySelector('.vw-fb')), 'Escape collapses find and returns focus to its button');
}

async function xlsx(page, fmt = 'xlsx') {
	const names = () => inEl(page, fmt, (el, sr, bar) => [...bar.querySelectorAll('.vw-seg [role=tab]')].map((b) => b.textContent));
	check(JSON.stringify(await names()) === JSON.stringify(['Sheet1', 'References', 'Unchanged']), `sheet tabs ${JSON.stringify(await names())}`);
	const cur = () => inEl(page, fmt, (el, sr) => sr.querySelector('.chrome .t [aria-current=true]')?.textContent);
	await inEl(page, fmt, (el, sr, bar) => bar.querySelectorAll('.vw-seg [role=tab]')[1].click());
	check(await until(async () => (await cur()) === 'References'), 'clicking a sheet tab switches the sheet');
	check((await inEl(page, fmt, (el, sr, bar) => bar.querySelector('.vw-seg [aria-selected=true]')?.textContent)) === 'References', 'segmented control shows the active sheet');
	await page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.vw-seg [aria-selected=true]').focus());
	await page.keyboard.press('ArrowRight');
	check(await until(async () => (await cur()) === 'Unchanged'), 'ArrowRight on the tabs moves to the next sheet');
	const hidden = await inEl(page, fmt, (el, sr, bar) => ({
		fb: [...sr.querySelectorAll('.xfb, .xfb-name')].filter((e) => e.getClientRects().length).length,
		foot: sr.querySelector('.vw-foot').hidden,
	}));
	check(hidden.fb === 0, 'no formula bar or name box');
	check(hidden.foot, 'no footer while nothing is selected');
	await inEl(page, fmt, (el, sr, bar) => bar.querySelectorAll('.vw-seg [role=tab]')[0].click());
	await until(async () => (await cur()) === 'Sheet1');
	// Select a cell: footer shows "address . value" in a 24px strip.
	await page.mouse.click(330, 150);
	const foot = await until(() => inEl(page, fmt, (el, sr) => { const f = sr.querySelector('.vw-foot'); return f.hidden ? null : { t: f.textContent, h: f.getBoundingClientRect().height }; }));
	check(foot && /^[A-Z]+\d+ · \S/.test(foot.t) && foot.h === 24, `footer after selecting a cell: ${JSON.stringify(foot)}`);
}

async function xlsxNarrow(browser, base) {
	const page = await openReady(browser, base, 'xlsx', { size: [390, 780], ctx: { hasTouch: true, isMobile: true } });
	try {
		const s = await inEl(page, 'xlsx', (el, sr, bar) => ({
			seg: bar.querySelector('.vw-seg').hidden,
			sel: !bar.querySelector('.vw-sel').hidden,
			opts: [...bar.querySelectorAll('.vw-sel option')].length,
			over: bar.scrollWidth > bar.clientWidth + 1,
		}));
		check(s.seg && s.sel && s.opts === 3, `narrow bar swaps the segmented tabs for a native select (${JSON.stringify(s)})`);
		check(!s.over, 'narrow bar does not overflow');
		await page.evaluate(() => {
			const sel = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.vw-sel');
			sel.value = sel.options[2].value;
			sel.dispatchEvent(new Event('change'));
		});
		check(await until(async () => (await inEl(page, 'xlsx', (el, sr) => sr.querySelector('.chrome .t [aria-current=true]')?.textContent)) === 'Unchanged'), 'the select switches the sheet');
	} finally {
		await page.context().close();
	}
}

async function pptx(page, fmt = 'pptx') {
	const pos = () => text(page, fmt, '[data-pos]');
	const is = (v) => until(async () => (await pos()) === v);
	check((await pos()) === '1 / 5', `pptx counter at open (${await pos()})`);
	check(await inEl(page, fmt, (el, sr, bar) => bar.querySelector('[data-a=prev]').disabled), 'previous is disabled on the first slide');
	await clickBar(page, fmt, '[data-a=next]');
	check(await is('2 / 5'), 'Next button -> 2 / 5');
	await clickBar(page, fmt, '[data-a=prev]');
	check(await is('1 / 5'), 'Previous button -> 1 / 5');
	// Keys act when the slide surface has focus.
	await inEl(page, fmt, (el) => el._v.focus());
	for (const [key, want] of [['ArrowRight', '2 / 5'], ['PageDown', '3 / 5'], ['ArrowLeft', '2 / 5'], ['PageUp', '1 / 5'], ['End', '5 / 5'], ['Home', '1 / 5']]) {
		await page.keyboard.press(key);
		check(await is(want), `${key} -> ${want}`);
	}
	// Horizontal swipe (touch pointer events).
	const swipe = (dx) =>
		inEl(page, fmt, (el, sr, bar, d) => {
			const v = el._v;
			const mk = (type, x) => new PointerEvent(type, { pointerType: 'touch', clientX: x, clientY: 300, bubbles: true, composed: true });
			v.dispatchEvent(mk('pointerdown', 500));
			v.dispatchEvent(mk('pointerup', 500 + d));
		}, dx);
	await swipe(-120);
	check(await is('2 / 5'), 'swipe left -> next slide');
	await swipe(120);
	check(await is('1 / 5'), 'swipe right -> previous slide');
	// Rail: hidden by default, toggled from the bar, jumps to a slide.
	const rail = () => inEl(page, fmt, (el, sr) => { const r = sr.querySelector('.vw-rail'); return r ? { open: r.hasAttribute('data-open'), vis: getComputedStyle(r).visibility, n: r.children.length } : null; });
	const r0 = await rail();
	check(!r0 || (!r0.open && r0.vis === 'hidden'), 'thumbnail rail is hidden by default');
	await clickBar(page, fmt, '[data-a=rail]');
	const r1 = await until(async () => { const r = await rail(); return r && r.open ? r : null; });
	check(r1 && r1.n === 5 && r1.vis === 'visible', `rail toggle opens the rail (${JSON.stringify(r1)})`);
	await inEl(page, fmt, (el, sr) => sr.querySelectorAll('.vw-rail button')[2].click());
	check(await is('3 / 5'), 'clicking a thumbnail goes to that slide');
	await clickBar(page, fmt, '[data-a=rail]');
	check((await rail()).open === false, 'rail toggles closed');
	// The slide stays centred on the desk (the #932 centring) with the 24px margin.
	const c = await inEl(page, fmt, (el, sr) => {
		const s = sr.querySelector('.dom [aria-roledescription=slide]').getBoundingClientRect();
		const v = el._v.getBoundingClientRect();
		return { l: s.left - v.left, r: v.right - s.right, t: s.top - v.top, b: v.bottom - s.bottom };
	});
	check(Math.abs(c.l - c.r) <= 2 && Math.abs(c.t - c.b) <= 2 && Math.min(c.l, c.r, c.t, c.b) >= 23.5, `slide centred with >= 24px margin (${JSON.stringify(c)})`);
}

async function phone(browser, base, fmt) {
	const page = await openReady(browser, base, fmt, { size: [390, 780], ctx: { hasTouch: true, isMobile: true, deviceScaleFactor: 2 }, query: '&file-name=report.' + fmt });
	try {
		const p = await inEl(page, fmt, (el, sr, bar) => ({
			h: bar.getBoundingClientRect().height,
			over: bar.scrollWidth > bar.clientWidth + 1,
			small: [...bar.querySelectorAll('button')].filter((b) => b.getClientRects().length && (b.offsetWidth < 44 || b.offsetHeight < 44)).map((b) => b.dataset.a),
			zoomInMenu: [...bar.querySelectorAll('.vw-menu .vw-mz')].some((b) => b.offsetParent),
		}));
		check(p.h <= 40, `phone: bar ${p.h}px (<= 40)`);
		check(!p.over, 'phone: bar fits 390px');
		check(p.small.length === 0, `phone: touch targets >= 44px (${p.small.join(',') || 'all ok'})`);
		check(await inEl(page, fmt, (el, sr, bar) => { bar.querySelector('.vw-mb').click(); return [...bar.querySelectorAll('.vw-menu .vw-mz')].some((b) => b.offsetParent); }), 'phone: zoom moves into the overflow menu');
	} finally {
		await page.context().close();
	}
}

async function states(browser, base) {
	console.log('\n== states ==');
	// Skeleton while the document opens, matching the document's shape; reserved box, no pulse when motion is reduced.
	for (const [fmt, layout] of [['docx', 'page'], ['xlsx', 'grid'], ['pptx', 'slide']]) {
		const page = await open(browser, base, fmt, { ctx: fmt === 'docx' ? { reducedMotion: 'reduce' } : {} });
		try {
			const sk = await page.waitForFunction(
				([tag]) => {
					const el = document.querySelector(tag);
					const s = el?.shadowRoot?.querySelector('.vw-sk');
					if (!s) return null;
					const r = s.getBoundingClientRect();
					const h = el.getBoundingClientRect();
					const bar = el.shadowRoot.querySelector('.vw');
					return { layout: s.dataset.layout, top: r.top - h.top, h: r.height, host: h.height, bar: !!bar, anim: getComputedStyle(s).animationName, i: s.firstElementChild.getBoundingClientRect().toJSON() };
				},
				[TAG(fmt)],
				{ timeout: 30_000, polling: 'raf' },
			);
			const v = await sk.jsonValue();
			check(v.layout === layout, `${fmt}: ${layout} skeleton while opening`);
			check(v.top === 40 && v.h >= v.host - 41, `${fmt}: skeleton fills the element below the bar (${v.top}, ${v.h}/${v.host})`);
			check(v.bar, `${fmt}: the bar is up before the document paints`);
			if (fmt === 'pptx') check(Math.abs(v.i.width / v.i.height - 16 / 9) < 0.02, `pptx skeleton is 16:9 (${(v.i.width / v.i.height).toFixed(2)})`);
			if (fmt === 'docx') check(v.anim === 'none', 'no pulse under prefers-reduced-motion');
			if (fmt === 'xlsx') check(v.anim === 'vw-pulse', 'gentle pulse otherwise');
		} finally {
			await page.context().close();
		}
	}
	// Error: one sentence, one button, a small code; the error is still emitted.
	const bad = readFileSync(FIXTURE.docx).subarray(0, 400);
	// A truncated zip: a corrupt .docx fails with a retryable code.
	const page = await open(browser, base, 'docx', { body: bad });
	try {
		const ok = await until(() => page.evaluate(() => !!document.querySelector('nitro-docx')?.shadowRoot?.querySelector('.vw-st[data-state=error]')), 30_000);
		check(ok, 'error state renders');
		const e = await inEl(page, 'docx', (el, sr) => {
			const st = sr.querySelector('.vw-st[data-state=error]');
			return { p: st.querySelector('p').textContent, code: st.querySelector('small').textContent, btn: [...st.querySelectorAll('button')].map((b) => b.textContent), hasTrace: /at |stack/i.test(st.textContent) };
		});
		check(e.p === "This file couldn't be opened." && e.btn.length === 1 && e.btn[0] === 'Try again' && e.code.length > 0 && !e.hasTrace, `error card ${JSON.stringify(e)}`);
		const n0 = await page.evaluate(() => window.__errors.length);
		check(n0 >= 1, 'nitro-error is still emitted');
		await inEl(page, 'docx', (el, sr) => sr.querySelector('.vw-st button').click());
		check(await until(async () => (await page.evaluate(() => window.__errors.length)) > n0), 'Try again re-runs the load (and reports the failure again)');
	} finally {
		await page.context().close();
	}
}

// ---- part 2: find, Contents, name, theming, sizing ----
const fsText = (page, fmt) => text(page, fmt, '.vw-fs');
const hl = (page, fmt) => inEl(page, fmt, () => ({ all: CSS.highlights.get('nx-find')?.size ?? 0, cur: CSS.highlights.get('nx-find-cur')?.size ?? 0 }));
const typeFind = async (page, fmt, q) => {
	await clickBar(page, fmt, '[data-a=find]');
	await page.keyboard.type(q);
};
const nitro = (page, fmt, fn, arg) => inEl(page, fmt, fn, arg);

async function findDocx(browser, base) {
	console.log('\n== find: docx ==');
	const page = await openReady(browser, base, 'docx', { body: reportDocx() });
	try {
		await typeFind(page, 'docx', 'CAFE owners');
		check(await until(async () => (await fsText(page, 'docx')) === '1 of 54'), `live count "1 of 54" for an upper-case, accent-free query (${await fsText(page, 'docx')})`);
		let h = await hl(page, 'docx');
		check(h.all === 54 && h.cur === 1, `every match is highlighted softly, the current one strongly on top (${h.all} + ${h.cur})`);
		check(await inEl(page, 'docx', (el, sr) => /::highlight\(nx-find-cur\)\{[^}]*62%/.test(sr.querySelector('style[data-nx-view]').textContent) && /::highlight\(nx-find\)\{[^}]*26%/.test(sr.querySelector('style[data-nx-view]').textContent)), 'the current highlight is stronger than the soft one');
		await page.keyboard.press('Enter');
		check(await until(async () => (await fsText(page, 'docx')) === '2 of 54'), 'Enter steps to the next match');
		await page.keyboard.press('Shift+Enter');
		await page.keyboard.press('Shift+Enter');
		check(await until(async () => (await fsText(page, 'docx')) === '54 of 54'), 'Shift+Enter steps back and wraps to the last match');
		await sleep(500);
		const off = await inEl(page, 'docx', (el) => {
			const r = [...CSS.highlights.get('nx-find-cur')][0].getBoundingClientRect();
			const b = el._r.getBoundingClientRect();
			return Math.abs(r.top + r.height / 2 - (b.top + b.height / 2));
		});
		check(off < 30, `the current match is scrolled to the centre of the pane (${off.toFixed(0)}px off)`);
		await clickBar(page, 'docx', '[data-a=find-next]');
		check(await until(async () => (await fsText(page, 'docx')) === '1 of 54'), 'the next button steps too (and wraps)');
		// Typing is debounced: nothing is searched in the first 120ms, and the last keystroke wins.
		const early = await inEl(page, 'docx', (el, sr, bar) => {
			const q = bar.querySelector('.vw-q');
			q.value = 'zzzz';
			q.dispatchEvent(new Event('input'));
			return bar.querySelector('.vw-fs').textContent;
		});
		check(early === '1 of 54', `typing is debounced (count unchanged straight after the keystroke: ${early})`);
		check(await until(async () => (await fsText(page, 'docx')) === 'No results'), 'a query with no hit says "No results"');
		h = await hl(page, 'docx');
		check(h.all === 0 && h.cur === 0, 'no highlights without a match');
		await page.keyboard.press('Escape');
		const gone = await inEl(page, 'docx', (el, sr, bar) => ({ hidden: bar.querySelector('.vw-qw').hidden, val: bar.querySelector('.vw-q').value, fs: bar.querySelector('.vw-fs').textContent, hl: CSS.highlights.size }));
		check(gone.hidden && gone.val === '' && gone.fs === '' && gone.hl === 0, `Escape closes find and clears the query and highlights (${JSON.stringify(gone)})`);
	} finally {
		await page.context().close();
	}
}

async function findXlsx(browser, base) {
	console.log('\n== find: xlsx ==');
	const page = await openReady(browser, base, 'xlsx', {});
	try {
		const ui = () => nitro(page, 'xlsx', async (el) => { const u = (await el.shellAction('ui')).ui; return { sel: u.selection, sheet: (u.tabs.find((t) => t.active) || {}).name }; });
		await typeFind(page, 'xlsx', '2');
		check(await until(async () => /^1 of \d{3}$/.test(await fsText(page, 'xlsx'))), `count across all sheets (${await fsText(page, 'xlsx')})`);
		check(await until(async () => (await ui()).sel === 'B1'), `the first match is selected (${(await ui()).sel})`);
		const h = await hl(page, 'xlsx');
		check(h.all > 10 && h.cur === 1, `matching cells are highlighted (${h.all} + ${h.cur})`);
		await page.keyboard.press('Shift+Enter');
		check(await until(async () => (await ui()).sheet === 'Unchanged' && (await ui()).sel === 'A1'), `a hit on another sheet switches sheet and selects the cell (${JSON.stringify(await ui())})`);
		check(/^(\d+) of \1$/.test(await fsText(page, 'xlsx')), `last match: ${await fsText(page, 'xlsx')}`);
		await page.keyboard.press('Enter');
		check(await until(async () => (await ui()).sheet === 'Sheet1' && (await ui()).sel === 'B1'), 'Enter wraps back to the first hit on the first sheet');
		await page.keyboard.press('Escape');
		check((await hl(page, 'xlsx')).all === 0, 'Escape clears the highlights');
	} finally {
		await page.context().close();
	}
}

async function findPptx(browser, base) {
	console.log('\n== find: pptx ==');
	const page = await openReady(browser, base, 'pptx', {});
	try {
		const pos = () => text(page, 'pptx', '[data-pos]');
		await typeFind(page, 'pptx', 'THE');
		check(await until(async () => (await fsText(page, 'pptx')) === '1 of 2'), `count (${await fsText(page, 'pptx')})`);
		check((await pos()) === '1 / 5', 'the first match is on slide 1');
		await page.keyboard.press('Enter');
		check(await until(async () => (await fsText(page, 'pptx')) === '2 of 2' && (await pos()) === '2 / 5'), 'Enter goes to the slide of the next match');
		const sh = await until(() => inEl(page, 'pptx', (el, sr) => sr.querySelectorAll('[data-nx-find]').length === 1 && CSS.highlights.get('nx-find-cur')?.size === 1));
		check(sh, 'the matching shape is outlined and the match highlighted');
		await page.keyboard.press('Shift+Enter');
		check(await until(async () => (await pos()) === '1 / 5' && (await fsText(page, 'pptx')) === '1 of 2'), 'Shift+Enter goes back to slide 1');
		await page.keyboard.press('Escape');
		check(await inEl(page, 'pptx', (el, sr) => sr.querySelectorAll('[data-nx-find]').length === 0 && CSS.highlights.size === 0), 'Escape removes the outline and highlights');
	} finally {
		await page.context().close();
	}
}

async function contents(browser, base) {
	console.log('\n== docx Contents drawer ==');
	const none = await openReady(browser, base, 'docx', {});
	try {
		check(await inEl(none, 'docx', (el, sr, bar) => bar.querySelector('.vw-ob').hidden), 'no Contents toggle for a document without headings');
	} finally {
		await none.context().close();
	}
	const page = await openReady(browser, base, 'docx', { body: reportDocx() });
	try {
		check(await until(() => inEl(page, 'docx', (el, sr, bar) => !bar.querySelector('.vw-ob').hidden)), 'the Contents toggle appears when there are headings');
		const lv = () => inEl(page, 'docx', (el, sr) => [...sr.querySelector('.vw-ol').children].map((b) => `${b.dataset.l}`).join(''));
		check(!(await inEl(page, 'docx', (el) => el.hasAttribute('data-vw-ol'))), 'closed by default');
		await clickBar(page, 'docx', '[data-a=outline]');
		const g = await inEl(page, 'docx', (el, sr) => {
			const nav = sr.querySelector('.vw-ol');
			const first = nav.children[0];
			return { w: nav.getBoundingClientRect().width, vw: el._v.getBoundingClientRect().left, n: nav.children.length, first: first.textContent, pressed: sr.querySelector('.vw-ob').getAttribute('aria-pressed'), pad: [...nav.children].slice(1, 4).map((b) => parseFloat(getComputedStyle(b).paddingLeft)) };
		});
		check(g.w === 240 && g.vw === 240, `a 240px side panel that pushes the page (${g.w}px, page pane at ${g.vw}px)`);
		check(g.n === 25 && g.first === 'Annual Report 2026' && g.pressed === 'true', `Title and Heading 1-3 are listed (${g.n} entries, first "${g.first}")`);
		check(g.pad[1] > g.pad[0] && (await lv()).startsWith('01232'), `levels are indented (${await lv()})`);
		const z = () => inEl(page, 'docx', (el) => el._r.scrollTop);
		await inEl(page, 'docx', (el, sr) => [...sr.querySelector('.vw-ol').children].find((b) => /^Chapter 4/.test(b.textContent)).click());
		check((await z()) > 500, `clicking an entry scrolls to it (scrollTop ${await z()})`);
		const top = await inEl(page, 'docx', (el) => {
			const h = [...el._r.querySelectorAll('.dve-print-block')].find((b) => /^Chapter 4/.test(b.textContent));
			return h.getBoundingClientRect().top - el._r.getBoundingClientRect().top;
		});
		check(top > 0 && top < 60, `the heading lands near the top of the pane (${top.toFixed(0)}px)`);
		const active = () => inEl(page, 'docx', (el, sr) => sr.querySelector('.vw-ol [aria-current]')?.textContent);
		check((await active()) === 'Chapter 4: Operations', `the clicked section is the current one (${await active()})`);
		await inEl(page, 'docx', (el) => (el._r.scrollTop = el._r.scrollHeight));
		check(await until(async () => /^6\./.test((await active()) || '') || /^Chapter 6/.test((await active()) || '')), `the current section follows the scroll (${await active()})`);
		await inEl(page, 'docx', (el, sr) => sr.querySelector('.vw-ob').focus());
		await page.keyboard.press('Escape');
		check(await inEl(page, 'docx', (el, sr) => !el.hasAttribute('data-vw-ol') && sr.activeElement === sr.querySelector('.vw-ob')), 'Escape closes the drawer and returns focus to the toggle');
		await clickBar(page, 'docx', '[data-a=outline]');
		await clickBar(page, 'docx', '[data-a=outline]');
		check(!(await inEl(page, 'docx', (el) => el.hasAttribute('data-vw-ol'))), 'the toggle closes it too');
	} finally {
		await page.context().close();
	}
	const ph = await openReady(browser, base, 'docx', { body: reportDocx(), size: [390, 780], ctx: { hasTouch: true, isMobile: true, deviceScaleFactor: 2 } });
	try {
		await until(() => inEl(ph, 'docx', (el, sr, bar) => !bar.querySelector('.vw-ob').hidden));
		await clickBar(ph, 'docx', '[data-a=outline]');
		const g = await inEl(ph, 'docx', (el, sr) => {
			const n = sr.querySelector('.vw-ol').getBoundingClientRect();
			return { w: n.width, host: el.getBoundingClientRect().width, pane: el._v.getBoundingClientRect().left };
		});
		check(g.w === g.host && g.pane === 0, `phone: an overlay sheet over the page (${g.w}px of ${g.host}px, the page is not pushed)`);
		await inEl(ph, 'docx', (el, sr) => [...sr.querySelector('.vw-ol').children].find((b) => /^Chapter 3/.test(b.textContent)).click());
		check(await inEl(ph, 'docx', (el) => !el.hasAttribute('data-vw-ol') && el._r.scrollTop > 300), 'phone: choosing an entry scrolls and closes the sheet');
	} finally {
		await ph.context().close();
	}
}

async function names(browser, base) {
	console.log('\n== file name ==');
	const get = (page) => text(page, 'docx', '.vw-name');
	let page = await openReady(browser, base, 'docx', { name: 'My%20Q3%20report%20%281%29.docx?token=ab#x' });
	try {
		check((await get(page)) === 'My Q3 report (1).docx', `from the src URL: last segment, decoded, query and hash stripped (${await get(page)})`);
		const bytes = Array.from(readFileSync(FIXTURE.docx));
		await page.evaluate((b) => document.querySelector('nitro-docx').loadFile(new File([new Uint8Array(b)], 'Plan B.docx')), bytes);
		check(await until(async () => (await get(page)) === 'Plan B.docx'), `from the File passed to loadFile (${await get(page)})`);
	} finally {
		await page.context().close();
	}
	page = await openReady(browser, base, 'docx', { name: 'from-url.docx', query: '&file-name=Host%20wins.docx' });
	try {
		check((await get(page)) === 'Host wins.docx', 'the file-name attribute wins');
	} finally {
		await page.context().close();
	}
	page = await openReady(browser, base, 'docx', { name: 'from-url.docx', query: '&file-name=' });
	try {
		check((await get(page)) === '' && (await inEl(page, 'docx', (el, sr, bar) => bar.querySelector('.vw-name').hidden)), 'file-name="" hides the name');
	} finally {
		await page.context().close();
	}
}

async function theming(browser, base) {
	console.log('\n== density and tokens ==');
	// The bar CSS is lazy, the space for it is reserved eagerly at 40px: a host that asks for another height must not see the page jump.
	for (const fmt of ['docx', 'xlsx', 'pptx']) {
		for (const [label, opts, bar] of [['view-density=compact', { attrs: { 'view-density': 'compact' } }, 32], ['--nx-view-bar-height:48px', { style: '--nx-view-bar-height:48px' }, 48]]) {
			const page = await openReady(browser, base, fmt, opts);
			try {
				const cls = await page.evaluate(() => window.__cls);
				const h = await inEl(page, fmt, (el, sr, bar) => bar.getBoundingClientRect().height);
				check(h === bar && cls < 0.01, `${fmt}: ${label} opens with a ${bar}px bar and CLS ${cls.toFixed(4)} < 0.01 (bar ${h}px)`);
			} finally {
				await page.context().close();
			}
		}
	}
	for (const fmt of ['docx', 'xlsx', 'pptx']) {
		const page = await openReady(browser, base, fmt, {});
		try {
			const m = () => inEl(page, fmt, (el, sr, bar) => ({ bar: bar.getBoundingClientRect().height, chrome: sr.querySelector('.v').getBoundingClientRect().top - el.getBoundingClientRect().top, btn: bar.querySelector('.vw-b:not([hidden])').getBoundingClientRect().height, msg: parseFloat(getComputedStyle(sr.querySelector('.vw-msg')).top) }));
			let v = await m();
			check(v.bar === 40 && v.btn === 32, `${fmt}: comfortable is a 40px bar with 32px targets (${v.bar}, ${v.btn})`);
			await inEl(page, fmt, (el) => el.setAttribute('view-density', 'compact'));
			v = await m();
			check(v.bar === 32 && v.chrome === 32 && v.btn === 28, `${fmt}: view-density=compact is a 32px bar with 28px targets (${v.bar}, ${v.btn}, space reserved ${v.chrome})`);
			await inEl(page, fmt, (el) => el.setAttribute('view-density', 'comfortable'));
			for (const [tok, want] of [['60px', 48], ['20px', 32], ['44px', 44]]) {
				await inEl(page, fmt, (el, sr, bar, t) => el.style.setProperty('--nx-view-bar-height', t), tok);
				v = await m();
				check(v.bar === want && v.chrome === want, `${fmt}: --nx-view-bar-height ${tok} -> ${want}px (clamped to 32..48)`);
			}
			await inEl(page, fmt, (el) => el.style.setProperty('--nx-view-radius', '12px'));
			check((await inEl(page, fmt, (el, sr, bar) => getComputedStyle(bar.querySelector('.vw-b')).borderRadius)) === '12px', `${fmt}: --nx-view-radius reaches the buttons`);
		} finally {
			await page.context().close();
		}
	}
}

/** Fill a host box that is not the window, then resize that box. */
async function sizing(browser, base, fmt) {
	console.log(`\n== sizing: ${fmt} ==`);
	const gauge = (page) => inEl(page, fmt, (el, sr, bar, fmt) => {
		const v = el._v.getBoundingClientRect();
		const box = el.getBoundingClientRect();
		const r = { w: box.width, h: box.height, hostScroll: el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1, bar: bar.scrollWidth > bar.clientWidth + 1, pane: [v.width, v.height], fits: true };
		if (fmt === 'docx') {
			const p = sr.querySelector('.dve-print-page').getBoundingClientRect();
			r.fits = p.left >= v.left - 1 && p.right <= v.right + 1;
			r.paneOver = el._r.scrollWidth > el._r.clientWidth + 1;
		} else if (fmt === 'pptx') {
			const s = sr.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
			r.fits = s.left >= v.left - 1 && s.right <= v.right + 1 && s.top >= v.top - 1 && s.bottom <= v.bottom + 1 && (s.width > v.width * 0.6 || s.height > v.height * 0.6);
		} else {
			const g = sr.querySelector('.xg-root').getBoundingClientRect();
			r.fits = Math.abs(g.width - v.width) <= 1 && Math.abs(g.height - v.height) <= 1;
		}
		return r;
	}, fmt);
	for (const [w, h] of [[320, 480], [768, 1024], [1440, 900]]) {
		const page = await openReady(browser, base, fmt, { size: [w, h] });
		try {
			const r = await gauge(page);
			check(Math.round(r.w) === w && Math.round(r.h) === h, `${w}x${h}: the element fills the box (${r.w}x${r.h})`);
			check(!r.hostScroll && !r.bar && !r.paneOver, `${w}x${h}: no scrollbar on the element, only inside the content area`);
			check(r.fits, `${w}x${h}: the ${fmt === 'docx' ? 'page' : fmt === 'pptx' ? 'slide' : 'grid'} fits the pane (${r.pane.map(Math.round)})`);
		} finally {
			await page.context().close();
		}
	}
	// The host resizes its own container; the window does not change.
	const page = await openReady(browser, base, fmt, { size: [1200, 900] });
	try {
		await page.evaluate(() => {
			const app = document.getElementById('app');
			app.style.cssText = 'position:fixed;left:0;top:0;width:900px;height:640px';
			const el = app.firstElementChild;
			el.style.width = '100%';
			el.style.height = '100%';
		});
		for (const [w, h] of [[900, 640], [420, 520], [1000, 700]]) {
			await page.evaluate(([w, h]) => Object.assign(document.getElementById('app').style, { width: w + 'px', height: h + 'px' }), [w, h]);
			// Sample every frame while it settles: the page may not spill out of the pane for long (no flicker).
			const spill = await page.evaluate(
				([tag, fmt]) => new Promise((done) => {
					const el = document.querySelector(tag);
					let bad = 0;
					let n = 0;
					const tick = () => {
						const v = el._v.getBoundingClientRect();
						let spills = false;
						if (fmt === 'docx') {
							const p = el.shadowRoot.querySelector('.dve-print-page').getBoundingClientRect();
							spills = p.right > v.right + 1 || p.left < v.left - 1;
						} else if (fmt === 'pptx') {
							const s = el.shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
							spills = s.right > v.right + 1 || s.bottom > v.bottom + 1;
						}
						bad += spills ? 1 : 0;
						if (++n < 40) requestAnimationFrame(tick);
						else done(bad);
					};
					requestAnimationFrame(tick);
				}),
				[TAG(fmt), fmt],
			);
			const r = await gauge(page);
			check(Math.round(r.w) === w && Math.round(r.h) === h && r.fits && !r.hostScroll, `container ${w}x${h}: re-fitted (element ${r.w}x${r.h}, content fits ${r.fits})`);
			check(spill <= 2, `container ${w}x${h}: the content spills out of the pane for at most 2 frames while re-fitting (${spill})`);
		}
	} finally {
		await page.context().close();
	}
}

// Catches: a zoom the host set (zoom-set, zoom-in) being thrown away by the next container resize: the view must go
// manual and keep that zoom, and only refit again on Fit; and the engine's uncapped refit being drawn above 100%
// on a frame when the pane grows. (Keyboard zoom is the editor's; read-only view has none.)
async function zoomSurvivesResize(browser, base) {
	console.log('\n== a zoom set by the host or the keyboard survives a resize (docx) ==');
	const zoom = (page) => inEl(page, 'docx', (el, sr) => parseInt(sr.querySelector('.z').textContent, 10));
	const resizeTo = (page, w, h) =>
		page.evaluate(([w, h]) => {
			const app = document.getElementById('app');
			app.style.cssText = `position:fixed;left:0;top:0;width:${w}px;height:${h}px`;
			const el = app.firstElementChild;
			el.style.width = '100%';
			el.style.height = '100%';
		}, [w, h]);
	const cases = {
		'host zoom-set': async (page) => inEl(page, 'docx', async (el) => { await el.shellAction('zoom-set', '80'); }),
		'host zoom-in': async (page) => inEl(page, 'docx', async (el) => { await el.shellAction('zoom-in', ''); }),
	};
	for (const [label, act] of Object.entries(cases)) {
		const page = await openReady(browser, base, 'docx', { size: [1100, 720] });
		try {
			const before = await zoom(page);
			await act(page);
			check(await until(async () => (await zoom(page)) !== before), `${label}: zoom changed from ${before}% (now ${await zoom(page)}%)`);
			const set = await zoom(page);
			await resizeTo(page, 900, 640);
			await sleep(800);
			await resizeTo(page, 1000, 700);
			await sleep(800);
			const after = await zoom(page);
			check(after === set, `${label}: a resize keeps the reader's zoom (${set}% -> ${after}%)`);
		} finally {
			await page.context().close();
		}
	}
	// Fit (no manual zoom): a pane that grows past the page width must never show the page above 100% on any frame
	// (the engine's own refit is capped before it is drawn).
	const page = await openReady(browser, base, 'docx', { size: [420, 520] });
	try {
		await resizeTo(page, 420, 520);
		await page.evaluate(() => {
			window.__over = 0;
			window.__n = 0;
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const tick = () => {
				const p = sr.querySelector('.dve-print-page');
				if (p && p.getBoundingClientRect().width > 816.5) window.__over++;
				if (++window.__n < 90) requestAnimationFrame(tick);
			};
			requestAnimationFrame(tick);
		});
		await resizeTo(page, 1000, 700);
		await sleep(1600);
		const over = await page.evaluate(() => window.__over);
		check(over === 0 && (await zoom(page)) === 100, `a container that grows past the page never shows it above 100% (${over} frames, zoom ${await zoom(page)}%)`);
	} finally {
		await page.context().close();
	}
}

// Catches: a second document opened into the same view (no resize in between) either shows an error (the view fit
// the previous document's pages while the new one was still loading, and the engine refused the fit) or never fits
// (its first-fit flag was not reset when its pages were laid out after the ready event).
async function secondDocumentFits(browser, base) {
	console.log('\n== a second document (A4) opened into the same view is fitted and kept in the pane ==');
	const a4 = Array.from(new Uint8Array(await mkDocx([['Title', 'A4 report'], [null, LOREM], [null, LOREM]], [11906, 16838])));
	const page = await openReady(browser, base, 'docx', { size: [600, 720] });
	try {
		await inEl(page, 'docx', async (el, sr, bar, bytes) => { await el.loadFile(new File([new Uint8Array(bytes)], 'a4-report.docx')); }, a4);
		const state = () => inEl(page, 'docx', (el, sr, bar) => {
			const p = el._r.querySelector('.dve-print-page');
			const v = el._v.getBoundingClientRect();
			const r = p ? p.getBoundingClientRect() : null;
			return {
				pw: p ? parseFloat(p.style.width) : 0,
				zoom: parseInt(sr.querySelector('.z').textContent, 10),
				vw: el._v.clientWidth,
				inside: !!r && r.left >= v.left - 1 && r.right <= v.right + 1,
				label: bar.querySelector('.vw-fit').getAttribute('aria-label'),
			};
		});
		const expect = (s) => Math.round(Math.min(100, ((s.vw - 48) / s.pw) * 100));
		const fitted = await until(async () => {
			const s = await state();
			return s.pw > 0 && s.pw < 800 && s.zoom === expect(s);
		});
		const s = await state();
		check(fitted, `the A4 page is fitted: readout ${s.zoom}% = the engine's fit ${expect(s)}% for a ${s.pw}px page in a ${s.vw}px pane`);
		check(s.zoom < 100, `the A4 fit is below 100% in a 600px pane (${s.zoom}%)`);
		check(s.inside, 'the A4 page does not spill past the pane');
		check(s.label === 'Fit page', `still fit-width (no manual change, Fit button says "${s.label}")`);
	} finally {
		await page.context().close();
	}
}

const { url, close } = await startServer();
const browser = await chromium.launch({
	args: ['--no-sandbox'],
	executablePath: process.env.NITRO_CHROME || process.env.HOST_API_CHROME || undefined,
});
try {
	for (const [fmt, run] of [['docx', docx], ['xlsx', xlsx], ['pptx', pptx]]) {
		const page = await common(browser, url, fmt);
		try {
			await page.reload({ waitUntil: 'domcontentloaded' });
			await painted(page, fmt);
			await sleep(1200);
			await run(page, fmt);
		} finally {
			await page.context().close();
		}
		await phone(browser, url, fmt);
	}
	await xlsxNarrow(browser, url);
	await single(browser, url);
	await defaults(browser, url);
	await states(browser, url);
	await findDocx(browser, url);
	await findXlsx(browser, url);
	await findPptx(browser, url);
	await contents(browser, url);
	await names(browser, url);
	await theming(browser, url);
	for (const f of ['docx', 'xlsx', 'pptx']) await sizing(browser, url, f);
	await zoomSurvivesResize(browser, url);
	await secondDocumentFits(browser, url);
} finally {
	await browser.close();
	close();
}
if (failures.length) {
	console.error(`\nview-mode: ${failures.length} failure(s)`);
	process.exit(1);
}
console.log('\nview-mode: all checks passed');
