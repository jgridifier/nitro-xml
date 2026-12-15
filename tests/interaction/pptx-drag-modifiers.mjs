// SPDX-License-Identifier: MIT
/**
 * pptx drag modifiers (#1285 lane 4), on slide 2 of the demo deck (three card text boxes side by side).
 * Real mouse and keyboard in the built pptx-full demo (Chromium). Waits on state only: nothing here sleeps for a fixed
 * time, and every waitForFunction predicate is synchronous. No CDP, so there is no browser-name guard to keep.
 * Run: node tests/interaction/pptx-drag-modifiers.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+drag moving the shape instead of leaving it and dropping a copy (or one copy for a two-shape selection,
 * or the copies on one shared point), a missing "+" cursor, copies that are not the selection afterwards, a copy that
 * takes more than one Ctrl+Z, Escape committing the copy, Ctrl released mid-drag still copying, Ctrl pressed on a
 * selected shape deselecting it before the drag can copy it; Ctrl+handle resizing from a fixed edge (or the centre
 * drifting, or a doubled / halved reach), Shift+Ctrl losing proportion; a resize edge that does not snap to a
 * neighbour's edge, draws no guide, or snaps with Alt held; Shift+rotate off the 15-degree grid; and a modifier pressed
 * or released with the mouse still not reaching the drag in progress.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SLIDE = 'ppt/slides/slide2.xml';
const BODIES = ['TextBox 5', 'TextBox 9', 'TextBox 13']; // the three card bodies, shapes 4, 8 and 12 of the slide
const IDS = [4, 8, 12].map((n) => `${SLIDE}-shape-${n}`);
const PX = 9525; // EMU per slide px

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });

// In-page helpers: top-level shapes are the `[data-element-id]` nodes not nested in another one.
const HELPERS = () => {
	const sr = () => document.querySelector('nitro-pptx').shadowRoot;
	const tops = (id) => [...sr().querySelectorAll('[data-element-id]')].filter((e) => e.getAttribute('data-element-id') === id && !e.parentElement.closest('[data-element-id]'));
	const box = (r) => ({ x: r.x, y: r.y, w: r.width, h: r.height });
	const angleOf = (e) => {
		const m = new DOMMatrix(getComputedStyle(e).transform);
		return (Math.atan2(m.b, m.a) * 180) / Math.PI;
	};
	window.__errors = [];
	window.__t = {
		count: (id) => tops(id).length,
		live: () => sr().querySelectorAll('[data-pptx-live]').length,
		rect: (id) => (tops(id)[0] ? box(tops(id)[0].getBoundingClientRect()) : null),
		copyRect: (id) => {
			const e = sr().querySelector('[data-pptx-live] [data-element-id]');
			return e && e.getAttribute('data-element-id') === id ? box(e.getBoundingClientRect()) : null;
		},
		sel: () => [...sr().querySelectorAll('.pptx-sel')].map((e) => ({ ...box(e.getBoundingClientRect()), id: e.dataset.for, angle: angleOf(e) })),
		guides: () => sr().querySelectorAll('.pptx-guide').length,
		cursor: () => getComputedStyle(sr().querySelector('.v')).cursor,
		handle: (n) => {
			const h = sr().querySelector(`.pptx-handle[data-handle=${n}]`);
			if (!h) return null;
			const b = h.getBoundingClientRect();
			return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
		},
	};
};

const slideBytes = async (page) => Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
const slideXml = async (page) => zipEntries(await slideBytes(page))[SLIDE]().toString('utf8');
const XFRM = /<a:xfrm([^>]*)><a:off x="(-?\d+)" y="(-?\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"\/>/;
const frameIn = (chunk) => {
	const m = chunk.match(XFRM);
	if (!m) return null;
	const rot = (m[1].match(/rot="(-?\d+)"/) || [])[1];
	return { x: +m[2], y: +m[3], cx: +m[4], cy: +m[5], rot: +(rot || 0) / 60000 };
};
/** Every `p:sp` of the slide as a frame, in file order. */
const shapes = (xml) =>
	xml
		.split('<p:sp>')
		.slice(1)
		.map((s) => ({ name: (s.match(/<p:cNvPr[^>]*name="([^"]*)"/) || [])[1], ...frameIn(s.slice(0, s.indexOf('</p:sp>'))) }))
		.filter((s) => s.cx !== undefined);
const keyOf = (s) => `${s.x},${s.y},${s.cx},${s.cy}`;
const bodyFrame = (xml, i) => shapes(xml).find((s) => s.name === BODIES[i]);
/** The frames of `after` that `before` did not have, one for one (a copy may sit exactly on its source). */
const added = (before, after) => {
	const left = before.map(keyOf);
	return after.filter((s) => {
		const at = left.indexOf(keyOf(s));
		if (at < 0) return true;
		left.splice(at, 1);
		return false;
	});
};
const near = (a, b, tol = 2) => Math.abs(a - b) <= tol;
const waitFrames = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** Poll the saved file until `pred(xml)` holds; each try waits two frames, not a fixed time. */
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		const xml = await slideXml(page);
		if (pred(xml)) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched; ${JSON.stringify(shapes(xml).map(keyOf))}`);
		await waitFrames(page);
	}
};
const waitUi = (page, label, fn, arg) =>
	page.waitForFunction(fn, arg, { timeout: TIMEOUT, polling: 'raf' }).catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});
const waitSelected = (page, n) => waitUi(page, `${n} selected`, (k) => window.__t.sel().length === k, n);
const rectOf = (page, id) => page.evaluate((i) => window.__t.rect(i), id);

async function open(page) {
	await page.addInitScript(HELPERS);
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitUi(page, 'viewer ready', () => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	});
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message)));
	await page.locator('.ox .pl > button').nth(1).click();
	await waitUi(page, 'slide 2 painted', () => !!window.__t.rect('ppt/slides/slide2.xml-shape-12'));
	await waitUi(page, 'ribbon built', () => document.querySelectorAll('.ox [role=tab]').length >= 4);
}

/**
 * Select the card bodies `which` by a click on the left edge band (selects the shape without entering its text), Shift-click
 * for the rest. Returns where to press to drag the first: on the same band, well clear of the select click, so the drag press
 * is not the second click of a double click (which would enter the text).
 */
async function selectBodies(page, which) {
	const band = async (i, down) => {
		const r = await rectOf(page, IDS[i]);
		return { x: r.x + 3, y: r.y + down, r };
	};
	const first = await band(which[0], 40);
	await page.mouse.click(first.x, first.y);
	await waitSelected(page, 1);
	await page.keyboard.down('Shift');
	for (const i of which.slice(1)) {
		const p = await band(i, 40);
		await page.mouse.click(p.x, p.y);
	}
	await page.keyboard.up('Shift');
	await waitSelected(page, which.length);
	const picked = await page.evaluate(() => window.__t.sel().map((s) => s.id).sort());
	if (picked.join() !== which.map((i) => IDS[i]).sort().join()) throw new Error(`the click selected ${picked.join()}`);
	const grab = await band(which[0], 70);
	return { x: grab.x, y: grab.y, r: grab.r };
}

/** The slide scale (screen px per slide px), from a body's saved width and its painted width. */
const scaleOf = (xml, i, r) => (r.w * PX) / bodyFrame(xml, i).cx;
const noErrors = async (page) => {
	const errors = await page.evaluate(() => window.__errors);
	if (errors.length) throw new Error(`nitro-error: ${errors.join(' | ')}`);
};
/** Drag in a few moves; the engine reads the pointer on each. */
const dragBy = async (page, from, dx, dy, steps = 6) => page.mouse.move(from.x + dx, from.y + dy, { steps });

const cases = [
	{
		id: 'ctrl-drag-copies-one-shape',
		fn: async (page) => {
			const xml0 = await slideXml(page);
			const before = shapes(xml0);
			const g = await selectBodies(page, [0]);
			const scale = scaleOf(xml0, 0, g.r);
			await page.keyboard.down('Alt'); // snapping off: the copy lands exactly where the pointer put it
			await page.mouse.move(g.x, g.y);
			await page.mouse.down();
			await dragBy(page, g, 20, 10, 4);
			await waitUi(page, 'a plain move first', (id) => window.__t.live() === 1 && window.__t.count(id) === 1, IDS[0]);
			// Ctrl pressed mid-drag, the mouse still: the shape stays and a copy follows the pointer, with the "+" cursor.
			await page.keyboard.down('Control');
			await waitUi(page, 'the copy preview', (id) => window.__t.live() === 1 && window.__t.count(id) === 2 && window.__t.cursor() === 'copy', IDS[0]);
			await dragBy(page, g, 120, 40);
			await waitUi(page, 'the copy follows the pointer', ([id, x]) => {
				const c = window.__t.copyRect(id);
				const o = window.__t.rect(id);
				return !!c && Math.abs(c.x - x - 120) <= 1.5 && Math.abs(o.x - x) <= 1;
			}, [IDS[0], g.r.x]);
			await page.mouse.up();
			await page.keyboard.up('Control');
			await page.keyboard.up('Alt');
			const xml1 = await waitSaved(page, 'one copy saved', (x) => shapes(x).length === before.length + 1);
			const [copy] = added(before, shapes(xml1));
			const o = bodyFrame(xml0, 0);
			if (!copy || !near(copy.x, o.x + (120 * PX) / scale, 2 * PX) || !near(copy.y, o.y + (40 * PX) / scale, 2 * PX)) throw new Error(`the copy is at ${JSON.stringify(copy)}, not the drop point`);
			if (!shapes(xml1).some((s) => keyOf(s) === keyOf(o))) throw new Error('the original moved');
			await waitUi(page, 'the copy is the selection', (id) => window.__t.sel().length === 1 && window.__t.sel()[0].id !== id, IDS[0]);
			// One Ctrl+Z takes the copy away.
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'undone in one step', (x) => shapes(x).map(keyOf).join('|') === before.map(keyOf).join('|'));
			await noErrors(page);
		},
	},
	{
		id: 'ctrl-drag-copies-a-selection',
		fn: async (page) => {
			const xml0 = await slideXml(page);
			const before = shapes(xml0);
			const g = await selectBodies(page, [0, 1]);
			const scale = scaleOf(xml0, 0, g.r);
			await page.keyboard.down('Alt');
			await page.keyboard.down('Control'); // held at the press
			await page.mouse.move(g.x, g.y);
			await page.mouse.down();
			await dragBy(page, g, 90, 30);
			await waitUi(page, 'both copies follow', (ids) => window.__t.live() === 2 && ids.every((i) => window.__t.count(i) === 2), IDS.slice(0, 2));
			await page.mouse.up();
			await page.keyboard.up('Control');
			await page.keyboard.up('Alt');
			const xml1 = await waitSaved(page, 'two copies saved', (x) => shapes(x).length === before.length + 2);
			const copies = added(before, shapes(xml1));
			for (const i of [0, 1]) {
				const o = bodyFrame(xml0, i);
				const want = { x: o.x + (90 * PX) / scale, y: o.y + (30 * PX) / scale };
				if (!copies.some((c) => near(c.x, want.x, 2 * PX) && near(c.y, want.y, 2 * PX) && near(c.cx, o.cx, PX))) throw new Error(`no copy of card ${i} at ${JSON.stringify(want)} in ${JSON.stringify(copies)}`);
				if (!shapes(xml1).some((s) => keyOf(s) === keyOf(o))) throw new Error(`card ${i} moved`);
			}
			await waitUi(page, 'the copies are the selection', (ids) => window.__t.sel().length === 2 && window.__t.sel().every((s) => !ids.includes(s.id)), IDS);
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'both copies undone in one step', (x) => shapes(x).map(keyOf).join('|') === before.map(keyOf).join('|'));
			await noErrors(page);
		},
	},
	{
		id: 'escape-cancels-a-copy',
		fn: async (page) => {
			const before = shapes(await slideXml(page));
			const g = await selectBodies(page, [0]);
			await page.keyboard.down('Control');
			await page.mouse.move(g.x, g.y);
			await page.mouse.down();
			await dragBy(page, g, 80, 30);
			await waitUi(page, 'the copy preview', (id) => window.__t.live() === 1 && window.__t.count(id) === 2, IDS[0]);
			await page.keyboard.press('Escape');
			await waitUi(page, 'the preview gone', (id) => window.__t.live() === 0 && window.__t.count(id) === 1, IDS[0]);
			// The button is still down: moving on must not bring the copy back.
			await dragBy(page, g, 140, 60, 4);
			await waitFrames(page);
			await waitFrames(page);
			if (await page.evaluate((id) => window.__t.live() !== 0 || window.__t.count(id) !== 1, IDS[0])) throw new Error('the preview resumed after Escape');
			await page.mouse.up();
			await page.keyboard.up('Control');
			await waitFrames(page);
			const after = shapes(await slideXml(page));
			if (after.map(keyOf).join('|') !== before.map(keyOf).join('|')) throw new Error('Escape still committed a copy');
			if (await page.evaluate(() => /Unsaved changes/.test(document.body.innerText))) throw new Error('the document is dirty after an escaped copy');
			await noErrors(page);
		},
	},
	{
		id: 'ctrl-released-mid-drag-is-a-plain-move',
		fn: async (page) => {
			const xml0 = await slideXml(page);
			const before = shapes(xml0);
			const g = await selectBodies(page, [0]);
			const scale = scaleOf(xml0, 0, g.r);
			await page.keyboard.down('Alt');
			await page.keyboard.down('Control');
			await page.mouse.move(g.x, g.y);
			await page.mouse.down();
			await dragBy(page, g, 100, 50);
			await waitUi(page, 'the copy preview', (id) => window.__t.count(id) === 2 && window.__t.cursor() === 'copy', IDS[0]);
			await page.keyboard.up('Control'); // the mouse button stays down
			await waitUi(page, 'a plain move again', (id) => window.__t.live() === 1 && window.__t.count(id) === 1 && window.__t.cursor() === 'move', IDS[0]);
			await page.mouse.up();
			await page.keyboard.up('Alt');
			const o = bodyFrame(xml0, 0);
			const xml1 = await waitSaved(page, 'the shape moved', (x) => {
				const s = shapes(x).find((b) => b.name === BODIES[0]);
				return !!s && s.x !== o.x;
			});
			if (shapes(xml1).length !== before.length) throw new Error('a copy was made after Ctrl was released');
			const s = bodyFrame(xml1, 0);
			if (!near(s.x, o.x + (100 * PX) / scale, 2 * PX) || !near(s.y, o.y + (50 * PX) / scale, 2 * PX)) throw new Error(`moved to ${JSON.stringify(s)}`);
			await noErrors(page);
		},
	},
	{
		id: 'ctrl-click-still-deselects',
		fn: async (page) => {
			// Ctrl on the press must not deselect the shape before a drag can copy it, but a Ctrl+click without a drag still
			// takes a selected shape out of the selection.
			await selectBodies(page, [0, 1]);
			const r = await rectOf(page, IDS[0]);
			await page.keyboard.down('Control');
			await page.mouse.click(r.x + 3, r.y + 40);
			await page.keyboard.up('Control');
			await waitUi(page, 'one card left selected', (id) => window.__t.sel().length === 1 && window.__t.sel()[0].id === id, IDS[1]);
			await noErrors(page);
		},
	},
	{
		id: 'ctrl-handle-resizes-from-the-centre',
		fn: async (page) => {
			const xml0 = await slideXml(page);
			const g = await selectBodies(page, [0]);
			const scale = scaleOf(xml0, 0, g.r);
			const s0 = (await page.evaluate(() => window.__t.sel()))[0];
			const h = await page.evaluate(() => window.__t.handle('e'));
			await page.keyboard.down('Alt');
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			// Ctrl pressed after the press, the mouse moved first without it: the edge follows the pointer, the centre stays.
			await page.mouse.move(h.x + 30, h.y, { steps: 3 });
			await waitUi(page, 'a one-sided resize first', ([w]) => Math.abs(window.__t.sel()[0].w - w - 30) <= 1.5, [s0.w]);
			await page.keyboard.down('Control');
			await waitUi(page, 'both sides grow', ([x, w]) => {
				const s = window.__t.sel()[0];
				return Math.abs(s.w - w - 60) <= 1.5 && Math.abs(s.x + s.w / 2 - x - w / 2) <= 1;
			}, [s0.x, s0.w]);
			await page.mouse.move(h.x + 70, h.y, { steps: 3 });
			await waitUi(page, 'the centre holds', ([x, w]) => {
				const s = window.__t.sel()[0];
				return Math.abs(s.w - w - 140) <= 1.5 && Math.abs(s.x + s.w / 2 - x - w / 2) <= 1;
			}, [s0.x, s0.w]);
			await page.mouse.up();
			await page.keyboard.up('Control');
			await page.keyboard.up('Alt');
			const o = bodyFrame(xml0, 0);
			const xml1 = await waitSaved(page, 'the resize saved', (x) => bodyFrame(x, 0).cx !== o.cx);
			const n = bodyFrame(xml1, 0);
			if (!near(n.cx, o.cx + (140 * PX) / scale, 2 * PX) || !near(n.x + n.cx / 2, o.x + o.cx / 2, PX)) throw new Error(`saved ${JSON.stringify(n)} from ${JSON.stringify(o)}`);
			await noErrors(page);
		},
	},
	{
		id: 'shift-ctrl-corner-keeps-proportion-about-the-centre',
		fn: async (page) => {
			await selectBodies(page, [0]);
			const s0 = (await page.evaluate(() => window.__t.sel()))[0];
			const h = await page.evaluate(() => window.__t.handle('se'));
			await page.keyboard.down('Alt');
			await page.keyboard.down('Control');
			await page.keyboard.down('Shift');
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(h.x + 60, h.y + 6, { steps: 4 });
			await waitUi(page, 'proportion kept about the centre', ([x, y, w, hh]) => {
				const s = window.__t.sel()[0];
				return (
					s.w > w + 60 &&
					Math.abs(s.w / s.h - w / hh) <= 0.02 &&
					Math.abs(s.x + s.w / 2 - x - w / 2) <= 1 &&
					Math.abs(s.y + s.h / 2 - y - hh / 2) <= 1
				);
			}, [s0.x, s0.y, s0.w, s0.h]);
			// Shift released: the proportion is free again (the box was not locked), still about the centre.
			await page.keyboard.up('Shift');
			await waitUi(page, 'free about the centre', ([x, y, w, hh]) => {
				const s = window.__t.sel()[0];
				return Math.abs(s.w / s.h - w / hh) > 0.02 && Math.abs(s.x + s.w / 2 - x - w / 2) <= 1 && Math.abs(s.y + s.h / 2 - y - hh / 2) <= 1;
			}, [s0.x, s0.y, s0.w, s0.h]);
			await page.mouse.up();
			await page.keyboard.up('Control');
			await page.keyboard.up('Alt');
			await noErrors(page);
		},
	},
	{
		id: 'resize-edge-snaps-to-a-neighbour-and-alt-turns-it-off',
		fn: async (page) => {
			const xml0 = await slideXml(page);
			const g = await selectBodies(page, [0]);
			const scale = scaleOf(xml0, 0, g.r);
			const target = (await rectOf(page, IDS[1])).x; // the next card's left edge
			const h = await page.evaluate(() => window.__t.handle('e'));
			const s0 = (await page.evaluate(() => window.__t.sel()))[0];
			const edge0 = s0.x + s0.w;
			// The pointer ends 3 screen px short of the neighbour's edge: inside the snap reach.
			const to = target - 3 - (edge0 - h.x);
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(to, h.y, { steps: 6 });
			await waitUi(page, 'snapped with a guide', ([t]) => {
				const s = window.__t.sel()[0];
				return window.__t.guides() >= 1 && Math.abs(s.x + s.w - t) <= 1;
			}, [target]);
			// Alt pressed, the mouse still: the edge goes to the pointer and the guide goes.
			await page.keyboard.down('Alt');
			await waitUi(page, 'free with Alt', ([t]) => {
				const s = window.__t.sel()[0];
				return window.__t.guides() === 0 && Math.abs(s.x + s.w - (t - 3)) <= 1.5;
			}, [target]);
			await page.keyboard.up('Alt');
			await waitUi(page, 'snapped again', ([t]) => Math.abs(window.__t.sel()[0].x + window.__t.sel()[0].w - t) <= 1 && window.__t.guides() >= 1, [target]);
			await page.mouse.up();
			await waitUi(page, 'guide gone after the drop', () => window.__t.guides() === 0 && window.__t.live() === 0);
			const o = bodyFrame(xml0, 0);
			const xml1 = await waitSaved(page, 'the resize saved', (x) => bodyFrame(x, 0).cx !== o.cx);
			const n = bodyFrame(xml1, 0);
			const next = bodyFrame(xml1, 1);
			if (!near(n.x + n.cx, next.x, 1.5 * PX) || !near(n.x, o.x, 2)) throw new Error(`the card ends at ${n.x + n.cx}, the next starts at ${next.x} (scale ${scale})`);
			await noErrors(page);
		},
	},
	{
		id: 'shift-rotate-snaps-to-15-degrees',
		fn: async (page) => {
			await selectBodies(page, [0]);
			const s0 = (await page.evaluate(() => window.__t.sel()))[0];
			const h = await page.evaluate(() => window.__t.handle('rot'));
			const c = { x: s0.x + s0.w / 2, y: s0.y + s0.h / 2 };
			// The pointer 37 degrees clockwise of the grip (which sits straight above the centre).
			const rad = ((-90 + 37) * Math.PI) / 180;
			const p = { x: Math.round(c.x + 160 * Math.cos(rad)), y: Math.round(c.y + 160 * Math.sin(rad)) };
			await page.keyboard.down('Shift');
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(p.x, p.y, { steps: 6 });
			await waitUi(page, 'on the 15 degree grid', () => Math.abs(window.__t.sel()[0].angle - 30) <= 0.05);
			await page.keyboard.up('Shift');
			await waitUi(page, 'free without Shift', () => {
				const a = window.__t.sel()[0].angle;
				return a > 34 && a < 40;
			});
			await page.keyboard.down('Shift');
			await waitUi(page, 'back on the grid', () => Math.abs(window.__t.sel()[0].angle - 30) <= 0.05);
			await page.mouse.up();
			await page.keyboard.up('Shift');
			const xml = await waitSaved(page, 'the rotation saved', (x) => bodyFrame(x, 0).rot !== 0);
			if (Math.abs(bodyFrame(xml, 0).rot - 30) > 0.001) throw new Error(`saved rotation ${bodyFrame(xml, 0).rot}`);
			await noErrors(page);
		},
	},
];

const rows = [];
try {
	for (const c of cases) {
		const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		const page = await context.newPage();
		const errors = [];
		page.on('pageerror', (e) => errors.push(String(e)));
		let msg = '';
		try {
			await open(page);
			await c.fn(page);
			if (errors.length) msg = `page errors: ${errors.join(' | ').slice(0, 200)}`;
		} catch (e) {
			msg = `error: ${String(e.message || e).split('\n')[0]}`;
		}
		rows.push({ id: c.id, msg });
		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
const bad = rows.filter((r) => r.msg);
console.log(`pptx drag modifiers: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.id}: ${r.msg}`).join(''));
process.exit(bad.length ? 1 : 0);
