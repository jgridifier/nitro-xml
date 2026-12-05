// SPDX-License-Identifier: MIT
/**
 * mode="view" (issue #935): one calm bar, no editor chrome, per-format navigation, the overflow menu, a
 * stable open (CLS < 0.01) and a keyboard order that matches the bar. Runs on the bare element
 * (demo/{docx,xlsx,pptx}-view.html?bare), the way a host app embeds it.
 *
 * Catches: editor chrome (ribbon, formatting buttons, formula bar) leaking into the viewer, a bar taller than
 * 40px, the page jumping when the document opens (late bar, late fit-to-width zoom, skeleton in flow), a
 * page counter that never follows the scroll, and `Open in editor` doing anything but fire the host event.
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

const TAG = (f) => `nitro-${f}`;
const FIXTURE = {
	docx: join(ROOT, 'demo/samples/paged.docx'),
	xlsx: join(ROOT, 'fixtures/generated/xlsx/structure_first_edit.xlsx'),
	pptx: join(ROOT, 'demo/samples/deck.pptx'),
};
const PAINT = '.dve-print-line, .xg-c, [aria-roledescription=slide]';

/** Fresh page on the bare view demo. `fx` serves the fixture through a route so the demo server stays untouched. */
async function open(browser, base, fmt, { size = [1100, 720], query = '', fx = FIXTURE[fmt], ext = fx.split('.').pop(), body = null, ctx = {} } = {}) {
	const context = await browser.newContext({ viewport: { width: size[0], height: size[1] }, ...ctx });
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
	await page.goto(`${base}/${fmt}-view.html?bare&src=${encodeURIComponent(`${base}/_fx/f.${ext}`)}${query}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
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
		check((await text(page, 'docx', '.vw-name')) === '', 'no file name, no name text unless the host passes one');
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
} finally {
	await browser.close();
	close();
}
if (failures.length) {
	console.error(`\nview-mode: ${failures.length} failure(s)`);
	process.exit(1);
}
console.log('\nview-mode: all checks passed');
