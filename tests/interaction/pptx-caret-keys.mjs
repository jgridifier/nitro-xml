// SPDX-License-Identifier: MIT
/**
 * PowerPoint caret keys inside a text body on the built pptx-full demo (Chromium), #727.
 * Run: node tests/interaction/pptx-caret-keys.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Home/End/Ctrl+Home/Ctrl+End ignored and Left not collapsing a word selection (the next
 * typed char replaced the selection); fast typing over a selection dropping characters; Ctrl+A in text edit selecting
 * nothing (typing landed mid-title, #1138) or, after Esc, no longer selecting every shape.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-caret-keys-site');
const SHOTS = process.env.PPTX_CARET_KEYS_SHOTS || '';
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
// Ready once the title's first run is laid out (a double-click on it lands on the word).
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
const TITLE_WAIT_MS = 10_000;

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await page.waitForFunction(titleReady, null, { timeout: 60_000 });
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
	const shot = async (name) => {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		await page.screenshot({ path: join(SHOTS, name) });
	};
	const titleText = () =>
		slideXml().then((x) => {
			const m = /<a:t>([^<]*)<\/a:t>/.exec(x);
			return m ? m[1] : '';
		});
	// Poll the saved model's title until it equals `want` or TITLE_WAIT_MS passes; returns the last value seen.
	const waitForTitle = async (want) => {
		const end = Date.now() + TITLE_WAIT_MS;
		for (;;) {
			const got = await titleText();
			if (got === want || Date.now() >= end) return got;
			await new Promise((r) => setTimeout(r, 50));
		}
	};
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
		// The word highlight is drawn synchronously on double-click; wait for it rather than a clock.
		await page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxph-r'), null, { timeout: 10_000 });
	};
	const fresh = async () => {
		await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span');
		}, null, { timeout: 60_000 });
		await page.waitForFunction(titleReady, null, { timeout: 60_000 });
	};
	await fresh();
	const original = await titleText();
	check(original === 'Nitro XML', `unexpected starting title ${JSON.stringify(original)}`);

	const cases = [
		['End', 'Nitro XMLQ'],
		['Home', 'QNitro XML'],
		['Control+End', 'Nitro XMLQ'],
		['Control+Home', 'QNitro XML'],
		['ArrowLeft', 'QNitro XML'],
		['ArrowRight', 'NitroQ XML'],
	];
	for (const [key, want] of cases) {
		await fresh();
		await dblclickTitleWord();
		await page.keyboard.press(key);
		await page.keyboard.type('Q');
		const got = await waitForTitle(want);
		check(got === want, `${key} then Q: want ${JSON.stringify(want)}, got ${JSON.stringify(got)} (last seen, waited up to ${TITLE_WAIT_MS} ms)`);
		await shot(`caret-${key.replace('+', '-')}.png`);
	}

	// Fast typing over a selection keeps every character.
	await fresh();
	await dblclickTitleWord();
	await page.keyboard.press('End');
	await page.keyboard.type(' rocks', { delay: 0 });
	const fast = await waitForTitle('Nitro XML rocks');
	check(fast === 'Nitro XML rocks', `fast typing after End: want "Nitro XML rocks", got ${JSON.stringify(fast)} (last seen, waited up to ${TITLE_WAIT_MS} ms)`);

	await fresh();
	await dblclickTitleWord();
	await page.keyboard.type('abcdef', { delay: 0 });
	const over = await waitForTitle('abcdef XML');
	check(over === 'abcdef XML', `fast typing over selection: want "abcdef XML", got ${JSON.stringify(over)} (last seen, waited up to ${TITLE_WAIT_MS} ms)`);

	// Ctrl+A in text edit selects the shape's text: typing replaces it, Backspace clears it (#1138).
	await fresh();
	await dblclickTitleWord();
	await page.keyboard.press('Control+a');
	await page.keyboard.type('New title');
	const repl = await waitForTitle('New title');
	check(repl === 'New title', `Ctrl+A then typing: want "New title", got ${JSON.stringify(repl)}`);

	await fresh();
	await dblclickTitleWord();
	await page.keyboard.press('Control+a');
	await page.keyboard.press('Backspace');
	// The emptied title has no run left, so the first <a:t> now belongs to the next shape: look for the old text.
	const clearEnd = Date.now() + TITLE_WAIT_MS;
	let left = await slideXml();
	while (/Nitro|XML/.test(left.split('</p:sp>')[0]) && Date.now() < clearEnd) left = await slideXml();
	check(!/Nitro|XML/.test(left.split('</p:sp>')[0]), 'Ctrl+A then Backspace: the title text is still there');

	// After Esc the shape is selected, not in text edit: Ctrl+A keeps selecting every shape (#713).
	await fresh();
	await dblclickTitleWord();
	await page.keyboard.press('Escape');
	await page.keyboard.press('Control+a');
	await page
		.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length > 1, null, { timeout: 10_000 })
		.catch(() => check(false, 'Ctrl+A outside text edit no longer selects all shapes'));
	check((await titleText()) === 'Nitro XML', 'Ctrl+A outside text edit changed the title');
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx caret keys:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx caret keys: Home/End/Ctrl+Home/Ctrl+End, Left/Right collapse, fast typing over a selection, Ctrl+A');
