// SPDX-License-Identifier: MIT
/**
 * Browser print path (`el.print()`, `executeCommand("file.export-pdf")`, Ctrl+P), Chromium, one file per format, read-only
 * and editable. `window.print` is stubbed: it records what is on screen at the moment of the call and then fires
 * `afterprint`. Run: node tests/export/print-ui.mjs   (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg)
 *
 * Catches: a trigger that never reaches window.print (Ctrl+P in an editor falling through to the browser's raw page
 * print, which prints the ribbon and chrome); print called before the print layout exists; a layout, banner, style
 * or marker left behind after the dialog closes; the viewer's scroll position, selection or active slide changed.
 * Every wait is on state: a synchronous page predicate polled one frame at a time (never an async waitForFunction).
 */
import { createServer } from 'node:http';
import { readFileSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { printAreaXlsx } from './fixtures.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const NITRO = join(ROOT, 'packages/nitro-xml');
const SAMPLES = join(ROOT, 'demo/samples');
const { chromium } = createRequire(join(ROOT, 'parity/visual/package.json'))('playwright');

const FILES = { docx: 'paged.docx', xlsx: 'tall.xlsx', pptx: 'deck.pptx' };
const MIME = { '.js': 'text/javascript', '.wasm': 'application/wasm' };
const HTML = `<!doctype html><body style="margin:0"><script type="module">
import * as L from '/nitro-xml/loader/index.js';
const [tag, name, readonly] = new URLSearchParams(location.search).get('o').split(',');
await L.initCore({ fontSource: false });
L['defineNitro' + tag[0].toUpperCase() + tag.slice(1)]();
const el = document.createElement('nitro-' + tag);
el.setAttribute('readonly', readonly);
el.style.cssText = 'display:block;width:1280px;height:800px';
document.body.append(el);
window.el = el;
window.calls = [];
window.keys = [];
window.errors = [];
el.addEventListener('nitro-error', (e) => window.errors.push(e.detail));
addEventListener('keydown', (e) => window.keys.push({ key: e.key, prevented: e.defaultPrevented }));
const chrome = () => {
  const sr = el.shadowRoot;
  const rows = [...sr.children].filter((c) => c.tagName !== 'STYLE' && !c.classList.contains('nxp-surface')).map((c) => {
    const s = getComputedStyle(c);
    return c.tagName + '.' + c.className + '|' + s.display + '|' + s.visibility;
  });
  const marks = document.querySelectorAll('[data-nxp-path],[data-nxp-hide],[data-nxp-pg]').length + sr.querySelectorAll('[data-nxp-path],[data-nxp-hide],[data-nxp-pg]').length;
  return { rows, marks, styles: document.querySelectorAll('style').length + sr.querySelectorAll('style').length, surface: !!sr.querySelector('.nxp-surface'), banner: [...sr.querySelectorAll('[role=status]')].map((n) => n.textContent).find((t) => /Save as PDF/.test(t)) || '' };
};
window.chrome = chrome;
window.print = () => {
  const sr = el.shadowRoot;
  const c = chrome();
  window.calls.push({
    ready: !!el._nxPrint, pages: el._nxPrint ? el._nxPrint.pages : 0,
    laidOut: sr.querySelectorAll('.nxp-page, .dve-print-page').length,
    paths: document.querySelectorAll('[data-nxp-path]').length, banner: c.banner,
  });
  dispatchEvent(new Event('afterprint'));
};
await el.loadBuffer(await (await fetch('/doc/' + name)).arrayBuffer(), name);
window.opened = true;
</script>`;

const TALL = printAreaXlsx(); // 70 rows: taller than the viewer, so it scrolls
function serve() {
	const server = createServer((q, r) => {
		const u = new URL(q.url, 'http://x');
		if (u.pathname === '/') return (r.setHeader('content-type', 'text/html'), r.end(HTML));
		if (u.pathname === '/doc/tall.xlsx') return r.end(Buffer.from(TALL));
		const file = u.pathname.startsWith('/doc/') ? join(SAMPLES, decodeURIComponent(u.pathname.slice(5))) : join(NITRO, u.pathname.replace('/nitro-xml/', ''));
		const p = normalize(file);
		if (!p.startsWith(NITRO) && !p.startsWith(SAMPLES)) return ((r.statusCode = 403), r.end());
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

const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r())));
const until = async (page, fn, ms = 20_000) => {
	const end = Date.now() + ms;
	let v;
	do {
		v = await fn();
		if (v) return v;
		await frame(page);
	} while (Date.now() < end);
	return v;
};

const failures = [];
const log = [];
const check = (ok, msg) => {
	log.push(`${ok ? 'ok  ' : 'FAIL'} ${msg}`);
	if (!ok) failures.push(msg);
};

const state = (page) => page.evaluate(async () => ({ chrome: window.chrome(), pos: window.el.getPosition(), sel: (await window.el.getSelection()) ?? null }));

const settled = (page, n) => until(page, () => page.evaluate((k) => window.calls.length === k && !window.el._nxPrint && !window.chrome().surface && !window.chrome().banner, n));

async function scenario(browser, base, fmt, readonly) {
	const tag = `${fmt} ${readonly === 'true' ? 'read-only' : 'editable'}`;
	const ctx = await browser.newContext({ viewport: { width: 1400, height: 900 } });
	const page = await ctx.newPage();
	try {
		await page.goto(`${base}/?o=${fmt},${FILES[fmt]},${readonly}`);
		await until(page, () => page.evaluate(() => window.opened === true));
		await until(page, () => page.evaluate((s) => !!window.el.shadowRoot.querySelector(s), { docx: '.dom', xlsx: '.xg-c', pptx: '[aria-roledescription=slide]' }[fmt]));
		// A selection and a scroll position that printing must leave alone.
		// Scroll first, then click a visible spot (a click into an editor may scroll its cell into view).
		if (fmt === 'pptx') await page.evaluate(() => window.el.shellAction('sheet', '2'));
		else await page.evaluate((f) => window.el.setPosition(f === 'xlsx' ? { scrollTop: 300 } : { page: 1 }), fmt);
		await until(page, () => page.evaluate(() => window.el.getPosition().scrollTop > 0 || window.el.getPosition().page > 0));
		const at = await page.evaluate(([f, sel]) => {
			const r = window.el.shadowRoot.querySelectorAll(sel)[f === 'xlsx' ? 7 : 0].getBoundingClientRect();
			return { x: r.x + Math.min(r.width / 2, 200), y: r.y + Math.min(r.height / 2, 120) };
		}, [fmt, { docx: '.dom', xlsx: '.xg-c', pptx: '[aria-roledescription=slide]' }[fmt]]);
		await page.mouse.click(at.x, at.y);
		await frame(page);
		const before = await state(page);
		// (an editable xlsx ignores setPosition scrolling: the position is then only compared, not required to be non-zero)
		check(fmt === 'pptx' ? before.pos.slide === 2 : fmt === 'xlsx' && readonly === 'false' ? true : before.pos.scrollTop > 0 || before.pos.page > 0, `${tag}: setup left a non-trivial position ${JSON.stringify(before.pos)}`);

		const triggers = [
			['el.print()', () => page.evaluate(() => void window.el.print().catch((e) => window.errors.push(e.code || String(e.message || e))))],
			['executeCommand("file.export-pdf")', () => page.evaluate(() => void window.el.executeCommand('file.export-pdf').catch((e) => window.errors.push(e.code || String(e.message || e))))],
			['Ctrl+P', async () => {
				// The editor's input proxy takes focus on a click into text; elsewhere the viewer is reached by Tab, so focus it as the keyboard would.
				if (!(await page.evaluate(() => document.activeElement === window.el))) await page.evaluate(() => window.el._v.focus());
				check(await until(page, () => page.evaluate(() => document.activeElement === window.el)), `${tag}: the viewer holds focus before Ctrl+P`);
				await page.keyboard.press('Control+p');
			}],
		];
		for (const [i, [name, fire]] of triggers.entries()) {
			const n = i + 1;
			await fire();
			const got = await until(page, () => page.evaluate((k) => window.calls.length >= k, n));
			check(got, `${tag}: ${name} reached window.print (errors ${JSON.stringify(await page.evaluate(() => window.errors))}, active ${await page.evaluate(() => window.el.shadowRoot.activeElement?.className ?? document.activeElement?.localName)})`);
			if (!got) return;
			const call = await page.evaluate((k) => window.calls[k - 1], n);
			check(call.ready && call.pages > 0 && call.laidOut > 0 && call.paths > 0, `${tag}: ${name}: print layout in place at the call (${JSON.stringify(call)})`);
			if (name.startsWith('exec')) check(/Save as PDF/.test(call.banner), `${tag}: ${name}: the destination hint is shown (${call.banner})`);
			if (name === 'Ctrl+P') {
				const k = await page.evaluate(() => window.keys.filter((e) => e.key === 'p').pop());
				check(k && k.prevented === true, `${tag}: Ctrl+P was preventDefault-ed (the browser's raw page print did not run)`);
			}
			check(await settled(page, n), `${tag}: ${name}: layout torn down after the dialog closed`);
			const after = await state(page);
			check(JSON.stringify(after.chrome) === JSON.stringify(before.chrome), `${tag}: ${name}: chrome, styles and markers as before (${JSON.stringify(before.chrome)} vs ${JSON.stringify(after.chrome)})`);
			check(JSON.stringify(after.pos) === JSON.stringify(before.pos), `${tag}: ${name}: scroll position and slide as before (${JSON.stringify(before.pos)} vs ${JSON.stringify(after.pos)})`);
			check(JSON.stringify(after.sel) === JSON.stringify(before.sel), `${tag}: ${name}: selection as before (${JSON.stringify(before.sel)} vs ${JSON.stringify(after.sel)})`);
			check((await page.evaluate(() => window.errors)).length === 0, `${tag}: ${name}: no error event`);
		}
	} finally {
		await ctx.close();
	}
}

const { server, base } = await serve();
const browser = await chromium.launch();
try {
	for (const fmt of ['docx', 'xlsx', 'pptx']) for (const ro of ['true', 'false']) await scenario(browser, base, fmt, ro);
} finally {
	server.close();
	await browser.close();
}
console.log(log.join('\n') + `\n\n${failures.length ? `FAIL: ${failures.length} check(s)` : 'PASS'}`);
process.exit(failures.length ? 1 : 0);
