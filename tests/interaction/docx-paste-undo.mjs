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
 * once sent one editor key, with a re-layout and repaint, per character); copied text keeps its look, also from a web
 * page, Keep Text Only drops it, and the ribbon's Paste button pastes (it did nothing).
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
	// The page comes back to where the text went in: the paste had scrolled it a page down.
	check(
		await until(() => {
			const e = document.querySelector('nitro-docx');
			const line = [...e.shadowRoot.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes('This sample'));
			const [r, v] = [line.getBoundingClientRect(), e.getBoundingClientRect()];
			return r.top >= v.top && r.bottom <= v.bottom;
		}, null, 'undo to scroll back to where the paste was'),
		'after undoing the big paste its place is out of view',
	);

	// Copy and paste keep the look; Keep Text Only drops it; the ribbon's Paste button reads the same clipboard.
	const boldRuns = (x, text) => (x.match(/<w:r[ >](?:(?!<\/w:r>).)*<\/w:r>/gs) || []).filter((r) => r.includes(`>${text}<`) && /<w:b(\/| w:val="(1|true)")/.test(r)).length;
	const plainRuns = (x, text) => (x.match(/<w:r[ >](?:(?!<\/w:r>).)*<\/w:r>/gs) || []).filter((r) => r.includes(text) && !/<w:b[ /]/.test(r)).length;
	const textNow = () => page.evaluate(() => document.querySelector('nitro-docx').shadowRoot.textContent || '');
	const count = async (word) => (await textNow()).split(word).length - 1;
	const grows = async (word, act, what) => {
		const n = await count(word);
		await act();
		await until(([w, m]) => (document.querySelector('nitro-docx').shadowRoot.textContent || '').split(w).length - 1 > m, [word, n], what);
	};
	const button = (id) => page.locator(`.ox [data-testid="ribbon-command-${id}"]:visible`).first();
	await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes('This sample'));
		// The word itself: a line is one span, whose middle is another word or the space between two.
		const text = [...line.querySelectorAll('span')].find((n) => !n.children.length && /sample/.test(n.textContent)).firstChild;
		const range = document.createRange();
		range.setStart(text, text.data.indexOf('sample'));
		range.setEnd(text, text.data.indexOf('sample') + 'sample'.length);
		const at = range.getBoundingClientRect();
		window.__word = { x: at.x + at.width / 2, y: at.y + at.height / 2 };
	});
	const word = await page.evaluate(() => window.__word);
	await page.mouse.dblclick(word.x, word.y);
	await page.waitForTimeout(350);
	check((await page.evaluate(() => document.querySelector('nitro-docx')._nxSel?.text)) === 'sample', 'a double click did not select the word');
	await page.keyboard.press('Control+b');
	await page.waitForTimeout(500);
	await page.keyboard.press('Control+c');
	await page.waitForTimeout(500);
	check(/font-weight:\s*(bold|700)/.test(await page.evaluate(async () => {
		for (const i of await navigator.clipboard.read()) if (i.types.includes('text/html')) return (await i.getType('text/html')).text();
		return '';
	})), 'copied text has no formatted copy on the clipboard for other programs');
	await page.keyboard.press('End');
	await grows('sample', () => page.keyboard.press('Control+v'), 'the copied word to land');
	check(boldRuns(await docXml(), 'sample') === 2, 'a bold word copied and pasted is not bold in the saved file');
	await grows('sample', () => button('home.paste').click(), "the ribbon's Paste button to paste");
	await page.keyboard.press('Home'); // beside text that is not bold, whose look the text alone takes on
	await page.waitForTimeout(200);
	await button('paste-options').click();
	await grows('sample', () => button('home.paste-text').click(), 'Keep Text Only to paste');
	xml = await docXml();
	check(plainRuns(xml, 'sample') === 1, `Keep Text Only should paste one word that is not bold, got ${plainRuns(xml, 'sample')}`);
	// What a browser or a mail puts on the clipboard, with a letter typed right behind it.
	await page.evaluate(() => {
		const as = (type, body) => new Blob([body], { type });
		return navigator.clipboard.write([new ClipboardItem({ 'text/plain': as('text/plain', 'Webhead\nalpha\nbeta'), 'text/html': as('text/html', '<h2>Webhead</h2><ul><li><i>alpha</i></li><li><a href="https://example.com/x">beta</a></li></ul>') })]);
	});
	await page.keyboard.press('Enter');
	await page.keyboard.press('Control+v');
	await page.keyboard.type('Q');
	await until(() => /betaQ/.test(document.querySelector('nitro-docx').shadowRoot.textContent || ''), null, 'the web text, and the letter typed after it, to land in order');
	xml = await docXml();
	const para = (text) => xml.split('</w:p>').find((p) => p.includes(text)) || '';
	check(/<w:pStyle w:val="Heading2"/.test(para('Webhead')), 'a heading from a web page is not a heading');
	check(/<w:numPr>/.test(para('alpha')) && /<w:i[ /]/.test(para('alpha')), 'a list item from a web page is not one, or lost its italics');
	check(/<w:hyperlink /.test(para('beta')), 'a link from a web page is not a link');
	await shot('after-rich-paste.png');
	// Cells copied in a spreadsheet come in as a table, and the caret goes on after it.
	const tables = xml.split('<w:tbl>').length;
	await page.evaluate(() => {
		const as = (type, body) => new Blob([body], { type });
		return navigator.clipboard.write([new ClipboardItem({ 'text/plain': as('text/plain', 'Region\tSales\nNorth\t42\n'), 'text/html': as('text/html', '<table><col width=90><col width=70><tr><th>Region</th><th>Sales</th></tr><tr><td>North</td><td align=right>42</td></tr></table>') })]);
	});
	await page.keyboard.press('End');
	await page.keyboard.press('Control+v');
	await page.keyboard.type('Z9');
	await until(() => /Region/.test(document.querySelector('nitro-docx').shadowRoot.textContent || '') && /Z9/.test(document.querySelector('nitro-docx').shadowRoot.textContent || ''), null, 'the pasted cells and the text typed after them');
	xml = await docXml();
	check(xml.split('<w:tbl>').length === tables + 1, 'cells from a spreadsheet did not become a table');
	const pasted = (xml.split('<w:tbl>').find((t) => t.includes('Region')) || '').split('</w:tbl>');
	check(/North/.test(pasted[0]) && !/Z9/.test(pasted[0]) && /Z9/.test(pasted[1] || ''), 'the text typed after pasting cells is not right behind the table');
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx paste/undo:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx paste/undo: pasting two paragraphs undoes as one step');
