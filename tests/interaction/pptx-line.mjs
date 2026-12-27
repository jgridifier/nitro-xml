// SPDX-License-Identifier: MIT
/**
 * PowerPoint lines on the built pptx-full demo (Chromium), #1246.
 * Run: node tests/interaction/pptx-line.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a Line (`prstGeom prst="line"`) painted as a filled box instead of a stroke; a line selected by clicking
 * the empty part of its frame, or not at all on its stroke; a box frame with eight handles and a rotate grip on a
 * line instead of its two end handles; an end-handle drag that needs more than one undo, loses the flips (the line
 * comes back on the old diagonal) or ignores Shift; Insert > Shape > Line sizing a box instead of running from the
 * press point to the release point; a horizontal (zero-height) line that does not paint; an existing deck's connector
 * painting as anything but a stroke in the main view and the thumbnail rail.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { clipPng, inEl, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-line-site');
const SHOTS = process.env.PPTX_LINE_SHOTS || '';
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
		// PPTX_LINE_CPU_SLOWDOWN=6 runs the page on a slow CPU, as a loaded CI runner does.
		if (process.env.PPTX_LINE_CPU_SLOWDOWN) {
			const cdp = await page.context().newCDPSession(page);
			await cdp.send('Emulation.setCPUThrottlingRate', { rate: Number(process.env.PPTX_LINE_CPU_SLOWDOWN) });
		}
		// The viewer's `error` events (a failed thumbnail paint is reported through one), kept for the failure message.
		await page.addInitScript(() => {
			window.__nxErrors = [];
			window.addEventListener('error', (e) => window.__nxErrors.push(String((e.detail && e.detail.message) || e.message || e.type)), true);
		});
		await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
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
	const slideXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
	};
	/** The saved Line shapes: frame in slide px, flips, whether the shape has a fill and the outline width. */
	const savedLines = async () =>
		(await slideXml())
			// PowerPoint writes a line as a connector.
			.split(/<p:(?:sp|cxnSp)>/)
			.filter((sp) => sp.includes('prst="line"'))
			.map((sp) => {
				const m = /<a:xfrm([^>]*)><a:off x="(-?\d+)" y="(-?\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"/.exec(sp);
				return {
					x: m && +m[2] / EMU,
					y: m && +m[3] / EMU,
					w: m && +m[4] / EMU,
					h: m && +m[5] / EMU,
					rot: m && (/rot="(-?\d+)"/.exec(m[1]) || [0, '0'])[1],
					flipH: !!m && /flipH="1"/.test(m[1]),
					flipV: !!m && /flipV="1"/.test(m[1]),
					noFill: /<p:spPr>.*?<a:noFill\/>.*?<a:ln[ >]/s.test(sp),
					solidFillBeforeLine: /<p:spPr>.*?<a:solidFill>.*?<a:ln[ >]/s.test(sp),
					lineW: (/<a:ln w="(\d+)"/.exec(sp) || [0, '0'])[1],
				};
			});
	const near = (a, b, tol = 3) => Math.abs(a - b) <= tol;
	const shot = async (name) => {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		await page.screenshot({ path: join(SHOTS, name) });
	};
	const selection = () =>
		inEl(page, 'pptx', (el, sr) => ({
			boxes: sr.querySelectorAll('.pptx-sel').length,
			handles: [...sr.querySelectorAll('.pptx-sel [data-handle]')].map((h) => h.getAttribute('data-handle')).sort(),
		}));
	const handleCentre = (name) =>
		inEl(
			page,
			'pptx',
			(el, sr, n) => {
				const h = sr.querySelector(`.pptx-sel [data-handle=${n}]`);
				if (!h) return null;
				const r = h.getBoundingClientRect();
				return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
			},
			name,
		);
	/** Painted connectors: the SVG stroke the painter drew, and whether the element has a box fill. */
	const paintedLines = () =>
		inEl(page, 'pptx', (el, sr) =>
			[...sr.querySelectorAll('[data-pptx-kind=connector]')].map((c) => {
				// The stroke is a direct child of the SVG; an arrowhead's path sits inside a marker in <defs>.
				const ln = c.querySelector('svg > line, svg > path');
				const r = c.getBoundingClientRect();
				return {
					id: c.getAttribute('data-element-id'),
					tag: ln && ln.tagName,
					x1: ln && ln.getAttribute('x1'),
					y1: ln && ln.getAttribute('y1'),
					x2: ln && ln.getAttribute('x2'),
					y2: ln && ln.getAttribute('y2'),
					stroke: ln && ln.getAttribute('stroke'),
					background: getComputedStyle(c).backgroundColor,
					rect: { x: r.x, y: r.y, w: r.width, h: r.height },
				};
			}),
		);
	/** Share of the pixels in `clip` that differ from the slide's background colour, read from a spot nothing is drawn on. */
	let background = null;
	const inkShare = async (clip) => {
		if (!background) {
			const empty = at(0.03, 0.97);
			const px = await clipPng(page, { x: Math.round(empty.x), y: Math.round(empty.y), width: 1, height: 1 });
			background = [px.data[0], px.data[1], px.data[2]];
		}
		const png = await clipPng(page, clip);
		let ink = 0;
		for (let i = 0; i < png.data.length; i += 4) {
			const d = Math.abs(png.data[i] - background[0]) + Math.abs(png.data[i + 1] - background[1]) + Math.abs(png.data[i + 2] - background[2]);
			if (d > 60) ink++;
		}
		return ink / (png.width * png.height);
	};
	const press = async (key) => {
		await page.keyboard.press(key);
	};
	const insertLine = async (from, to, shift = false) => {
		await page.getByRole('tab', { name: 'Insert', exact: true }).click();
		await page.getByRole('button', { name: 'Shapes', exact: true }).click();
		// The category tile, not the Recently Used copy that appears after the first insert.
		await page.getByTestId('shape-item-line').click();
		if (shift) await page.keyboard.down('Shift');
		await page.mouse.move(from.x, from.y);
		await page.mouse.down();
		await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 3 });
		await page.mouse.move(to.x, to.y, { steps: 3 });
		await page.mouse.up();
		if (shift) await page.keyboard.up('Shift');
	};

	// ---- Insert > Shape > Line: from the press point to the release point ----
	const r = await slide();
	const at = (fx, fy) => ({ x: r.x + fx * r.w, y: r.y + fy * r.h });
	const a = at(0.1, 0.68);
	const b = at(0.4, 0.92);
	await insertLine(a, b);
	check(await until(async () => (await savedLines()).length === 1), 'Insert > Shape > Line placed no prst="line" shape');
	let lines = await savedLines();
	const drawn = lines[0];
	if (drawn) {
		const want = { x: (a.x - r.x) / r.k, y: (a.y - r.y) / r.k, w: (b.x - a.x) / r.k, h: (b.y - a.y) / r.k };
		check(
			near(drawn.x, want.x) && near(drawn.y, want.y) && near(drawn.w, want.w) && near(drawn.h, want.h),
			`the line is not where it was dragged: got ${[drawn.x, drawn.y, drawn.w, drawn.h].map(Math.round)}, want ${Object.values(want).map(Math.round)}`,
		);
		check(!drawn.flipH && !drawn.flipV, 'a line dragged down and to the right is flipped');
		check(drawn.noFill && !drawn.solidFillBeforeLine, 'an inserted Line carries a fill (Office does not fill a line)');
		check(drawn.lineW === '12700', `an inserted Line has no 1 pt outline: w=${drawn.lineW}`);
	}

	// ---- It paints as a thin stroke, not a filled box ----
	await until(async () => (await paintedLines()).length === 1);
	let painted = await paintedLines();
	check(painted.length === 1, `expected one painted connector, got ${painted.length}`);
	const p0 = painted[0];
	if (p0) {
		check(p0.tag === 'line' && p0.x1 === '0' && p0.y1 === '0' && p0.x2 !== '0' && p0.y2 !== '0', `the line is not a top-left to bottom-right SVG stroke: ${JSON.stringify(p0)}`);
		check(/^rgba\(0, 0, 0, 0\)$|^transparent$/.test(p0.background), `the line element has a box fill: ${p0.background}`);
		// Pixels: the frame is mostly empty slide with a thin stroke through it, never a filled box.
		const clip = { x: Math.round(a.x), y: Math.round(a.y), width: Math.round(b.x - a.x), height: Math.round(b.y - a.y) };
		const ink = await inkShare({ ...clip, x: clip.x + 1, y: clip.y + 1 });
		check(ink > 0.002 && ink < 0.08, `painted ink share inside the frame is ${ink.toFixed(4)}: want a thin stroke (0.002 to 0.08), not a filled box`);
		const corner = await inkShare({ x: Math.round(b.x - 40), y: Math.round(a.y + 4), width: 36, height: 24 });
		check(corner === 0, `the top-right corner of a down-right line's frame is painted (${corner.toFixed(3)})`);
	}
	await shot('line-inserted.png');

	// ---- Selected: two end handles, no box frame, no rotate grip ----
	let sel = await selection();
	check(sel.boxes === 1 && sel.handles.join() === 'end,start', `a selected line shows ${JSON.stringify(sel)}, want the two end handles only`);

	// ---- Hit test: off the stroke inside the frame misses, on the stroke selects ----
	const offStroke = { x: b.x - 24, y: a.y + 10 };
	await page.mouse.click(offStroke.x, offStroke.y);
	check(await until(async () => (await selection()).boxes === 0), 'clicking empty slide inside a diagonal line\'s frame selected the line');
	const onStroke = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
	await page.mouse.click(onStroke.x, onStroke.y);
	check(await until(async () => (await selection()).boxes === 1), 'clicking on the stroke did not select the line');
	// 3 px below the stroke (vertically), still inside the few-pixel tolerance band.
	await page.mouse.click(onStroke.x + 2, onStroke.y + 2 * ((b.y - a.y) / (b.x - a.x)) + 3);
	check((await selection()).boxes === 1, 'a click 3 px off the stroke (inside the tolerance band) did not keep the line selected');
	sel = await selection();
	check(sel.handles.join() === 'end,start', `after selecting by click the line shows ${JSON.stringify(sel)}`);

	// ---- Drag the end handle past the start: frame and flips change, one undo restores it ----
	const before = (await savedLines())[0];
	const endHandle = await handleCentre('end');
	check(!!endHandle, 'no end handle to drag');
	const target = at(0.04, 0.6);
	if (endHandle) {
		await page.mouse.move(endHandle.x, endHandle.y);
		await page.mouse.down();
		await page.mouse.move((endHandle.x + target.x) / 2, (endHandle.y + target.y) / 2, { steps: 4 });
		await page.mouse.move(target.x, target.y, { steps: 4 });
		await page.mouse.up();
	}
	check(await until(async () => (await savedLines())[0]?.flipH === true), 'dragging the end handle past the start did not flip the saved line');
	let moved = (await savedLines())[0];
	if (moved && before) {
		check(near(moved.x, (target.x - r.x) / r.k) && near(moved.y, (target.y - r.y) / r.k), `the dragged end is not at the pointer: frame at ${Math.round(moved.x)},${Math.round(moved.y)}`);
		// The fixed (start) end stays put: its corner is the frame's bottom-right now.
		check(near(moved.x + moved.w, before.x) && near(moved.y + moved.h, before.y), 'the start end of the line moved while its end was dragged');
		check(moved.flipH && moved.flipV && moved.rot === '0', `the dragged line is not flipped both ways and upright: ${JSON.stringify(moved)}`);
	}
	check((await savedLines()).length === 1, 'the end-handle drag added or removed a shape');
	await shot('line-end-dragged.png');
	await press('Control+z');
	check(
		await until(async () => {
			const l = (await savedLines())[0];
			return !!l && !l.flipH && !l.flipV && before && near(l.x, before.x, 1) && near(l.w, before.w, 1) && near(l.h, before.h, 1);
		}),
		'one Ctrl+Z did not restore the line to its frame and flips before the end-handle drag',
	);
	check((await savedLines()).length === 1, 'Ctrl+Z after the end-handle drag removed the line (the drag took more than one undo step, or it undid the insert)');

	// ---- Shift while dragging an end: 45 degree steps, length kept ----
	const start = await handleCentre('start');
	const end2 = await handleCentre('end');
	if (start && end2) {
		await page.keyboard.down('Shift');
		await page.mouse.move(end2.x, end2.y);
		await page.mouse.down();
		// Slightly below the horizontal through the start end: Shift pulls it onto the horizontal.
		await page.mouse.move(start.x + 150, start.y + 9, { steps: 5 });
		await page.mouse.up();
		await page.keyboard.up('Shift');
		check(await until(async () => (await savedLines())[0]?.h === 0), 'Shift while dragging an end did not snap the line to the horizontal');
		moved = (await savedLines())[0];
		if (moved) {
			const len = Math.hypot(150, 9) / r.k;
			check(near(moved.w, len, 2) && !moved.flipH && !moved.flipV, `the snapped line kept the wrong length or flips: ${JSON.stringify(moved)} want w=${Math.round(len)}`);
		}
		await press('Control+z');
		check(await until(async () => ((await savedLines())[0]?.h ?? 0) > 5), 'one Ctrl+Z did not undo the Shift-constrained drag');
	}

	// ---- Insert with Shift, up and to the left: horizontal, zero height, flipped, still painted ----
	const c = at(0.62, 0.8);
	const d = at(0.9, 0.8 - 0.02);
	await insertLine(d, c, true);
	check(await until(async () => (await savedLines()).length === 2), 'the second Insert > Shape > Line placed nothing');
	lines = await savedLines();
	const flat = lines.find((l) => l.h === 0);
	check(!!flat, `Shift while drawing did not make a horizontal (zero-height) line: ${JSON.stringify(lines)}`);
	if (flat) {
		check(flat.flipH && !flat.flipV, `a line drawn right to left is not flipH only: ${JSON.stringify(flat)}`);
		check(near(flat.w, (d.x - c.x) / r.k, 2), `the horizontal line has the wrong length: ${flat.w}`);
	}
	await until(async () => (await paintedLines()).length === 2);
	painted = await paintedLines();
	const flatPainted = painted.find((p) => p.y1 === p.y2 && p.y1 === '0');
	check(!!flatPainted, `a zero-height line is not painted as a level stroke: ${JSON.stringify(painted)}`);
	if (flatPainted && flat) {
		check(flatPainted.x1 !== '0' && flatPainted.x2 === '0', `the flipH line does not run right to left: ${JSON.stringify(flatPainted)}`);
		const band = await inkShare({ x: Math.round(c.x + 4), y: Math.round(flatPainted.rect.y - 3), width: Math.round(d.x - c.x - 8), height: 7 });
		check(band > 0.1, `the zero-height line paints no stroke (${band.toFixed(3)} of its band inked)`);
	}
	await shot('line-horizontal.png');

	// ---- An existing deck: a connector paints as a stroke in the main view and in the rail ----
	// A fresh page: opening a file over a deck with unsaved edits asks first.
	await page.close();
	await openDemo();
	await page.locator('#app input[type=file]').setInputFiles(join(ROOT, 'fixtures/real/pptx/python-pptx-test_slides.pptx'));
	check(await until(async () => (await paintedLines()).length === 1 && (await savedLines()).length === 0, 20_000), 'the fixture deck did not open with its one connector painted');
	painted = await paintedLines();
	if (painted[0]) {
		const fx = painted[0];
		check(fx.tag === 'line' && fx.y1 === fx.y2 && fx.stroke, `the fixture's horizontal connector is not a level stroke: ${JSON.stringify(fx)}`);
		check(/^rgba\(0, 0, 0, 0\)$|^transparent$/.test(fx.background), `the fixture's connector has a box fill: ${fx.background}`);
	}
	// The rail's thumbnail is a clone of the painted slide in its own shadow root.
	const railLines = () =>
		page.evaluate(() =>
			[...document.querySelectorAll('.th')]
				.filter((th) => th.shadowRoot)
				.flatMap((th) =>
					[...th.shadowRoot.querySelectorAll('[data-pptx-kind=connector] svg line')].map((l) => ({
						y1: l.getAttribute('y1'),
						y2: l.getAttribute('y2'),
						x2: l.getAttribute('x2'),
						stroke: l.getAttribute('stroke'),
					})),
				),
		);
	const railState = () =>
		page.evaluate(() => ({
			thumbs: [...document.querySelectorAll('.th')].map((th) => ({
				live: th.dataset.live || null,
				shadowRoot: !!th.shadowRoot,
				slides: th.shadowRoot ? th.shadowRoot.querySelectorAll('[aria-roledescription=slide]').length : 0,
				kinds: th.shadowRoot ? [...th.shadowRoot.querySelectorAll('[data-pptx-kind]')].map((n) => n.getAttribute('data-pptx-kind')) : [],
			})),
			errors: window.__nxErrors,
		}));
	// The current slide's thumbnail is live before its content is judged.
	check(await until(async () => (await page.locator('.pl > button[aria-current=true] .th[data-live]').count()) === 1, 20_000), `the current slide's rail thumbnail never rendered: ${JSON.stringify(await railState())}`);
	check(await until(async () => (await railLines()).length === 1, 20_000), `the rail's thumbnail does not show the connector as a stroke: ${JSON.stringify(await railLines())} ${JSON.stringify(await railState())}`);
	const rl = (await railLines())[0];
	check(!rl || (rl.y1 === rl.y2 && rl.x2 !== '0' && !!rl.stroke), `the rail's connector is not a level stroke: ${JSON.stringify(rl)}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx line:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx line: paints as a stroke, hit on the stroke only, end handles drag with one undo, Shift snaps, insert from press to release');
