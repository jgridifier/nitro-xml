// SPDX-License-Identifier: MIT
/**
 * DOCX caret only while the document has focus, on the built docx-full demo (Chromium), #1071.
 * Run: bun tests/interaction/docx-caret-focus.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * Writes shots of the unfocused load and the focused state at 1280x800 and 1440x900 to out/docx-caret-focus-shots.
 *
 * Catches: the editor drawing its caret on load before anyone clicked in or tabbed to the document, and a
 * re-layout while focus is elsewhere bringing the caret back. Negative control: a click in the document still
 * shows the caret on the clicked line.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-caret-focus-site');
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
const SHOTS = join(HERE, 'out/docx-caret-focus-shots');
mkdirSync(SHOTS, { recursive: true });

// Whether the caret bar is drawn: shown, with a height, inside the viewer.
const caretShown = () => {
	const bar = document.querySelector('nitro-docx')?.shadowRoot?.querySelector('.nxc');
	if (!bar) return false;
	const r = bar.getBoundingClientRect();
	return getComputedStyle(bar).display !== 'none' && r.height > 0;
};
// The same check negated, self-contained: page.evaluate serialises a function, so it cannot call caretShown.
const caretHidden = () => {
	const bar = document.querySelector('nitro-docx')?.shadowRoot?.querySelector('.nxc');
	if (!bar) return true;
	const r = bar.getBoundingClientRect();
	return !(getComputedStyle(bar).display !== 'none' && r.height > 0);
};

try {
	for (const [width, height] of [[1280, 800], [1440, 900]]) {
		const context = await browser.newContext({ viewport: { width, height } });
		const page = await context.newPage();
		const until = async (pred, what) => {
			const end = Date.now() + 20_000;
			while (Date.now() < end) {
				if (await page.evaluate(pred)) return true;
				await page.waitForTimeout(25);
			}
			failures.push(`${width}x${height}: timed out waiting for ${what}`);
			return false;
		};
		await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-docx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line') && e.shadowRoot.querySelector('.nxc');
		}, null, { timeout: 60_000 });
		// Let the load settle (progressive pages, fonts, layout) before judging the unfocused state.
		await page.waitForTimeout(1500);
		const focusedOnLoad = await page.evaluate(() => !!document.querySelector('nitro-docx').shadowRoot.activeElement);
		check(!focusedOnLoad, `${width}x${height}: the demo focused the editor on load, so the unfocused case is not tested`);
		check(!(await page.evaluate(caretShown)), `${width}x${height}: a caret is drawn on load while the editor has no focus`);
		await page.screenshot({ path: join(SHOTS, `${width}x${height}-load.png`) });

		// Click into the first line: the caret shows there.
		const pt = await page.evaluate(() => {
			const line = document.querySelector('nitro-docx').shadowRoot.querySelector('.dve-print-line');
			const r = line.getBoundingClientRect();
			return { x: r.x + Math.min(40, r.width / 2), y: r.y + r.height / 2 };
		});
		await page.mouse.click(pt.x, pt.y);
		if (await until(caretShown, 'the caret to show after a click in the document')) {
			const at = await page.evaluate(() => {
				const r = document.querySelector('nitro-docx').shadowRoot.querySelector('.nxc').getBoundingClientRect();
				return { x: r.x, top: r.top, bottom: r.bottom };
			});
			check(at.top <= pt.y && at.bottom >= pt.y, `${width}x${height}: the caret is not on the clicked line (${JSON.stringify(at)} vs ${JSON.stringify(pt)})`);
		}
		await page.screenshot({ path: join(SHOTS, `${width}x${height}-focused.png`) });

		// Focus leaves the document: the caret goes away, and a re-layout (resize) does not bring it back.
		await page.evaluate(() => {
			const b = document.createElement('button');
			b.id = 'nx-focus-sink';
			b.textContent = 'sink';
			document.body.appendChild(b);
			b.focus();
		});
		await until(caretHidden, 'the caret to hide after focus left the document');
		await page.setViewportSize({ width: width - 40, height });
		await page.waitForTimeout(400);
		check(!(await page.evaluate(caretShown)), `${width}x${height}: a re-layout while unfocused drew the caret again`);

		// Negative control: clicking back into the document shows the caret again.
		await page.mouse.click(pt.x, pt.y);
		await until(caretShown, 'the caret to show again when focus came back');
		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx caret focus:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx caret focus: no caret on load, caret on click, hidden on blur and after a re-layout');
