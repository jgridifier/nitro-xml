// SPDX-License-Identifier: MIT
/**
 * Insert > Text Box armed but not yet placed, on the built pptx-full demo (Chromium), #1047.
 * Run: node tests/interaction/pptx-textbox-armed.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: typing after Insert > Text Box without drawing a box scattering the letters into the slide's title and
 * subtitle (existing shapes must never receive keystrokes while a text box is armed).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-textbox-armed-site');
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
const until = async (fn, ms = 5000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await new Promise((r) => setTimeout(r, 25));
	}
	return false;
};

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await until(() => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]').length >= 1));
	const slideXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
	};
	const shapes = (x) => x.match(/<p:sp>[\s\S]*?<\/p:sp>/g) ?? [];
	const boxes = (x) => (x.match(/txBox="1"/g) ?? []).length;
	const before = await slideXml();
	const nb = boxes(before);
	// An engine edit re-serialises attributes in another order, so a shape is compared by its text and box, not its bytes.
	const sig = (sp) => (sp.match(/<a:t>[^<]*<\/a:t>|<a:(?:off|ext) [^>]*>/g) ?? []).join('');
	const original = shapes(before).map(sig);
	const placing = () => page.evaluate(() => document.querySelector('nitro-pptx').dataset.placing || '');
	const arm = async () => {
		await page.getByRole('button', { name: 'Text Box', exact: true }).click();
		await until(async () => (await placing()) === 'text-box');
	};
	const junk = async () => {
		await page.keyboard.type('Boxtext!');
		for (const k of ['Backspace', 'Delete', 'ArrowLeft', 'ArrowDown', 'Home', 'End']) await page.keyboard.press(k);
	};
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();

	// Escape disarms; the junk keys before it touch nothing.
	await arm();
	await junk();
	await page.keyboard.press('Escape');
	check(await until(async () => (await placing()) === ''), 'Escape did not disarm the armed text box');

	// Armed, junk typed, then a dragged box: later keys queue behind earlier ones, so once the box holds "zed" every stray key has landed.
	const r = await page.evaluate(() => {
		const b = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { x: b.x, y: b.y };
	});
	await arm();
	await junk();
	await page.mouse.move(r.x + 300, r.y + 300);
	await page.mouse.down();
	await page.mouse.move(r.x + 560, r.y + 370, { steps: 4 });
	await page.mouse.up();
	await until(async () => boxes(await slideXml()) === nb + 1);
	await page.keyboard.type('zed');
	await until(async () => (await slideXml()).includes('zed'));
	let xml = await slideXml();
	check(xml.includes('zed') && boxes(xml) === nb + 1, 'the dragged box did not take its text');
	for (const [i, sg] of original.entries()) check(sig(shapes(xml)[i] ?? '') === sg, `existing shape ${i} changed while the text box was armed`);

	// Enter and Space still place the default box.
	for (const [key, n] of [['Enter', nb + 2], ['Space', nb + 3]]) {
		await arm();
		await page.keyboard.press(key);
		await until(async () => boxes(await slideXml()) >= n);
		check(boxes(await slideXml()) === n, `${key} did not place the default text box`);
	}
	xml = await slideXml();
	for (const [i, sg] of original.entries()) check(sig(shapes(xml)[i] ?? '') === sg, `existing shape ${i} changed after Enter / Space placement`);
	// Catches: boxes placed by keyboard landing over the title, or the second one exactly over the first.
	const at = shapes(xml).filter((x) => x.includes('txBox="1"')).slice(-2).map((x) => (x.match(/<a:off [^>]*>/) ?? [''])[0]);
	const high = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').offsetHeight * 9525);
	const top = Number((at[0].match(/ y="(-?\d+)"/) ?? [])[1]);
	check(at.length === 2 && at[0] !== at[1], `the second box covers the first: ${at}`);
	check(top > high * 0.35 && top < high * 0.65, `the first box is not in the middle of the slide: ${at[0]} of ${high}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx textbox armed:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx textbox armed: typing before a box is placed touches no existing shape');
