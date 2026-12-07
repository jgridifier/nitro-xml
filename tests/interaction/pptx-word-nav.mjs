// SPDX-License-Identifier: MIT
/**
 * PowerPoint word and paragraph caret navigation on the built pptx-full demo (Chromium).
 * Run: node tests/interaction/pptx-word-nav.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+Arrow doing nothing (or a slide change / nudge) in a PowerPoint text body; Ctrl+Right stopping at the end of
 * a word instead of the start of the next; punctuation not a stop of its own; Ctrl+Up / Down missing paragraph starts or
 * leaving the body; Ctrl+Shift+Right not extending the selection; Ctrl+Backspace taking more than one undo step.
 * Not covered: table cells (the viewer places no caret in them) and the notes pane (a native <textarea>).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-word-nav-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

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
const BUDGET_MS = 10_000;
/** Poll (state only, no fixed sleeps) until `read()` satisfies `ok`; returns the last value. */
const until = async (read, ok, budgetMs = BUDGET_MS) => {
	const t0 = Date.now();
	let v = await read();
	while (!ok(v) && Date.now() - t0 < budgetMs) {
		await new Promise((r) => setTimeout(r, 25));
		v = await read();
	}
	return v;
};
const titleReady = () => {
	const sr = document.querySelector('nitro-pptx').shadowRoot;
	for (const s of sr.querySelectorAll('.pptxv-para span')) {
		if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
			const r = document.createRange();
			r.selectNodeContents(s);
			return r.getBoundingClientRect().width > 0;
		}
	}
	return false;
};

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span');
	}, null, { timeout: 60_000 });
	await page.waitForFunction(titleReady, null, { timeout: 60_000 });

	/** The caret offset in the engine, or -1. */
	const caret = () => page.evaluate(async () => {
		const r = await document.querySelector('nitro-pptx').shellAction('pptx-caret', '');
		return r && r.k ? r.k[1] : -1;
	});
	const selected = () => page.evaluate(async () => (await document.querySelector('nitro-pptx').getSelection()).textRange?.text ?? '');
	/** The title shape's paragraphs from the saved model. */
	const paras = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
		const sp = /<p:txBody>([\s\S]*?)<\/p:txBody>/.exec(xml);
		return sp ? [...sp[1].matchAll(/<a:p>([\s\S]*?)<\/a:p>/g)].map((p) => [...p[1].matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join('')) : [];
	};
	const at = (want) => until(caret, (c) => c === want);
	const step = async (key, want, label) => {
		await page.keyboard.press(key);
		const got = await at(want);
		check(got === want, `${label}: ${key} want caret ${want}, got ${got}`);
	};

	// Build "Nitro XML alpha, beta" + "next para" in the title: word starts 0 6 10 15(,) 17 / 22 27, ends 21 / 31.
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
	await page.keyboard.press('Control+End');
	await page.keyboard.type(' alpha, beta');
	await page.keyboard.press('Enter');
	await page.keyboard.type('next para');
	await at(31);
	const built = await until(paras, (p) => p.length === 2 && p[1] === 'next para');
	check(built.join('|') === 'Nitro XML alpha, beta|next para', `setup: got ${JSON.stringify(built)}`);

	await step('Control+ArrowLeft', 27, 'left');
	await step('Control+ArrowLeft', 22, 'left');
	await step('Control+ArrowLeft', 17, 'left to the previous paragraph last word');
	await step('Control+ArrowLeft', 15, 'punctuation is its own stop');
	await step('Control+ArrowRight', 17, 'right');
	await step('Control+ArrowRight', 21, 'right to the paragraph end');
	await step('Control+ArrowRight', 22, 'right across the paragraph break');
	await step('Control+ArrowUp', 0, 'paragraph up');
	await step('Control+ArrowDown', 22, 'paragraph down');
	await step('Control+ArrowDown', 31, 'paragraph down at the last paragraph goes to the end');
	await step('Control+ArrowDown', 31, 'held at the end of the body');
	await step('Control+ArrowRight', 31, 'held at the end of the body');
	await step('Control+Home', 0, 'home');
	await step('Control+ArrowLeft', 0, 'held at the start of the body');
	await step('Control+ArrowRight', 6, 'right skips the trailing space');

	// Shift extends from the anchor by the same stops.
	await page.keyboard.press('Control+Home');
	await at(0);
	await page.keyboard.press('Control+Shift+ArrowRight');
	await page.keyboard.press('Control+Shift+ArrowRight');
	await at(10);
	const sel = await until(selected, (s) => s === 'Nitro XML ');
	check(sel === 'Nitro XML ', `Ctrl+Shift+Right x2 selected ${JSON.stringify(sel)}`);
	await page.keyboard.press('Control+Shift+ArrowLeft');
	const shrunk = await until(selected, (s) => s === 'Nitro ');
	check(shrunk === 'Nitro ', `Ctrl+Shift+Left selected ${JSON.stringify(shrunk)}`);

	// Ctrl+Backspace removes the word before the caret as one undo step; Ctrl+Delete the word after it.
	await page.keyboard.press('Control+End');
	await at(31);
	await page.keyboard.press('Control+Backspace');
	const cut = await until(paras, (p) => p[1] === 'next ');
	check(cut.join('|') === 'Nitro XML alpha, beta|next ', `Ctrl+Backspace: got ${JSON.stringify(cut)}`);
	check((await at(27)) === 27, 'caret after Ctrl+Backspace should sit at 27');
	await page.keyboard.press('Control+z');
	const undone = await until(paras, (p) => p[1] !== 'next ');
	check(undone.join('|') === 'Nitro XML alpha, beta|next para', `one Ctrl+Z after Ctrl+Backspace: got ${JSON.stringify(undone)}`);
	await page.keyboard.press('Control+Home');
	await at(0);
	await page.keyboard.press('Control+Delete');
	const fwd = await until(paras, (p) => p[0] !== 'Nitro XML alpha, beta');
	check(fwd.join('|') === 'XML alpha, beta|next para', `Ctrl+Delete: got ${JSON.stringify(fwd)}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx word nav:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx word nav: Ctrl+Arrow word and paragraph stops, Shift extension, Ctrl+Backspace / Delete in one undo step');
