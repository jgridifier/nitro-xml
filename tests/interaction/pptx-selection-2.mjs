// SPDX-License-Identifier: MIT
/**
 * PowerPoint selection that behaves like PowerPoint (#1214), on the built pptx-full demo (Chromium): triple-click
 * selects the paragraph under the pointer, Tab / Shift+Tab with no text edit cycle the slide's shapes in z-order and
 * wrap, Tab in text edit still indents, the slide rail multi-selects (Ctrl+click, Shift+click, Shift+Down) with Delete
 * and Duplicate acting on the set as ONE undo step, and a drag of two slides shows the insertion line and lands in the
 * right place with one undo. Real mouse and keyboard. State waits only: nothing here sleeps for a fixed time, and
 * every waitForFunction predicate is synchronous (an async predicate resolves at once); reads of the async content API
 * poll inside the page on animation frames.
 * Run: node tests/interaction/pptx-selection-2.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a triple-click selecting the whole shape's text (or the wrong paragraph); Tab with nothing selected walking
 * into the status bar, not selecting the first shape; Tab or Shift+Tab not wrapping, or a Tab in text edit cycling
 * shapes instead of indenting; a Ctrl+click or Shift+click on the rail selecting one slide; Delete or Duplicate on a
 * set acting on one slide, or taking more than one Ctrl+Z; a rail drag with no insertion line, a blank slot mid-drag,
 * a dragged set landing in the wrong place, or the drop taking more than one undo step.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const TIMEOUT = 20_000;
const WAIT = { timeout: TIMEOUT, polling: 'raf' };

const HELPERS = () => {
	const el = () => document.querySelector('nitro-pptx');
	const sr = () => el().shadowRoot;
	const btns = () => [...document.querySelectorAll('.pl > button')];
	window.__s = {
		n: () => btns().length,
		current: () => btns().findIndex((b) => b.getAttribute('aria-current') === 'true'),
		picked: () => btns().flatMap((b, i) => (b.hasAttribute('data-picked') ? [i] : [])),
		rect: (i) => {
			const r = btns()[i].getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		},
		canvas: () => (sr().querySelector('.dom [aria-roledescription=slide]') || { textContent: '' }).textContent,
		hostFocused: () => document.activeElement === el(),
		// Top-level shapes of the painted slide in z-order (document order), and the ones selected now.
		shapes: () => [...sr().querySelectorAll('[data-element-id]')].filter((e) => !e.parentElement.closest('[data-element-id]')).map((e) => e.getAttribute('data-element-id')),
		selected: () => [...sr().querySelectorAll('.pptx-sel[data-for]')].map((n) => n.dataset.for),
		live: () => (sr().querySelector('[data-nx-sr-live]') || { textContent: '' }).textContent,
		ins: () => {
			const i = document.querySelector('.nx-ghost .nx-ins');
			if (!i) return null;
			const r = i.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		},
		// A thumbnail shows its picture and is neither hidden nor transparent.
		visible: () => btns().map((b) => {
			const s = getComputedStyle(b);
			return s.visibility !== 'hidden' && Number(s.opacity) > 0.2 && !!b.querySelector('.th').dataset.live;
		}),
	};
};

const failures = [];
const check = (id, ok, msg) => ok || failures.push(`${id}: ${msg}`);
const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

/** Run `fn` in the page until it returns something truthy (polled on animation frames, bounded). */
const until = (page, label, fn, arg) =>
	step(
		label,
		page.evaluate(
			([src, a, ms]) =>
				new Promise((resolve, reject) => {
					const f = new Function('a', `return (${src})(a)`);
					const t0 = performance.now();
					const tick = () => {
						Promise.resolve(f(a)).then((v) => {
							if (v) return resolve(v);
							if (performance.now() - t0 > ms) return reject(new Error(`not met within ${ms} ms`));
							requestAnimationFrame(tick);
						}, reject);
					};
					tick();
				}),
			[fn.toString(), arg, TIMEOUT],
		),
	);

/** The deck's slide order as the first text of each slide (rail labels are positional, so read the content). */
const order = (page) =>
	page.evaluate(async () => {
		const c = await document.querySelector('nitro-pptx').getContent();
		return c.slides.map((s) => s.shapes.map((x) => x.text || '').join(' ').slice(0, 24));
	});
const same = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);
/** Wait until the deck's slide order is `want`. */
const untilOrder = (page, label, want) =>
	until(page, label, async (w) => {
		const c = await document.querySelector('nitro-pptx').getContent();
		const got = c.slides.map((s) => s.shapes.map((x) => x.text || '').join(' ').slice(0, 24));
		return got.length === w.length && got.every((x, i) => x === w[i]);
	}, want);
const savedSlide = async (page, name) => {
	const z = zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
	return z[name]().toString('utf8');
};

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const site = join(HERE, 'out/pptx-selection-2-site');
assemble(site);
const server = await startBuilt(site);
const browser = await pw.chromium.launch();

async function open() {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })).newPage();
	page.errors = [];
	page.on('pageerror', (e) => page.errors.push(String(e)));
	page.on('console', (m) => m.type() === 'error' && page.errors.push(m.text()));
	await page.addInitScript(HELPERS);
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step(
		'deck open',
		page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span') && window.__s.n() >= 5 && window.__s.visible().every(Boolean);
		}, null, { timeout: 60_000, polling: 'raf' }),
	);
	return page;
}
const clickThumb = async (page, i, modifiers) => {
	await page.locator('.pl > button').nth(i).click({ modifiers });
	await page.waitForFunction((n) => window.__s.current() === n, i, WAIT);
};
// The text range the caret module holds selected (the content API's getSelection() maps offsets through the opened deck's paragraph runs,
// which a deck typed into this session does not match).
const selection = (page) => page.evaluate(() => (document.querySelector('nitro-pptx')._nxPptxSel || {}).text ?? null);
const centre = (page, text) =>
	page.evaluate((t) => {
		for (const p of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')) {
			const s = p.querySelector('span');
			if (s && p.textContent === t) {
				const b = s.getBoundingClientRect();
				return { x: b.left + Math.min(b.width / 2, 24), y: b.top + b.height / 2 };
			}
		}
		return null;
	}, text);

try {
	// ---- triple-click selects one paragraph; Tab in text edit still indents ----
	{
		const page = await open();
		await clickThumb(page, 1);
		await page.waitForFunction(() => window.__s.canvas().includes('Files never leave the device'), null, WAIT);
		const triple = async (text) => {
			const at = await centre(page, text);
			if (!at) throw new Error(`no paragraph "${text}" on the slide: ${JSON.stringify(await page.evaluate(() => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')].map((p) => p.textContent)))}`);
			await page.mouse.move(at.x, at.y);
			for (let i = 0; i < 3; i++) {
				await page.mouse.down();
				await page.mouse.up();
			}
		};
		// The last text box of the slide gets two more paragraphs (nothing sits below it for its growth to overlap): three paragraphs.
		// Its own text is replaced by a short word first: a paragraph that wraps (it does in a wider fallback font) makes End stop at the end of
		// the visual line, as in PowerPoint, and the new paragraphs then split the old text and overflow the box they are clicked in.
		const old = await page.evaluate(() => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para')].pop().textContent);
		const first = 'First';
		const paras = [first, 'Second', 'Third'];
		const at0 = await centre(page, old);
		await page.mouse.click(at0.x, at0.y);
		await page.keyboard.press('Control+a');
		await page.keyboard.type(first);
		await page.waitForFunction((w) => window.__s.canvas().includes(w), first, WAIT);
		await page.keyboard.press('End');
		await page.keyboard.press('Enter');
		await page.keyboard.type('Second');
		await page.keyboard.press('Enter');
		await page.keyboard.type('Third');
		await page.waitForFunction(() => window.__s.canvas().includes('Third'), null, WAIT);
		await page.keyboard.press('Escape');
		await page.keyboard.press('Escape');
		const text = () => page.evaluate(() => (document.querySelector('nitro-pptx')._nxPptxSel || {}).text ?? null);
		// Catches: a triple-click selecting the whole shape's text (every paragraph) instead of the one under the pointer.
		await triple('Second');
		await until(page, 'triple-click selects', () => !!(document.querySelector('nitro-pptx')._nxPptxSel || {}).text);
		const mid = await text();
		check('triple-middle', mid === 'Second\n', `triple-click on the middle paragraph selected ${JSON.stringify(mid)}, want "Second\\n" (the paragraph and its mark)`);
		await page.keyboard.press('Escape');
		await page.keyboard.press('Escape');
		await triple('Third');
		await until(page, 'triple-click on the last paragraph', () => (document.querySelector('nitro-pptx')._nxPptxSel || {}).text === 'Third');
		await triple(first);
		await until(page, 'triple-click on the first paragraph', (w) => (document.querySelector('nitro-pptx')._nxPptxSel || {}).text === w, `${first}\n`);
		// Ctrl+A in text edit still selects all of the shape's text.
		await page.keyboard.press('Control+a');
		await until(page, 'Ctrl+A selects all text', (w) => (document.querySelector('nitro-pptx')._nxPptxSel || {}).text === w, paras.join('\n'));

		// Catches: Tab in a text box cycling to another shape (or leaving the slide) instead of demoting the paragraph.
		const levelOnes = async () => ((await savedSlide(page, 'ppt/slides/slide2.xml')).match(/<a:pPr\b[^>]*\blvl="1"/g) || []).length;
		const before = await levelOnes();
		await triple('Third');
		await until(page, 'Third selected', () => (document.querySelector('nitro-pptx')._nxPptxSel || {}).text === 'Third');
		await page.keyboard.press('ArrowLeft'); // collapses to the start of the paragraph
		await until(page, 'the selection collapsed', () => !document.querySelector('nitro-pptx')._nxPptxSel);
		await until(page, 'the text box is the selection', () => window.__s.selected().length === 1);
		const inBox = await page.evaluate(() => window.__s.selected());
		await page.keyboard.press('Tab');
		// The saved package is polled once per two animation frames, for at most 600 polls.
		let levels = before;
		for (let i = 0; i < 600 && levels <= before; i++) {
			levels = await levelOnes();
			if (levels <= before) await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
		}
		check('tab-indents', levels > before, `Tab in text edit left ${levels} paragraphs at level 1 (${before} before)`);
		check('tab-stays', same(await page.evaluate(() => window.__s.selected()), inBox) && (await page.evaluate(() => window.__s.hostFocused())), 'Tab in text edit changed the selected shape or moved focus');
		check('triple-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- Tab / Shift+Tab cycle the slide's shapes in z-order, wrapping round ----
	{
		const page = await open();
		const corner = await page.evaluate(() => {
			const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide]').getBoundingClientRect();
			return { x: r.right - 6, y: r.bottom - 6 };
		});
		await page.mouse.click(corner.x, corner.y); // focus the slide; nothing under the pointer
		await page.keyboard.press('Escape');
		await until(page, 'nothing selected', () => window.__s.selected().length === 0 && window.__s.hostFocused());
		const shapes = await page.evaluate(() => window.__s.shapes());
		check('tab-shapes', shapes.length >= 2, `the first slide has ${shapes.length} top-level shapes`);
		// Catches: Tab with nothing selected moving focus to the status bar, or not taking the first shape.
		for (let i = 0; i < shapes.length; i++) {
			await page.keyboard.press('Tab');
			await until(page, `Tab ${i + 1} selects shape ${i + 1}`, (w) => window.__s.selected().join() === w, shapes[i]);
			check(`tab-focus-${i}`, await page.evaluate(() => window.__s.hostFocused()), `focus left the slide on Tab ${i + 1}`);
		}
		// Catches: Tab past the front-most shape ending the cycle instead of wrapping to the back-most.
		await page.keyboard.press('Tab');
		await until(page, 'Tab wraps to the first shape', (w) => window.__s.selected().join() === w, shapes[0]);
		// Catches: Shift+Tab from the back-most shape not wrapping to the front-most.
		await page.keyboard.press('Shift+Tab');
		await until(page, 'Shift+Tab wraps to the last shape', (w) => window.__s.selected().join() === w, shapes[shapes.length - 1]);
		await page.keyboard.press('Shift+Tab');
		await until(page, 'Shift+Tab steps back', (w) => window.__s.selected().join() === w, shapes[shapes.length - 2]);
		// The new selection is spoken through the viewer's live region.
		await until(page, 'selection announced', () => window.__s.live().length > 0);
		// Catches: Esc then Tab doing nothing, or Tab from nothing picking the last shape.
		await page.keyboard.press('Escape');
		await until(page, 'Esc clears the selection', () => window.__s.selected().length === 0);
		await page.keyboard.press('Tab');
		await until(page, 'Esc then Tab selects the first shape', (w) => window.__s.selected().join() === w, shapes[0]);
		// F6 still moves focus out of the slide to the next region, so a keyboard user can leave it.
		await page.keyboard.press('F6');
		await until(page, 'F6 leaves the slide', () => !window.__s.hostFocused());
		check('tab-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- rail multi-select: Ctrl+click, Shift+click, Shift+Down; Delete and Duplicate as one undo step ----
	{
		const page = await open();
		const base = await order(page);
		check('rail-base', base.length >= 5 && new Set(base).size === base.length, `deck slides are not distinguishable by text: ${JSON.stringify(base)}`);
		await clickThumb(page, 0);
		// Catches: Ctrl+click selecting just the clicked slide (replacing, not adding to, the selection).
		await clickThumb(page, 2, ['Control']);
		await until(page, 'Ctrl+click adds', () => window.__s.picked().join() === '0,2');
		check('ctrl-shows-clicked', (await page.evaluate(() => window.__s.current())) === 2, 'the main view is not on the slide last clicked');
		await clickThumb(page, 2, ['Control']);
		await until(page, 'Ctrl+click toggles off', () => window.__s.picked().length === 0);
		// Catches: Shift+click selecting just the clicked slide, not the range from the anchor.
		await clickThumb(page, 1);
		await clickThumb(page, 3, ['Shift']);
		await until(page, 'Shift+click selects the range', () => window.__s.picked().join() === '1,2,3');
		// Catches: Shift+Down not extending the selection (or moving the single selection).
		await page.keyboard.press('Shift+ArrowDown');
		await until(page, 'Shift+Down extends', () => window.__s.picked().join() === '1,2,3,4' && window.__s.current() === 4);
		await page.keyboard.press('Shift+ArrowUp');
		await until(page, 'Shift+Up shrinks', () => window.__s.picked().join() === '1,2,3' && window.__s.current() === 3);

		// Catches: Delete removing only the current slide of the set, or the set taking more than one undo to restore.
		await page.keyboard.press('Delete');
		await untilOrder(page, 'Delete removes the whole set', [base[0], ...base.slice(4)]);
		await page.keyboard.press('Control+z');
		await untilOrder(page, 'one Ctrl+Z restores the set', base);

		// Catches: Duplicate copying only the current slide, or the copies taking more than one undo to remove.
		await clickThumb(page, 0);
		await clickThumb(page, 1, ['Shift']);
		await until(page, 'two selected', () => window.__s.picked().join() === '0,1');
		await page.keyboard.press('Control+d');
		await untilOrder(page, 'Duplicate copies both', [base[0], base[0], base[1], base[1], ...base.slice(2)]);
		await until(page, 'the copies are selected', () => window.__s.picked().join() === '1,3');
		await page.keyboard.press('Control+z');
		await untilOrder(page, 'one Ctrl+Z removes both copies', base);
		check('rail-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- rail drag of two slides: insertion line, no blank slot, lands in the right place, one undo ----
	{
		const page = await open();
		const base = await order(page);
		await clickThumb(page, 0);
		await clickThumb(page, 1, ['Shift']);
		await until(page, 'two selected', () => window.__s.picked().join() === '0,1');
		const r = await page.evaluate(() => [0, 1, 2, 3].map((i) => window.__s.rect(i)));
		const x = r[0].x + r[0].w / 2;
		const y0 = r[0].y + r[0].h / 2;
		// Drop between slide 4 and slide 5: below slide 4's midline.
		const y1 = r[3].y + r[3].h - 6;
		await page.mouse.move(x, y0);
		await page.mouse.down();
		await page.mouse.move(x, y0 + 20, { steps: 4 });
		await page.mouse.move(x, y1, { steps: 30 });
		// Catches: no insertion line while dragging; a line that is not at the drop position (the top of the third slot).
		await until(page, 'insertion line at the drop position', (a) => {
			const i = window.__s.ins();
			return !!i && i.w > 40 && i.h >= 2 && i.h <= 6 && Math.abs(i.y + i.h / 2 - a.y) <= 4;
		}, { y: r[2].y });
		// Catches: slots going blank mid-drag (every thumbnail keeps its picture and stays visible).
		check('drag-no-blank', await page.evaluate(() => window.__s.visible().every(Boolean)), 'a rail slot is blank or hidden during the drag');
		check('drag-badge', await page.evaluate(() => document.querySelector('.nx-ghost .nx-badge')?.textContent === '2'), 'the lifted copy does not show that two slides are dragged');
		await page.mouse.up();
		// The set lands together, in order, between slides 4 and 5.
		await untilOrder(page, 'drop moves the set', [base[2], base[3], base[0], base[1], ...base.slice(4)]);
		await until(page, 'drag settled', () => !document.querySelector('.nx-ghost') && !document.querySelector('.pl[data-lift]') && window.__s.picked().join() === '2,3');
		// Catches: the drop taking more than one undo step to put both slides back.
		await page.keyboard.press('Control+z');
		await untilOrder(page, 'one Ctrl+Z puts both back', base);
		check('drag-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}
} catch (e) {
	failures.push(`threw: ${e.message}`);
} finally {
	await browser.close();
	server.close();
}

if (failures.length) {
	console.error(`pptx-selection-2: FAIL\n- ${failures.join('\n- ')}`);
	process.exit(1);
}
console.log('pptx-selection-2: ok');
