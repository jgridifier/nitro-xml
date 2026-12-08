// SPDX-License-Identifier: MIT
/**
 * DOCX Home > Styles gallery on the built docx-full demo (Chromium), #928.
 * Run: node tests/interaction/docx-styles-gallery.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * NITRO_CHROME=/path/to/chrome overrides the browser binary.
 *
 * Catches: the Styles gallery staying on the five built-in tiles (no engine quick styles), a quick-style
 * tile that cannot be reached or activated from the keyboard, a tile press that does not set the
 * caret paragraph's w:pStyle in the saved package, and a gallery highlight that does not follow the
 * caret paragraph's style (stuck on the last press, or never shown).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { inEl, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-styles-gallery-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const QUOTE = '[data-testid="ribbon-command-style-Quote"]';
// Normal, Title and Heading 1-3 keep their documented ids (ribbon-command-home.style-heading-1); other styles use style-<id>.
const tileId = (id) => 'ribbon-command-' + (/^(Normal|Title|Heading[123])$/.test(id) ? 'home.style-' + id.toLowerCase().replace(/^heading/, 'heading-') : 'style-' + id);
const tileSel = (id) => `.ox [data-testid="${tileId(id)}"]`;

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
const browser = await pw.chromium.launch({ headless: true, args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

/** Count of `w:pStyle w:val="Quote"` in the saved word/document.xml. */
const quoteCount = async (page) => {
	const arr = await inEl(page, 'docx', async (el) => Array.from(await el.save()));
	const xml = zipEntries(Buffer.from(arr))['word/document.xml']().toString('utf8');
	return (xml.match(/<w:pStyle w:val="Quote"\/>/g) || []).length;
};

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });

	// Open paged.docx through the ribbon's own file picker: it carries the quick styles (Quote among them).
	await page.setInputFiles('.ox input[type=file]', join(ROOT, 'demo/samples/paged.docx'));
	await page.waitForSelector(QUOTE, { timeout: 60_000 });
	await page.waitForTimeout(300);
	const tiles = await page.$$eval('.ox .rb.g-quick', (bs) => bs.map((b) => b.textContent.trim()));
	check(tiles.includes('Quote') && tiles.includes('Title'), `Styles gallery should list the engine's quick styles, got ${JSON.stringify(tiles)}`);
	check(tiles.length > 5, `Styles gallery should not be the five built-in tiles, got ${tiles.length}`);
	check((await quoteCount(page)) === 0, 'paged.docx should start without a Quote paragraph');

	// Put the caret in the document, then reach the gallery from the keyboard: Home tab, Tab into the ribbon, arrows to Quote.
	const point = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim());
		if (!line) return null;
		const r = line.getBoundingClientRect();
		return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
	});
	if (!point) throw new Error('no text target');
	await page.mouse.click(point.x, point.y);
	await page.waitForTimeout(300);
	// Ribbon buttons do not take focus from a pointer press, so focus the Home tab from the keyboard, then Tab into the panel.
	// Tab walks the tab strip (Collapse) into the panel; arrows then move across the tiles.
	const reachTile = async (id) => {
		await page.evaluate(() => document.querySelector('.ox [role=tab][data-t=Home]').focus());
		for (let i = 0; i < 4; i++) {
			if (await page.evaluate(() => !!document.activeElement?.closest('.rbn'))) break;
			await page.keyboard.press('Tab');
		}
		for (let i = 0; i < 200; i++) {
			if (await page.evaluate((sel) => document.activeElement?.matches(sel) ?? false, tileSel(id))) return true;
			await page.keyboard.press('ArrowRight');
		}
		return false;
	};
	/** Ids of the gallery tiles whose aria-pressed is true, once the ribbon has caught up with the caret. */
	const waitPressed = async (expected) => {
		try {
			await page.waitForFunction((want) => {
				const on = [...document.querySelectorAll('.ox .rb.g-quick[aria-pressed="true"]')].map((b) => b.dataset.testid);
				return JSON.stringify(on.sort()) === JSON.stringify(want.slice().sort());
			}, expected.map(tileId), { timeout: 5000 });
			return true;
		} catch {
			return false;
		}
	};
	const pressedNow = () => page.$$eval('.ox .rb.g-quick[aria-pressed="true"]', (bs) => bs.map((b) => b.dataset.testid));
	/** Clicks the first rendered line containing `text` (the caret moves to that paragraph). */
	const caretTo = async (text) => {
		const at = await page.evaluate((t) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes(t));
			if (!line) return null;
			line.scrollIntoView({ block: 'center' });
			const r = line.getBoundingClientRect();
			return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
		}, text);
		if (!at) throw new Error(`no rendered line contains "${text}"`);
		await page.mouse.click(at.x, at.y);
		await page.waitForTimeout(300);
	};

	const reached = await reachTile('Quote');
	check(reached, 'Quote tile should be reachable with Tab and arrow keys in the Home ribbon');
	await page.keyboard.press('Enter');
	await page.waitForTimeout(500);
	check((await quoteCount(page)) === 1, `Enter on the Quote tile should set one paragraph to Quote in the saved package, got ${await quoteCount(page)}`);
	// The caret is still in the Quote paragraph: only the Quote tile is pressed.
	check(await waitPressed(['Quote']), `caret in a Quote paragraph should press only the Quote tile, got ${JSON.stringify(await pressedNow())}`);

	// Heading 1: apply it to the second paragraph from the gallery; the caret stays in that Heading 1 paragraph.
	await caretTo('Second paragraph on page one');
	check(await reachTile('Heading1'), 'Heading 1 tile should be reachable with Tab and arrow keys');
	await page.keyboard.press('Enter');
	await page.waitForTimeout(500);
	check(await waitPressed(['Heading1']), `caret in a Heading 1 paragraph should press the Heading 1 tile, got ${JSON.stringify(await pressedNow())}`);

	// Body paragraph: the highlight moves to Normal (no explicit style).
	await caretTo('More text on page two');
	check(await waitPressed(['Normal']), `caret in a body paragraph should press the Normal tile, got ${JSON.stringify(await pressedNow())}`);

	// Heading 2 from the gallery on that body paragraph: the highlight follows to Heading 2.
	check(await reachTile('Heading2'), 'Heading 2 tile should be reachable with Tab and arrow keys');
	await page.keyboard.press('Enter');
	await page.waitForTimeout(500);
	check(await waitPressed(['Heading2']), `Heading 2 applied from the gallery should press the Heading 2 tile, got ${JSON.stringify(await pressedNow())}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx styles gallery:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx styles gallery: engine quick styles listed, Quote reachable by keyboard and applied to the caret paragraph, gallery highlight follows the caret style');
