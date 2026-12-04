// SPDX-License-Identifier: MIT
/**
 * PowerPoint Slide Show (#921) on the built pptx-full demo (Chromium).
 * Run: node tests/interaction/pptx-slideshow.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: F5 doing nothing (browser reload) while the viewer has focus; F5 swallowed while
 * focus is outside any pptx viewer; the show not starting from slide 1 / the current slide;
 * Right/Left/Home/End/number+Enter/click navigation; Esc leaving the editor on the wrong slide;
 * no full-viewport overlay when the Fullscreen API is refused; an overlay with no role,
 * no keyboard focus or no aria-live slide counter; startSlideShow/endSlideShow and the
 * nitro-slideshow events missing.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-slideshow-site');
const SHOTS = process.env.PPTX_SLIDESHOW_SHOTS || '';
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
const browser = await pw.chromium.launch(process.env.HOST_API_CHROME ? { executablePath: process.env.HOST_API_CHROME } : {});
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const open = async (context) => {
	const page = await context.newPage();
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await page.waitForTimeout(500);
	return page;
};
const shot = async (page, name) => {
	if (!SHOTS) return;
	mkdirSync(SHOTS, { recursive: true });
	await page.screenshot({ path: join(SHOTS, name) });
};
/** Editor position text, e.g. "Slide 2 of 5" (the status bar). */
const editorPos = (page) => page.evaluate(() => (document.querySelector('[data-pos]') || {}).textContent || '');
const overlay = (page) =>
	page.evaluate(() => {
		const el = document.querySelector('nitro-pptx');
		const o = el.shadowRoot.querySelector('[data-nitro-slideshow]');
		if (!o) return null;
		const r = o.getBoundingClientRect();
		const live = o.querySelector('[aria-live]');
		return {
			role: o.getAttribute('role'),
			label: o.getAttribute('aria-label'),
			focused: el.shadowRoot.activeElement === o,
			counter: live ? live.textContent.trim() : null,
			polite: live ? live.getAttribute('aria-live') : null,
			mode: el.getAttribute('data-slideshow'),
			fullscreen: document.fullscreenElement === el,
			rect: { x: r.x, y: r.y, w: r.width, h: r.height },
			vw: innerWidth,
			vh: innerHeight,
			text: el.shadowRoot.querySelector('[aria-roledescription=slide]')?.textContent || '',
			slide: (() => {
				const r = el.shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
				return { x: r.x, y: r.y, w: r.width, h: r.height };
			})(),
			selection: el.shadowRoot.querySelectorAll('.pptx-sel, [data-pptx-handle]').length +
				[...el.shadowRoot.querySelectorAll('.nxs, .nxph, .nxpc')].filter((n) => getComputedStyle(n).display !== 'none').length,
		};
	});
const settle = (page) => page.waitForTimeout(450);
const counter = async (page) => (await overlay(page))?.counter;
/** Focus the slide canvas the way a user does: click empty slide background. */
const focusViewer = async (page) => {
	const r = await page.evaluate(() => {
		const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { x: s.x, y: s.y, w: s.width, h: s.height };
	});
	await page.mouse.click(r.x + r.w * 0.03, r.y + r.h * 0.92);
	await settle(page);
};

try {
	// Run 1: the Fullscreen API works (or at least is attempted); run 2: it is refused and the overlay must cover the viewport.
	for (const refuse of [false, true]) {
		const tag = refuse ? 'overlay' : 'fullscreen';
		const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		if (refuse) await context.addInitScript(() => { Element.prototype.requestFullscreen = () => Promise.reject(new TypeError('denied')); });
		const page = await open(context);
		await focusViewer(page);
		check((await editorPos(page)).includes('Slide 1 of'), `${tag}: editor did not start on slide 1 (${await editorPos(page)})`);

		// Select the title first: the show must not draw selection chrome over the slide.
		await page.mouse.click(...(await page.evaluate(() => {
			const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
			return [r.x + r.width * 0.3, r.y + r.height * 0.5];
		})));
		await settle(page);
		// F5 from the viewer: swallows the reload, starts at slide 1.
		const reloadPrevented = await page.evaluate(() => {
			const v = document.querySelector('nitro-pptx').shadowRoot.querySelector('.v');
			v.focus();
			const e = new KeyboardEvent('keydown', { key: 'F5', code: 'F5', bubbles: true, cancelable: true, composed: true });
			v.dispatchEvent(e);
			return e.defaultPrevented;
		});
		check(reloadPrevented, `${tag}: F5 with the viewer focused was not preventDefault-ed (browser would reload)`);
		await settle(page);
		let o = await overlay(page);
		check(!!o, `${tag}: F5 did not open the slide show overlay`);
		if (o) {
			check(o.role === 'dialog' && !!o.label, `${tag}: overlay has no role=dialog and aria-label (${o.role}/${o.label})`);
			check(o.focused, `${tag}: overlay does not hold keyboard focus`);
			check(o.polite === 'polite' && /^Slide 1 of \d+$/.test(o.counter || ''), `${tag}: aria-live counter is not "Slide 1 of N" (${o.polite}/${o.counter})`);
			check(Math.abs(o.rect.w - o.vw) < 2 && Math.abs(o.rect.h - o.vh) < 2, `${tag}: overlay is not full-viewport (${o.rect.w}x${o.rect.h} in ${o.vw}x${o.vh})`);
			if (refuse) check(o.mode === 'overlay' && !o.fullscreen, `${tag}: refused fullscreen did not fall back to the overlay (${o.mode})`);
			else check(o.mode === 'fullscreen' || o.mode === 'overlay', `${tag}: data-slideshow mode missing (${o.mode})`);
		}
		if (o) {
			// The slide is upscaled to fill the viewport (editor fit stops at 100%) and centred with black bars.
			const want = Math.min(o.vw, o.vh * (16 / 9));
			check(Math.abs(o.slide.w - want) < 4, `${tag}: slide is ${o.slide.w}px wide, expected it to fill ${want}px`);
			check(Math.abs(o.slide.x + o.slide.w / 2 - o.vw / 2) < 4 && Math.abs(o.slide.y + o.slide.h / 2 - o.vh / 2) < 4, `${tag}: slide is not centred (${JSON.stringify(o.slide)})`);
			check(o.selection === 0, `${tag}: ${o.selection} selection outline/handle nodes drawn over the slide`);
		}
		await shot(page, `${tag}-slide1.png`);
		const slide1Text = o ? o.text : '';

		await page.keyboard.press('ArrowRight');
		await settle(page);
		o = await overlay(page);
		check(!!o && /^Slide 2 of \d+$/.test(o.counter || ''), `${tag}: ArrowRight did not show slide 2 (${o && o.counter})`);
		check(!!o && o.text !== slide1Text, `${tag}: slide 2 painted the same content as slide 1`);
		await shot(page, `${tag}-slide2.png`);

		await page.keyboard.press('Escape');
		await settle(page);
		check((await overlay(page)) === null, `${tag}: Esc did not close the overlay`);
		check((await editorPos(page)).includes('Slide 2 of'), `${tag}: after Esc the editor is not on slide 2 (${await editorPos(page)})`);
		check(await page.evaluate(() => !document.fullscreenElement), `${tag}: still fullscreen after Esc`);

		// Shift+F5 from the current slide (2).
		await page.evaluate(() => {
			const v = document.querySelector('nitro-pptx').shadowRoot.querySelector('.v');
			v.focus();
			v.dispatchEvent(new KeyboardEvent('keydown', { key: 'F5', code: 'F5', shiftKey: true, bubbles: true, cancelable: true, composed: true }));
		});
		await settle(page);
		check((await counter(page)) && /^Slide 2 of/.test(await counter(page)), `${tag}: Shift+F5 did not start on the current slide 2 (${await counter(page)})`);

		// Navigation keys.
		const nav = async (key, want, label) => {
			await page.keyboard.press(key);
			await settle(page);
			const c = await counter(page);
			check(new RegExp(`^Slide ${want} of`).test(c || ''), `${tag}: ${label} expected slide ${want}, got ${c}`);
		};
		await nav('Space', 3, 'Space');
		await nav('ArrowDown', 4, 'ArrowDown');
		await nav('PageDown', 5, 'PageDown');
		await nav('ArrowUp', 4, 'ArrowUp');
		await nav('PageUp', 3, 'PageUp');
		await nav('ArrowLeft', 2, 'ArrowLeft');
		await nav('End', 5, 'End');
		await nav('Home', 1, 'Home');
		// Number + Enter.
		await page.keyboard.press('4');
		await page.keyboard.press('Enter');
		await settle(page);
		check(/^Slide 4 of/.test((await counter(page)) || ''), `${tag}: "4" Enter did not jump to slide 4 (${await counter(page)})`);
		// Click advances.
		await page.mouse.click(720, 450);
		await settle(page);
		check(/^Slide 5 of/.test((await counter(page)) || ''), `${tag}: click did not advance to slide 5 (${await counter(page)})`);
		await page.keyboard.press('Escape');
		await settle(page);
		check((await editorPos(page)).includes('Slide 5 of'), `${tag}: after Esc the editor is not on slide 5 (${await editorPos(page)})`);

		// Focus outside any pptx viewer: F5 must stay the browser's reload.
		const outside = await page.evaluate(() => {
			document.activeElement && document.activeElement.blur && document.activeElement.blur();
			const e = new KeyboardEvent('keydown', { key: 'F5', code: 'F5', bubbles: true, cancelable: true, composed: true });
			document.body.dispatchEvent(e);
			return e.defaultPrevented;
		});
		check(!outside, `${tag}: F5 outside the viewer was preventDefault-ed (reload broken)`);
		await settle(page);
		check((await overlay(page)) === null, `${tag}: F5 outside the viewer started a show`);

		const hasTab = (await page.locator('[role=tab][data-t="Slide Show"]').count()) > 0;
		check(hasTab || refuse, 'ribbon has no Slide Show tab');
		if (!refuse && hasTab) {
			// Slide Show ribbon tab: both commands present with real icons; From Current Slide starts where the editor is.
			await page.locator('[role=tab][data-t="Slide Show"]').click();
			const rb = await page.evaluate(() => {
				const tab = document.querySelector('[role=tab][data-t="Slide Show"]');
				const panel = document.querySelector('#ox-p');
				const names = ['From Beginning', 'From Current Slide'];
				return {
					labelledOk: !!tab.id && !/\s/.test(tab.id) && panel.getAttribute('aria-labelledby') === tab.id,
					buttons: names.map((n) => {
						const b = [...panel.querySelectorAll('button')].find((x) => x.textContent.trim() === n);
						return { n, found: !!b, icon: b ? (b.querySelector('svg')?.innerHTML || '').length : 0, disabled: b ? b.disabled : null };
					}),
				};
			});
			check(rb.labelledOk, 'Slide Show tab id has whitespace or the panel is not labelled by it');
			for (const b of rb.buttons) {
				check(b.found, `ribbon has no "${b.n}" button`);
				check(b.icon > 20, `"${b.n}" has no real icon`);
			}
			await page.locator('#ox-p button', { hasText: 'From Beginning' }).click();
			await settle(page);
			check(/^Slide 1 of/.test((await counter(page)) || ''), `ribbon From Beginning (editor on slide 5) did not start at slide 1 (${await counter(page)})`);
			await page.keyboard.press('ArrowRight');
			await page.keyboard.press('Escape');
			await settle(page);
			await page.locator('#ox-p button', { hasText: 'From Current Slide' }).click();
			await settle(page);
			check(/^Slide 2 of/.test((await counter(page)) || ''), `ribbon From Current Slide (editor on slide 2) did not start at slide 2 (${await counter(page)})`);
			await page.keyboard.press('Escape');
			await settle(page);
			// Host API + events.
			const api = await page.evaluate(async () => {
				try {
				const el = document.querySelector('nitro-pptx');
				const ev = [];
				el.addEventListener('nitro-slideshow', (e) => ev.push(e.detail));
				await el.startSlideShow({ from: 2 });
				const during = el.shadowRoot.querySelector('[data-nitro-slideshow] [aria-live]')?.textContent.trim();
				await el.endSlideShow();
				const after = el.shadowRoot.querySelector('[data-nitro-slideshow]');
				return { during, after: !!after, ev, pos: el.getPosition().slide };
				} catch (e) {
					return { during: '', after: false, ev: [], pos: -1, error: String(e) };
				}
			});
			check(!api.error, `host API threw: ${api.error}`);
			check(/^Slide 3 of/.test(api.during || ''), `startSlideShow({from:2}) did not show slide 3 (${api.during})`);
			check(!api.after, 'endSlideShow() left the overlay open');
			check(api.ev.length === 2 && api.ev[0].state === 'start' && api.ev[1].state === 'end' && api.ev[1].slide === 2, `nitro-slideshow events wrong: ${JSON.stringify(api.ev)}`);
			check(api.pos === 2, `getPosition().slide after endSlideShow is ${api.pos}, expected 2`);
		}
		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx slide show:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx slide show: F5 / Shift+F5, keyboard + click navigation, Esc returns to the shown slide, overlay fallback, host API');
