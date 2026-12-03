// SPDX-License-Identifier: MIT
/**
 * DOCX character formatting honours the text selection on the built docx-full demo (Chromium), #523.
 * Run: node tests/interaction/docx-format-selection.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+C on a selected word copying nothing or the whole paragraph; Ctrl+B / Ctrl+I after selecting a single word formatting the whole paragraph
 * (the toggle ignored the selection and hit the caret's entire run).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-format-selection-site');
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
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });

	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });
	await page.waitForTimeout(500);

	const docXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		return zipEntries(bytes)['word/document.xml']().toString('utf8');
	};

	/** Poll `fn` until it returns a truthy value (or timeout); returns the last value. */
	const until = async (fn, ms = 10_000) => {
		const end = Date.now() + ms;
		let v;
		while (Date.now() < end) {
			v = await fn();
			if (v) return v;
			await page.waitForTimeout(100);
		}
		return v;
	};

	const point = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const lines = [...sr.querySelectorAll('.dve-print-line')];
		const line = lines.find((n) => (n.textContent || '').includes('This sample')) || lines[0];
		if (!line) return null;
		const r = line.getBoundingClientRect();
		return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
	});
	if (!point) throw new Error('no text target');
	await page.mouse.click(point.x, point.y);
	await page.waitForTimeout(350);

	// Select the word "sample" by double-click, then Ctrl+B.
	const word = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		for (const span of sr.querySelectorAll('.dve-print-line > span')) {
			const i = (span.textContent || '').indexOf('sample');
			if (i < 0 || !span.firstChild) continue;
			const range = document.createRange();
			range.setStart(span.firstChild, i);
			range.setEnd(span.firstChild, i + 6);
			const r = range.getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
		}
		return null;
	});
	if (!word) throw new Error('no "sample" word in the first view');
	await page.mouse.dblclick(word.x, word.y);
	const selected = await until(() => page.evaluate(() => {
		const el = document.querySelector('nitro-docx');
		return !!(el._nxSel && el._nxSel.text === 'sample');
	}));
	check(selected, 'double-click did not select the word "sample" within 10s');
	// Ctrl+C copies just the selected word, not the paragraph.
	await page.keyboard.press('Control+c');
	const copied = await until(() => page.evaluate(() => navigator.clipboard.readText())) || '';
	check(copied === 'sample', `Ctrl+C on a selected word should copy "sample", got ${JSON.stringify(copied)}`);
	await page.keyboard.press('Control+b');
	// Runs of the paragraph: which text is bold.
	const boldText = async (tag) => {
		const xml = await docXml();
		const para = xml.split('</w:p>').find((p) => p.includes('This sample') || p.includes('sample'));
		if (!para) return null;
		const runs = [...para.matchAll(/<w:r>(.*?)<\/w:r>|<w:r [^>]*>(.*?)<\/w:r>/gs)].map((m) => m[1] ?? m[2]);
		return runs.filter((r) => /<w:b\/>|<w:b w:val="(1|true)"\/>/.test(r)).map((r) => [...r.matchAll(/<w:t[^>]*>([^<]*)<\/w:t>/g)].map((m) => m[1]).join('')).join('|');
	};
	// Poll the saved document until `want(bold)` holds (the edit is async); returns the last bold text seen.
	const boldUntil = async (want) => {
		let last = null;
		await until(async () => ((last = await boldText()), want(last)));
		return last;
	};
	const isWord = (b) => !!b && b.trim() === 'sample';
	let bold = await boldUntil(isWord);
	check(isWord(bold), `Ctrl+B on a selected word should bold only "sample", got bold text: ${JSON.stringify(bold)}`);
	// Ctrl+B again toggles the selection off; Ctrl+Z restores bold in one step.
	await page.keyboard.press('Control+b');
	bold = await boldUntil((b) => !b);
	check(!bold, `second Ctrl+B should clear bold on the selection, got ${JSON.stringify(bold)}`);
	await page.keyboard.press('Control+z');
	bold = await boldUntil(isWord);
	check(isWord(bold), `one Ctrl+Z should undo the second toggle, got ${JSON.stringify(bold)}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx format selection:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx format selection: Ctrl+B formats and Ctrl+C copies only the selected word');
