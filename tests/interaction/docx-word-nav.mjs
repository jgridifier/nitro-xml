// SPDX-License-Identifier: MIT
/**
 * DOCX word navigation in Chromium: Ctrl+Right / Ctrl+Shift+Left / Ctrl+Up / Ctrl+Down move the caret as Word does.
 * Run: node tests/interaction/docx-word-nav.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+Arrow doing nothing in the docx editor (screen-reader audit, #557); Ctrl+Right stopping at the end of a word
 * instead of the start of the next; Ctrl+Shift+Left not extending the selection; Ctrl+Up / Down not landing on paragraph starts.
 * Fixture paragraph 1 is "Page 1 seed=4": word starts at 0, 5, 7, 11 ("="), 12 ("4").
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-word-nav-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(join(SITE, 'fixtures'), { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
cpSync(join(ROOT, 'fixtures/generated/docx/pages_10.docx'), join(SITE, 'fixtures/pages_10.docx'));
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
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });
	await page.evaluate(async () => {
		const el = document.querySelector('nitro-docx');
		const ready = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
		await el.loadBuffer(await (await fetch('./fixtures/pages_10.docx')).arrayBuffer(), 'pages_10.docx');
		await ready;
	});
	await page.waitForFunction(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		return (sr.querySelector('.dve-print-line')?.textContent || '').startsWith('Page 1');
	}, null, { timeout: 30_000 });

	/** The caret as [paragraph id, character offset], read from the engine. */
	const caret = () => page.evaluate(async () => {
		const k = (await document.querySelector('nitro-docx').shellAction('docx-caret', '')).k;
		return k ? [k[0], k[1]] : null;
	});
	const selection = () => page.evaluate(async () => (await document.querySelector('nitro-docx').getSelection()).text);
	/** Poll (state only, no fixed sleeps) until `read()` satisfies `ok`; returns the last value. */
	const until = async (read, ok, budgetMs = 5000) => {
		const t0 = Date.now();
		let v = await read();
		while (!ok(v) && Date.now() - t0 < budgetMs) {
			await new Promise((r) => setTimeout(r, 25));
			v = await read();
		}
		return v;
	};
	/** Press a chord and wait for the caret to reach `offset` (and, if given, paragraph `bid`). */
	const pressTo = async (chord, offset, bid) => {
		await page.keyboard.press(chord);
		const c = await until(caret, (c) => c && c[1] === offset && (bid === undefined || c[0] === bid));
		check(c && c[1] === offset && (bid === undefined || c[0] === bid), `${chord}: expected offset ${offset}${bid ? ` in ${bid}` : ''}, got ${JSON.stringify(c)}`);
		return c;
	};

	// Click into the first line, then Home puts the caret at offset 0 of "Page 1 seed=4".
	const pt = await page.evaluate(() => {
		const line = document.querySelector('nitro-docx').shadowRoot.querySelector('.dve-print-line');
		const r = line.getBoundingClientRect();
		return { x: r.x + 4, y: r.y + r.height / 2 };
	});
	await page.mouse.click(pt.x, pt.y);
	await until(caret, (c) => c !== null);
	await page.keyboard.press('Home');
	const start = await until(caret, (c) => c && c[1] === 0);
	check(start && start[1] === 0, `Home did not reach offset 0: ${JSON.stringify(start)}`);
	const first = start && start[0];

	// Ctrl+Right x3: the starts of "1", "seed" and "=" (spaces belong to the word before).
	await pressTo('Control+ArrowRight', 5, first);
	await pressTo('Control+ArrowRight', 7, first);
	await pressTo('Control+ArrowRight', 11, first);

	// Ctrl+Shift+Left from the "=" selects back to the start of "seed".
	await page.keyboard.press('Control+Shift+ArrowLeft');
	const sel = await until(selection, (s) => s === 'seed');
	check(sel === 'seed', `Ctrl+Shift+Left should select "seed", got ${JSON.stringify(sel)}`);
	const afterSel = await caret();
	check(afterSel && afterSel[1] === 7, `Ctrl+Shift+Left should leave the caret at 7, got ${JSON.stringify(afterSel)}`);
	// A second press extends to the previous word start.
	await page.keyboard.press('Control+Shift+ArrowLeft');
	const sel2 = await until(selection, (s) => s === '1 seed');
	check(sel2 === '1 seed', `second Ctrl+Shift+Left should select "1 seed", got ${JSON.stringify(sel2)}`);

	// Ctrl+Down goes to the next paragraph's start, Ctrl+Up back to this one's.
	await page.keyboard.press('Control+ArrowRight');
	await until(caret, (c) => c && c[1] === 7);
	await page.keyboard.press('Control+ArrowDown');
	const next = await until(caret, (c) => c && c[0] !== first);
	check(next && next[0] !== first && next[1] === 0, `Ctrl+Down should land at the start of the next paragraph, got ${JSON.stringify(next)}`);
	await pressTo('Control+ArrowUp', 0, first);
	check((await selection()) === '', `Ctrl+Up should collapse the selection, got ${JSON.stringify(await selection())}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx word navigation:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx word navigation: Ctrl+Right x3, Ctrl+Shift+Left, Ctrl+Up/Down');
