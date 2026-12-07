// SPDX-License-Identifier: MIT
/**
 * DOCX two-paragraph paste undo on the built docx-full demo (Chromium), #714.
 * Run: node tests/interaction/docx-paste-undo.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: pasting `hello\nworld` into a docx recording 3 undo steps (insert
 * "hello", splitParagraph, insert "world") instead of one, so one Ctrl+Z
 * removes only "world" instead of the whole paste.
 *
 * Also: a ~5,000 character, 50 line paste lands in under 1 s and undoes as one step (the loader
 * once sent one editor key, with a re-layout and repaint, per character).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-paste-undo-site');
const SHOTS = process.env.DOCX_PASTE_SHOTS || '';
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

	// Bounded poll on a synchronous page predicate (never a sleep as the synchronisation): the paste and
	// the undo are queued behind one editor key per character, so their landing time depends on the machine.
	const until = async (pred, arg, what) => {
		const end = Date.now() + 20_000;
		while (Date.now() < end) {
			if (await page.evaluate(pred, arg)) return true;
			await page.waitForTimeout(25);
		}
		failures.push(`timed out waiting for ${what}`);
		return false;
	};

	const shot = async (name) => {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		await page.screenshot({ path: join(SHOTS, name) });
	};
	const docXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		return zipEntries(bytes)['word/document.xml']().toString('utf8');
	};
	const parasWith = (xml, text) => xml.split('</w:p>').filter((p) => p.includes(text)).length;

	// Click mid-paragraph into the "This sample document..." line (notes.docx).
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
	// The input proxy takes focus once the click reaches the editor.
	await until(() => !!document.querySelector('nitro-docx').shadowRoot.activeElement, null, 'the editor input to take focus');

	// Paste undo: one Ctrl+Z removes the whole two-paragraph paste.
	await page.evaluate(() => navigator.clipboard.writeText('hello\nworld'));
	await page.keyboard.press('Control+v');
	await until(() => (document.querySelector('nitro-docx').shadowRoot.textContent || '').includes('world'), null, 'the pasted text to land');
	await shot('after-paste.png');
	let xml = await docXml();
	check(xml.includes('hello') && xml.includes('world'), 'paste of two paragraphs did not land in the document');
	check(parasWith(xml, 'hello') === 1 && parasWith(xml, 'world') === 1, 'pasted text did not land in exactly one paragraph each');
	check(
		xml.split('</w:p>').findIndex((p) => p.includes('hello')) !== xml.split('</w:p>').findIndex((p) => p.includes('world')),
		'paste did not split into two paragraphs',
	);
	await page.keyboard.press('Control+z');
	await until(() => !(document.querySelector('nitro-docx').shadowRoot.textContent || '').includes('world'), null, 'the undo to remove the paste');
	await shot('after-paste-undo.png');
	xml = await docXml();
	check(!xml.includes('hello') && !xml.includes('world'), 'Ctrl+Z after pasting two paragraphs did not remove the whole paste');
	check(xml.includes('This sample document'), 'Ctrl+Z after pasting removed the original paragraph text');

	// Big paste: one engine command, not one key per character.
	await page.mouse.click(point.x, point.y);
	await page.waitForTimeout(350);
	const lines = Array.from({ length: 50 }, (_, i) => `LINE${String(i + 1).padStart(2, '0')} ` + 'abcdefghij'.repeat(9));
	const big = lines.join('\n');
	await page.evaluate((t) => navigator.clipboard.writeText(t), big);
	const t0 = Date.now();
	await page.keyboard.press('Control+v');
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return !!e && e.shadowRoot.textContent.includes('LINE50');
	}, null, { timeout: 30_000 });
	const ms = Date.now() - t0;
	console.log(`docx paste of ${big.length} chars over ${lines.length} lines: paste->paint ${ms} ms`);
	check(ms < 1000, `a ${big.length} character paste took ${ms} ms (limit 1000)`);
	xml = await docXml();
	check(lines.every((l) => xml.includes(l)), 'the big paste did not land in the document');
	check(
		lines.every((l) => parasWith(xml, l) === 1),
		'the big paste did not land as one paragraph per line',
	);
	await page.keyboard.press('Control+z');
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return !!e && !e.shadowRoot.textContent.includes('LINE01');
	}, null, { timeout: 30_000 });
	xml = await docXml();
	check(!xml.includes('LINE01') && !xml.includes('LINE50'), 'Ctrl+Z after the big paste did not remove all of it');
	check(xml.includes('This sample document'), 'Ctrl+Z after the big paste removed the original text');
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx paste/undo:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx paste/undo: pasting two paragraphs undoes as one step');
