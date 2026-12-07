// SPDX-License-Identifier: MIT
/**
 * PowerPoint Insert > Text Box and Insert > Shape on the built pptx-full demo (Chromium), #602.
 * Run: node tests/interaction/pptx-insert.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Insert > Text Box leaving no caret (typed text lost, empty shape saved); Insert > Shape
 * dropping a fixed blue rectangle with no gallery, no chosen preset and no click/drag placement.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-insert-site');
const SHOTS = process.env.PPTX_INSERT_SHOTS || '';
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
await new Promise((r) => server.listen(Number(process.env.PPTX_INSERT_PORT || 0), '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
// Wait for the state the next assertion reads (never a fixed sleep); on timeout the assertion reports the actual state.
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
	await until(() =>
		page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]').length >= 1),
	);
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
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	const r = await slideRect();

	// Catches #1047: armed placement routing letters into the existing title/subtitle.
	const original = await slideXml();
	const shapeTexts = (xml) => new Map((xml.match(/<p:sp>[\s\S]*?<\/p:sp>/g) || []).map((shape) => [
		/<p:cNvPr id="(\d+)"/.exec(shape)?.[1],
		[...shape.matchAll(/<a:t>([\s\S]*?)<\/a:t>/g)].map((m) => m[1]).join(''),
	]));
	const originalShapes = shapeTexts(original);
	const unchanged = async (label) => {
		const saved = await slideXml();
		for (const [id, text] of originalShapes) check(shapeTexts(saved).get(id) === text, `${label}: existing shape ${id} text changed in saved slide1.xml`);
		check(saved.includes('<a:t>Nitro XML</a:t>'), `${label}: saved slide-1 title changed`);
	};
	await page.getByRole('button', { name: 'Text Box', exact: true }).click();
	await page.keyboard.type('Box', { delay: 30 });
	const cdp = await page.context().newCDPSession(page);
	await cdp.send('Input.insertText', { text: 'Mobile' });
	await cdp.send('Input.imeSetComposition', { text: '文', selectionStart: 1, selectionEnd: 1 });
	await cdp.send('Input.insertText', { text: '文' });
	await unchanged('typing before placement');
	check((await slideXml()).split('<p:sp>').length === original.split('<p:sp>').length, 'letters unexpectedly placed a box');
	await page.keyboard.press('Escape');
	check(await page.evaluate(() => !document.querySelector('nitro-pptx').dataset.placing), 'Escape did not disarm placement');
	await unchanged('cancelled placement');

	// The original repro includes Space, the documented default-placement shortcut.
	await page.getByRole('button', { name: 'Text Box', exact: true }).click();
	await page.keyboard.type('Box text', { delay: 30 });
	check(await until(async () => [...shapeTexts(await slideXml())].some(([id, text]) => !originalShapes.has(id) && text === 'text')), 'Space did not place a box and enter typing');
	await unchanged('Space placement');
	await shot('armed-text-box-typing.png');

	// Hold insertion in flight: fast keys must not escape to the previous selection.
	await page.evaluate(() => {
		const e = document.querySelector('nitro-pptx');
		const apply = e._d.applyEdit.bind(e._d);
		e._d.applyEdit = async (spec) => {
			if (JSON.parse(spec).command === 'insert.text-box') {
				e._d.applyEdit = apply;
				await new Promise((resolve) => { window.releasePlacement = resolve; });
			}
			return apply(spec);
		};
	});
	await page.getByRole('button', { name: 'Text Box', exact: true }).click();
	await page.keyboard.press('Enter');
	await page.waitForFunction(() => !!window.releasePlacement);
	const beforePendingKeys = shapeTexts(await slideXml());
	await page.keyboard.type('Pending');
	for (const [id, text] of beforePendingKeys) check(shapeTexts(await slideXml()).get(id) === text, `pending placement edited shape ${id}`);
	await page.evaluate(() => window.releasePlacement());
	await page.waitForFunction(() => !document.querySelector('nitro-pptx').dataset.placing);
	await page.keyboard.type('Placed');
	check(await until(async () => (await slideXml()).includes('Placed')), 'Enter placement did not enter typing');
	await unchanged('Enter placement');

	// Text Box: drag a box, type straight away, no click in between.
	await page.getByRole('button', { name: 'Text Box', exact: true }).click();
	await page.mouse.move(r.x + 300, r.y + 120);
	await page.mouse.down();
	await page.mouse.move(r.x + 560, r.y + 190, { steps: 4 });
	await page.mouse.up();
	await until(async () => (await slideXml()).includes('txBox="1"'));
	await page.keyboard.type('Box text', { delay: 30 });
	await until(async () => (await slideXml()).includes('Box text'));
	await shot('text-box-typing.png');
	let xml = await slideXml();
	check(xml.includes('Box text'), 'text typed right after Insert > Text Box is not in the saved slide');
	const tb = xml.split('<p:sp>').find((s) => s.includes('Box text')) || '';
	check(/txBox="1"/.test(tb), 'the typed shape is not a text box (txBox)');
	const m = /<a:off x="(\d+)" y="(\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"/.exec(tb);
	if (m) {
		const [x, y, w, h] = m.slice(1).map((v) => (+v / EMU) * 1);
		const near = (a, b) => Math.abs(a - b) <= 3;
		check(near(x, 300 / r.k) && near(y, 120 / r.k) && near(w, 260 / r.k) && near(h, 70 / r.k), `text box not placed where dragged: ${[x, y, w, h].map(Math.round)}`);
	} else check(false, 'text box has no xfrm');

	// Shape gallery: it lists the presets and Oval is placed by dragging.
	await page.getByRole('button', { name: 'Shape', exact: true }).click();
	const items = await page.getByRole('menuitem').allTextContents();
	await shot('shape-gallery.png');
	for (const want of ['Rectangle', 'Rounded Rectangle', 'Oval', 'Right Arrow']) check(items.includes(want), `shape gallery lacks ${want}: ${items}`);
	await page.getByRole('menuitem', { name: 'Oval', exact: true }).click();
	await page.mouse.move(r.x + 120, r.y + 300);
	await page.mouse.down();
	await page.mouse.move(r.x + 320, r.y + 400, { steps: 4 });
	await page.mouse.up();
	await until(async () => /prst="ellipse"/.test(await slideXml()));
	xml = await slideXml();
	check(/prst="ellipse"/.test(xml), 'Oval was not saved as an ellipse');

	// Rounded rectangle by a plain click: default size at the click, and a second insert gets its own id.
	await page.getByRole('button', { name: 'Shape', exact: true }).click();
	await page.getByRole('menuitem', { name: 'Rounded Rectangle', exact: true }).click();
	await page.mouse.click(r.x + 700, r.y + 300);
	await until(async () => (await slideXml()).includes('prst="roundRect"'));
	await shot('shapes-placed.png');
	xml = await slideXml();
	const rr = xml.split('<p:sp>').find((s) => s.includes('prst="roundRect"')) || '';
	const sz = /<a:ext cx="(\d+)" cy="(\d+)"/.exec(rr);
	check(!!sz && Math.round(+sz[1] / EMU) === 200 && Math.round(+sz[2] / EMU) === 120, `click did not drop the default 200x120 shape: ${sz && sz.slice(1)}`);
	const ids = [...xml.matchAll(/<p:cNvPr id="(\d+)"/g)].map((x) => x[1]);
	check(new Set(ids).size === ids.length, `duplicate shape ids on the slide: ${ids}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx insert:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx insert: text box types, shape gallery places by drag and click');
