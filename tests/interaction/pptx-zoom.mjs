// SPDX-License-Identifier: MIT
/**
 * pptx zoom, fit, status bar, notes splitter and canvas focus frame on the pptx-full demo (Chromium).
 * Run: node tests/interaction/pptx-zoom.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * State waits only: every wait is a synchronous predicate over DOM state.
 *
 * Catches: a status-bar readout that says 100% while the slide is fitted at 87%; zoom that grows the slide from its
 * top-left corner (or from the wrong point on Ctrl+wheel); a Fit button that is not a pressed toggle or leaves the
 * slide off-centre; an invisible, mouse-only notes splitter; a focus-less canvas on Tab, or a focus frame that
 * also shows after every click.
 */
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startServer } from './server.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const require = createRequire(join(ROOT, 'parity/visual/package.json'));
const { chromium } = require('playwright');

const failures = [];
const check = (ok, msg) => {
	console.log(`  ${ok ? 'PASS' : 'FAIL'}: ${msg}`);
	if (!ok) failures.push(msg);
};

/** Slide box, readout and desk, read in one go. `settled` = no zoom preview on the slide and the readout matches the box. */
const GEO = () => {
	const el = document.querySelector('nitro-pptx');
	const s = el && el.shadowRoot && el.shadowRoot.querySelector('.dom [aria-roledescription=slide]');
	const dom = s && el.shadowRoot.querySelector('.dom');
	if (!s || !s.children.length) return null;
	const r = s.getBoundingClientRect();
	const d = dom.getBoundingClientRect();
	const lw = parseFloat(s.style.width);
	const zl = document.querySelector('.sb .zl');
	return {
		x: r.left, y: r.top, w: r.width, h: r.height, lw, sc: r.width / lw,
		dl: d.left, dt: d.top, dw: dom.clientWidth, dh: dom.clientHeight,
		pct: Math.round((r.width / lw) * 100) + '%', text: zl && zl.textContent,
		preview: !!(s.style.scale || s.style.translate),
		fit: document.querySelector('.sb [data-fit]')?.getAttribute('aria-pressed'),
	};
};
const geo = (page) => page.evaluate(GEO);
/** Wait for a geometry that satisfies `cond` (a source string over `g` and the argument `a`), no preview showing. */
const until = (page, cond, a = null) =>
	page.waitForFunction(
		([geoSrc, src, arg]) => {
			const g = new Function('return (' + geoSrc + ')()')();
			return !!g && !g.preview && new Function('g', 'a', 'return ' + src)(g, arg);
		},
		[GEO.toString(), cond, a],
		{ timeout: 20_000 },
	);

async function open(browser, url, extra = {}) {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, ...extra })).newPage();
	await page.goto(`${url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	// Painted, with the rail listing every slide and the readout showing the true scale.
	await until(page, 'g.text === g.pct && document.querySelectorAll(".pl > button").length >= 2');
	return page;
}

const { url, close } = await startServer();
const browser = await chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.HOST_API_CHROME || process.env.NITRO_CHROME || undefined });
try {
	const page = await open(browser, url);

	// ---- true percent at load ----
	const g0 = await geo(page);
	check(g0.text === Math.round((g0.w / g0.lw) * 100) + '%', `readout "${g0.text}" equals the rendered slide width over its px width (${(g0.sc * 100).toFixed(1)}%)`);
	check(g0.fit === 'true', 'Fit is pressed while the slide is fitted');
	await page.locator('[data-testid="ribbon-tab-view"]').click();
	await page.waitForFunction(() => [...document.querySelectorAll('[role=tabpanel] button')].some((b) => /Fit to Window/.test(b.textContent) && b.getAttribute('aria-pressed') === 'true'), null, { timeout: 20_000 });
	check(true, 'View tab has a pressed Fit to Window while fitted');
	const view = await page.evaluate(() => {
		const panel = document.querySelector('[role=tabpanel]');
		const hundred = [...panel.querySelectorAll('button, .rd')].filter((n) => n.textContent.trim() === '100%' && !n.hidden);
		return { hundred: hundred.length, rd: panel.querySelectorAll('.rd[data-r=zoom]:not([hidden])').length, fitBtn: !!panel.querySelector('[aria-pressed]') };
	});
	check(view.hundred <= 1 && view.rd === 0, `View tab shows 100% at most once (${view.hundred} copies, ${view.rd} readouts)`);
	await page.locator('[data-testid="ribbon-tab-home"]').click();

	// ---- Ctrl+wheel zooms around the pointer, 1:1 ----
	const px = g0.x + g0.w * 0.75;
	const py = g0.y + g0.h * 0.5;
	const under = { x: (px - g0.x) / g0.sc, y: (py - g0.y) / g0.sc };
	await page.mouse.move(px, py);
	await page.keyboard.down('Control');
	await page.mouse.wheel(0, -100);
	await page.keyboard.up('Control');
	await until(page, 'g.text !== a.text && g.text === g.pct', { text: g0.text });
	const g1 = await geo(page);
	const dx = g1.x + under.x * g1.sc - px;
	const dy = g1.y + under.y * g1.sc - py;
	check(g1.sc > g0.sc * 1.05, `Ctrl+wheel up zoomed in (${g0.text} -> ${g1.text})`);
	check(Math.abs(dx) <= 2 && Math.abs(dy) <= 2, `slide point under the pointer moved by (${dx.toFixed(1)}, ${dy.toFixed(1)}) px`);
	check((await page.evaluate(() => document.querySelector('.sb [data-fit]').getAttribute('aria-pressed'))) === 'false', 'zooming by wheel leaves fit mode');

	// ---- zoom-in button keeps the viewport centre fixed ----
	await page.evaluate(() => {
		const d = document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom');
		d.scrollLeft += 30;
		d.scrollTop += 30;
	});
	const c0 = await geo(page);
	const cx = c0.dl + c0.dw / 2;
	const cy = c0.dt + c0.dh / 2;
	const at = { x: (cx - c0.x) / c0.sc, y: (cy - c0.y) / c0.sc };
	await page.locator('.sb [data-z=zoom-in]').click();
	await until(page, 'g.text !== a.text && g.text === g.pct', { text: c0.text });
	const c1 = await geo(page);
	const ex = c1.x + at.x * c1.sc - cx;
	const ey = c1.y + at.y * c1.sc - cy;
	check(c1.sc > c0.sc, `zoom in grew the slide (${c0.text} -> ${c1.text})`);
	check(Math.abs(ex) <= 2 && Math.abs(ey) <= 2, `viewport centre stayed on the same slide point (off by ${ex.toFixed(1)}, ${ey.toFixed(1)} px)`);
	check(Number(c1.text.replace('%', '')) % 10 === 0, `button zoom lands on a multiple of 10 (${c1.text})`);

	// ---- Fit: pressed toggle, centred, the load percent ----
	await page.locator('.sb [data-fit]').click();
	await until(
		page,
		'g.text === a.text && Math.abs((g.x - g.dl) - (g.dl + g.dw - (g.x + g.w))) <= 1 && Math.abs((g.y - g.dt) - (g.dt + g.dh - (g.y + g.h))) <= 1',
		{ text: g0.text },
	);
	const f = await geo(page);
	check(f.text === g0.text, `Fit returns to the fit percent (${f.text} vs ${g0.text} at load)`);
	check(Math.abs(f.x - f.dl - (f.dl + f.dw - (f.x + f.w))) <= 1 && Math.abs(f.y - f.dt - (f.dt + f.dh - (f.y + f.h))) <= 1, 'the fitted slide is centred in the stage within 1 px');
	check(f.fit === 'true', 'Fit is pressed again after fitting');

	// ---- window resize re-fits ----
	await page.setViewportSize({ width: 1280, height: 800 });
	await until(page, 'g.fit === "true" && Math.abs((g.x - g.dl) - (g.dl + g.dw - (g.x + g.w))) <= 1 && g.dw < a.dw && g.sc < a.sc * 0.95 && g.text === g.pct', { dw: f.dw, sc: f.sc });
	const rz = await geo(page);
	check(rz.sc < f.sc && rz.fit === 'true', `fit mode re-fits on resize (${f.text} -> ${rz.text})`);

	// ---- notes splitter: visible, draggable, keyboard-operable ----
	await page.locator('[data-testid=status-notes]').click();
	await page.waitForFunction(() => { const p = document.querySelector('[data-testid=notes-pane]'); return p && !p.hidden && !p.dataset.anim; }, null, { timeout: 20_000 });
	const sep = page.locator('[data-testid=notes-pane] [role=separator]');
	const height = () => page.evaluate(() => document.querySelector('[data-testid=notes-pane]').getBoundingClientRect().height);
	const look = await sep.evaluate((n) => { const b = getComputedStyle(n, '::before'); return { h: n.getBoundingClientRect().height, bg: b.backgroundColor, now: n.getAttribute('aria-valuenow') }; });
	check(look.h >= 8 && look.bg !== 'rgba(0, 0, 0, 0)' && Number(look.now) > 0, `splitter is visible (${look.h}px, grip ${look.bg}) and reports aria-valuenow ${look.now}`);
	const h0 = await height();
	const b = await sep.boundingBox();
	await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
	await page.mouse.down();
	await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2 - 40, { steps: 4 });
	await page.mouse.up();
	await page.waitForFunction((h) => document.querySelector('[data-testid=notes-pane]').getBoundingClientRect().height > h + 30, h0, { timeout: 20_000 });
	const h1 = await height();
	check(h1 >= h0 + 30, `dragging the splitter up grew the pane (${h0} -> ${h1})`);
	await sep.focus();
	await page.keyboard.press('ArrowUp');
	await page.waitForFunction((h) => document.querySelector('[data-testid=notes-pane]').getBoundingClientRect().height > h + 8, h1, { timeout: 20_000 });
	const h2 = await height();
	await page.keyboard.press('ArrowDown');
	await page.waitForFunction((h) => document.querySelector('[data-testid=notes-pane]').getBoundingClientRect().height < h - 8, h2, { timeout: 20_000 });
	const h3 = await height();
	check(h2 > h1 && h3 < h2, `arrow keys resize the pane (${h1} -> ${h2} -> ${h3}, aria-valuenow ${await sep.getAttribute('aria-valuenow')})`);
	// Closing keeps working (the pane slides out, then leaves the layout).
	await page.locator('[data-testid=status-notes]').click();
	await page.waitForFunction(() => document.querySelector('[data-testid=notes-pane]').hidden, null, { timeout: 20_000 });
	check(true, 'notes pane closes');

	// ---- canvas focus frame ----
	const frame = (p) =>
		p.evaluate(() => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const v = sr.querySelector('.v');
			return { on: sr.activeElement && sr.activeElement.classList.contains('nxp'), attr: v.hasAttribute('data-nxkb'), shadow: (({ content, borderTopStyle: st, borderTopWidth: w }) => (content === 'none' || st === 'none' ? 'none' : w))(getComputedStyle(v, '::after')) };
		});
	await page.evaluate(() => document.querySelector('.prs').focus());
	await page.keyboard.press('Tab');
	await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.activeElement?.classList.contains('nxp'), null, { timeout: 20_000 });
	const kb = await frame(page);
	check(kb.on && kb.attr && kb.shadow !== 'none', `Tab onto the canvas shows the focus frame (${kb.shadow.slice(0, 40)})`);
	await page.context().close();

	const m = await open(browser, url);
	const gm = await geo(m);
	await m.mouse.click(gm.x + gm.w / 2, gm.y + gm.h * 0.9);
	await m.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.activeElement?.classList.contains('nxp'), null, { timeout: 20_000 });
	const ms = await frame(m);
	check(ms.on && !ms.attr && ms.shadow === 'none', 'a mouse click puts focus on the canvas without the focus frame');
	await m.context().close();
} finally {
	await browser.close();
	close();
}

if (failures.length) {
	console.error(`pptx-zoom: ${failures.length} check(s) failed`);
	process.exit(1);
}
console.log('pptx-zoom: all checks passed');
