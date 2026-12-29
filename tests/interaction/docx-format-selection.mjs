// SPDX-License-Identifier: MIT
/**
 * DOCX character formatting honours the text selection on the built docx-full demo (Chromium), #523.
 * Run: node tests/interaction/docx-format-selection.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+C on a selected word copying nothing or the whole paragraph; Ctrl+B / Ctrl+I after selecting a single word formatting the whole paragraph
 * (the toggle ignored the selection and hit the caret's entire run); the ribbon's Font Size being a button that set 18 pt
 * instead of a box that shows and takes a size (#544); Enter at the end of a heading starting another heading (#726); Home, End,
 * Shift+Home and Ctrl+Home doing nothing in a paragraph made with Enter (#725).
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
	await page.waitForTimeout(350);
	// Ctrl+C copies just the selected word, not the paragraph.
	await page.keyboard.press('Control+c');
	await page.waitForTimeout(300);
	const copied = await page.evaluate(() => navigator.clipboard.readText());
	check(copied === 'sample', `Ctrl+C on a selected word should copy "sample", got ${JSON.stringify(copied)}`);
	await page.keyboard.press('Control+b');
	await page.waitForTimeout(500);
	// Runs of the paragraph: which text is bold.
	const boldText = async (tag) => {
		const xml = await docXml();
		const para = xml.split('</w:p>').find((p) => p.includes('This sample') || p.includes('sample'));
		if (!para) return null;
		const runs = [...para.matchAll(/<w:r>(.*?)<\/w:r>|<w:r [^>]*>(.*?)<\/w:r>/gs)].map((m) => m[1] ?? m[2]);
		return runs.filter((r) => /<w:b\/>|<w:b w:val="(1|true)"\/>/.test(r)).map((r) => [...r.matchAll(/<w:t[^>]*>([^<]*)<\/w:t>/g)].map((m) => m[1]).join('')).join('|');
	};
	let bold = await boldText();
	check(bold && bold.trim() === 'sample', `Ctrl+B on a selected word should bold only "sample", got bold text: ${JSON.stringify(bold)}`);
	// Ctrl+B again toggles the selection off; Ctrl+Z restores bold in one step.
	await page.keyboard.press('Control+b');
	await page.waitForTimeout(500);
	bold = await boldText();
	check(!bold, `second Ctrl+B should clear bold on the selection, got ${JSON.stringify(bold)}`);
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(500);
	bold = await boldText();
	check(bold && bold.trim() === 'sample', `one Ctrl+Z should undo the second toggle, got ${JSON.stringify(bold)}`);

	// The ribbon's size box shows the text's size and sets the one typed, on the selection only.
	const size = page.locator('.ox .rbn input[data-testid="ribbon-command-home.font-size"]');
	const sized = async (half) => {
		const xml = await docXml();
		const runs = [...xml.matchAll(/<w:r(?: [^>]*)?>(.*?)<\/w:r>/gs)].map((m) => m[1]);
		return runs.filter((r) => r.includes(`<w:sz w:val="${half}"/>`)).map((r) => [...r.matchAll(/<w:t[^>]*>([^<]*)<\/w:t>/g)].map((m) => m[1]).join('')).join('|');
	};
	await page.mouse.dblclick(word.x, word.y);
	await page.waitForTimeout(350);
	const shown = Number(await size.inputValue());
	check(shown > 0, `the size box should show the text's size, got ${JSON.stringify(await size.inputValue())}`);
	await size.fill('33.5');
	await size.press('Enter');
	await page.waitForTimeout(600);
	check((await sized(67)) === 'sample', `33.5 typed in the size box should size only "sample", got ${JSON.stringify(await sized(67))}`);
	check((await size.inputValue()) === '33.5', `the size box should show 33.5, got ${JSON.stringify(await size.inputValue())}`);
	await page.locator('.ox .rbn [data-testid="ribbon-command-home.grow-font"]').click();
	await page.waitForTimeout(600);
	check((await sized(72)) === 'sample', `Grow Font should step only "sample" to 36 pt, got ${JSON.stringify(await sized(72))}`);

	// Catches: a Home button that changes the caret's paragraph or drops the selection (only Bold, Italic and the font did not).
	const selected = () => page.evaluate(() => document.querySelector('nitro-docx')._nxSel?.text ?? null);
	const press = async (id) => {
		await page.locator(`.ox .rbn [data-testid="ribbon-command-${id}"]`).click();
		await page.waitForTimeout(600);
	};
	await press('home.highlight');
	const lit = [...(await docXml()).matchAll(/<w:r(?: [^>]*)?>(.*?)<\/w:r>/gs)].map((m) => m[1]).filter((r) => r.includes('<w:highlight w:val="yellow"/>'));
	check(lit.length === 1 && lit[0].includes('>sample<'), `Highlight should color only "sample", got ${JSON.stringify(lit)}`);
	await press('home.align-center');
	check(/<w:jc w:val="center"\/>/.test((await docXml()).split('</w:p>').find((p) => p.includes('>sample<')) || ''), 'Center did not center the selected paragraph');
	check((await selected()) === 'sample', `the selection should stay through Highlight and Center, got ${JSON.stringify(await selected())}`);

	// Enter at the end of a heading, then text: the new paragraph is not a heading.
	const heading = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes('What we shipped'));
		line?.scrollIntoView({ block: 'center' });
		const r = line?.getBoundingClientRect();
		return r && { x: r.x + 10, y: r.y + r.height / 2 };
	});
	if (!heading) throw new Error('no heading "What we shipped"');
	await page.mouse.click(heading.x, heading.y);
	await page.waitForTimeout(350);
	await page.keyboard.press('End');
	await page.keyboard.press('Enter');
	await page.keyboard.type('Plain text');
	await page.waitForTimeout(600);
	const paras = (await docXml()).split('</w:p>');
	const styleOf = (text) => /<w:pStyle w:val="([^"]+)"/.exec(paras.find((p) => p.includes(text)) || '')?.[1];
	check(/heading/i.test(styleOf('What we shipped') || ''), `the heading keeps its style, got ${styleOf('What we shipped')}`);
	check(paras.some((p) => p.includes('Plain text')), 'the text typed after Enter is saved');
	check(!/heading/i.test(styleOf('Plain text') || ''), `Enter after a heading should start body text, got ${styleOf('Plain text')}`);

	// The navigation keys in that new paragraph: each marker typed after a key shows where the caret went.
	const textOf = (xml) => xml.split('</w:p>').map((p) => [...p.matchAll(/<w:t(?: [^>]*)?>([^<]*)<\/w:t>/g)].map((m) => m[1]).join(''));
	const pressType = async (key, marker) => {
		await page.keyboard.press(key);
		await page.keyboard.type(marker);
	};
	await pressType('Home', 'H');
	await pressType('End', 'E');
	await page.waitForTimeout(400);
	const near = (texts) => JSON.stringify(texts.slice(texts.indexOf('What we shipped'), texts.indexOf('What we shipped') + 3));
	let texts = textOf(await docXml());
	check(texts.includes('HPlain textE'), `Home then H, End then E in a new paragraph should give "HPlain textE", got ${near(texts)}`);
	await pressType('Shift+Home', 'Solo');
	await page.waitForTimeout(400);
	texts = textOf(await docXml());
	check(texts.includes('Solo'), `Shift+Home then typing should replace the line with "Solo", got ${near(texts)}`);
	// Shift+Home stops where the line starts and Shift+Up goes on from there: typing replaces both lines' text up to it.
	await page.keyboard.press('ArrowLeft');
	await page.keyboard.press('Shift+End');
	await page.keyboard.type('a');
	await page.keyboard.press('Shift+ArrowUp');
	await page.keyboard.press('Shift+Home');
	await page.keyboard.type('Title');
	await pressType('Control+Home', 'Top');
	await page.waitForTimeout(400);
	texts = textOf(await docXml());
	check(texts.includes('Title') && !texts.includes('What we shipped') && !texts.includes('Sola'), `Shift+Up and Shift+Home should select the line above too, got ${JSON.stringify(texts.slice(0, 12))}`);
	check((texts.find((t) => t) || '').startsWith('Top'), `Ctrl+Home then typing should land at the document start, got ${JSON.stringify(texts.find((t) => t))}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx format selection:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx format selection: Ctrl+B, a size and Grow Font format only the selected word; Enter after a heading starts body text; Home and End work there');
