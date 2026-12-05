// SPDX-License-Identifier: MIT
/**
 * Fast typing into a PowerPoint title on the built pptx-full demo (Chromium), #638.
 * Run: node tests/interaction/pptx-fast-typing.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: fast typing replacing the slide with an engine error ("expected 3 widths, got 2") or dropping characters.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-fast-typing-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const EMU = 9525; // one slide px

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
const server = createServer((req, rsp) => {
	const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
	try {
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
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await page.waitForTimeout(400);
	const slideRect = () =>
		page.evaluate(() => {
			const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]');
			const r = s.getBoundingClientRect();
			return { x: r.x, y: r.y, k: r.width / s.offsetWidth };
		});
	const slideXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
	};
	const titleText = () =>
		slideXml().then((x) => {
			const m = /<a:t>([^<]*)<\/a:t>/.exec(x);
			return m ? m[1] : '';
		});
	const dblclickTitleWord = async () => {
		const box = await page.evaluate(() => {
			for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
				if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
					const rng = document.createRange();
					rng.setStart(s.firstChild, 0);
					rng.setEnd(s.firstChild, 3);
					const b = rng.getBoundingClientRect();
					return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
				}
			}
			return null;
		});
		if (!box) throw new Error('title span "Nitro" not found');
		await page.mouse.dblclick(box.x, box.y);
		await page.waitForTimeout(300);
	};
	const fresh = async () => {
		await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span');
		}, null, { timeout: 60_000 });
		await page.waitForTimeout(400);
	};
	// A CPU slowdown on the page widens the window between a key's engine round trip and the next one;
	// it throttles the browser, never the typist (keys are sent with no delay at all).
	await (await page.context().newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: 4 });
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
	const RUNS = Number(process.env.PPTX_FAST_TYPING_RUNS || 10);
	const N = 240;
	const text = 'Nitro QA 1126 wide title '.repeat(Math.ceil(N / 25)).slice(0, N);
	for (let run = 0; run < RUNS; run++) {
		// Even runs type over the double-click word selection, odd runs after End (no selection).
		const over = run % 2 === 0;
		await fresh();
		const shapesBefore = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]').length);
		await dblclickTitleWord();
		if (!over) await page.keyboard.press('End');
		await page.keyboard.type(text, { delay: 0 });
		const want = over ? `${text} XML` : `Nitro XML${text}`;
		// The engine drains the queued keys asynchronously: wait until the title holds every character, or give up.
		let got = '';
		for (const t0 = Date.now(); Date.now() - t0 < 30_000; await page.waitForTimeout(250)) {
			got = await titleText();
			if (got === want) break;
		}
		check(got === want, `run ${run}: title has ${got.length} chars, want ${want.length}: ${JSON.stringify(got.slice(0, 60))}`);
		const state = await page.evaluate(() => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			return {
				slide: !!sr.querySelector('[aria-roledescription=slide]'),
				shapes: sr.querySelectorAll('[data-element-id]').length,
				alert: /expected \d+ (widths|layout values)/.test(sr.textContent),
			};
		});
		check(state.slide && state.shapes === shapesBefore && !state.alert, `run ${run}: slide not intact ${JSON.stringify(state)} (had ${shapesBefore} shapes)`);
	}
	check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx fast typing:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx fast typing: 240 characters typed at full speed, 10 runs, slide intact');
