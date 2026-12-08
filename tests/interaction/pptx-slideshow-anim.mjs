// SPDX-License-Identifier: MIT
/**
 * PowerPoint Slide Show transitions and build animations on the built pptx-full demo (Chromium).
 * Run: node tests/interaction/pptx-slideshow-anim.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a show started while the previous one was still closing (its late fullscreen exit ended the new show, so Alt+F5 right after Esc showed no Presenter View); a build step waited on through a transient animation (a repaint mid-step or a slow runner made the next key finish the step instead of playing the next one, so the slide never advanced); a file's transition not played (no WAAPI animation on the two stacked layers, or a layer left
 * over afterwards); build steps firing in the wrong order or skipping ahead to the next slide; Left not
 * undoing one build; a previous slide not shown in its finished state; advance-after not advancing;
 * prefers-reduced-motion still sliding; an unsupported transition failing silently; B not blanking;
 * a saved, unedited deck losing its p:transition / p:timing.
 * Presenter View: no second window (or no notes, no next-slide preview, no counter), navigation that
 * does not reach the audience window or does not come back, B not blanking both, Esc leaving the
 * popup open, the popup-blocked and Alt+F5 in-page fallback missing. State waits only: no timing sleeps.
 */
import { mkdirSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';
import { buildShowDeck } from './pptx-show-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-slideshow-anim/site');
const SHOTS = process.env.PPTX_SHOW_SHOTS || '';

mkdirSync(join(HERE, 'out/pptx-slideshow-anim'), { recursive: true });
assemble(SITE);
const server = await startBuilt(SITE);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch(process.env.NITRO_CHROME ? { executablePath: process.env.NITRO_CHROME } : {});
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const deck = buildShowDeck(join(ROOT, 'demo/samples/deck.pptx'));

const T = 20_000;
/** Every waitForFunction on `page` fails with the test line that called it and the last state the show was seen in (a bare Playwright timeout names neither). */
const labelled = (page, what) => {
	const wait = page.waitForFunction.bind(page);
	page.waitForFunction = (fn, arg, opts) => {
		const at = (new Error().stack.split('\n').filter((l) => l.includes('pptx-slideshow-anim.mjs'))[1] || '').trim();
		return wait(fn, arg, opts).catch(async (e) => {
			const seen = await page
				.evaluate(() => {
					const sr = document.querySelector('nitro-pptx')?.shadowRoot;
					return {
						counter: sr?.querySelector('[data-nitro-slideshow] [aria-live]')?.textContent.trim(),
						show: !!sr?.querySelector('[data-nitro-slideshow]'),
						animations: sr?.getAnimations().length,
						fullscreen: !!document.fullscreenElement,
						events: (window.__ss || []).map((x) => x.state + ':' + x.slide + (x.index != null ? '/' + x.index : '')).join(' '),
					};
				})
				.catch((x) => `page gone: ${x.message}`);
			throw new Error(`${what} wait ${at} timed out; last seen ${JSON.stringify(seen)}\n${e.message}`);
		});
	};
	return page;
};
const open = async (context) => {
	const page = labelled(await context.newPage(), 'page');
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	const painted = () =>
		page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return !!(e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]') && document.querySelectorAll('.pl > button').length >= 2);
		}, null, { timeout: 60_000 });
	await painted();
	// The demo opens its own sample first; a file chosen while that loads can lose the race.
	await page.setInputFiles('input[type=file]', { name: 'show.pptx', mimeType: 'application/octet-stream', buffer: deck.bytes });
	await page.waitForFunction(() => /show/.test(document.querySelector('[data-doc]')?.textContent || ''), null, { timeout: 60_000 });
	await painted();
	await page.evaluate(() => {
		window.__ss = [];
		document.addEventListener('nitro-slideshow', (e) => window.__ss.push({ state: e.detail.state, slide: e.detail.slide, ...e.detail }));
	});
	return { page, errors };
};
const events = (page, state) => page.evaluate((s) => window.__ss.filter((e) => e.state === s), state);
const counter = (page) => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow] [aria-live]')?.textContent.trim() || '');
const waitCounter = (page, n) =>
	page.waitForFunction((n) => new RegExp(`^Slide ${n} of`).test(document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow] [aria-live]')?.textContent.trim() || ''), n, { timeout: T });
const waitEvent = (page, state, n) =>
	page.waitForFunction(([s, n]) => window.__ss.filter((e) => e.state === s).length >= n, [state, n], { timeout: T }).catch(async (e) => {
		throw new Error(`waiting for ${n} "${state}" event(s); saw ${JSON.stringify(await page.evaluate(() => window.__ss))}\n${e.message}`);
	});
/** Element id of each build target of slide 1, read once from the engine. */
let IDS = {};
const vis = (page, spid) =>
	page.evaluate(([id]) => {
		const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id="${id}"]`);
		return n ? getComputedStyle(n).visibility : 'missing';
	}, [IDS[spid]]);
const waitVis = (page, spid, want) =>
	page.waitForFunction(([id, want]) => {
		const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id="${id}"]`);
		return !!n && getComputedStyle(n).visibility === want;
	}, [IDS[spid], want], { timeout: T });
const layers = (page) => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-nxss-layer]').length);
const waitIdle = (page) => page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.getAnimations().length === 0, null, { timeout: T });
const shot = async (page, name) => SHOTS && (mkdirSync(SHOTS, { recursive: true }), page.screenshot({ path: join(SHOTS, name) }));
/** Press a key and wait until the show reacts (an animation exists or the counter moved). */
const press = (page, key) => page.keyboard.press(key);
const startShow = async (page, from = 0) => {
	await page.evaluate((n) => document.querySelector('nitro-pptx').startSlideShow({ from: n }), from);
	await page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]'), null, { timeout: T });
	await waitEvent(page, 'start', 1);
};

try {
	// ---- normal motion ----
	const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, reducedMotion: 'no-preference' });
	const { page, errors } = await open(ctx);
	IDS = await page.evaluate(async () => {
		const d = document.querySelector('nitro-pptx')._d;
		const msg = await d._request('sa', () => d._worker.postMessage({ type: 'sa', op: 'host-slideshow', arg: '0' }));
		return JSON.parse(msg.result).targets;
	});
	await startShow(page, 0);
	await waitCounter(page, 1);
	await waitVis(page, '3', 'hidden');
	check((await vis(page, '3')) === 'hidden' && (await vis(page, '4')) === 'hidden', 'build targets are visible before their entrance');
	await shot(page, 'slide1-before-builds.png');

	// Build 1: fade in spid 3. A WAAPI animation exists on the shape, finishes, and the slide has not changed.
	await press(page, 'ArrowRight');
	await waitEvent(page, 'build', 1);
	check((await events(page, 'build'))[0].animations > 0, 'click 1 played no animation on its shape');
	check((await vis(page, '3')) === 'visible', 'click 1 did not show TextBox 2');
	check((await vis(page, '4')) === 'hidden', 'click 1 also showed Rectangle 3 (steps out of order)');
	check((await counter(page)).startsWith('Slide 1 of'), `click 1 left slide 1 (${await counter(page)})`);
	// Build 2: fly in spid 4.
	await press(page, 'Space');
	await waitEvent(page, 'build', 2);
	check((await vis(page, '4')) === 'visible', 'click 2 did not fly in Rectangle 3');
	await shot(page, 'slide1-builds-2.png');
	// Back: undo build 2 only.
	await press(page, 'ArrowLeft');
	await waitEvent(page, 'build', 3);
	check((await vis(page, '4')) === 'hidden' && (await vis(page, '3')) === 'visible', 'Left did not undo exactly one build');
	check((await counter(page)).startsWith('Slide 1 of'), 'Left on a build left slide 1');
	// Forward again, then build 3 (fade out spid 3).
	await press(page, 'ArrowRight');
	await waitEvent(page, 'build', 4);
	await press(page, 'ArrowRight');
	await waitEvent(page, 'build', 5);
	check((await vis(page, '3')) === 'hidden' && (await vis(page, '4')) === 'visible', 'click 3 did not exit TextBox 2');
	check((await counter(page)).startsWith('Slide 1 of'), 'build clicks left slide 1');

	// Next click: slide 2 with its push transition on two stacked layers.
	await press(page, 'ArrowRight');
	await waitEvent(page, 'transition-start', 1);
	const ts = (await events(page, 'transition-start'))[0];
	check(ts.type === 'push' && ts.animations === 2, `slide 2 transition is not a 2-layer push (${JSON.stringify(ts)})`);
	check(ts.dur === 1000, `push spd=slow should run 1000 ms (${ts.dur})`);
	const mid = await page.evaluate(() => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const on = sr.getAnimations().filter((a) => a.effect.target.hasAttribute('data-nxss-layer'));
		return { n: on.length, props: [...new Set(on.flatMap((a) => a.effect.getKeyframes().flatMap((k) => Object.keys(k))))].filter((p) => !['offset', 'computedOffset', 'easing', 'composite'].includes(p)) };
	});
	check(mid.n === 2, `expected two layer animations while pushing, saw ${mid.n}`);
	check(mid.props.every((p) => ['transform', 'opacity', 'clipPath'].includes(p)), `transition animates non-composited properties: ${mid.props}`);
	await shot(page, 'slide2-push-start.png');
	await waitEvent(page, 'transition-end', 1);
	const te = (await events(page, 'transition-end'))[0];
	check(te.states.length === 2 && te.states.every((s) => s === 'finished'), `push animations did not finish (${JSON.stringify(te.states)})`);
	await waitCounter(page, 2);
	await waitIdle(page);
	check((await layers(page)) === 0, 'transition layers left in the DOM after the push');
	check((await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.v').style.visibility)) === '', 'the live slide stayed hidden after the transition');

	// Back to slide 1: finished state, no transition.
	const before = (await events(page, 'transition-start')).length;
	await press(page, 'ArrowLeft');
	await waitCounter(page, 1);
	await waitVis(page, '4', 'visible');
	check((await vis(page, '3')) === 'hidden' && (await vis(page, '4')) === 'visible', 'going back did not show slide 1 in its finished state');
	check((await events(page, 'transition-start')).length === before, 'going back played a transition');

	// Slide 3: p14 vortex (mc:AlternateContent), then advance-after 1.2 s lands on slide 4 with no key.
	await press(page, '3');
	await press(page, 'Enter');
	await waitEvent(page, 'transition-start', 2);
	const vt = (await events(page, 'transition-start'))[1];
	check(vt.type === 'vortex' && vt.dur === 700, `slide 3 transition is not the p14 vortex at 700 ms (${JSON.stringify(vt)})`);
	await waitCounter(page, 4);
	await waitEvent(page, 'transition-start', 3);
	check((await events(page, 'transition-start'))[2].type === 'fade', 'advance-after did not run slide 4 fade');
	await waitEvent(page, 'transition-end', 3);

	// Slide 5: unsupported honeycomb falls back to a cross-fade and says so.
	await press(page, '5');
	await press(page, 'Enter');
	await waitCounter(page, 5);
	await page.waitForFunction(() => window.__ss.some((e) => e.state === 'debug' && /honeycomb/.test((e.notes || []).join(' '))), null, { timeout: T });
	const dbg = (await events(page, 'debug')).flatMap((e) => e.notes).join(' | ');
	check(/honeycomb/.test(dbg) && /cross-fade/.test(dbg), `no debug note for the unsupported honeycomb (${dbg})`);
	await waitEvent(page, 'transition-end', 4);

	// B blanks, B returns; any other key returns without navigating.
	await press(page, 'b');
	check(await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]').getAttribute('data-blank') === 'black'), 'B did not black the screen');
	await shot(page, 'black.png');
	await press(page, 'b');
	check(await page.evaluate(() => !document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]').hasAttribute('data-blank')), 'second B did not restore the slide');
	await press(page, 'w');
	await press(page, 'ArrowLeft');
	check(await page.evaluate(() => !document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]').hasAttribute('data-blank')) && (await counter(page)).startsWith('Slide 5'), 'a key on the white screen did not just return to the slide');

	await press(page, 'Escape');
	await page.waitForFunction(() => !document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]'), null, { timeout: T });
	check((await vis(page, '3')) !== 'hidden', 'build styles leaked into the editor after the show ended');

	// Saved, unedited: the transitions and the timing tree are still in the file.
	const saved = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const z = zipEntries(saved);
	const s1 = z['ppt/slides/slide1.xml']().toString('utf8');
	const s3 = z['ppt/slides/slide3.xml']().toString('utf8');
	check(s1.includes('<p:timing>') && s1.includes('presetID="2"'), 'saved deck lost the slide 1 p:timing');
	check(z['ppt/slides/slide2.xml']().toString('utf8').includes('<p:push dir="l"/>') && /p14:vortex/.test(s3) && /p14:dur="700"/.test(s3), 'saved deck lost its transitions');
	check(errors.length === 0, `page errors: ${errors}`);
	await ctx.close();

	// ---- prefers-reduced-motion: short fade instead of the push, builds appear at once ----
	const rctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, reducedMotion: 'reduce' });
	const r = await open(rctx);
	await startShow(r.page, 0);
	await waitCounter(r.page, 1);
	await waitVis(r.page, '3', 'hidden');
	await press(r.page, 'ArrowRight');
	await waitVis(r.page, '3', 'visible');
	await press(r.page, '2');
	await press(r.page, 'Enter');
	await waitEvent(r.page, 'transition-start', 1);
	const rt = (await events(r.page, 'transition-start'))[0];
	check(rt.dur === 150, `reduced motion: expected a 150 ms fade, got ${rt.dur} ms`);
	await waitEvent(r.page, 'transition-end', 1);
	const moved = await r.page.evaluate(() => window.__ss.some((e) => e.state === 'debug' && /approximated/.test((e.notes || []).join(''))));
	check(!moved, 'reduced motion still reported the push as approximated');
	await rctx.close();
	// ---- Presenter View: popup window with a postMessage channel ----
	const pctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
	const pp = await open(pctx);
	const page2 = pp.page;
	await page2.getByTestId('status-notes').click();
	await page2.waitForFunction(() => !!document.querySelector('[data-testid=notes-text]'), null, { timeout: T });
	const typeNotes = async (rail, text) => {
		await page2.locator('.pl > button').nth(rail).click();
		await page2.waitForFunction((n) => new RegExp(`^Slide ${n + 1}\\b`).test(document.querySelector('[data-pos]')?.textContent || ''), rail, { timeout: T });
		await page2.waitForFunction(() => document.querySelector('[data-testid=notes-text]')?.value === '', null, { timeout: T });
		await page2.click('[data-testid=notes-text]');
		await page2.keyboard.type(text, { delay: 10 });
		await page2.waitForFunction((t) => document.querySelector('[data-testid=notes-text]')?.value === t, text, { timeout: T });
	};
	await typeNotes(1, 'Second slide notes');
	await typeNotes(2, 'Third slide notes');
	const [popup0] = await Promise.all([
		page2.waitForEvent('popup'),
		page2.evaluate(() => document.querySelector('nitro-pptx').startSlideShow({ from: 1, presenter: true })),
	]);
	const popup = labelled(popup0, 'popup');
	await waitEvent(page2, 'presenter', 1);
	check((await events(page2, 'presenter'))[0].mode === 'popup', `presenter did not open a popup (${JSON.stringify((await events(page2, 'presenter'))[0])})`);
	const pvText = (sel) => popup.evaluate((s) => document.querySelector(s)?.textContent ?? null, sel);
	const waitPv = (sel, want) => popup.waitForFunction(([s, w]) => document.querySelector(s)?.textContent === w, [sel, want], { timeout: T });
	await waitPv('[data-testid=pv-notes]', 'Second slide notes');
	await waitPv('[data-testid=pv-count]', '2 / 5');
	await popup.waitForFunction(() => ['pv-current', 'pv-next'].every((id) => !!document.querySelector(`[data-testid=${id}]`)?.shadowRoot?.querySelector('[data-element-id]')), null, { timeout: T });
	if (SHOTS) await popup.screenshot({ path: join(SHOTS, 'presenter-popup.png') });
	// Presenter -> audience: N advances the audience window.
	await popup.keyboard.press('n');
	await waitCounter(page2, 3);
	await waitPv('[data-testid=pv-count]', '3 / 5');
	await waitPv('[data-testid=pv-notes]', 'Third slide notes');
	// Audience -> presenter: Left in the audience window moves the presenter back.
	await page2.keyboard.press('ArrowLeft');
	await waitCounter(page2, 2);
	await waitPv('[data-testid=pv-count]', '2 / 5');
	// B blanks the audience, B restores.
	await popup.keyboard.press('b');
	await page2.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]').getAttribute('data-blank') === 'black', null, { timeout: T });
	await popup.keyboard.press('b');
	await page2.waitForFunction(() => !document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]').hasAttribute('data-blank'), null, { timeout: T });
	// Prev / Next buttons, number + Enter, font size and timer controls.
	await popup.getByRole('button', { name: 'Next (N)' }).click();
	await waitCounter(page2, 3);
	await popup.getByRole('button', { name: 'Previous (P)' }).click();
	await waitCounter(page2, 2);
	await popup.keyboard.press('5');
	await popup.keyboard.press('Enter');
	await waitCounter(page2, 5);
	await popup.waitForFunction(() => !!document.querySelector('.pv-end') && !document.querySelector('.pv-end').hidden, null, { timeout: T });
	const fs0 = await popup.evaluate(() => parseFloat(document.querySelector('[data-testid=pv-notes]').style.fontSize));
	await popup.getByRole('button', { name: 'Larger notes text' }).click();
	check((await popup.evaluate(() => parseFloat(document.querySelector('[data-testid=pv-notes]').style.fontSize))) > fs0, 'the notes font-size control did nothing');
	await popup.getByRole('button', { name: 'Pause the timer' }).click();
	check((await popup.getByRole('button', { name: 'Resume the timer' }).getAttribute('aria-pressed')) === 'true', 'timer pause did not toggle');
	await popup.getByRole('button', { name: 'Reset the timer' }).click();
	await waitPv('[data-testid=pv-timer]', '0:00:00');
	// Esc in the presenter ends the show and closes the popup.
	await popup.keyboard.press('Escape');
	await page2.waitForFunction(() => !document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-slideshow]'), null, { timeout: T });
	await popup.waitForEvent('close', { timeout: T }).catch(() => {});
	check(popup.isClosed(), 'the presenter window stayed open after the show ended');
	check(pp.errors.length === 0, `page errors: ${pp.errors}`);
	await pctx.close();

	// ---- popup blocked: Presenter View in this window; Alt+F5 asks for it directly ----
	const bctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
	await bctx.addInitScript(() => {
		window.open = () => null;
	});
	const bp = await open(bctx);
	// From slide 4, not slide 2: Right from slide 2 lands on slide 3, which the file advances after 1.2 s, so a slow runner saw "4 / 5" and never "3 / 5".
	await bp.page.evaluate(() => document.querySelector('nitro-pptx').startSlideShow({ from: 3, presenter: true }));
	await waitEvent(bp.page, 'presenter', 1);
	const inl = (await events(bp.page, 'presenter'))[0];
	check(inl.mode === 'inline' && /blocked/.test(inl.reason || ''), `blocked popup did not fall back in-page (${JSON.stringify(inl)})`);
	await bp.page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-presenter] [data-testid=pv-next]')?.shadowRoot?.querySelector('[data-element-id]') != null, null, { timeout: T });
	await shot(bp.page, 'presenter-inline.png');
	await press(bp.page, 'ArrowRight');
	await bp.page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-presenter] [data-testid=pv-count]')?.textContent === '5 / 5', null, { timeout: T });
	await press(bp.page, 'Escape');
	await bp.page.waitForFunction(() => !document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-presenter]'), null, { timeout: T });
	await bp.page.evaluate(() => {
		const v = document.querySelector('nitro-pptx').shadowRoot.querySelector('.v');
		v.focus();
		v.dispatchEvent(new KeyboardEvent('keydown', { key: 'F5', code: 'F5', altKey: true, bubbles: true, cancelable: true, composed: true }));
	});
	await bp.page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nitro-presenter]'), null, { timeout: T });
	await bctx.close();
} finally {
	await browser.close();
	server.close();
	rmSync(join(HERE, 'out/pptx-slideshow-anim'), { recursive: true, force: true });
}
if (failures.length) {
	console.error('FAIL pptx slide show animation:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok: pptx slide show transitions, builds, auto-advance, reduced motion, debug note, blank screen');
