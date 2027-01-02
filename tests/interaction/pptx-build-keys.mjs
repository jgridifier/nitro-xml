// SPDX-License-Identifier: MIT
/**
 * The keys and lines a deck is built with, on the built pptx-full demo (Chromium).
 * Run: node tests/interaction/pptx-build-keys.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+D after a moved copy putting the next one back at the small default offset; F4 doing nothing, or repeating
 * on the old selection; Ctrl+K going to the browser instead of the Link dialog, or the dialog not listing the slides; an
 * arrow drawn between two shapes showing no connection points, ending where the pointer was instead of on them, or saved
 * without `a:stCxn` / `a:endCxn`; the arrow staying behind when its shape is dragged, or the follow taking a second undo.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { inEl, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-build-keys-site');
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
// Wait for the state the next assertion reads (never a fixed sleep); on timeout the assertion reports the actual state.
const until = async (fn, ms = 8000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await new Promise((r) => setTimeout(r, 25));
	}
	return false;
};

try {
	let page = null;
	const openDemo = async () => {
		page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
		await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
		}, null, { timeout: 60_000 });
		// The demo is still opening its sample when the slide first paints: a press lands on the "Opening..." veil
		// (`div.drop`) until the open is finished (the document name is set last).
		await page.waitForFunction(() => {
			const veil = document.querySelector('.over');
			const name = document.querySelector('[data-doc]');
			return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0) && !!name && name.textContent === 'deck.pptx';
		}, null, { timeout: 60_000 });
		await until(() => inEl(page, 'pptx', (el, sr) => sr.querySelectorAll('[data-element-id]').length >= 1));
	};
	await openDemo();

	const slide = () =>
		inEl(page, 'pptx', (el, sr) => {
			const s = sr.querySelector('[aria-roledescription=slide]');
			const r = s.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height, k: r.width / s.offsetWidth };
		});
	const slideXml = async () => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))))['ppt/slides/slide1.xml']().toString('utf8');
	const cmd = (id) => page.evaluate((c) => document.querySelector('nitro-pptx').shellAction('cmd', c), id);
	/** The saved shapes whose XML has `pick`: frame in slide px and the XML. */
	const shapes = async (pick) =>
		(await slideXml())
			.split(/(?=<p:(?:sp|cxnSp)>)/)
			.filter((sp) => sp.includes(pick))
			.map((sp) => {
				const m = /<a:off x="(-?\d+)" y="(-?\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"/.exec(sp);
				return { x: +m[1] / EMU, y: +m[2] / EMU, w: +m[3] / EMU, h: +m[4] / EMU, xml: sp };
			});
	const near = (a, b, tol = 1.5) => Math.abs(a - b) <= tol;
	const r = await slide();
	const at = (x, y) => ({ x: r.x + x * r.k, y: r.y + y * r.k });
	const drag = async (from, to, during) => {
		await page.mouse.move(from.x, from.y);
		await page.mouse.down();
		await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 3 });
		await page.mouse.move(to.x, to.y, { steps: 3 });
		if (during) await during();
		await page.mouse.up();
	};
	const PENTAGON = 'prst="pentagon"';
	const rect = (x, y) => cmd(`insert.shape=${JSON.stringify({ shapeType: 'pentagon', x, y, width: 80, height: 60 })}`);

	// ---- Ctrl+D: the copy is moved, and the next one lands the same distance on ----
	await rect(100, 100);
	check(await until(async () => (await shapes(PENTAGON)).length === 1), 'insert.shape placed no shape');
	await page.mouse.click(at(140, 130).x, at(140, 130).y);
	await page.keyboard.press('Control+d');
	await until(async () => (await shapes(PENTAGON)).length === 2);
	const copy = (await shapes(PENTAGON))[1];
	await drag(at(copy.x + 40, copy.y + 30), at(copy.x + 190, copy.y + 30));
	check(await until(async () => (await shapes(PENTAGON))[1].x > copy.x + 100), 'the copy did not move');
	await page.keyboard.press('Control+d');
	await until(async () => (await shapes(PENTAGON)).length === 3);
	const [one, two, three] = await shapes(PENTAGON);
	check(!!three && near(three.x - two.x, two.x - one.x) && near(three.y - two.y, two.y - one.y), `the third shape is not one more step on: ${JSON.stringify([one, two, three].map((s) => s && [s.x, s.y]))}`);

	// ---- F4: the fill goes on the shape selected now ----
	await cmd('home.shape-fill=00B050');
	await until(async () => (await shapes(PENTAGON)).some((s) => s.xml.includes('00B050')));
	await page.mouse.click(at(one.x + 40, one.y + 30).x, at(one.x + 40, one.y + 30).y);
	await page.keyboard.press('F4');
	check(await until(async () => (await shapes(PENTAGON))[0].xml.includes('00B050')), 'F4 did not repeat the fill on the newly selected shape');
	check(!(await shapes(PENTAGON))[1].xml.includes('00B050'), 'F4 filled a shape that was not selected');

	// ---- Ctrl+K: the Link dialog, with the slides of the deck ----
	await page.keyboard.press('Control+k');
	await page.getByTestId('link-to').waitFor({ state: 'visible', timeout: 5000 });
	check(await until(async () => (await page.getByTestId('link-to').locator('option').count()) > 5), 'the Link dialog does not list the slides');
	await page.keyboard.press('Escape');

	// ---- An arrow from the right of one shape to the left of another ----
	for (const x of [100, 500]) await cmd(`insert.shape=${JSON.stringify({ shapeType: 'plaque', x, y: 400, width: 100, height: 60 })}`);
	const PLAQUE = 'prst="plaque"';
	await until(async () => (await shapes(PLAQUE)).length === 2);
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	await page.getByRole('button', { name: 'Shapes', exact: true }).click();
	await page.getByTestId('shape-item-arrow').click();
	let dots = 0;
	await drag(at(203, 428), at(496, 433), async () => {
		dots = await page.getByTestId('connection-points').locator('i').count();
	});
	check(dots === 4, `${dots} connection points show while drawing over a shape, want 4`);
	const LINE = 'prst="straightConnector1"';
	check(await until(async () => (await shapes(LINE)).length === 1), 'no arrow was drawn');
	const arrow = (await shapes(LINE))[0];
	check(near(arrow.x, 200) && near(arrow.y, 430) && near(arrow.w, 300) && arrow.h < 1, `the arrow is not on the connection points: ${JSON.stringify([arrow.x, arrow.y, arrow.w, arrow.h])}`);
	const ids = (await shapes(PLAQUE)).map((s) => /<p:cNvPr id="(\d+)"/.exec(s.xml)[1]);
	check(arrow.xml.includes(`<a:stCxn id="${ids[0]}" idx="3"/><a:endCxn id="${ids[1]}" idx="1"/>`), `the arrow is not saved as attached to ${ids}: ${/<p:cNvCxnSpPr.*?<p:nvPr/.exec(arrow.xml)}`);

	// The second shape is dragged down: the arrow's end goes along, and one Ctrl+Z takes both back.
	await drag(at(550, 430), at(550, 530));
	check(
		await until(async () => {
			const [line] = await shapes(LINE);
			const to = (await shapes(PLAQUE))[1];
			return to.y > 450 && near(line.y, 430) && near(line.y + line.h, to.y + 30) && near(line.x + line.w, to.x);
		}),
		`the arrow did not follow its shape: ${JSON.stringify((await shapes(LINE)).map((s) => [s.x, s.y, s.w, s.h]))}`,
	);
	await page.keyboard.press('Control+z');
	check(
		await until(async () => near((await shapes(PLAQUE))[1].y, 400) && (await shapes(LINE))[0].h < 1),
		'one Ctrl+Z did not put back both the shape and the arrow',
	);
} catch (e) {
	// Report what failed before the throw too: the earlier checks say how far the run got.
	failures.push(`the run threw: ${(e && e.message) || e}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx build keys:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx build keys: Ctrl+D spacing, F4, Ctrl+K, and an arrow that attaches to two shapes and follows');
