// SPDX-License-Identifier: MIT
/**
 * PowerPoint shortcuts and typing-undo grouping on the built pptx-full demo (Chromium), #527.
 * Run: node tests/interaction/pptx-shortcuts-undo.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+M (New Slide) and Ctrl+D (duplicate shape) doing nothing; typing undo
 * removing one character per Ctrl+Z instead of the whole typing run; a two-paragraph
 * paste undoing one character at a time; PageDown/PageUp not changing slides after a
 * thumbnail click (focus sits outside the viewer element).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-shortcuts-undo-site');
const SHOTS = process.env.PPTX_SHORTCUTS_SHOTS || '';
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
	const context = await browser.newContext({ permissions: ['clipboard-read', 'clipboard-write'], viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await page.waitForTimeout(400);

	const shot = async (name) => {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		await page.screenshot({ path: join(SHOTS, name) });
	};
	// Slide 1 title "Nitro XML" is centred at ~41% of the slide height; the
	// bottom-left corner is empty background.
	const slideRect = () =>
		page.evaluate(() => {
			const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]');
			const r = s.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		});
	const savedXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const entries = zipEntries(bytes);
		const out = {};
		for (const [name, read] of Object.entries(entries)) {
			if (/^ppt\/slides\/slide\d+\.xml$/.test(name)) out[name] = read().toString('utf8');
		}
		return out;
	};
	const slideCount = async () => Object.keys(await savedXml()).length;
	const titleClick = async (dbl) => {
		const r = await slideRect();
		await page.mouse[dbl ? 'dblclick' : 'click'](r.x + r.w * 0.5, r.y + r.h * 0.41);
		await page.waitForTimeout(300);
	};
	const paneCurrent = () =>
		page.evaluate(() => {
			const b = document.querySelector('.pl [aria-current="true"]');
			return b ? b.dataset.g : null;
		});

	// Ctrl+D duplicates the selected title shape.
	await titleClick(false);
	await page.keyboard.press('Control+d');
	await page.waitForTimeout(400);
	await shot('after-ctrl-d.png');
	let xml = await savedXml();
	let titles = (xml['ppt/slides/slide1.xml'].match(/<a:t>Nitro XML<\/a:t>/g) || []).length;
	check(titles === 2, `Ctrl+D did not duplicate the title shape (found ${titles} "Nitro XML" runs)`);
	// Undo the duplicate so the later steps see a single title.
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(300);
	xml = await savedXml();
	titles = (xml['ppt/slides/slide1.xml'].match(/<a:t>Nitro XML<\/a:t>/g) || []).length;
	check(titles === 1, `undo of the Ctrl+D duplicate left ${titles} "Nitro XML" runs`);

	// Ctrl+M inserts a slide from the background (no selection).
	const r = await slideRect();
	await page.mouse.click(r.x + r.w * 0.03, r.y + r.h * 0.9);
	await page.waitForTimeout(200);
	await page.keyboard.press('Control+m');
	await page.waitForTimeout(400);
	await shot('after-ctrl-m.png');
	check((await slideCount()) === 6, 'Ctrl+M did not add a slide (sample deck has 5)');

	// PageDown / PageUp after clicking a thumbnail (focus is on the thumbnail button,
	// outside the viewer element, so the shell hotkey path must still see the keys).
	await page.locator('.pl [data-g="0"]').click();
	await page.waitForTimeout(300);
	check((await paneCurrent()) === '0', 'clicking thumbnail 1 did not make slide 1 current');
	await page.keyboard.press('PageDown');
	await page.waitForTimeout(300);
	check((await paneCurrent()) === '1', 'PageDown after a thumbnail click did not move to slide 2');
	await page.keyboard.press('PageUp');
	await page.waitForTimeout(300);
	check((await paneCurrent()) === '0', 'PageUp after a thumbnail click did not move back to slide 1');

	// Typing undo: one Ctrl+Z removes the whole " Rocks" run.
	await titleClick(true);
	await page.keyboard.press('End');
	await page.keyboard.type(' Rocks', { delay: 30 });
	await page.waitForTimeout(300);
	await page.keyboard.press('Escape');
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(400);
	await shot('after-typing-undo.png');
	xml = await savedXml();
	check(!xml['ppt/slides/slide1.xml'].includes('Nitro XML Rocks'), 'Ctrl+Z after typing " Rocks" did not remove the whole run');
	check(xml['ppt/slides/slide1.xml'].includes('Nitro XML'), 'Ctrl+Z after typing removed the original title text');

	// Paste undo: one Ctrl+Z removes the whole two-paragraph paste.
	await page.evaluate(() => navigator.clipboard.writeText('Para1\nPara2'));
	await titleClick(true);
	await page.keyboard.press('End');
	await page.keyboard.press('Control+v');
	await page.waitForTimeout(400);
	xml = await savedXml();
	check(xml['ppt/slides/slide1.xml'].includes('Para1') && xml['ppt/slides/slide1.xml'].includes('Para2'), 'paste of two paragraphs did not land in the title');
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(400);
	xml = await savedXml();
	check(!xml['ppt/slides/slide1.xml'].includes('Para1') && !xml['ppt/slides/slide1.xml'].includes('Para2'), 'Ctrl+Z after pasting two paragraphs did not remove the whole paste');
	check(xml['ppt/slides/slide1.xml'].includes('Nitro XML'), 'Ctrl+Z after pasting removed the original title text');
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx shortcuts/undo:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx shortcuts/undo: Ctrl+D duplicates, Ctrl+M adds a slide, typing and paste undo as one step, PageUp/PageDown work from thumbnails');
