// SPDX-License-Identifier: MIT
/**
 * pptx Shape Format tab (#1285), on slide 2 of the demo deck (three card text boxes side by side).
 * Real mouse and keyboard in the built pptx-full demo (Chromium). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/pptx-shape-format.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a Shape Format tab that stays after the selection goes or never shows for a shape; Height / Width typed into
 * the box reaching only the first of several shapes, taking one undo step per shape, or ignoring units ("5 cm"); a mixed
 * selection showing one shape's value instead of a blank box; spinner / arrow stepping that skips shapes or uses the wrong
 * step; Lock Aspect Ratio that is not saved (noChangeAspect) or does not scale the other side; a refused size (0, negative,
 * text) that is applied, or leaves the typed text in the box; a resize or rotate handle drag that moves only the grabbed
 * shape, has no live preview on the others, survives Escape, or takes more than one undo step; a picture that stretches on
 * a corner drag, or that Shift does not release; and sizes that do not survive save and reopen; and a Format Shape pane that
 * reaches only one of the selected shapes, takes more than one undo step, gives its keys to the slide, or puts what was
 * typed for one shape on the next one clicked.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { deflateSync } from 'node:zlib';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SLIDE = 'ppt/slides/slide2.xml';
const BODIES = ['TextBox 5', 'TextBox 9', 'TextBox 13']; // the three card bodies, shapes 4, 8 and 12 of the slide
const BODY_INDEX = [4, 8, 12];
const PX = 9525; // EMU per slide px
const IN = 914400; // EMU per inch
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const TAB = '.ox [role=tab][data-t="Shape Format"]';
const PICTURE_TAB = '.ox [role=tab][data-t="Picture Format"]';

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const slideBytes = async (page) => Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
const slideXml = async (page) => zipEntries(await slideBytes(page))[SLIDE]().toString('utf8');
const spOf = (xml, name) => {
	const sp = xml.split('<p:sp>').find((s) => s.includes(`name="${name}"`)) || '';
	return sp.slice(0, sp.indexOf('</p:sp>'));
};
const XFRM = /<a:xfrm([^>]*)><a:off x="(-?\d+)" y="(-?\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"\/>/;
const frameIn = (chunk) => {
	const m = chunk.match(XFRM);
	if (!m) return null;
	const rot = (m[1].match(/rot="(-?\d+)"/) || [])[1];
	return { x: +m[2], y: +m[3], cx: +m[4], cy: +m[5], rot: +(rot || 0) / 60000 };
};
const frameOf = (xml, name) => frameIn(spOf(xml, name));
const frames = (xml) => BODIES.map((n) => frameOf(xml, n));
const picOf = (xml) => {
	const pic = xml.split('<p:pic>')[1] || '';
	return pic.slice(0, pic.indexOf('</p:pic>'));
};
const near = (a, b, tol = 2) => Math.abs(a - b) <= tol;
const waitFrames = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** Poll the saved file until `pred(xml)` holds; each try waits two frames, not a fixed time. */
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		let xml;
		try {
			xml = await slideXml(page);
		} catch (e) {
			// Only while a deck is being replaced (a reopen) does the old document go away under the poll; any other error stands.
			if (!/document disposed|no document/.test(String(e.message || e)) || Date.now() > end) throw e;
			await new Promise((r) => setTimeout(r, 25)); // the page has no frame to wait on while it swaps documents
			continue;
		}
		if (pred(xml)) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched; frames ${JSON.stringify(frames(xml))}`);
		await waitFrames(page);
	}
};
const waitUi = (page, label, fn, arg) =>
	page.waitForFunction(fn, arg, { timeout: TIMEOUT, polling: 'raf' }).catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

async function open(page) {
	await page.addInitScript(() => {
		window.__errors = [];
	});
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitUi(page, 'viewer ready', () => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	});
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message)));
	await goToSlide2(page);
}
async function goToSlide2(page) {
	await page.locator('.ox .pl > button').nth(1).click();
	await waitUi(page, 'slide 2 painted', () => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-12"]'));
	await waitUi(page, 'ribbon built', () => document.querySelectorAll('.ox [role=tab]').length >= 4);
}

const waitSelected = (page, n) =>
	waitUi(page, `${n} selected`, (k) => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === k, n);

/** Select card bodies by a click on the left edge band (selects the shape without entering its text), Shift-click for the rest. */
async function selectBodies(page, which) {
	const edge = (i) =>
		page.evaluate((n) => {
			const r = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect();
			// The left edge band, a little below the top: the text box above (TextBox 4, 8, 12) can grow over the top edge, and a
			// box made 4 in tall runs off the slide at the bottom. The band is left of the text, so the click selects without editing.
			return { x: r.x + 3, y: r.y + 40 };
		}, BODY_INDEX[i]);
	const first = await edge(which[0]);
	await page.mouse.click(first.x, first.y);
	// By name, not by count: another shape may have been the one selected before.
	await waitUi(page, 'the first body selected', (id) => {
		const sel = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel')];
		return sel.length === 1 && sel[0].dataset.for === id;
	}, `ppt/slides/slide2.xml-shape-${BODY_INDEX[which[0]]}`);
	await page.keyboard.down('Shift');
	for (const i of which.slice(1)) {
		const p = await edge(i);
		await page.mouse.click(p.x, p.y);
	}
	await page.keyboard.up('Shift');
	await waitSelected(page, which.length);
	const picked = await page.evaluate(() => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel')].map((e) => e.dataset.for).sort());
	const wanted = which.map((i) => `ppt/slides/slide2.xml-shape-${BODY_INDEX[i]}`).sort();
	if (picked.join() !== wanted.join()) throw new Error(`the click selected ${picked.join()}, not the card bodies ${wanted.join()}`);
	if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) {
		await page.keyboard.press('Escape');
		await waitUi(page, 'the shape selected, not edited', () => !document.querySelector('nitro-pptx')._nxPptxEditing());
		await waitSelected(page, which.length);
	}
}
async function openFormatTab(page, tab = TAB) {
	await waitUi(page, 'the format tab offered', (s) => !!document.querySelector(s), tab);
	await page.locator(tab).click();
	await waitUi(page, 'the Height box enabled', (s) => { const i = document.querySelector(s); return !!i && !i.disabled; }, BTN('format.height'));
}

const box = (page, sz) => page.locator(BTN(`format.${sz}`));
const boxValue = (page, sz) => box(page, sz).inputValue();
const waitBox = (page, sz, want) =>
	waitUi(page, `the ${sz} box showing ${JSON.stringify(want)}`, ([s, w]) => document.querySelector(s).value === w, [BTN(`format.${sz}`), want]);
/** Type into a box and press Enter, as a user does. */
async function typeInto(page, sz, text) {
	await box(page, sz).click();
	await page.keyboard.press('Control+a');
	await page.keyboard.type(text);
	await page.keyboard.press('Enter');
}
const undo = (page) => page.keyboard.press('Control+z');
const errors = (page) => page.evaluate(() => window.__errors.slice());

/** Painted box of an element, in slide px (the view may be scaled). */
const painted = (page, idx) =>
	page.evaluate((n) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const k = sr.querySelector('[aria-roledescription=slide]');
		const s = k.getBoundingClientRect().width / k.offsetWidth;
		const r = sr.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect();
		return { w: r.width / s, h: r.height / s };
	}, idx);
const handleAt = (page, name, which) =>
	page.evaluate(
		([n, i]) => {
			const sels = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel')];
			const h = sels[i].querySelector(`.pptx-handle[data-handle=${n}]`);
			const b = h.getBoundingClientRect();
			return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
		},
		[name, which],
	);

// A real w x h RGB PNG (decodable by the browser), for the picture case.
const CRC = Array.from({ length: 256 }, (_, n) => {
	let c = n;
	for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
	return c >>> 0;
});
const crc32 = (b) => {
	let c = 0xffffffff;
	for (const x of b) c = CRC[(c ^ x) & 255] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};
const makePng = (w, h) => {
	const chunk = (type, data) => {
		const body = Buffer.concat([Buffer.from(type), data]);
		const out = Buffer.alloc(12 + data.length);
		out.writeUInt32BE(data.length, 0);
		body.copy(out, 4);
		out.writeUInt32BE(crc32(body), 8 + data.length);
		return out;
	};
	const ihdr = Buffer.alloc(13);
	ihdr.writeUInt32BE(w, 0);
	ihdr.writeUInt32BE(h, 4);
	ihdr.set([8, 2, 0, 0, 0], 8);
	const raw = Buffer.alloc((w * 3 + 1) * h, 0x80);
	for (let y = 0; y < h; y++) raw[y * (w * 3 + 1)] = 0;
	return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), chunk('IHDR', ihdr), chunk('IDAT', deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
};

const cases = [
	{
		id: 'tab-follows-the-selection',
		fn: async (page) => {
			check((await page.locator(TAB).count()) === 0, 'Shape Format is offered with nothing selected');
			await selectBodies(page, [0]);
			await waitUi(page, 'the Shape Format tab offered for one shape', (s) => !!document.querySelector(s), TAB);
			await page.keyboard.press('Escape');
			await waitUi(page, 'the Shape Format tab gone with the selection', (s) => !document.querySelector(s), TAB);
			await selectBodies(page, [0, 1, 2]);
			await waitUi(page, 'the Shape Format tab offered for three shapes', (s) => !!document.querySelector(s), TAB);
		},
	},
	{
		id: 'typed-size-reaches-all-three-shapes-one-undo-units-and-refusals',
		fn: async (page) => {
			const start = frames(await slideXml(page));
			await selectBodies(page, [0, 1, 2]);
			await openFormatTab(page);
			await typeInto(page, 'height', '2');
			let xml = await waitSaved(page, 'Height 2 on all three', (x) => frames(x).every((f) => f.cy === 2 * IN));
			check(frames(xml).every((f, i) => f.cx === start[i].cx && f.x === start[i].x && f.y === start[i].y), 'Height moved or widened a shape');
			await waitBox(page, 'height', '2.00"');
			const p = await Promise.all(BODY_INDEX.map((n) => painted(page, n)));
			check(p.every((q) => near(q.h, 192, 1)), `the painted heights are not 2 in on every shape: ${JSON.stringify(p)}`);
			await typeInto(page, 'width', '4');
			await waitSaved(page, 'Width 4 on all three', (x) => frames(x).every((f) => f.cx === 4 * IN && f.cy === 2 * IN));
			await undo(page);
			await waitSaved(page, 'one Ctrl+Z takes the width off all three', (x) => frames(x).every((f, i) => f.cx === start[i].cx && f.cy === 2 * IN));
			await undo(page);
			xml = await waitSaved(page, 'one more Ctrl+Z takes the height off all three', (x) => frames(x).every((f, i) => f.cy === start[i].cy));
			check(frames(xml).every((f, i) => f.cx === start[i].cx), 'undoing the height changed a width');

			// A typed unit: 5 cm is 1,800,000 EMU.
			await typeInto(page, 'width', '5 cm');
			await waitSaved(page, '5 cm on all three', (x) => frames(x).every((f) => f.cx === 1_800_000));
			await waitBox(page, 'width', '1.97"');
			await undo(page);
			await waitSaved(page, 'one undo of 5 cm', (x) => frames(x).every((f, i) => f.cx === start[i].cx));

			// Refusals: nothing changes, the box shows the old value again, the host hears about it.
			const before = await slideXml(page);
			const shown = await boxValue(page, 'height');
			const n0 = (await errors(page)).length;
			for (const bad of ['0', '-3', 'tall', '99']) {
				await typeInto(page, 'height', bad);
				await waitUi(page, `${bad} refused`, (n) => window.__errors.length > n, n0 + (['0', '-3', 'tall', '99'].indexOf(bad)));
				await waitBox(page, 'height', shown);
			}
			check((await slideXml(page)) === before, 'a refused size changed the slide');
			const said = (await errors(page)).slice(n0).join(' | ');
			check(/size_invalid|size/i.test(said), `the refusals were not reported as size errors: ${said}`);
		},
	},
	{
		id: 'mixed-selection-is-blank-and-spinner-and-arrows-step-tenth-of-an-inch',
		fn: async (page) => {
			const start = frames(await slideXml(page));
			await selectBodies(page, [0, 1, 2]);
			await openFormatTab(page);
			await typeInto(page, 'width', '2');
			await waitSaved(page, 'Width 2', (x) => frames(x).every((f) => f.cx === 2 * IN));
			await waitBox(page, 'width', '2.00"');
			// One shape taller: the Height box is blank for the mix, and still shows a shared Width.
			await page.keyboard.press('Escape');
			await waitSelected(page, 0);
			await selectBodies(page, [1]);
			await openFormatTab(page);
			await typeInto(page, 'height', '4');
			await waitSaved(page, 'the middle box 4 in tall', (x) => frameOf(x, BODIES[1]).cy === 4 * IN);
			await page.keyboard.press('Escape');
			await waitSelected(page, 0);
			await selectBodies(page, [0, 1, 2]);
			await openFormatTab(page);
			await waitUi(page, 'the Height box blank for different heights', (s) => document.querySelector(s).value === '' && !document.querySelector(s).disabled, BTN('format.height'));
			await waitBox(page, 'width', '2.00"');
			// Typing into the blank box sets the height on every shape.
			await typeInto(page, 'height', '2');
			await waitSaved(page, 'Height 2 on all three after the mix', (x) => frames(x).every((f) => f.cy === 2 * IN));

			await page.locator(BTN('format.height-up')).click();
			await waitSaved(page, 'spinner up: +0.1 in on all three', (x) => frames(x).every((f) => f.cy === 2 * IN + 91440));
			await page.locator(BTN('format.width-down')).click();
			await waitSaved(page, 'spinner down: -0.1 in wide on all three', (x) => frames(x).every((f) => f.cx === 2 * IN - 91440));
			await box(page, 'height').click();
			await page.keyboard.press('ArrowDown');
			await waitSaved(page, 'ArrowDown: -0.1 in tall on all three', (x) => frames(x).every((f) => f.cy === 2 * IN));
			await page.keyboard.press('ArrowUp');
			await waitSaved(page, 'ArrowUp: +0.1 in', (x) => frames(x).every((f) => f.cy === 2 * IN + 91440));
			// Escape puts the shown value back instead of applying what was typed.
			await box(page, 'height').click();
			await page.keyboard.press('Control+a');
			await page.keyboard.type('7');
			await page.keyboard.press('Escape');
			await waitBox(page, 'height', '2.10"');
			check(frames(await slideXml(page)).every((f) => f.cy === 2 * IN + 91440), 'Escape applied the typed height');
			check(start.length === 3, 'the deck lost a text box');
		},
	},
	{
		id: 'lock-aspect-ratio-scales-the-other-side-and-is-saved',
		fn: async (page) => {
			const start = frames(await slideXml(page));
			await selectBodies(page, [0, 1, 2]);
			await openFormatTab(page);
			const lock = page.locator(BTN('format.lock-aspect'));
			check((await lock.getAttribute('aria-pressed')) !== 'true', 'Lock Aspect Ratio started pressed for text boxes');
			await lock.click();
			await waitUi(page, 'Lock Aspect Ratio pressed', (s) => document.querySelector(s).getAttribute('aria-pressed') === 'true', BTN('format.lock-aspect'));
			const xml0 = await waitSaved(page, 'noChangeAspect saved on all three', (x) => BODIES.every((n) => /<a:spLocks[^>]*noChangeAspect="1"/.test(spOf(x, n))));
			await typeInto(page, 'height', '2');
			const xml = await waitSaved(page, 'Height 2 scales each width in proportion', (x) =>
				frames(x).every((f, i) => f.cy === 2 * IN && near(f.cx / f.cy, start[i].cx / start[i].cy, 0.01)),
			);
			check(xml !== xml0, 'the locked height did not change the slide');
			await undo(page);
			await waitSaved(page, 'one undo of the locked height', (x) => frames(x).every((f, i) => f.cy === start[i].cy && f.cx === start[i].cx));
			await lock.click();
			await waitUi(page, 'Lock Aspect Ratio released', (s) => document.querySelector(s).getAttribute('aria-pressed') !== 'true', BTN('format.lock-aspect'));
			await waitSaved(page, 'noChangeAspect off again', (x) => BODIES.every((n) => !/noChangeAspect="1"/.test(spOf(x, n))));
			await typeInto(page, 'height', '2');
			await waitSaved(page, 'unlocked: only the height moves', (x) => frames(x).every((f, i) => f.cy === 2 * IN && f.cx === start[i].cx));
		},
	},
	{
		id: 'handle-drag-resizes-all-three-live-one-undo-escape-cancels',
		fn: async (page) => {
			const start = frames(await slideXml(page));
			await selectBodies(page, [0, 1, 2]);
			const before = await Promise.all(BODY_INDEX.map((n) => painted(page, n)));
			const rawWidths = await page.evaluate(
				(ids) => ids.map((n) => document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect().width),
				BODY_INDEX,
			);
			const h = await handleAt(page, 'se', 0);
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(h.x + 20, h.y + 20, { steps: 4 });
			await waitUi(
				page,
				'live preview on all three shapes',
				([ids, w]) => {
					const sr = document.querySelector('nitro-pptx').shadowRoot;
					return ids.every((n, i) => sr.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect().width > w[i] + 5);
				},
				[BODY_INDEX, rawWidths],
			);
			// Escape drops the drag: nothing changed, nothing to undo.
			await page.keyboard.press('Escape');
			await page.mouse.up();
			await waitFrames(page);
			check(frames(await slideXml(page)).every((f, i) => f.cx === start[i].cx && f.cy === start[i].cy), 'Escape did not cancel the multi-shape resize');

			// Escape also drops the selection (as in the single-shape drag); pick the three again.
			if ((await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length)) !== 3) await selectBodies(page, [0, 1, 2]);
			const h2 = await handleAt(page, 'se', 0);
			await page.mouse.move(h2.x, h2.y);
			await page.mouse.down();
			await page.mouse.move(h2.x + 24, h2.y + 12, { steps: 4 });
			const mid = await Promise.all(BODY_INDEX.map((n) => painted(page, n)));
			check(mid.every((q, i) => q.w > before[i].w + 5 && q.h > before[i].h + 2), `the live preview did not grow every shape: ${JSON.stringify(mid)}`);
			await page.mouse.up();
			const xml = await waitSaved(page, 'all three resized by the same delta', (x) => frames(x).every((f, i) => f.cx > start[i].cx && f.cy > start[i].cy));
			const d = frames(xml).map((f, i) => [f.cx - start[i].cx, f.cy - start[i].cy]);
			check(d.every(([dx, dy]) => near(dx, d[0][0], PX) && near(dy, d[0][1], PX)), `the shapes did not change by the same delta: ${JSON.stringify(d)}`);
			check(frames(xml).every((f, i) => f.x === start[i].x && f.y === start[i].y), 'a shape moved while resizing from the bottom-right handle');
			await undo(page);
			await waitSaved(page, 'one Ctrl+Z undoes the multi-shape resize', (x) => frames(x).every((f, i) => f.cx === start[i].cx && f.cy === start[i].cy));
		},
	},
	{
		id: 'rotate-handle-turns-all-three-by-the-same-angle-one-undo',
		fn: async (page) => {
			await selectBodies(page, [0, 1, 2]);
			const h = await handleAt(page, 'rot', 0);
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(h.x + 60, h.y + 20, { steps: 6 });
			await page.mouse.up();
			const xml = await waitSaved(page, 'all three turned', (x) => frames(x).every((f) => f.rot !== 0));
			const r = frames(xml).map((f) => f.rot);
			check(r.every((v) => near(v, r[0], 0.05)), `the shapes turned by different angles: ${JSON.stringify(r)}`);
			await undo(page);
			await waitSaved(page, 'one Ctrl+Z undoes the multi-shape turn', (x) => frames(x).every((f) => f.rot === 0));
			// The Rotation box turns every shape too.
			await openFormatTab(page);
			await typeInto(page, 'rotation', '30');
			await waitSaved(page, 'Rotation 30 on all three', (x) => frames(x).every((f) => near(f.rot, 30, 0.01)));
			await undo(page);
			await waitSaved(page, 'one undo of the Rotation box', (x) => frames(x).every((f) => f.rot === 0));
		},
	},
	{
		id: 'picture-keeps-proportion-on-corner-drag-and-shift-releases-it',
		fn: async (page) => {
			const [chooser] = await Promise.all([page.waitForEvent('filechooser'), (async () => {
				await page.getByRole('tab', { name: 'Insert', exact: true }).click();
				await page.getByRole('button', { name: 'Insert a picture' }).click();
			})()]);
			await chooser.setFiles({ name: 'wide.png', mimeType: 'image/png', buffer: makePng(400, 200) });
			let xml = await waitSaved(page, 'the picture inserted', (x) => x.includes('<p:pic>'));
			await waitSelected(page, 1);
			check(/<a:picLocks[^>]*noChangeAspect="1"/.test(picOf(xml)), 'an inserted picture is not saved locked');
			await openFormatTab(page, PICTURE_TAB);
			check((await page.locator(TAB).count()) === 0, 'Shape Format is offered for a picture alone');
			await waitUi(page, 'Lock Aspect Ratio pressed for a picture', (s) => document.querySelector(s)?.getAttribute('aria-pressed') === 'true', BTN('format.lock-aspect'));
			const f0 = frameIn(picOf(xml));
			const drag = async (shift, dx, dy) => {
				const h = await handleAt(page, 'se', 0);
				await page.mouse.move(h.x, h.y);
				if (shift) await page.keyboard.down('Shift');
				await page.mouse.down();
				await page.mouse.move(h.x + dx, h.y + dy, { steps: 5 });
				await page.mouse.up();
				if (shift) await page.keyboard.up('Shift');
			};
			await drag(false, 60, 5);
			xml = await waitSaved(page, 'the picture resized', (x) => frameIn(picOf(x)).cx !== f0.cx);
			const f1 = frameIn(picOf(xml));
			check(near(f1.cx / f1.cy, 2, 0.02), `a corner drag stretched the picture: ${f1.cx}x${f1.cy}`);
			await drag(true, 60, 5);
			xml = await waitSaved(page, 'Shift released the picture', (x) => frameIn(picOf(x)).cx !== f1.cx);
			const f2 = frameIn(picOf(xml));
			check(!near(f2.cx / f2.cy, 2, 0.02), `Shift did not release the picture's proportion: ${f2.cx}x${f2.cy}`);
		},
	},
	{
		id: 'sizes-survive-save-and-reopen',
		fn: async (page) => {
			await selectBodies(page, [0, 1, 2]);
			await openFormatTab(page);
			await typeInto(page, 'height', '2');
			await typeInto(page, 'width', '2.5');
			await waitSaved(page, 'sizes set', (x) => frames(x).every((f) => f.cy === 2 * IN && f.cx === 2.5 * IN));
			const bytes = await slideBytes(page);
			// A fresh page opens the saved bytes through the demo's file input.
			const again = await page.context().newPage();
			await open(again);
			await again.locator('#app input[type=file]').setInputFiles({ name: 'sized.pptx', mimeType: 'application/vnd.openxmlformats-officedocument.presentationml.presentation', buffer: bytes });
			await waitSaved(again, 'the reopened deck holds the sizes', (x) => frames(x).every((f) => f.cy === 2 * IN && f.cx === 2.5 * IN));
			await goToSlide2(again);
			await selectBodies(again, [0, 1, 2]);
			await openFormatTab(again);
			await waitBox(again, 'height', '2.00"');
			await waitBox(again, 'width', '2.50"');
		},
	},
	{
		id: 'format-pane',
		fn: async (page) => {
			const pane = '.ox .fmt-pane';
			const field = (id) => page.locator(`${pane} [data-testid="format-pane-${id}"]`);
			const type = async (id, text) => {
				await field(id).click();
				await page.keyboard.press('Control+a');
				await page.keyboard.type(text);
				await page.keyboard.press('Enter');
			};
			const waitField = (id, want) =>
				waitUi(page, `${id} showing ${JSON.stringify(want)}`, ([s, w]) => document.querySelector(s)?.value === w, [`${pane} [data-testid="format-pane-${id}"]`, want]);
			const start = await slideXml(page);
			await selectBodies(page, [0, 1]);
			await openFormatTab(page);
			await page.locator(BTN('format-pane')).click();
			await waitUi(page, 'the pane open', (s) => { const p = document.querySelector(s); return !!p && !p.hidden; }, pane);
			// The two bodies stand side by side: no one horizontal position, one height.
			await waitField('x', '');
			check((await field('height').inputValue()) !== '', 'the height the shapes share is blank');
			await type('y', '1.5');
			await waitSaved(page, 'both shapes moved to 1.5"', (xml) => [0, 1].every((i) => Math.abs(frameOf(xml, BODIES[i]).y - 1.5 * IN) < 20));
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one undo for both, from inside the pane', (xml) => [0, 1].every((i) => frameOf(xml, BODIES[i]).y === frameOf(start, BODIES[i]).y));
			// A letter or Delete typed in the pane is the box's, never the slide's.
			await field('width').click();
			await page.keyboard.press('Control+a');
			await page.keyboard.press('Delete');
			await page.keyboard.type('lots');
			await page.keyboard.press('Enter');
			await waitUi(page, 'a refused width says why', (s) => /not a length/.test(document.querySelector(s)?.textContent || ''), `${pane} [data-testid="format-pane-error"]`);
			check(frames(await slideXml(page)).every(Boolean), 'a key typed in the pane removed a shape');
			// Typed for one shape, then a click on another: the first one gets it.
			await selectBodies(page, [0]);
			await waitField('x', `${Math.round((frameOf(start, BODIES[0]).x / IN) * 100) / 100}"`);
			await field('fill-transparency').scrollIntoViewIfNeeded();
			await field('width').click();
			await page.keyboard.press('Control+a');
			await page.keyboard.type('2');
			await selectBodies(page, [2]);
			const xml = await waitSaved(page, 'the width on the shape it was typed for', (x) => frameOf(x, BODIES[0]).cx === 2 * IN);
			check(frameOf(xml, BODIES[2]).cx === frameOf(start, BODIES[2]).cx, 'the shape clicked next took the width typed for the one before');
			// The pane follows the selection.
			await waitField('width', `${Math.round((frameOf(xml, BODIES[2]).cx / IN) * 100) / 100}"`);
			check((await errors(page)).length === 0, `page errors: ${JSON.stringify(await errors(page))}`);
		},
	},
];

try {
	for (const c of cases.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
		const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		const page = await context.newPage();
		const pageErrors = [];
		page.on('pageerror', (e) => pageErrors.push(String(e)));
		const mark = failures.length;
		try {
			await open(page);
			await c.fn(page);
			if (pageErrors.length) failures.push(`${c.id}: page errors: ${pageErrors.join(' | ').slice(0, 200)}`);
		} catch (e) {
			failures.push(`${c.id}: ${String(e.message || e).split('\n')[0]}`);
		}
		for (let i = mark; i < failures.length; i++) if (!failures[i].startsWith(c.id)) failures[i] = `${c.id}: ${failures[i]}`;
		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx shape format: ok');
process.exit(failures.length ? 1 : 0);
