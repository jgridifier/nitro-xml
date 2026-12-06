// SPDX-License-Identifier: MIT
/**
 * A rotated PowerPoint text box keeps its rotation and its height, and a reopen of the saved file paints it
 * the same way (Chromium).
 * Run: node tests/interaction/pptx-rotate-text.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a text box turned with the rotate handle drawing its text unrotated (the box outline turns, the text does not);
 * a reopen of the saved file dropping that rotation; an a:spAutoFit title painted at a measured height
 * on open and at the authored a:ext height after its first edit.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-rotate-text-site');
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
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	const TITLE = '[data-element-id="ppt/slides/slide1.xml-shape-0"]';
	// The sample title is spAutoFit with an authored 154px box; it must paint at that height from the first frame.
	await page.waitForFunction((sel) => {
		const e = document.querySelector('nitro-pptx');
		const t = e && e.shadowRoot && e.shadowRoot.querySelector(sel);
		return !!t && t.style.height !== '';
	}, TITLE, { timeout: 60_000 });
	const title = () =>
		page.evaluate((sel) => {
			const t = document.querySelector('nitro-pptx').shadowRoot.querySelector(sel);
			return { height: t.style.height, transform: t.style.transform, textTransform: t.firstElementChild.style.transform };
		}, TITLE);
	const opened = await title();
	check(opened.height === '154px', `title painted ${opened.height} on open, expected the authored 154px`);
	check(opened.transform === '', `unrotated title carries a transform: ${opened.transform}`);

	const r = await page.evaluate(() => {
		const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { x: s.x, y: s.y, w: s.width, h: s.height };
	});
	await page.mouse.click(r.x + r.w * 0.5, r.y + r.h * 0.41);
	await page.waitForFunction(() => {
		const root = document.querySelector('nitro-pptx').shadowRoot;
		return root.querySelectorAll('.pptx-sel').length === 1 && !!root.querySelector('[data-handle="rot"]');
	}, null, { timeout: 30_000 });
	const handle = await page.evaluate(() => {
		const b = document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-handle="rot"]').getBoundingClientRect();
		return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
	});
	await page.mouse.move(handle.x, handle.y);
	await page.mouse.down();
	await page.mouse.move(handle.x + 150, handle.y + 40, { steps: 5 });
	await page.mouse.up();
	await page.waitForFunction((sel) => {
		const t = document.querySelector('nitro-pptx').shadowRoot.querySelector(sel);
		return !!t && t.style.transform.startsWith('rotate(');
	}, TITLE, { timeout: 30_000 }).catch(() => failures.push('the rotated text box was never painted with a rotate transform'));
	const rotated = await title();
	check(/^rotate\(-?[\d.]+deg\)$/.test(rotated.transform), `rotated title transform: ${rotated.transform}`);
	check(rotated.height === '154px', `rotating changed the title height from 154px to ${rotated.height}`);

	// Reopen the saved bytes: the fresh paint must equal the in-session paint.
	const saved = await page.evaluate(async (sel) => {
		const el = document.querySelector('nitro-pptx');
		const bytes = await el.save();
		el.shadowRoot.querySelector(sel).dataset.stale = '1';
		await el.loadBuffer(new Uint8Array(bytes).buffer, 'rotated.pptx');
		return Array.from(bytes);
	}, TITLE);
	const xml = zipEntries(Buffer.from(saved))['ppt/slides/slide1.xml']().toString('utf8');
	check(/<a:xfrm rot="\d+"/.test(xml), 'the saved slide has no a:xfrm/@rot');
	await page.waitForFunction((sel) => {
		const t = document.querySelector('nitro-pptx').shadowRoot.querySelector(sel);
		return !!t && !t.dataset.stale && t.style.transform !== '';
	}, TITLE, { timeout: 30_000 }).catch(() => failures.push('the reopened file painted its rotated text box without a transform'));
	const reopened = await title();
	check(reopened.transform === rotated.transform, `reopen paints ${reopened.transform}, the session painted ${rotated.transform}`);
	check(reopened.height === rotated.height, `reopen paints height ${reopened.height}, the session painted ${rotated.height}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx rotate text:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx rotate text: rotated text box keeps its rotation and autofit height, reopen matches');
