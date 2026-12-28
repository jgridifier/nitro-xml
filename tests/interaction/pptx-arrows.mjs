// SPDX-License-Identifier: MIT
/**
 * PowerPoint arrows on the built pptx-full demo (Chromium), part of #1267.
 * Run: node tests/interaction/pptx-arrows.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: the Shapes gallery's Lines row missing Arrow and Double Arrow or listing them out of PowerPoint's order; an
 * Arrow dragged onto the slide that saves without its triangle tail end, or with the head at the wrong end; a Double Arrow
 * missing one head; the heads saved but not painted, or painted at the wrong end of the stroke (the head is the marker on
 * the stroke's end, so its pixels must sit at the release point of the drag, and at both ends for a Double Arrow); Shift
 * ignored while drawing an arrow; Shape Outline > Arrows changing a head by more than one undo step, dropping the size the
 * arrow was inserted with, or not saving; a saved deck that loses its heads when it is opened again.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { clipPng, inEl, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-arrows-site');
const SHOTS = process.env.PPTX_ARROWS_SHOTS || '';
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
	const saveBytes = async () => Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const slideXml = async () => zipEntries(await saveBytes())['ppt/slides/slide1.xml']().toString('utf8');
	/** The saved straight connectors (the Arrow and Double Arrow presets): frame, flips and each end's a:headEnd / a:tailEnd. */
	const savedArrows = async () =>
		(await slideXml())
			// PowerPoint writes a line as a connector.
			.split(/<p:(?:sp|cxnSp)>/)
			.filter((sp) => sp.includes('prst="straightConnector1"'))
			.map((sp) => {
				const m = /<a:xfrm([^>]*)><a:off x="(-?\d+)" y="(-?\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"/.exec(sp);
				return {
					x: m && +m[2] / EMU,
					y: m && +m[3] / EMU,
					w: m && +m[4] / EMU,
					h: m && +m[5] / EMU,
					flipH: !!m && /flipH="1"/.test(m[1]),
					flipV: !!m && /flipV="1"/.test(m[1]),
					head: (/<a:headEnd[^>]*\/>/.exec(sp) || [null])[0],
					tail: (/<a:tailEnd[^>]*\/>/.exec(sp) || [null])[0],
					lnOrder: /<a:ln[ >].*<a:solidFill>.*<a:headEnd.*<a:tailEnd|<a:ln[ >].*<a:solidFill>.*<a:tailEnd/s.test(sp),
				};
			});
	const near = (a, b, tol = 3) => Math.abs(a - b) <= tol;
	const shot = async (name) => {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		await page.screenshot({ path: join(SHOTS, name) });
	};
	/** What the painter drew for each connector: which stroke ends carry a marker, and the marker's path and direction rule. */
	const paintedArrows = () =>
		inEl(page, 'pptx', (el, sr) =>
			[...sr.querySelectorAll('[data-pptx-kind=connector]')].map((c) => {
				const ln = c.querySelector('svg > line, svg > path');
				const marker = (attr) => {
					const ref = ln && ln.getAttribute(attr);
					const m = ref && /url\(#(.+)\)/.exec(ref);
					const def = m && [...c.querySelectorAll('marker')].find((x) => x.id === m[1]);
					return def ? { orient: def.getAttribute('orient'), d: def.querySelector('path') && def.querySelector('path').getAttribute('d'), fill: def.querySelector('path') && def.querySelector('path').getAttribute('fill') } : null;
				};
				const r = c.getBoundingClientRect();
				return { id: c.getAttribute('data-element-id'), stroke: ln && ln.getAttribute('stroke'), start: marker('marker-start'), end: marker('marker-end'), rect: { x: r.x, y: r.y, w: r.width, h: r.height } };
			}),
		);
	/** An inserted line's outline colour (Office's default line: accent 1 darkened 50%), #2F528F. */
	const LINE = [0x2f, 0x52, 0x8f];
	/** Share of the pixels in `clip` painted in the line's colour: the stroke and the heads, whatever the slide shows behind. */
	const inkShare = async (clip) => {
		const png = await clipPng(page, clip);
		let ink = 0;
		for (let i = 0; i < png.data.length; i += 4) {
			const d = Math.abs(png.data[i] - LINE[0]) + Math.abs(png.data[i + 1] - LINE[1]) + Math.abs(png.data[i + 2] - LINE[2]);
			if (d < 60) ink++;
		}
		return ink / (png.width * png.height);
	};
	/**
	 * Ink in a small window beside the stroke near its end `tip` (the line runs from `from` to `tip`): a head is wider than
	 * the stroke and fills it, a bare stroke end leaves it empty. The lines here are 6 pt (8 px) wide so the head is large
	 * enough to read from pixels; the window sits 6 px back from the tip and 9 px off the stroke's centre line.
	 */
	const inkBesideEnd = (tip, from) => {
		const len = Math.hypot(from.x - tip.x, from.y - tip.y);
		const ux = (from.x - tip.x) / len; // along the stroke, from the tip back
		const uy = (from.y - tip.y) / len;
		const cx = tip.x + ux * 6 * r.k - uy * 9 * r.k;
		const cy = tip.y + uy * 6 * r.k + ux * 9 * r.k;
		return inkShare({ x: Math.round(cx - 2), y: Math.round(cy - 2), width: 4, height: 4 });
	};
	/** Thicken the selected line to 6 pt so its heads can be told from the stroke by pixels. */
	const thicken = () => page.evaluate(() => document.querySelector('nitro-pptx').shellAction('cmd', 'home.shape-outline=weight:6'));
	const insertWith = async (tile, from, to, shift = false) => {
		await page.getByRole('tab', { name: 'Insert', exact: true }).click();
		await page.getByRole('button', { name: 'Shapes', exact: true }).click();
		await page.getByTestId(`shape-item-${tile}`).click();
		if (shift) await page.keyboard.down('Shift');
		await page.mouse.move(from.x, from.y);
		await page.mouse.down();
		await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 3 });
		await page.mouse.move(to.x, to.y, { steps: 3 });
		await page.mouse.up();
		if (shift) await page.keyboard.up('Shift');
	};

	// ---- The Lines row: Line, Arrow, Double Arrow, in PowerPoint's order ----
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	await page.getByRole('button', { name: 'Shapes', exact: true }).click();
	await page.getByTestId('shape-gallery').waitFor({ state: 'visible' });
	const row = await page.evaluate(() => [...document.querySelectorAll('[data-testid=shape-gallery] [data-cat=Lines] button.sgi')].map((b) => b.getAttribute('aria-label')));
	check(row.join() === 'Line,Arrow,Double Arrow', `the Lines row is ${JSON.stringify(row)}, want Line, Arrow, Double Arrow`);
	await page.keyboard.press('Escape');

	// ---- Arrow: press at one end, release at the other ----
	const r = await slide();
	const at = (fx, fy) => ({ x: r.x + fx * r.w, y: r.y + fy * r.h });
	const a = at(0.1, 0.66);
	const b = at(0.4, 0.92);
	await insertWith('arrow', a, b);
	check(await until(async () => (await savedArrows()).length === 1), 'Insert > Shape > Arrow placed no straight connector');
	let arrows = await savedArrows();
	const arrow = arrows[0];
	const TRI = '<a:tailEnd type="triangle" w="med" len="med"/>';
	if (arrow) {
		check(arrow.tail === TRI, `the Arrow's tail end is ${arrow.tail}, want ${TRI}`);
		check(arrow.head === null, `the Arrow has a head at its start: ${arrow.head}`);
		check(arrow.lnOrder, 'the arrowhead is written before the outline colour inside a:ln');
		check(near(arrow.x, (a.x - r.x) / r.k) && near(arrow.y, (a.y - r.y) / r.k) && near(arrow.w, (b.x - a.x) / r.k) && near(arrow.h, (b.y - a.y) / r.k) && !arrow.flipH && !arrow.flipV, `the Arrow is not where it was dragged: ${JSON.stringify(arrow)}`);
	}
	await until(async () => (await paintedArrows()).length === 1);
	let painted = await paintedArrows();
	const p0 = painted[0];
	check(!!p0 && !!p0.end && !p0.start, `the Arrow paints ${JSON.stringify(p0)}: want a marker on its end only`);
	if (p0 && p0.end) {
		check(p0.end.orient === 'auto-start-reverse', `the head's direction rule is ${p0.end.orient}`);
		check(p0.end.d === 'M0 0 L10 5 L0 10 Z' && p0.end.fill === p0.stroke, `the head is not a filled triangle in the stroke colour: ${JSON.stringify(p0.end)} stroke ${p0.stroke}`);
	}
	// Pixels: the triangle is solid ink beside the stroke at the release point; the press point (no head) has none.
	await thicken();
	check(await until(async () => (await inkBesideEnd(b, a)) > 0.5), `the head is not painted at the release point: ink ${(await inkBesideEnd(b, a)).toFixed(3)}`);
	const startInk = await inkBesideEnd(a, b);
	check(startInk < 0.1, `the Arrow's press point carries a head: ink ${startInk.toFixed(3)} beside the stroke there`);
	await shot('arrow-inserted.png');

	// ---- Double Arrow: a head at both ends ----
	const c = at(0.52, 0.66);
	const d = at(0.9, 0.9);
	await insertWith('doubleArrow', c, d);
	check(await until(async () => (await savedArrows()).length === 2), 'Insert > Shape > Double Arrow placed no second connector');
	arrows = await savedArrows();
	const dbl = arrows.find((x) => x.head);
	check(!!dbl && dbl.head === '<a:headEnd type="triangle" w="med" len="med"/>' && dbl.tail === TRI, `the Double Arrow ends are ${JSON.stringify(dbl && [dbl.head, dbl.tail])}`);
	await until(async () => (await paintedArrows()).length === 2);
	painted = await paintedArrows();
	check(painted.filter((p) => p.start && p.end).length === 1 && painted.filter((p) => !p.start && p.end).length === 1, `painted ends: ${JSON.stringify(painted.map((p) => [!!p.start, !!p.end]))}`);
	await thicken();
	check(
		await until(async () => (await inkBesideEnd(c, d)) > 0.5 && (await inkBesideEnd(d, c)) > 0.5),
		`the Double Arrow is not headed at both ends: ink ${(await inkBesideEnd(c, d)).toFixed(3)} at the press point, ${(await inkBesideEnd(d, c)).toFixed(3)} at the release point`,
	);
	await shot('double-arrow-inserted.png');

	// ---- Shift: an arrow drawn slightly off the horizontal snaps to it ----
	const e = at(0.12, 0.45);
	const f = at(0.34, 0.45 + 0.02);
	await insertWith('arrow', e, f, true);
	check(await until(async () => (await savedArrows()).length === 3), 'the Shift-drawn Arrow placed nothing');
	arrows = await savedArrows();
	const flat = arrows.find((x) => x.h === 0);
	check(!!flat && flat.tail === TRI && near(flat.w, (f.x - e.x) / r.k, 3), `Shift while drawing an Arrow did not make a level arrow: ${JSON.stringify(arrows.map((x) => [Math.round(x.w), Math.round(x.h)]))}`);

	// ---- Shape Outline > Arrows: End Arrow type to Stealth is one undo step and keeps the inserted size ----
	// Select the first Arrow by its stroke (the Shift one and the Double Arrow are elsewhere).
	await page.mouse.click((a.x + b.x) / 2, (a.y + b.y) / 2);
	// The selection is the arrow's two end handles on the stroke just clicked.
	const selected = () =>
		inEl(page, 'pptx', (el, sr) => {
			const box = sr.querySelector('.pptx-sel');
			const hs = [...sr.querySelectorAll('.pptx-sel [data-handle]')].map((h) => h.getBoundingClientRect());
			return { boxes: sr.querySelectorAll('.pptx-sel').length, handles: hs.length, x: box ? (hs[0].x + hs[1].x) / 2 : null, y: box ? (hs[0].y + hs[1].y) / 2 : null };
		});
	check(
		await until(async () => {
			const s = await selected();
			return s.boxes === 1 && s.handles === 2 && near(s.x, (a.x + b.x) / 2, 12) && near(s.y, (a.y + b.y) / 2, 12);
		}),
		`clicking the Arrow's stroke did not select it: ${JSON.stringify(await selected())}`,
	);
	await page.getByRole('tab', { name: 'Home', exact: true }).click();
	const pickArrow = async (id) => {
		await page.getByTestId('ribbon-command-home.shape-outline-options').click();
		await page.getByTestId('color-arrows').click();
		await page.getByTestId(`ribbon-command-home.shape-outline=arrows:${id}`).click();
	};
	await pickArrow('tail.type=stealth');
	const STEALTH = '<a:tailEnd type="stealth" w="med" len="med"/>';
	check(await until(async () => (await savedArrows()).some((x) => x.tail === STEALTH)), `End Arrow > Stealth did not save ${STEALTH}: ${JSON.stringify((await savedArrows()).map((x) => x.tail))}`);
	check(
		await until(async () => (await paintedArrows()).some((p) => p.end && p.end.d === 'M0 0 L10 5 L0 10 L3 5 Z')),
		`the stealth head is not painted: ${JSON.stringify((await paintedArrows()).map((p) => p.end && p.end.d))}`,
	);
	await pickArrow('head.type=oval');
	check(await until(async () => (await savedArrows()).some((x) => x.head === '<a:headEnd type="oval"/>' && x.tail === STEALTH)), 'Begin Arrow > Oval did not save a:headEnd type="oval"');
	await shot('arrow-formatted.png');
	// One Ctrl+Z takes back the Begin Arrow pick only; the next takes back the End Arrow pick, not the insert.
	await page.keyboard.press('Control+z');
	check(await until(async () => (await savedArrows()).filter((x) => x.head === '<a:headEnd type="oval"/>').length === 0), 'one Ctrl+Z did not undo the Begin Arrow pick');
	check((await savedArrows()).some((x) => x.tail === STEALTH), 'the first Ctrl+Z also undid the End Arrow pick (the picks took more than one step each, or were merged)');
	await page.keyboard.press('Control+z');
	check(await until(async () => (await savedArrows()).every((x) => x.tail === TRI)), 'the second Ctrl+Z did not restore the triangle tail end');
	check((await savedArrows()).length === 3, 'undoing an arrowhead pick removed an arrow');
	// Pick again so the saved deck below carries a changed head, then save and reopen.
	await pickArrow('tail.type=diamond');
	const DIAMOND = '<a:tailEnd type="diamond" w="med" len="med"/>';
	check(await until(async () => (await savedArrows()).some((x) => x.tail === DIAMOND)), 'End Arrow > Diamond did not save');

	// ---- Save and reopen: the saved heads paint again ----
	const saved = await saveBytes();
	const savedSummary = (await savedArrows()).map((x) => [x.head, x.tail]);
	await page.close();
	await openDemo();
	await page.locator('#app input[type=file]').setInputFiles({ name: 'arrows.pptx', mimeType: 'application/vnd.openxmlformats-officedocument.presentationml.presentation', buffer: saved });
	check(await until(async () => (await paintedArrows()).length === 3, 20_000), `the saved deck did not reopen with its three arrows painted: ${(await paintedArrows()).length}`);
	painted = await paintedArrows();
	const kinds = painted.map((p) => `${p.start ? p.start.d : '-'}|${p.end ? p.end.d : '-'}`).sort();
	const want = ['M0 0 L10 5 L0 10 Z|M0 0 L10 5 L0 10 Z', '-|M0 0 L10 5 L0 10 Z', '-|M5 0 L10 5 L5 10 L0 5 Z'].sort();
	check(kinds.join('\n') === want.join('\n'), `the reopened deck paints heads ${JSON.stringify(kinds)}, want ${JSON.stringify(want)} (saved ends ${JSON.stringify(savedSummary)})`);
	await shot('arrows-reopened.png');
} catch (e) {
	// Report what failed before the throw too: the earlier checks say how far the run got.
	failures.push(`the run threw: ${(e && e.message) || e}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx arrows:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx arrows: Lines row, Arrow and Double Arrow insert by drag with their heads saved and painted at the right ends, Shift snaps, Arrows menu is one undo step, saved heads reopen');
