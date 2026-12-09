// SPDX-License-Identifier: MIT
/**
 * Empty-placeholder prompts ("Click to add title") on the built pptx-full demo (Chromium), lane 11 of #557.
 * Run: node tests/interaction/pptx-placeholder-prompts.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a New Slide that shows blank boxes instead of PowerPoint's prompts; a click into the prompt that leaves the
 * prompt under the caret or puts no caret in the empty shape; typed text that does not replace the prompt; a prompt that
 * does not come back after the text is deleted and the shape left; a prompt (or its dashed outline) leaking into the rail
 * thumbnail clone, Slide Show or the saved file.
 * Waits are on state (synchronous page predicates), never on a fixed delay.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const site = join(HERE, 'out/pptx-placeholder-prompts-site');
assemble(site);
const server = await startBuilt(site);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const T = { timeout: 30_000, polling: 'raf' };

/** Page-side view of the prompts and the edit chrome. `sr` is the viewer's shadow root. */
const SNAP = () => {
	const el = document.querySelector('nitro-pptx');
	const sr = el.shadowRoot;
	const prompts = [...sr.querySelectorAll('.pptx-ph-prompt')].map((p) => {
		const r = p.getBoundingClientRect();
		return {
			text: p.textContent.replace(/\s+/g, ' ').trim(),
			visible: getComputedStyle(p).visibility !== 'hidden',
			state: p.dataset.state,
			x: r.x + r.width / 2,
			y: r.y + Math.min(r.height / 2, 60),
			inOverlay: !!p.closest('.pptx-overlay'),
		};
	});
	const sel = sr.querySelector('.pptx-sel');
	const c = sr.querySelector('.nxpc');
	const texts = [...sr.querySelectorAll('.dom [data-pptx-element] .pptxv-para')].map((p) => p.textContent);
	return {
		prompts,
		boxes: sr.querySelectorAll('.pptx-ph-box').length,
		mode: sel ? sel.dataset.mode : null,
		caret: getComputedStyle(c).display !== 'none',
		texts,
		slides: document.querySelectorAll('.pl > button').length,
		current: [...document.querySelectorAll('.pl > button')].findIndex((b) => b.getAttribute('aria-current') === 'true'),
	};
};
const snap = (page) => page.evaluate(SNAP);
/** Wait until `pred(snapshot, arg)` (a sync, self-contained function) holds; on timeout report the last snapshot. */
const waitState = async (page, pred, arg, what) => {
	try {
		await page.waitForFunction(([snapSrc, predSrc, a]) => new Function('s', 'a', `return (${predSrc})((${snapSrc})(), a)`)(null, a), [SNAP.toString(), pred.toString(), arg], T);
	} catch (e) {
		throw new Error(`${what}: not reached; last state ${JSON.stringify(await snap(page))}`, { cause: e });
	}
};
const visible = (s, text) => s.prompts.filter((p) => p.visible && p.text === text);

const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
const errors = [];
page.on('pageerror', (e) => errors.push(String(e)));
page.on('dialog', (d) => d.accept());
const bytesOf = async () => Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
const promptTextIn = (buf) => {
	const z = zipEntries(buf);
	return Object.keys(z).filter((n) => /\.xml$/.test(n) && /Click (icon )?to add/.test(z[n]().toString('utf8')));
};

try {
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && !e.document._eR && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span') && document.querySelectorAll('.pl > button').length >= 2;
	}, null, T);
	const before = await snap(page);
	check(before.prompts.length === 0 && before.boxes === 0, `a filled slide shows prompts: ${JSON.stringify(before.prompts)}`);
	const n0 = before.slides;

	// ---- New Slide: both empty placeholders show their prompt in the overlay layer ----
	await page.getByRole('tab', { name: 'Home', exact: true }).click();
	// The face adds a slide with the current slide's layout (this deck's slide 1 is Blank), so pick Title and Content in the gallery.
	await page.locator('[data-testid="ribbon-command-slide-options"]').click();
	await page.getByRole('menuitemradio', { name: 'Title and Content', exact: true }).click();
	await waitState(page, (s, n) => s.slides === n + 1 && s.current === 1 && s.prompts.some((p) => p.visible && p.text === 'Click to add title'), n0, 'New Slide shows "Click to add title"');
	const fresh = await snap(page);
	check(visible(fresh, 'Click to add text').length === 1, `no "Click to add text" prompt: ${JSON.stringify(fresh.prompts)}`);
	check(fresh.prompts.every((p) => p.inOverlay), 'a prompt is outside the .pptx-overlay layer (a thumbnail clone would carry it)');
	check(fresh.boxes === 2, `expected a dashed box per empty placeholder, got ${fresh.boxes}`);
	const dashed = await page.evaluate(() => getComputedStyle(document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-ph-box')).borderTopStyle);
	check(dashed === 'dashed', `placeholder outline is ${dashed}, expected dashed`);
	const strayBullet = await page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [data-pptx-bullet-marker]'));
	check(!strayBullet, 'an empty body placeholder paints a stray bullet');

	// ---- Click the title prompt: caret in the empty shape, prompt gone ----
	const title = fresh.prompts.find((p) => p.text === 'Click to add title');
	await page.mouse.click(title.x, title.y);
	await waitState(page, (s) => s.mode === 'edit' && s.caret && s.prompts.every((p) => p.text !== 'Click to add title' || !p.visible), null, 'click on the title prompt: dashed edit outline, caret, prompt hidden');
	const editing = await snap(page);
	check(visible(editing, 'Click to add text').length === 1, 'the other placeholder lost its prompt while the title is edited');

	// ---- Type: the text replaces the prompt; Esc leaves it ----
	await page.keyboard.type('Hello');
	await waitState(page, (s) => s.texts.includes('Hello'), null, 'typed text shows in the title');
	await page.keyboard.press('Escape');
	await waitState(page, (s) => s.mode === 'select' && s.prompts.length === 1 && s.prompts[0].text === 'Click to add text', null, 'after Esc: the title shows "Hello", only the body prompt remains');
	const typed = await snap(page);
	check(typed.texts.includes('Hello'), `title text missing: ${JSON.stringify(typed.texts)}`);

	// ---- The rail thumbnail of this slide is a clone of it: no prompt, no outline ----
	await waitState(page, () => { const th = document.querySelector('.pl > button[aria-current=true] .th[data-live]'); return !!th && !!th.shadowRoot && th.shadowRoot.textContent.includes('Hello'); }, null, 'the current rail thumbnail shows the typed slide');
	const thumb = await page.evaluate(() => {
		const th = document.querySelector('.pl > button[aria-current=true] .th');
		return { text: th.shadowRoot.textContent, prompt: th.shadowRoot.querySelectorAll('.pptx-ph-prompt, .pptx-ph-box, .pptx-overlay').length };
	});
	check(thumb.text.includes('Hello') && thumb.prompt === 0, `rail thumbnail: ${JSON.stringify(thumb)}`);

	// ---- Delete all the text and leave: the prompt returns ----
	const hello = await page.evaluate(() => {
		const span = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.dom [data-pptx-element] .pptxv-para span')].find((s) => s.textContent === 'Hello');
		const b = span.getBoundingClientRect();
		return { x: b.right - 2, y: b.top + b.height / 2 };
	});
	await page.mouse.click(hello.x, hello.y);
	await waitState(page, (s) => s.mode === 'edit' && s.caret, null, 'click on the title text edits it');
	await page.keyboard.press('End');
	for (let i = 0; i < 5; i++) await page.keyboard.press('Backspace');
	await waitState(page, (s) => !s.texts.some((t) => t.includes('Hello') || t.includes('H')) && s.mode === 'edit' && s.prompts.every((p) => p.text !== 'Click to add title' || !p.visible), null, 'text deleted while editing: the prompt stays hidden');
	await page.keyboard.press('Escape');
	await waitState(page, (s) => s.mode === 'select' && s.prompts.some((p) => p.visible && p.text === 'Click to add title'), null, 'after leaving the emptied title: the prompt is back');

	// ---- Slide Show paints no prompt: the show repaints the same surface for the audience ----
	const show = await page.evaluate(async () => {
		const el = document.querySelector('nitro-pptx');
		const sr = el.shadowRoot;
		const width = () => sr.querySelector('[aria-roledescription=slide]').getBoundingClientRect().width;
		const w0 = width();
		await el.startSlideShow({ from: 1 });
		const t0 = performance.now();
		// The show is on screen once its counter reads slide 2 and the slide has been laid out for the audience.
		for (; performance.now() - t0 < 20_000; ) {
			const n = sr.querySelector('[data-nitro-slideshow] [aria-live]');
			if (n && /^Slide 2 of/.test(n.textContent.trim()) && Math.abs(width() - w0) > 1) break;
			await new Promise((r) => requestAnimationFrame(r));
		}
		const res = { shown: /^Slide 2 of/.test(sr.querySelector('[data-nitro-slideshow] [aria-live]')?.textContent.trim() || ''), grew: Math.abs(width() - w0) > 1, prompts: sr.querySelectorAll('.pptx-ph-prompt, .pptx-ph-box').length };
		await el.endSlideShow();
		return res;
	});
	check(show.shown && show.grew && show.prompts === 0, `slide show: ${JSON.stringify(show)}`);
	await waitState(page, (s) => s.prompts.some((p) => p.visible && p.text === 'Click to add title'), null, 'back in the editor the prompts return');

	// ---- Save and reopen: no prompt text in any part ----
	const saved = await bytesOf();
	check(promptTextIn(saved).length === 0, `saved package holds prompt text in ${promptTextIn(saved)}`);
	await page.setInputFiles('input[type=file]', { name: 'prompts.pptx', mimeType: 'application/octet-stream', buffer: saved });
	// The reopened deck is a clean document (the unsaved-changes mark clears) that opens on its first slide.
	await page.waitForFunction(() => !document.querySelector('.ox')?.hasAttribute('data-dirty'), null, T);
	await waitState(page, (s, n) => s.slides === n + 1 && s.current === 0, n0, 'reopened deck');
	const again = await bytesOf();
	check(promptTextIn(again).length === 0, `reopened and saved package holds prompt text in ${promptTextIn(again)}`);
	if (errors.length) failures.push(`page errors ${JSON.stringify(errors)}`);
} catch (e) {
	failures.push(String((e && e.stack) || e).split('\n').slice(0, 4).join(' | '));
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx placeholder prompts:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx placeholder prompts: New Slide shows the prompts, a click edits and hides one, typed text replaces it, it returns when emptied, and none reaches the thumbnail, Slide Show or the saved file');
