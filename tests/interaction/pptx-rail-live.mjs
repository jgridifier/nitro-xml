// SPDX-License-Identifier: MIT
/**
 * The PowerPoint slide rail on the built pptx-full demo (Chromium), lane 7 of #557: live thumbnails, lifted-ghost
 * drag-reorder, one Tab stop, and a context menu whose rows all work. Real mouse and keyboard. Waits on state only:
 * nothing here sleeps for a fixed time, and every waitForFunction predicate is synchronous (an async predicate
 * resolves at once); reads of the async content API poll inside the page on animation frames.
 * Run: node tests/interaction/pptx-rail-live.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * Env: PPTX_RAIL_FRAME_GATE=1 fails on a drag frame p95 over 20 ms or any long task (the release-build gate; without it
 * the numbers are only printed, for dev wasm). PPTX_RAIL_SHOTS=<dir> saves screenshots (never inside the repo).
 *
 * Catches: a move or typed edit leaving the slide's rail thumbnail stale; a thumbnail re-rendered on every key
 * instead of once the typing settles; a rail drag with no lifted thumbnail or no gap opening; Esc dropping the slide
 * anyway; a drop that does not reorder the deck; every thumbnail being its own Tab stop; a context-menu row that
 * does nothing, or Delete / Ctrl+D / Ctrl+M (listed in the menu) not working with the rail focused.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { pct } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const TIMEOUT = 20_000;
const WAIT = { timeout: TIMEOUT, polling: 'raf' };
const GATE = process.env.PPTX_RAIL_FRAME_GATE === '1';
const SHOTS = process.env.PPTX_RAIL_SHOTS || '';

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const HELPERS = () => {
	const el = () => document.querySelector('nitro-pptx');
	const sr = () => el().shadowRoot;
	const btns = () => [...document.querySelectorAll('.pl > button')];
	window.__r = {
		n: () => btns().length,
		th: (i) => btns()[i].querySelector('.th'),
		html: (i) => (btns()[i].querySelector('.th').shadowRoot || { innerHTML: '' }).innerHTML,
		text: (i) => (btns()[i].querySelector('.th').shadowRoot || { textContent: '' }).textContent,
		live: (i) => !!btns()[i].querySelector('.th').dataset.live,
		rect: (i) => {
			const r = btns()[i].getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		},
		ghost: () => {
			// The lifted copy lives in a fixed layer outside the rail (`.nx-ghost`), so the rail's overflow cannot clip it.
			const g = document.querySelector('.nx-ghost button');
			if (!g) return null;
			const r = g.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height, i: btns().findIndex((b) => b.dataset.g === g.dataset.g), shadow: getComputedStyle(g).boxShadow, transform: g.style.transform };
		},
		lifted: () => !!document.querySelector('.pl[data-lift]') || !!document.querySelector('.nx-ghost'),
		tabbable: () => btns().filter((b) => b.tabIndex >= 0).length,
		activeInRail: () => !!document.activeElement && !!document.activeElement.closest && !!document.activeElement.closest('.pl'),
		current: () => btns().findIndex((b) => b.getAttribute('aria-current') === 'true'),
		slideText: () => (sr().querySelector('[aria-roledescription=slide]') || { textContent: '' }).textContent,
		// Counts how often a slide is mounted into thumbnail `i`'s shadow root.
		watch: (i) => {
			window.__mounts = 0;
			const root = btns()[i].querySelector('.th').shadowRoot;
			new MutationObserver((rs) => {
				for (const r of rs) for (const n of r.addedNodes) if (n.nodeType === 1 && n.matches('[aria-roledescription=slide]')) window.__mounts++;
			}).observe(root, { childList: true });
		},
	};
};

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

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const site = join(HERE, 'out/pptx-rail-live-site');
assemble(site);
const server = await startBuilt(site);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })).newPage();
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
	await page.addInitScript(HELPERS);
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step(
		'deck open',
		page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span') && window.__r.n() >= 5 && window.__r.live(0);
		}, null, { timeout: 60_000, polling: 'raf' }),
	);
	const shot = (name) => (SHOTS ? page.screenshot({ path: join(SHOTS, name), clip: { x: 0, y: 0, width: 520, height: 900 } }) : null);
	await shot('rail-rest.png');

	// ---- one Tab stop (T7) ----
	check((await page.evaluate(() => window.__r.tabbable())) === 1, 'the rail is not a single Tab stop');
	await page.evaluate(() => document.querySelectorAll('.pl > button')[window.__r.current()].focus());
	await page.keyboard.press('Tab');
	check(!(await page.evaluate(() => window.__r.activeInRail())), 'Tab from the current thumbnail stayed inside the rail');
	await page.keyboard.press('Shift+Tab');
	check(await page.evaluate(() => window.__r.activeInRail() && document.activeElement.getAttribute('aria-current') === 'true'), 'Shift+Tab did not return to the current thumbnail');
	await page.keyboard.press('ArrowDown');
	await step('arrow moves the current slide', page.waitForFunction(() => window.__r.current() === 1 && document.activeElement === document.querySelectorAll('.pl > button')[1], null, WAIT));
	check((await page.evaluate(() => window.__r.tabbable())) === 1, 'after an arrow the rail has more than one Tab stop');
	await page.keyboard.press('Home');
	await step('Home', page.waitForFunction(() => window.__r.current() === 0, null, WAIT));

	// ---- live thumbnails (T1): typing ----
	const word = await page.evaluate(() => {
		for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
			if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
				const rng = document.createRange();
				rng.setStart(s.firstChild, 0);
				rng.setEnd(s.firstChild, 3);
				const b = rng.getBoundingClientRect();
				return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
			}
		}
		return null;
	});
	if (!word) throw new Error('title span "Nitro" not found');
	const before = await page.evaluate(() => window.__r.text(0));
	await page.evaluate(() => window.__r.watch(0));
	await page.mouse.dblclick(word.x, word.y);
	await step('editing', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc'), null, WAIT));
	const TYPED = 'ZQ rail live check';
	await page.keyboard.type(TYPED, { delay: 0 });
	await step('typing reaches the slide', page.waitForFunction((t) => window.__r.slideText().includes(t), TYPED.replace(/\s+/g, ' '), WAIT));
	await step('the thumbnail shows the typed text', page.waitForFunction((t) => window.__r.text(0).includes(t), TYPED, WAIT));
	const mounts = await page.evaluate(() => window.__mounts);
	// Dev wasm can pause between keys longer than the settle window, so allow a few; one per key is the bug.
	check(mounts >= 1 && mounts * 3 <= TYPED.length, `${TYPED.length} typed keys mounted the thumbnail ${mounts} times (want once the typing settled)`);
	check(!(await page.evaluate((b) => window.__r.text(0) === b, before)), 'thumbnail text unchanged after typing');
	await shot('rail-after-edit.png');

	// ---- live thumbnails (T1): a move ----
	const sel = await page.evaluate(() => {
		const s = document.querySelector('nitro-pptx').shadowRoot;
		const tops = [...s.querySelectorAll('[data-element-id]')].filter((e) => !e.parentElement.closest('[data-element-id]'));
		const e = tops.find((n) => n.getAttribute('data-pptx-kind') === 'shape') || tops[tops.length - 1];
		const r = e.getBoundingClientRect();
		return { id: e.getAttribute('data-element-id'), x: r.x + r.width - 14, y: r.y + r.height / 2 };
	});
	await page.keyboard.press('Escape'); // leave text editing
	await page.mouse.click(sel.x, sel.y);
	await step('shape selected', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel'), null, WAIT));
	const thumbShape = (id) => page.evaluate((i) => {
		const root = window.__r.th(0).shadowRoot;
		const n = root && [...root.querySelectorAll('[data-element-id]')].find((e) => e.getAttribute('data-element-id') === i);
		return n ? n.style.left + '|' + n.style.top : null;
	}, id);
	const at0 = await thumbShape(sel.id);
	await page.evaluate(() => window.__r.watch(0));
	// Plain arrows nudge the selected shape; Shift+Arrow now resizes it (left/top stay put), so it is not a move.
	for (let i = 0; i < 6; i++) await page.keyboard.press('ArrowRight');
	await step('the thumbnail follows the move', page.waitForFunction(([i, b]) => {
		const root = window.__r.th(0).shadowRoot;
		const n = root && [...root.querySelectorAll('[data-element-id]')].find((e) => e.getAttribute('data-element-id') === i);
		return !!n && n.style.left + '|' + n.style.top !== b;
	}, [sel.id, at0], WAIT));
	const moveMounts = await page.evaluate(() => window.__mounts);
	check(moveMounts >= 1 && moveMounts <= 2, `six nudges mounted the thumbnail ${moveMounts} times`);

	// ---- drag reorder (T2) ----
	const base = await order(page);
	check(base.length >= 5 && new Set(base).size === base.length, `deck slides are not distinguishable by text: ${JSON.stringify(base)}`);
	const r0 = await page.evaluate(() => window.__r.rect(0));
	const r2 = await page.evaluate(() => window.__r.rect(2));
	const startY = r0.y + r0.h / 2;
	const dropY = r2.y + r2.h - 8; // below slide 3's midline: slide 1 lands third
	await page.evaluate(() => {
		window.__fr = [];
		window.__lt = 0;
		let last = performance.now();
		window.__frOn = true;
		const tick = (t) => {
			window.__fr.push(t - last);
			last = t;
			if (window.__frOn) requestAnimationFrame(tick);
		};
		requestAnimationFrame(tick);
		new PerformanceObserver((l) => (window.__lt += l.getEntries().length)).observe({ entryTypes: ['longtask'] });
	});
	await page.mouse.move(r0.x + 60, startY);
	await page.mouse.down();
	await page.mouse.move(r0.x + 60, startY + 20, { steps: 4 });
	await step('ghost lifted', page.waitForFunction(() => !!window.__r.ghost() && window.__r.ghost().i === 0, null, WAIT));
	const steps = 40;
	for (let s = 1; s <= steps; s++) await page.mouse.move(r0.x + 60, startY + 20 + ((dropY - startY - 20) * s) / steps);
	// The lifted thumbnail follows the pointer (its centre within 2 px of the pointer's offset), is scaled and elevated.
	await step(
		'ghost follows the pointer',
		page.waitForFunction(([y0, y1, r]) => {
			const g = window.__r.ghost();
			return !!g && Math.abs(g.y + g.h / 2 - (r.y + r.h / 2 + (y1 - y0))) <= 2;
		}, [startY, dropY, r0], WAIT),
	);
	const g = await page.evaluate(() => window.__r.ghost());
	check(g.w > r0.w * 1.01 && g.shadow !== 'none', `ghost is not lifted (width ${g.w} vs ${r0.w}, shadow ${g.shadow})`);
	// The neighbours slide apart: slide 2 and 3 have moved up one slot, so slide 3's old place is empty.
	await step('neighbours opened the gap', page.waitForFunction(([top]) => Math.abs(window.__r.rect(1).y - top) <= 1, [r0.y], WAIT));
	await shot('rail-mid-drag.png');
	// Esc cancels: back where it was, nothing reordered.
	await page.keyboard.press('Escape');
	await step('Esc settles the drag', page.waitForFunction(() => !window.__r.lifted(), null, WAIT));
	await page.mouse.up();
	await step('slide 1 is back in place', page.waitForFunction(([y]) => Math.abs(window.__r.rect(0).y - y) <= 1 && Math.abs(window.__r.rect(1).y - window.__r.rect(0).y - window.__r.rect(0).h) < 40, [r0.y], WAIT));
	check(same(await order(page), base), 'Esc reordered the deck');
	check((await page.evaluate(() => window.__r.current())) === 0, 'the click after a cancelled drag navigated');

	// Drop: slide 1 lands third.
	await page.mouse.move(r0.x + 60, startY);
	await page.mouse.down();
	await page.mouse.move(r0.x + 60, startY + 20, { steps: 4 });
	await step('ghost lifted again', page.waitForFunction(() => !!window.__r.ghost(), null, WAIT));
	for (let s = 1; s <= steps; s++) await page.mouse.move(r0.x + 60, startY + 20 + ((dropY - startY - 20) * s) / steps);
	await step('gap open', page.waitForFunction(([top]) => Math.abs(window.__r.rect(1).y - top) <= 1, [r0.y], WAIT));
	await page.mouse.up();
	const want = [base[1], base[2], base[0], ...base.slice(3)];
	await page.evaluate((w) => (window.__want = w), want[2]);
	await until(page, 'drop reorders the deck', async () => {
		const c = await document.querySelector('nitro-pptx').getContent();
		return c.slides[2].shapes.map((x) => x.text || '').join(' ').slice(0, 24) === window.__want;
	});
	check(same(await order(page), want), `drop gave ${JSON.stringify(await order(page))}, want ${JSON.stringify(want)}`);
	await step('rail settled', page.waitForFunction(() => !window.__r.lifted() && [...document.querySelectorAll('.pl > button')].every((b) => !b.style.transform), null, WAIT));
	// Thumbnails rebuilt after the drop show the slides at once (no placeholder frame): every one is live.
	check(await page.evaluate(() => [0, 1, 2].every((i) => window.__r.live(i))), 'a thumbnail lost its picture after the reorder');
	const frames = await page.evaluate(() => {
		window.__frOn = false;
		return { fr: window.__fr.slice(2), lt: window.__lt };
	});
	const p95 = pct(frames.fr, 95);
	console.log(`drag frames: n=${frames.fr.length} p50=${pct(frames.fr, 50).toFixed(1)} p95=${p95.toFixed(1)} max=${Math.max(...frames.fr).toFixed(1)} ms, long tasks=${frames.lt}`);
	if (GATE) {
		check(p95 < 20, `drag frame p95 ${p95.toFixed(1)} ms is over 20 ms`);
		check(frames.lt === 0, `${frames.lt} long tasks (over 50 ms) during the drag`);
	}

	// Alt+Down still moves a slide from the keyboard, and focus stays on it.
	await page.evaluate(() => document.querySelectorAll('.pl > button')[2].focus());
	await page.keyboard.press('Alt+ArrowUp');
	await until(page, 'Alt+Up reorders', async () => (await document.querySelector('nitro-pptx').getContent()).slides[1].shapes.map((x) => x.text || '').join(' ').slice(0, 24) === window.__want, null);
	await step('focus stays on the moved slide after Alt+Up', page.waitForFunction(() => document.activeElement === document.querySelectorAll('.pl > button')[1], null, WAIT));

	// ---- context menu (T5): every row works ----
	const n0 = (await order(page)).length;
	const menu = async (index) => {
		const b = await page.evaluate((i) => {
			const r = window.__r.rect(i);
			return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
		}, index);
		await page.mouse.click(b.x, b.y, { button: 'right' });
		await step('menu open', page.waitForFunction(() => !!document.querySelector('.nx-cx [role=menuitem]'), null, WAIT));
	};
	const rows = () => page.evaluate(() => [...document.querySelectorAll('.nx-cx [role=menuitem]')].map((r) => ({ name: r.textContent, key: r.dataset.k || '', off: r.getAttribute('aria-disabled') === 'true' })));
	await menu(1);
	const listed = await rows();
	check(JSON.stringify(listed.map((r) => [r.name, r.key])) === JSON.stringify([['Cut', 'Ctrl+X'], ['Copy', 'Ctrl+C'], ['Paste', 'Ctrl+V'], ['New Slide', 'Ctrl+M'], ['Duplicate Slide', 'Ctrl+D'], ['Delete Slide', 'Del'], ['Layout', ''], ['Add Section', '']]), `menu rows: ${JSON.stringify(listed)}`);
	// Paste stays off until a slide is copied (as in PowerPoint); every other row works on a four-slide-plus deck.
	check(listed.every((r) => r.off === (r.name === 'Paste')), `a menu row is disabled on a four-slide-plus deck, or Paste is on with nothing copied: ${JSON.stringify(listed)}`);
	await shot('rail-menu.png');
	await page.getByRole('menuitem', { name: 'New Slide' }).click();
	await step('New Slide row', page.waitForFunction((n) => window.__r.n() === n + 1, n0, WAIT));
	await menu(1);
	await page.getByRole('menuitem', { name: 'Duplicate Slide' }).click();
	await step('Duplicate Slide row', page.waitForFunction((n) => window.__r.n() === n + 2, n0, WAIT));
	await menu(1);
	await page.getByRole('menuitem', { name: 'Delete Slide' }).click();
	await step('Delete Slide row', page.waitForFunction((n) => window.__r.n() === n + 1, n0, WAIT));
	// The shortcuts the menu lists work with the rail focused.
	await page.evaluate(() => document.querySelectorAll('.pl > button')[window.__r.current()].focus());
	await page.keyboard.press('Control+d');
	await step('Ctrl+D on the rail', page.waitForFunction((n) => window.__r.n() === n + 2, n0, WAIT));
	await page.keyboard.press('Control+m');
	await step('Ctrl+M on the rail', page.waitForFunction((n) => window.__r.n() === n + 3, n0, WAIT));
	await step('focus stays in the rail', page.waitForFunction(() => window.__r.activeInRail(), null, WAIT));
	await page.keyboard.press('Delete');
	await step('Delete on the rail', page.waitForFunction((n) => window.__r.n() === n + 2, n0, WAIT));

	// ---- the rail follows the current slide ----
	await page.setViewportSize({ width: 1440, height: 520 });
	const inRail = (i) => {
		const b = document.querySelectorAll('.pl > button')[i];
		const [r, p] = [b.getBoundingClientRect(), b.closest('.pane').getBoundingClientRect()];
		return b.getAttribute('aria-current') === 'true' && r.top >= p.top - 1 && r.bottom <= p.bottom + 1;
	};
	const showSlide = (i) => page.evaluate((k) => document.querySelector('nitro-pptx').shellAction('sheet', document.querySelectorAll('.pl > button')[k].dataset.g), i);
	const lastSlide = (await page.evaluate(() => window.__r.n())) - 1;
	// Catches: the current slide changing (PageDown, New Slide, Find) with its thumbnail left out of sight in the rail.
	await showSlide(lastSlide);
	await step('the rail scrolls down to the current slide', page.waitForFunction(inRail, lastSlide, WAIT));
	await showSlide(0);
	await step('the rail scrolls back up to the current slide', page.waitForFunction(inRail, 0, WAIT));

	check(errors.length === 0, `page errors: ${JSON.stringify(errors.slice(0, 3))}`);
} finally {
	await browser.close();
	server.close();
}

if (failures.length) {
	console.error(`FAIL pptx rail live:\n  ${failures.join('\n  ')}`);
	process.exit(1);
}
console.log('ok pptx rail live: thumbnails follow edits (once per settle), drag lifts and cancels, one Tab stop, menu rows work');
