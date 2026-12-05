// SPDX-License-Identifier: MIT
/**
 * PowerPoint Select All / Group / Ungroup shortcuts on the built pptx-full demo (Chromium), #713.
 * Run: node tests/interaction/pptx-shortcuts-select-group.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+A (Select All) and Ctrl+G (Group) doing nothing in the pptx editor, from
 * canvas focus and from ribbon focus, because the pptx chrome table only carried the shared
 * Office keys and ribbon keydowns never reached the shell handler; Ctrl+Shift+G (Ungroup)
 * missing the same way. Also catches Ctrl+A in the ribbon search box selecting shapes
 * instead of keeping its native text meaning.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-shortcuts-select-group-site');
const SHOTS = process.env.PPTX_SHORTCUTS_SHOTS || '';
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
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });

	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });

	await until(() =>
		page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]').length >= 3),
	);

	const shot = async (name) => {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		await page.screenshot({ path: join(SHOTS, name) });
	};
	// Slide 1 of the sample deck has three top-level shapes: the "Nitro XML" title
	// centred at ~41% of the slide height, the subtitle at ~59%, and a thin rule.
	// Selected shapes carry a `.pptx-sel` outline in the shadow DOM.
	const slideRect = () =>
		page.evaluate(() => {
			const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]');
			const r = s.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		});
	const selCount = () =>
		page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length);
	const savedXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const entries = zipEntries(bytes);
		const out = {};
		for (const [name, read] of Object.entries(entries)) {
			if (/^ppt\/slides\/slide\d+\.xml$/.test(name)) out[name] = read().toString('utf8');
		}
		return out;
	};
	const groupBody = (xml) => {
		const m = xml['ppt/slides/slide1.xml'].match(/<p:grpSp>([\s\S]*?)<\/p:grpSp>/);
		return m ? m[1] : null;
	};

	// Ctrl+A from canvas focus selects all three shapes on slide 1.
	const r = await slideRect();
	await page.mouse.click(r.x + r.w * 0.03, r.y + r.h * 0.9);
	await until(() => page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.activeElement || document.querySelector('nitro-pptx').matches(':focus-within')));
	await page.keyboard.press('Control+a');
	await until(async () => (await selCount()) === 3);
	await shot('after-ctrl-a-canvas.png');
	check((await selCount()) === 3, `Ctrl+A from canvas focus selected ${await selCount()} shapes, expected 3`);

	// Clicking empty background clears the selection again.
	await page.mouse.click(r.x + r.w * 0.03, r.y + r.h * 0.9);
	await until(async () => (await selCount()) === 0);
	check((await selCount()) === 0, `background click left ${await selCount()} shapes selected, expected 0`);

	// Ctrl+A in the ribbon search box keeps its native meaning: no shapes selected.
	await page.evaluate(() => document.querySelector('.srch input').focus());
	await page.keyboard.press('Control+a');
	// No observable change is expected, so wait for a worker round trip queued behind the key event.
	await page.evaluate(() => document.querySelector('nitro-pptx').shellAction('ui', ''));
	check((await selCount()) === 0, `Ctrl+A in the ribbon search box selected ${await selCount()} shapes, expected 0`);

	// Ctrl+A from ribbon focus (Home tab) selects all three shapes.
	await page.evaluate(() => document.querySelector('[role=tab][data-t="Home"]').focus());
	await page.keyboard.press('Control+a');
	await until(async () => (await selCount()) === 3);
	await shot('after-ctrl-a-ribbon.png');
	check((await selCount()) === 3, `Ctrl+A from ribbon focus selected ${await selCount()} shapes, expected 3`);

	// Ctrl+G groups exactly two selected shapes (title + Shift-clicked subtitle).
	await page.mouse.click(r.x + r.w * 0.5, r.y + r.h * 0.41);
	await until(async () => (await selCount()) === 1);
	check((await selCount()) === 1, `clicking the title selected ${await selCount()} shapes, expected 1`);
	// page.mouse.click ignores a `modifiers` option, so hold Shift on the keyboard instead.
	await page.keyboard.down('Shift');
	await page.mouse.click(r.x + r.w * 0.5, r.y + r.h * 0.59);
	await page.keyboard.up('Shift');
	await until(async () => (await selCount()) === 2);
	check((await selCount()) === 2, `Shift-clicking the subtitle selected ${await selCount()} shapes, expected 2`);
	await page.keyboard.press('Control+g');
	await until(async () => groupBody(await savedXml()) !== null);
	await shot('after-ctrl-g.png');
	let xml = await savedXml();
	let grp = groupBody(xml);
	check(grp !== null, 'Ctrl+G did not group the two selected shapes (no <p:grpSp> in saved slide1.xml)');
	check(grp !== null && grp.includes('Nitro XML') && grp.includes('Open Office files in the browser'), 'Ctrl+G group does not contain both selected shapes');

	// Ctrl+Shift+G ungroups again.
	await page.keyboard.press('Control+Shift+g');
	await until(async () => groupBody(await savedXml()) === null);
	xml = await savedXml();
	check(groupBody(xml) === null, 'Ctrl+Shift+G did not ungroup (saved slide1.xml still has <p:grpSp>)');
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx shortcuts select/group:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx shortcuts select/group: Ctrl+A selects all from canvas and ribbon focus (not in the search box), Ctrl+G groups two selected shapes, Ctrl+Shift+G ungroups');
