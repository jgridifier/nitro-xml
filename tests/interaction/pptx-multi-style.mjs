// SPDX-License-Identifier: MIT
/**
 * pptx multi-selection styling and keys (#1285), on slide 2 of the demo deck (three card text boxes side by side).
 * Real mouse and keyboard in the built pptx-full demo (Chromium). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/pptx-multi-style.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a ribbon style (Fill, Outline, Font Color, Bold, Font Size) that reaches only the first of several selected shapes
 * or takes one undo step per shape; Align / Distribute that move the wrong edge; Shift+Arrow that does not resize (or
 * resizes from the centre), Alt+Left / Right that do not turn the shape or let the browser go Back; Arrange > Rotate / Flip
 * that skip a shape; Shift+Arrow or Alt+Arrow acting on a shape while its text is edited (they extend the text selection);
 * and shape commands that stay enabled, or silently pick a shape, with nothing selected.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SLIDE = 'ppt/slides/slide2.xml';
const BODIES = ['TextBox 5', 'TextBox 9', 'TextBox 13']; // the three card bodies, shapes 4, 8 and 12 of the slide
const BODY_INDEX = [4, 8, 12];
const PX = 9525; // EMU per slide px
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const ARROW = (cmd) => BTN(`${cmd}-options`);

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const slideXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)[SLIDE]().toString('utf8');
};
const spOf = (xml, name) => {
	const sp = xml.split('<p:sp>').find((s) => s.includes(`name="${name}"`)) || '';
	return sp.slice(0, sp.indexOf('</p:sp>'));
};
const frameOf = (xml, name) => {
	const m = spOf(xml, name).match(/<a:xfrm([^>]*)><a:off x="(-?\d+)" y="(-?\d+)"\/><a:ext cx="(\d+)" cy="(\d+)"\/>/);
	if (!m) return null;
	const attr = (k) => (m[1].match(new RegExp(`${k}="(-?\\d+)"`)) || [])[1];
	return { x: +m[2], y: +m[3], cx: +m[4], cy: +m[5], rot: +(attr('rot') || 0) / 60000, flipH: /flipH="1"/.test(m[1]), flipV: /flipV="1"/.test(m[1]) };
};
const frames = (xml) => BODIES.map((n) => frameOf(xml, n));
const near = (a, b, tol = 2) => Math.abs(a - b) <= tol;
const turn = (deg) => ((deg % 360) + 360) % 360;

/** Poll the saved file until `pred(xml)` holds; each try waits two frames, not a fixed time. */
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		const xml = await slideXml(page);
		if (pred(xml)) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched; frames ${JSON.stringify(frames(xml))}`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};
const waitUi = (page, label, fn, arg) =>
	page.waitForFunction(fn, arg, { timeout: TIMEOUT, polling: 'raf' }).catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

async function open(page) {
	await page.addInitScript(() => {
		window.__errors = [];
		window.__altPrevented = [];
		// Bubble phase on window: runs after every element handler, so it sees whether one cancelled the default at once.
		window.addEventListener('keydown', (e) => {
			if (e.altKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) window.__altPrevented.push(e.defaultPrevented);
		});
	});
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitUi(page, 'viewer ready', () => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	});
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message)));
	await page.locator('.ox .pl > button').nth(1).click();
	await waitUi(page, 'slide 2 painted', () => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-12"]'));
	await waitUi(page, 'ribbon built', (s) => !!document.querySelector(s), BTN('home.bold'));
}

const waitSelected = (page, n) =>
	waitUi(page, `${n} selected`, (k) => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === k, n);

/** Select card bodies by a click on the top edge band (selects the shape without entering its text), Shift-click for the rest. */
async function selectBodies(page, which) {
	const edge = (i) =>
		page.evaluate((n) => {
			const r = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + 3 };
		}, BODY_INDEX[i]);
	const first = await edge(which[0]);
	await page.mouse.click(first.x, first.y);
	await waitSelected(page, 1);
	await page.keyboard.down('Shift');
	for (const i of which.slice(1)) {
		const p = await edge(i);
		await page.mouse.click(p.x, p.y);
	}
	await page.keyboard.up('Shift');
	await waitSelected(page, which.length);
	// A click on a text box leaves its text in edit; Esc steps to the selected shape, whose arrows act on the shape.
	if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) {
		await page.keyboard.press('Escape');
		await waitUi(page, 'the shape selected, not edited', () => !document.querySelector('nitro-pptx')._nxPptxEditing());
		await waitSelected(page, which.length);
	}
	await waitUi(page, 'shape commands enabled', (s) => !document.querySelector(s).disabled, BTN('home.bold'));
}

const arrangeItem = async (page, name) => {
	await page.locator(BTN('arrange')).click();
	await page.getByRole('menuitem', { name, exact: true }).click();
};
const pickSwatch = async (page, cmd, name) => {
	await page.locator(ARROW(cmd)).click();
	await page.getByRole('menuitem', { name, exact: true }).click();
};
const undo = (page) => page.keyboard.press('Control+z');

const cases = [
	{
		id: 'five-ribbon-styles-reach-all-three-shapes-one-undo-each',
		fn: async (page) => {
			await selectBodies(page, [0, 1, 2]);
			const all = (xml, pred) => BODIES.every((n) => pred(spOf(xml, n)));
			const effects = [
				['fill', () => pickSwatch(page, 'home.shape-fill', 'Light Green'), (sp) => sp.includes('<a:srgbClr val="92D050"/>')],
				['outline', () => pickSwatch(page, 'home.shape-outline', 'Dark Blue'), (sp) => /<a:ln[^>]*>.*<a:srgbClr val="002060"\/>/s.test(sp)],
				['font colour', () => pickSwatch(page, 'home.font-color', 'Dark Red'), (sp) => /<a:rPr[^>]*><a:solidFill><a:srgbClr val="C00000"\/>/.test(sp)],
				['bold', () => page.locator(BTN('home.bold')).click(), (sp) => /<a:rPr[^>]*\bb="1"/.test(sp)],
				['font size', () => page.locator(BTN('home.grow-font')).click(), (sp) => /<a:rPr[^>]*\bsz="2000"/.test(sp)],
			];
			for (const [name, apply, has] of effects) {
				await apply();
				await waitSaved(page, `${name} on all three shapes`, (xml) => all(xml, has));
			}
			for (let i = effects.length - 1; i >= 0; i--) {
				await undo(page);
				const [name, , has] = effects[i];
				await waitSaved(page, `one Ctrl+Z takes ${name} off all three shapes`, (xml) => all(xml, (sp) => !has(sp)));
				const xml = await slideXml(page);
				for (const [prev, , kept] of effects.slice(0, i)) check(all(xml, kept), `undoing ${name} also took ${prev} off a shape`);
			}
			check((await page.evaluate(() => window.__errors.length)) === 0, 'a style raised an error');
		},
	},
	{
		id: 'align-and-distribute-by-geometry',
		fn: async (page) => {
			// Make the three boxes differ: widen the middle one with Shift+Arrow and move it right with the arrows.
			const base = frameOf(await slideXml(page), BODIES[1]);
			await selectBodies(page, [1]);
			await page.keyboard.press('Shift+ArrowRight');
			for (let i = 0; i < 3; i++) await page.keyboard.press('ArrowRight');
			let xml = await waitSaved(page, 'the middle box widened and moved', (x) => {
				const f = frameOf(x, BODIES[1]);
				// The painted view holds whole slide pixels, so a move starts from the rounded left edge.
				return f && f.cx === base.cx + 8 * PX && f.x === (Math.round(base.x / PX) + 24) * PX;
			});
			const start = frames(xml);
			check(start[1].y === base.y && start[1].cy === base.cy, 'Shift+Arrow resize moved the top edge or changed the height');
			await selectBodies(page, [0, 1, 2]);
			const unchanged = (x) => frames(x).every((f, i) => f.x === start[i].x && f.cx === start[i].cx);

			await arrangeItem(page, 'Align Left');
			// The painted view holds whole pixels, so an edge can land up to half a pixel from the exact one.
			await waitSaved(page, 'Align Left', (x) => frames(x).every((f) => near(f.x, Math.min(...start.map((s) => s.x)), PX / 2) && !(f.x === start[2].x)));
			await undo(page);
			await waitSaved(page, 'one undo of Align Left', unchanged);

			await arrangeItem(page, 'Align Center');
			xml = await waitSaved(page, 'Align Center', (x) => {
				const c = frames(x).map((f) => f.x + f.cx / 2);
				return c.every((v) => near(v, c[0])) && !unchanged(x);
			});
			check(frames(xml).every((f, i) => f.cx === start[i].cx), 'Align Center changed a width');
			await undo(page);
			await waitSaved(page, 'one undo of Align Center', unchanged);

			await arrangeItem(page, 'Distribute Horizontally');
			xml = await waitSaved(page, 'Distribute Horizontally', (x) => {
				const [a, b, c] = frames(x);
				return near(b.x - (a.x + a.cx), c.x - (b.x + b.cx), PX) && b.x !== start[1].x;
			});
			const [a, , c] = frames(xml);
			check(a.x === start[0].x && c.x === start[2].x, 'Distribute moved an outer shape');
			await undo(page);
			await waitSaved(page, 'one undo of Distribute', unchanged);
		},
	},
	{
		id: 'shift-arrow-resizes-alt-arrow-rotates-menu-rotates-and-flips',
		fn: async (page) => {
			const f0 = frameOf(await slideXml(page), BODIES[0]);
			await selectBodies(page, [0]);
			await page.keyboard.press('Shift+ArrowRight');
			await waitSaved(page, 'Shift+Right widens by 8 px with the corner fixed', (x) => {
				const f = frameOf(x, BODIES[0]);
				return f.cx === f0.cx + 8 * PX && f.x === f0.x && f.y === f0.y && f.cy === f0.cy;
			});
			await page.keyboard.press('Control+Shift+ArrowDown');
			await waitSaved(page, 'Ctrl+Shift+Down grows by 1 px', (x) => frameOf(x, BODIES[0]).cy === (Math.round(f0.cy / PX) + 1) * PX);
			await page.keyboard.press('Shift+ArrowLeft');
			await waitSaved(page, 'Shift+Left shrinks by 8 px', (x) => frameOf(x, BODIES[0]).cx === f0.cx);
			await undo(page);
			await waitSaved(page, 'one undo of the shrink', (x) => frameOf(x, BODIES[0]).cx === f0.cx + 8 * PX);

			await page.keyboard.press('Alt+ArrowRight');
			await waitSaved(page, 'Alt+Right turns 15 degrees clockwise', (x) => near(frameOf(x, BODIES[0]).rot, 15, 0.01));
			await undo(page);
			await waitSaved(page, 'one undo of the turn', (x) => frameOf(x, BODIES[0]).rot === 0);
			await page.keyboard.press('Alt+ArrowLeft');
			await waitSaved(page, 'Alt+Left turns 15 degrees counter-clockwise', (x) => near(frameOf(x, BODIES[0]).rot, 345, 0.01));
			const prevented = await page.evaluate(() => window.__altPrevented);
			check(prevented.length === 2 && prevented.every(Boolean), `Alt+Left / Right left the browser default (history Back) alive: ${JSON.stringify(prevented)}`);

			// The menu turns and mirrors every selected shape, each as one undo step. (Turn the first box back first: a click
			// on the top edge of a turned box would miss it.)
			await undo(page);
			await waitSaved(page, 'one undo of the counter-clockwise turn', (x) => frameOf(x, BODIES[0]).rot === 0);
			await selectBodies(page, [0, 1, 2]);
			const start = frames(await slideXml(page));
			const all = (x, pred) => frames(x).every((f, i) => pred(f, start[i]));
			await arrangeItem(page, 'Rotate Right 90°');
			await waitSaved(page, 'Rotate Right 90 on all three', (x) => all(x, (f, s) => near(f.rot, turn(s.rot + 90), 0.01)));
			await undo(page);
			await waitSaved(page, 'one undo of Rotate Right', (x) => all(x, (f, s) => near(f.rot, s.rot, 0.01)));
			await arrangeItem(page, 'Rotate Left 90°');
			await waitSaved(page, 'Rotate Left 90 on all three', (x) => all(x, (f, s) => near(f.rot, turn(s.rot - 90), 0.01)));
			await undo(page);
			await waitSaved(page, 'one undo of Rotate Left', (x) => all(x, (f, s) => near(f.rot, s.rot, 0.01)));
			await arrangeItem(page, 'Flip Horizontal');
			await waitSaved(page, 'Flip Horizontal on all three', (x) => all(x, (f) => f.flipH && !f.flipV));
			await undo(page);
			await waitSaved(page, 'one undo of Flip Horizontal', (x) => all(x, (f) => !f.flipH));
			await arrangeItem(page, 'Flip Vertical');
			await waitSaved(page, 'Flip Vertical on all three', (x) => all(x, (f) => f.flipV && !f.flipH));
			await undo(page);
			await waitSaved(page, 'one undo of Flip Vertical', (x) => all(x, (f) => !f.flipV));
		},
	},
	{
		id: 'arrows-and-shift-arrow-still-edit-the-text-while-editing',
		fn: async (page) => {
			const f0 = frameOf(await slideXml(page), BODIES[0]);
			// A click on a glyph edits the text: dashed outline and a caret.
			const word = await page.evaluate(() => {
				const sp = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-text')[2].querySelectorAll('.pptxv-para span')].find((s) => s.textContent.trim());
				const q = sp.getBoundingClientRect();
				return { x: q.x + q.width / 2, y: q.y + q.height / 2 };
			});
			await page.mouse.click(word.x, word.y);
			await waitUi(page, "mode 'edit' after the click in the text", () => document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel')?.dataset.mode === 'edit');
			// Home, Right (caret after "F"), Shift+Right twice (selects "il"), then a typed letter replaces the selection.
			await page.keyboard.press('Home');
			await page.keyboard.press('ArrowRight');
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Alt+ArrowRight');
			await page.keyboard.press('Q');
			const xml = await waitSaved(page, 'the typed letter replaced the two selected characters', (x) => spOf(x, BODIES[0]).includes('<a:t>FQes never leave the device</a:t>'));
			const f = frameOf(xml, BODIES[0]);
			// The height follows the text (the box auto-fits it), so it is not compared: no resize, no move, no turn, no flip.
			const key = ({ x, y, cx, rot, flipH, flipV }) => JSON.stringify({ x, y, cx, rot, flipH, flipV });
			check(key(f) === key(f0), `Shift+Arrow or Alt+Arrow acted on the shape while its text was edited: ${key(f)} vs ${key(f0)}`);
		},
	},
	{
		id: 'nothing-selected-disables-shape-commands-and-refuses-them',
		fn: async (page) => {
			const before = await slideXml(page);
			check((await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length)) === 0, 'a shape started out selected');
			for (const cmd of ['home.bold', 'home.italic', 'home.grow-font', 'home.shape-fill', 'home.shape-outline', 'home.font-color']) {
				const off = await page.locator(BTN(cmd)).evaluate((b) => b.disabled);
				check(off, `${cmd} is enabled with nothing selected`);
			}
			await page.locator(BTN('arrange')).click();
			for (const name of ['Align Left', 'Rotate Right 90°', 'Flip Horizontal', 'Bring to Front']) {
				const off = await page.getByRole('menuitem', { name, exact: true }).evaluate((b) => b.disabled || b.getAttribute('aria-disabled') === 'true');
				check(off, `${name} is enabled with nothing selected`);
			}
			await page.keyboard.press('Escape');
			// Through the API the command is refused out loud, never applied to a shape nobody picked.
			const said = await page.evaluate(() => document.querySelector('nitro-pptx').shellAction('cmd', 'home.bold').then(() => 'resolved', (e) => String((e && e.message) || e)));
			check(/no_selection/.test(said) || (await page.evaluate(() => window.__errors.some((m) => /no_selection/.test(String(m))))), `Bold with nothing selected was not refused: ${said}`);
			// Shift+Arrow and Alt+Arrow with nothing selected do nothing at all.
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Alt+ArrowRight');
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
			check((await slideXml(page)) === before, 'a command or key with nothing selected changed the slide');
		},
	},
];

try {
	for (const c of cases.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
		const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		const page = await context.newPage();
		const errors = [];
		page.on('pageerror', (e) => errors.push(String(e)));
		const mark = failures.length;
		try {
			await open(page);
			await c.fn(page);
			if (errors.length) failures.push(`${c.id}: page errors: ${errors.join(' | ').slice(0, 200)}`);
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
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx multi style: ok');
process.exit(failures.length ? 1 : 0);
