// SPDX-License-Identifier: MIT
/**
 * Key-to-paint latency of typing into a Word document on the built docx-full demo (Chromium).
 * Types 20 characters 90 ms apart at the start of the document, records in the page how long each
 * key took to reach the painted first line (the first animation frame after the line holds the
 * character), and prints p50 / p95 over the characters of every round.
 *
 * Run: node tests/interaction/docx-typing-latency.mjs [--fixture <docx>] [--rounds N]
 *        [--pkg label=<dir with the wasm pkg>]...   (several --pkg values run interleaved, A/B)
 * Needs scripts/build-wasm.sh output in packages/nitro-xml/pkg unless --pkg is given.
 *
 * Catches: a per-keystroke cost that grows with the document (a typed character reaching the
 * screen only after the whole package is saved and parsed again), and typed characters that never
 * reach the painted line.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

const args = process.argv.slice(2);
const opt = (name, fallback) => {
	const i = args.indexOf(name);
	return i >= 0 ? args[i + 1] : fallback;
};
const fixture = resolve(opt('--fixture', join(ROOT, 'demo/samples/sample.docx')));
const rounds = Number(opt('--rounds', '3'));
const pkgs = args.flatMap((a, i) => (args[i - 1] === '--pkg' ? [a] : [])).map((s) => {
	const [label, dir] = s.split('=');
	return { label, dir: resolve(dir) };
});
if (!pkgs.length) pkgs.push({ label: 'built', dir: join(ROOT, 'packages/nitro-xml/pkg') });

const CHARS = 20;
const GAP_MS = 90;

function site(label, pkgDir) {
	const dir = join(HERE, 'out', `docx-typing-latency-${label}`);
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(join(dir, 'fixtures'), { recursive: true });
	cpSync(join(ROOT, 'demo'), dir, { recursive: true });
	rmSync(join(dir, 'nitro-xml'), { recursive: true, force: true });
	cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(dir, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
	cpSync(pkgDir, join(dir, 'nitro-xml/pkg'), { recursive: true });
	cpSync(fixture, join(dir, 'fixtures/doc.docx'));
	return dir;
}

const servers = [];
async function serve(dir) {
	const server = createServer((req, rsp) => {
		try {
			const f = normalize(join(dir, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
			if (!f.startsWith(dir) || !statSync(f).isFile()) throw new Error('404');
			rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
			createReadStream(f).pipe(rsp);
		} catch {
			rsp.writeHead(404).end();
		}
	});
	await new Promise((r) => server.listen(0, '127.0.0.1', r));
	servers.push(server);
	return `http://127.0.0.1:${server.address().port}/demo`;
}

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const samples = Object.fromEntries(pkgs.map((p) => [p.label, []]));
const bases = {};
for (const p of pkgs) bases[p.label] = await serve(site(p.label, p.dir));

const pct = (xs, q) => {
	const s = [...xs].sort((a, b) => a - b);
	return s.length ? s[Math.min(s.length - 1, Math.ceil(q * s.length) - 1)] : NaN;
};

async function round(label) {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.on('pageerror', (e) => failures.push(`${label}: page error: ${e.message}`));
	try {
		await page.goto(`${bases[label]}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-docx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
		}, null, { timeout: 60_000 });
		await page.evaluate(async () => {
			const el = document.querySelector('nitro-docx');
			const ready = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
			await el.loadBuffer(await (await fetch('./fixtures/doc.docx')).arrayBuffer(), 'doc.docx');
			await ready;
		});
		await page.waitForFunction(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const line = sr.querySelector('.dve-print-line');
			return !!line && (line.textContent || '').trim().length > 0;
		}, null, { timeout: 60_000 });
		// Page side: a keydown stamps the time; once the first printed line holds the typed prefix, the
		// next animation frame is the paint that shows the key. The latency array is read back by length.
		await page.evaluate(
			([n]) => {
				const sr = document.querySelector('nitro-docx').shadowRoot;
				const lat = (window.__lat = []);
				const stamps = [];
				let keys = 0;
				addEventListener('keydown', (e) => {
					if (e.key.length === 1) stamps.push({ t0: performance.now(), want: ++keys });
				}, true);
				const first = () => sr.querySelector('.dve-print-line');
				const check = () => {
					while (stamps.length && (first()?.textContent || '').startsWith(window.__prefix(stamps[0].want))) {
						const s = stamps.shift();
						requestAnimationFrame(() => lat.push(performance.now() - s.t0));
					}
				};
				window.__prefix = (k) => 'abcdefghijklmnopqrstuvwxyz'.slice(0, k);
				new MutationObserver(check).observe(sr, { subtree: true, childList: true, characterData: true });
				// Keys may paint without a DOM mutation the observer sees first: poll as well.
				const tick = () => { check(); if (lat.length < n) requestAnimationFrame(tick); };
				requestAnimationFrame(tick);
			},
			[CHARS],
		);
		// Caret to the start of the document, then type 20 distinct characters 90 ms apart.
		await page.locator('nitro-docx').first().evaluate((el) => el.focus && el.focus());
		const line = await page.evaluate(() => {
			const l = document.querySelector('nitro-docx').shadowRoot.querySelector('.dve-print-line');
			const r = l.getBoundingClientRect();
			return { x: r.x + 1, y: r.y + r.height / 2 };
		});
		await page.mouse.click(line.x, line.y);
		await page.keyboard.press('Home');
		await page.keyboard.press('Control+Home');
		const text = 'abcdefghijklmnopqrstuvwxyz'.slice(0, CHARS);
		await page.keyboard.type(text, { delay: GAP_MS });
		await page.waitForFunction((n) => window.__lat.length >= n, CHARS, { timeout: 60_000 });
		return await page.evaluate(() => window.__lat.slice());
	} finally {
		await page.close();
	}
}

try {
	for (let r = 0; r < rounds; r++) {
		for (const p of pkgs) samples[p.label].push(...(await round(p.label)));
	}
	for (const p of pkgs) {
		const xs = samples[p.label];
		console.log(`${p.label}: n=${xs.length} p50=${pct(xs, 0.5).toFixed(1)}ms p95=${pct(xs, 0.95).toFixed(1)}ms max=${Math.max(...xs).toFixed(1)}ms`);
	}
} catch (e) {
	failures.push(String(e && e.stack ? e.stack : e));
} finally {
	await browser.close();
	for (const s of servers) s.close();
}
if (failures.length) {
	console.error('FAIL docx typing latency:\n  ' + failures.join('\n  '));
	process.exit(1);
}
