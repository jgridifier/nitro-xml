// SPDX-License-Identifier: MIT
/**
 * DOCX Home/End on a wrapped paragraph on the built docx-full demo (Chromium), #1044.
 * Run: bun tests/interaction/docx-home-end.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: End on a wrapped line drawing the caret at the start of the next one, so a second End went to that line's end; the caret counting only painted characters while Word layout drops the space each line wraps
 * at, so every position after a wrap was one character short: End then typing landed before the
 * paragraph's last character, and Home on line 2 then typing landed before the space on line 1.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-home-end-site');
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
const MARK = 'This sample';

const unescape = (s) => s.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&amp;/g, '&');
const paraText = (xml) => {
	const p = xml.split('</w:p>').find((x) => x.includes(MARK));
	if (!p) return null;
	return [...p.matchAll(/<w:t(?:\s[^>]*)?>([^<]*)<\/w:t>/g)].map((m) => unescape(m[1])).join('');
};

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	const until = async (pred, arg, what) => {
		const end = Date.now() + 20_000;
		while (Date.now() < end) {
			if (await page.evaluate(pred, arg)) return true;
			await page.waitForTimeout(25);
		}
		failures.push(`timed out waiting for ${what}`);
		return false;
	};
	const docText = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		return paraText(zipEntries(bytes)['word/document.xml']().toString('utf8'));
	};
	const open = async () => {
		await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-docx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
		}, null, { timeout: 60_000 });
		// The lines of the "This sample document ..." paragraph, with a point in the middle of each.
		return page.evaluate((mark) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const first = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes(mark));
			if (!first) return null;
			const block = first.closest('[data-bid]');
			return [...block.querySelectorAll('.dve-print-line')].map((l) => {
				const r = l.getBoundingClientRect();
				return { text: l.textContent || '', x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
			});
		}, MARK);
	};
	// One case on a fresh document: click line `li`, press `keys`, type Y, and compare the saved paragraph.
	const run = async (label, li, keys, expected) => {
		const lines = await open();
		if (!lines || lines.length < 2) {
			failures.push(`${label}: the "${MARK}" paragraph does not wrap (${lines ? lines.length : 0} lines)`);
			return;
		}
		const before = await docText();
		await page.mouse.click(lines[li].x, lines[li].y);
		await until(() => !!document.querySelector('nitro-docx').shadowRoot.activeElement, null, `${label}: the editor input to take focus`);
		for (const k of keys) await page.keyboard.press(k);
		await page.keyboard.type('Y');
		await until((t) => (document.querySelector('nitro-docx').shadowRoot.textContent || '').split('Y').length > t, (before.split('Y').length), `${label}: the typed Y to paint`);
		const after = await docText();
		const want = expected(before, lines);
		check(after === want, `${label}: saved\n    ${JSON.stringify(after)}\n  expected\n    ${JSON.stringify(want)}`);
	};
	// Source index where line 2 starts: after line 1's text and the space it wraps at.
	const line2Start = (text, lines) => text.indexOf(lines[1].text.trimStart());
	const insertAt = (text, i) => text.slice(0, i) + 'Y' + text.slice(i);

	await run('End on the last line', 1, ['End'], (t) => t + 'Y');
	await run('Home on line 2', 1, ['Home'], (t, lines) => insertAt(t, line2Start(t, lines)));
	await run('End on line 1 (after the space it wraps at)', 0, ['End'], (t, lines) => insertAt(t, line2Start(t, lines)));
	// The caret is drawn on the line End was pressed on, and a second End stays there.
	await run('End twice on line 1', 0, ['End', 'End'], (t, lines) => insertAt(t, line2Start(t, lines)));
	const lines = await open();
	await page.mouse.click(lines[0].x, lines[0].y);
	await until(() => !!document.querySelector('nitro-docx').shadowRoot.activeElement, null, 'the editor input to take focus');
	await page.keyboard.press('End');
	await until(
		([y, x]) => {
			const b = document.querySelector('nitro-docx').shadowRoot.querySelector('.nxc').getBoundingClientRect();
			return b.height > 0 && b.top < y && b.bottom > y && b.left > x;
		},
		[lines[0].y, lines[0].x + 200],
		'the caret at the end of line 1 after End',
	);
	await run('Home then End on the last line', 1, ['Home', 'End'], (t) => t + 'Y');

	// Enter, Home and a letter typed in one go: the letter starts the new paragraph. Home waits for the line Enter makes.
	for (let round = 0; round < 3; round++) {
		const at = await open();
		const text = await docText();
		await page.mouse.click(at[1].x, at[1].y);
		await until(() => !!document.querySelector('nitro-docx').shadowRoot.activeElement, null, 'the editor input to take focus');
		const shown = await page.evaluate(() => (document.querySelector('nitro-docx').shadowRoot.textContent || '').split('X').length);
		await Promise.all([page.keyboard.press('Enter'), page.keyboard.press('Home'), page.keyboard.press('X')]);
		await until((n) => (document.querySelector('nitro-docx').shadowRoot.textContent || '').split('X').length > n, shown, 'the typed X to paint');
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		const paras = zipEntries(bytes)['word/document.xml']().toString('utf8').split('</w:p>').map((p) => [...p.matchAll(/<w:t(?:\s[^>]*)?>([^<]*)<\/w:t>/g)].map((m) => unescape(m[1])).join(''));
		const i = paras.findIndex((p) => p.includes(MARK));
		const [head, tail] = [paras[i], paras[i + 1]];
		check(tail[0] === 'X' && head + tail.slice(1) === text, `Enter, Home, X in one go: saved ${JSON.stringify([head, tail])}`);
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx Home/End:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx Home/End: End, Home and Home+End on a wrapped paragraph type where Word does');
