// SPDX-License-Identifier: MIT
/**
 * Office ribbon collapse on the built Word, Excel and PowerPoint demos (Chromium).
 * Run: node tests/interaction/ribbon-collapse.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+F1 not toggling the ribbon body (or toggling it while also typing into an editable docx);
 * a tab double-click not collapsing; a tab click on a collapsed ribbon pushing the document down instead of
 * opening an overlay; the overlay not closing on Escape; collapsed state lost on reload.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { openDemo, TAGS, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/ribbon-collapse-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json' };
const FORMATS = ['docx', 'xlsx', 'pptx'];
const KEY = 'nitro-ribbon-collapsed';

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
if (!statSync(join(ROOT, 'packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm'), { throwIfNoEntry: false })) throw new Error('ribbon-collapse: missing wasm pkg; run scripts/build-wasm.sh');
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

/** Whether the ribbon body (#ox-p) is hidden, and whether the overlay (data-peek) is up. */
const ribbonState = (page) =>
	page.evaluate(() => {
		const p = document.querySelector('.ox #ox-p');
		const col = document.querySelector('.ox .col');
		return { hidden: p.hidden, peek: document.querySelector('.ox').hasAttribute('data-peek'), expanded: col.getAttribute('aria-expanded') };
	});
const savedFlag = (page) => page.evaluate((k) => localStorage.getItem(k), KEY);
/** Top edge of the document host (the viewer element) in viewport pixels. */
const hostTop = (page, fmt) => page.evaluate((tag) => document.querySelector(tag).getBoundingClientRect().top, TAGS[fmt]);
const tabLocator = (page, i) => page.locator('.ox [role=tab][data-t]').nth(i);

try {
	for (const fmt of FORMATS) {
		const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		const page = await context.newPage();
		await openDemo(page, base, fmt, 'full');
		await page.waitForSelector('.ox [role=tab][data-t]', { timeout: 60_000 });
		const start = await ribbonState(page);
		check(!start.hidden && start.expanded === 'true' && !start.peek, `${fmt}: ribbon should start expanded, got ${JSON.stringify(start)}`);
		const expandedTop = await hostTop(page, fmt);

		// 1. Ctrl+F1 collapses the body and expands it again; the saved flag follows.
		await tabLocator(page, 0).focus();
		await page.keyboard.press('Control+F1');
		let st = await ribbonState(page);
		check(st.hidden && st.expanded === 'false', `${fmt}: Ctrl+F1 did not collapse the ribbon, got ${JSON.stringify(st)}`);
		check((await savedFlag(page)) === '1', `${fmt}: collapsed state not saved (localStorage ${KEY} = ${await savedFlag(page)})`);
		await page.keyboard.press('Control+F1');
		st = await ribbonState(page);
		check(!st.hidden && st.expanded === 'true', `${fmt}: second Ctrl+F1 did not expand the ribbon, got ${JSON.stringify(st)}`);
		check((await savedFlag(page)) === '0', `${fmt}: expanded state not saved`);

		// 2. Double-clicking a tab toggles the collapsed state.
		await tabLocator(page, 1).dblclick();
		st = await ribbonState(page);
		check(st.hidden && !st.peek, `${fmt}: double-click on a tab did not collapse the ribbon, got ${JSON.stringify(st)}`);
		await tabLocator(page, 1).dblclick();
		st = await ribbonState(page);
		check(!st.hidden && !st.peek, `${fmt}: second double-click on a tab did not expand the ribbon, got ${JSON.stringify(st)}`);

		// 3. Collapsed: a single tab click opens an overlay that leaves the document's top edge where it was.
		await page.keyboard.press('Control+F1');
		const collapsedTop = await hostTop(page, fmt);
		check(expandedTop - collapsedTop > 20, `${fmt}: collapsing did not free the ribbon's height (expanded top ${expandedTop}, collapsed top ${collapsedTop})`);
		await tabLocator(page, 0).click();
		st = await ribbonState(page);
		check(!st.hidden && st.peek, `${fmt}: tab click on a collapsed ribbon did not open the overlay, got ${JSON.stringify(st)}`);
		const peekTop = await hostTop(page, fmt);
		check(Math.abs(peekTop - collapsedTop) < 0.5, `${fmt}: overlay moved the document top edge (collapsed ${collapsedTop}, overlay ${peekTop})`);
		await page.keyboard.press('Escape');
		st = await ribbonState(page);
		check(st.hidden && !st.peek, `${fmt}: Escape did not close the overlay, got ${JSON.stringify(st)}`);
		check((await savedFlag(page)) === '1', `${fmt}: closing the overlay changed the saved collapsed state`);

		// 4. Collapsed state survives a reload.
		await openDemo(page, base, fmt, 'full');
		await page.waitForSelector('.ox [role=tab][data-t]', { timeout: 60_000 });
		st = await ribbonState(page);
		check(st.hidden && st.expanded === 'false', `${fmt}: collapsed state not restored after reload, got ${JSON.stringify(st)}`);

		// 5. Ctrl+F1 inside an editable docx toggles the ribbon and inserts no text.
		if (fmt === 'docx') {
			const docXml = async () => {
				const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
				return zipEntries(bytes)['word/document.xml']().toString('utf8');
			};
			const point = await page.evaluate(() => {
				const sr = document.querySelector('nitro-docx').shadowRoot;
				const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes('This sample')) || sr.querySelector('.dve-print-line');
				const r = line.getBoundingClientRect();
				return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
			});
			await page.mouse.click(point.x, point.y);
			await page.waitForTimeout(300);
			const before = await docXml();
			await page.keyboard.press('Control+F1');
			await page.waitForTimeout(200);
			st = await ribbonState(page);
			check(!st.hidden, `docx: Ctrl+F1 in the editor did not expand the collapsed ribbon, got ${JSON.stringify(st)}`);
			check((await docXml()) === before, 'docx: Ctrl+F1 inside the editable document changed its text');
			await page.keyboard.press('Control+F1');
		}

		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL ribbon collapse:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok ribbon collapse: Ctrl+F1 and tab double-click toggle, collapsed tab click overlays without moving the document, Escape closes, state persists, Ctrl+F1 in docx inserts no text (docx, xlsx, pptx)');
