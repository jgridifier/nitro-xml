// SPDX-License-Identifier: MIT
/**
 * Lane 0 chrome quick fixes on the built Word, Excel and PowerPoint full demos (Chromium).
 * Run: node tests/interaction/pptx-chrome-quickwins.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a 28 px dead strip under the ribbon (the collapse button leaving the tab row); the slide rail arriving
 * late and pushing the stage 178 px (layout shift after the slide exists); a shape move or resize drag sending
 * text-position pptx-caret actions and leaving a text selection behind; cursor:auto over shapes and glyphs; a
 * blinking caret on a shape that is selected but not being edited; the selected thumbnail drawing its ring as a
 * border that shifts its box by 1 px.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-chrome-quickwins-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
const server = createServer((req, rsp) => {
	try {
		const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
		if (!f.startsWith(SITE) || !statSync(f).isFile()) throw new Error('404');
		rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
		createReadStream(f).pipe(rsp);
	} catch {
		rsp.writeHead(404).end();
	}
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch(process.env.HOST_API_CHROME ? { executablePath: process.env.HOST_API_CHROME } : {});
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const T = { timeout: 60_000 };

try {
	// ---- Ribbon geometry on every format: the collapse button sits on the tab row, the body starts at the ribbon's bottom ----
	for (const fmt of ['docx', 'xlsx', 'pptx']) {
		const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
		await page.goto(`${base}/${fmt}-full.html`, { waitUntil: 'domcontentloaded', ...T });
		await page.waitForFunction(() => document.querySelectorAll('.ox .rbn .rb').length > 10, null, { ...T, polling: 'raf' });
		const g = await page.evaluate(() => {
			const r = (s) => document.querySelector(s).getBoundingClientRect();
			return { col: r('.rib>.col').top, colEnd: r('.rib>.col').bottom, tabs: r('.rib>.tabs').top, tabsEnd: r('.rib>.tabs').bottom, rbn: r('.rib>.rbn').bottom, body: r('.body').top };
		});
		check(g.col >= g.tabs && g.colEnd <= g.tabsEnd, `${fmt}: collapse button top ${g.col} is not on the tab row (${g.tabs}..${g.tabsEnd})`);
		check(Math.abs(g.body - g.rbn) < 0.5, `${fmt}: body top ${g.body} is not at the ribbon bottom ${g.rbn} (dead strip)`);
		await page.close();
	}

	// ---- PowerPoint: layout shift after the slide exists, rail reserved from mount ----
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.addInitScript(() => {
		window.__shifts = [];
		new PerformanceObserver((l) => {
			for (const e of l.getEntries()) if (!e.hadRecentInput) window.__shifts.push({ t: e.startTime, v: e.value });
		}).observe({ type: 'layout-shift', buffered: true });
		const tick = () => {
			const el = document.querySelector('nitro-pptx');
			if (el && el.shadowRoot && el.shadowRoot.querySelector('[aria-roledescription=slide]')) window.__slideAt = performance.now();
			else requestAnimationFrame(tick);
		};
		requestAnimationFrame(tick);
	});
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', ...T });
	await page.waitForFunction(() => window.__slideAt !== undefined && document.querySelector('.over')?.hidden === true && document.querySelectorAll('.pane .pl button').length >= 2 && document.querySelectorAll('.ox .rbn .rb').length > 10, null, { ...T, polling: 'raf' });
	const cls = await page.evaluate(() => window.__shifts.filter((s) => s.t >= window.__slideAt).reduce((a, s) => a + s.v, 0));
	check(cls < 0.1, `layout shift after the slide exists is ${cls.toFixed(3)}, expected < 0.1`);

	await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptxv-para span'), null, { ...T, polling: 'raf' });
	const ring = await page.evaluate(() => {
		const th = [...document.querySelectorAll('.pane .pl button')].map((b) => b.querySelector('.th'));
		const cs = (n) => getComputedStyle(n);
		const cur = document.querySelector('.pane .pl button[aria-current=true] .th');
		return { cur: cs(cur).outlineStyle + ' ' + cs(cur).outlineWidth + ' ' + cs(cur).outlineOffset, border: cs(cur).borderTopWidth, other: cs(th.find((n) => n !== cur)).borderTopWidth, outlineColor: cs(cur).outlineColor };
	});
	check(ring.cur === 'solid 2px 2px', `current thumbnail ring is ${ring.cur}, expected solid 2px 2px`);
	check(ring.border === ring.other, `current thumbnail border ${ring.border} differs from the others ${ring.other} (1 px shift)`);

	const q = (fn, arg) => page.evaluate(([src, a]) => new Function('el', 'sr', 'a', `return (${src})(el, sr, a)`)(document.querySelector('nitro-pptx'), document.querySelector('nitro-pptx').shadowRoot, a), [fn.toString(), arg]);
	check(await q((el, sr) => getComputedStyle(sr.querySelector('.dom')).userSelect === 'none'), 'the editable slide DOM still allows native text selection');

	// A glyph point and a body point of the title shape.
	const pts = await q((el, sr) => {
		const span = [...sr.querySelectorAll('.pptxv-para span')].find((s) => s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro'));
		const shape = span.closest('[data-pptx-element]');
		const rng = document.createRange();
		rng.setStart(span.firstChild, 0);
		rng.setEnd(span.firstChild, 3);
		const b = rng.getBoundingClientRect();
		const s = shape.getBoundingClientRect();
		return { glyph: { x: b.left + b.width / 2, y: b.top + b.height / 2 }, body: { x: s.right - 24, y: s.top + s.height / 2 }, textRight: b.right, shapeRight: s.right };
	});
	check(pts.shapeRight - pts.textRight > 60, 'title has no empty body area to the right of its text');
	const cursorAt = (p) => q((el, sr, a) => getComputedStyle(sr.elementFromPoint(a.x, a.y)).cursor, p);
	check((await cursorAt(pts.glyph)) === 'text', `cursor over a glyph is ${await cursorAt(pts.glyph)}, expected text`);
	check((await cursorAt(pts.body)) === 'move', `cursor over a shape body is ${await cursorAt(pts.body)}, expected move`);

	// Count text-position actions: a drag across glyphs must send them (control), a shape drag must not.
	await q((el) => {
		window.__caretActions = 0;
		const orig = el.shellAction.bind(el);
		el.shellAction = (op, arg) => {
			if (op === 'pptx-caret') window.__caretActions++;
			return orig(op, arg);
		};
	});
	const actions = () => page.evaluate(() => window.__caretActions);
	const selected = () => q((el, sr) => ({ sel: sr.querySelectorAll('.pptx-sel').length, hl: sr.querySelectorAll('.nxph-r').length, text: !!el._nxPptxSel }));

	// A click on a glyph edits (caret, dashed outline); Esc leaves the shape selected: no caret while it is not being edited.
	await page.mouse.click(pts.glyph.x, pts.glyph.y);
	await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-mode=edit]').length === 1, null, { ...T, polling: 'raf' });
	const caretShown = () => q((el, sr) => getComputedStyle(sr.querySelector('.nxpc')).display !== 'none');
	await page.keyboard.press('Escape');
	await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-mode=select]').length === 1, null, { ...T, polling: 'raf' });
	check(!(await caretShown()), 'the caret shows on a shape that is selected but not being edited');
	// Control: dragging across glyphs is a text drag and reports positions.
	await page.mouse.move(pts.glyph.x - 20, pts.glyph.y);
	const before = await actions();
	await page.mouse.down();
	await page.mouse.move(pts.glyph.x + 60, pts.glyph.y, { steps: 6 });
	await page.mouse.up();
	await page.waitForFunction((n) => window.__caretActions > n, before, { ...T, polling: 'raf' });
	check((await actions()) > before, 'a drag across glyphs sent no pptx-caret action (the counter is not wired)');
	// Double-click enters text editing: the caret shows, in the difference blend so it reads on any fill.
	await page.mouse.dblclick(pts.glyph.x, pts.glyph.y);
	await page.keyboard.press('End');
	await page.waitForFunction(() => { const c = document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc'); return c && getComputedStyle(c).display !== 'none'; }, null, { ...T, polling: 'raf' });
	check(await q((el, sr) => getComputedStyle(sr.querySelector('.nxpc')).mixBlendMode === 'difference'), 'the caret does not use the difference blend');
	await page.keyboard.press('Escape');
	await page.waitForFunction(() => getComputedStyle(document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc')).display === 'none', null, { ...T, polling: 'raf' });

	// A shape drag from the empty body: no text-position action and no text selection afterwards.
	const n0 = await actions();
	await page.mouse.move(pts.body.x, pts.body.y);
	await page.mouse.down();
	// The press itself reports the click position once; wait for it so only the drag is counted.
	await page.waitForFunction((n) => window.__caretActions > n, n0, { ...T, polling: 'raf' });
	const n1 = await actions();
	await page.mouse.move(pts.body.x - 60, pts.body.y + 50, { steps: 10 });
	await page.mouse.up();
	await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { ...T, polling: 'raf' });
	const after = await selected();
	check((await actions()) === n1, `a shape drag sent ${(await actions()) - n1} pptx-caret actions, expected 0`);
	check(after.hl === 0 && !after.text, `a shape drag left a text selection (${JSON.stringify(after)})`);
	await page.close();
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx chrome quick fixes:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx chrome quick fixes: ribbon rows, no layout shift after the slide, rail ring, cursors, caret only while editing, no caret actions in a shape drag (docx, xlsx, pptx)');
