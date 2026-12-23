// SPDX-License-Identifier: MIT
/**
 * Everyday PowerPoint keys and wheel on the built pptx-full demo (Chromium): #1205 (Tab level, font size and
 * alignment keys, undo from the rail, rail Ctrl+Up/Down and Enter), #1206 (wheel changes slide when the slide fits,
 * Fit scales a small deck up) and #1207 (Move Slide leaves the rail stale). Real keyboard and mouse. State waits only:
 * polls on the page or the saved package, never a fixed sleep, and every waitForFunction predicate is synchronous.
 * Run: node tests/interaction/pptx-everyday-keys.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const WAIT = { timeout: 20_000, polling: 'raf' };
const SMALL = join(ROOT, 'fixtures/real/pptx/poi-60810.pptx');
const TABLE = join(ROOT, 'fixtures/real/pptx/python-pptx-ph-populated-placeholders.pptx');

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const site = join(HERE, 'out/pptx-everyday-keys-site');
assemble(site);
const server = await startBuilt(site);
const browser = await pw.chromium.launch();
const failures = [];
const check = (id, ok, msg) => ok || failures.push(`${id}: ${msg}`);

const HELPERS = () => {
	const el = () => document.querySelector('nitro-pptx');
	const btns = () => [...document.querySelectorAll('.pl > button')];
	window.addEventListener('wheel', (e) => (window.__wheelAt = e.timeStamp), true);
	// Every distinct painted scale of a 960-wide slide (the small deck), from its first visible frame on.
	const scales = [];
	const sample = () => {
		const s = el()?.shadowRoot?.querySelector('.dom [aria-roledescription=slide]');
		if (s && s.offsetWidth === 960) {
			const r = s.getBoundingClientRect();
			const v = Math.round((r.width / 960) * 1000) / 1000;
			if (r.width > 0 && getComputedStyle(s).visibility !== 'hidden' && scales[scales.length - 1] !== v) scales.push(v);
		}
		requestAnimationFrame(sample);
	};
	requestAnimationFrame(sample);
	window.__k = {
		scales,
		n: () => btns().length,
		current: () => btns().findIndex((b) => b.getAttribute('aria-current') === 'true'),
		focused: () => btns().findIndex((b) => b === document.activeElement),
		// A thumbnail's text without its <style> blocks, and the text of the slide on the canvas.
		thumb: (i) => {
			const r = btns()[i].querySelector('.th').shadowRoot;
			return r ? [...r.children].filter((c) => c.tagName !== 'STYLE' && c.tagName !== 'SLOT').map((c) => c.textContent).join('') : '';
		},
		canvas: () => (el().shadowRoot.querySelector('.dom [aria-roledescription=slide]') || { textContent: '' }).textContent,
		hostFocused: () => document.activeElement === el(),
		wheelQuiet: () => performance.now() - (window.__wheelAt ?? -1e9) > 600,
		scroll: () => {
			const d = el().shadowRoot.querySelector('.dom');
			return { top: d.scrollTop, range: d.scrollHeight - d.clientHeight };
		},
		fit: () => {
			const d = el().shadowRoot.querySelector('.dom').getBoundingClientRect();
			const s = el().shadowRoot.querySelector('.dom [aria-roledescription=slide]');
			const r = s.getBoundingClientRect();
			return { scale: r.width / s.offsetWidth, gapX: Math.min(r.left - d.left, d.right - r.right), gapY: Math.min(r.top - d.top, d.bottom - r.bottom), w: r.width, desk: d.width };
		},
	};
};

const savedZip = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
const part = (z, name) => z[name]().toString('utf8');
/** Slide part names in presentation order, read from the saved p:sldIdLst and its relationships. */
const slideOrder = (z) => {
	const rels = new Map([...part(z, 'ppt/_rels/presentation.xml.rels').matchAll(/<Relationship\b[^>]*>/g)].map((m) => [/\bId="([^"]+)"/.exec(m[0])[1], /\bTarget="([^"]+)"/.exec(m[0])[1]]));
	return [...part(z, 'ppt/presentation.xml').matchAll(/<p:sldId\b[^>]*\br:id="([^"]+)"/g)].map((m) => rels.get(m[1]));
};
/** Poll the saved package until `pick(zip)` is accepted by `ok`; on timeout the last value is returned (and the check on it fails). */
async function saved(page, pick, ok, label) {
	const end = Date.now() + 8_000;
	let last;
	for (;;) {
		last = pick(await savedZip(page));
		if (ok(last)) return last;
		if (Date.now() > end) return (failures.push(`${label}: timed out, last ${JSON.stringify(last)}`), last);
		await new Promise((r) => setTimeout(r, 50));
	}
}
const settle = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

async function open(file) {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })).newPage();
	page.errors = [];
	page.on('pageerror', (e) => page.errors.push(String(e)));
	await page.addInitScript(HELPERS);
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => window.__k.n() >= 5 && document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptxv-para span'), null, WAIT);
	if (file) {
		// Both fixtures have more than the demo's five slides: the rail lists the new deck once it has opened.
		await page.setInputFiles('input[type=file]', file);
		await page.waitForFunction(() => window.__k.n() > 5 && !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide] > *'), null, WAIT);
	}
	return page;
}
const clickThumb = async (page, i) => {
	await page.locator('.pl > button').nth(i).click();
	await page.waitForFunction((n) => window.__k.current() === n, i, WAIT);
};
const pressK = (page, combo) => page.keyboard.press(combo);

try {
	// ---- #1205: Tab / Shift+Tab / Alt+Shift+arrows, font size and alignment, in a text box ----
	{
		const page = await open();
		await clickThumb(page, 1);
		await page.waitForFunction(() => window.__k.canvas().includes('Why it matters'), null, WAIT);
		// The title text box of slide 2 is one paragraph with no indent: click into it for a caret.
		// The editor, not the hidden viewer that draws the rail's thumbnails (it holds this slide too while it draws it).
		await page.locator('nitro-pptx:not([aria-hidden])').getByText('Why it matters', { exact: true }).click();
		const algn = (z) => /<a:pPr\b[^>]*\balgn="(\w+)"/.exec(part(z, 'ppt/slides/slide2.xml'))?.[1] ?? 'none';
		const size = (z) => Number(/<a:rPr\b[^>]*\bsz="(\d+)"/.exec(part(z, 'ppt/slides/slide2.xml'))?.[1] ?? 0);

		// Catches: Ctrl+E / Ctrl+L / Ctrl+R / Ctrl+J doing nothing (or the browser's own Reload / Address bar taking them).
		for (const [combo, want] of [['Control+e', 'ctr'], ['Control+r', 'r'], ['Control+j', 'just'], ['Control+l', 'l']]) {
			await pressK(page, combo);
			const got = await saved(page, algn, (v) => v === want, `${combo} aligns`).catch((e) => String(e.message));
			check(`align-${combo}`, got === want, `${combo} gave ${got}, want ${want}`);
		}

		// Catches: Ctrl+Shift+> / Ctrl+] (and the "." variant some layouts send) not growing the font, and < / [ not shrinking it.
		// With only a caret a size step acts on the word under it (#1241): select the whole title so the first run grows too.
		await page.keyboard.press('Control+a');
		const s0 = size(await savedZip(page));
		await pressK(page, 'Control+Shift+>');
		const s1 = await saved(page, size, (v) => v > s0, 'Ctrl+Shift+> grows');
		await pressK(page, 'Control+]');
		const s2 = await saved(page, size, (v) => v > s1, 'Ctrl+] grows');
		await pressK(page, 'Control+Shift+.');
		const s3 = await saved(page, size, (v) => v > s2, 'Ctrl+Shift+. grows');
		await pressK(page, 'Control+Shift+<');
		const s4 = await saved(page, size, (v) => v < s3, 'Ctrl+Shift+< shrinks');
		await pressK(page, 'Control+[');
		const s5 = await saved(page, size, (v) => v < s4, 'Ctrl+[ shrinks');
		await pressK(page, 'Control+Shift+,');
		await saved(page, size, (v) => v < s5, 'Ctrl+Shift+, shrinks');
		check('font-size-keys', s1 > s0 && s2 > s1 && s3 > s2 && s4 < s3 && s5 < s4, `sizes ${[s0, s1, s2, s3, s4, s5]}`);

		// Three paragraphs, typed: the title, then "Second" and "Third". Each paragraph's list level and text, from the saved XML.
		await pressK(page, 'End');
		await pressK(page, 'Enter');
		await page.keyboard.type('Second');
		await pressK(page, 'Enter');
		await page.keyboard.type('Third');
		const paras = (z) => {
			const sp = part(z, 'ppt/slides/slide2.xml').split('<p:sp>').find((s) => s.includes('Third')) ?? '';
			return [...sp.matchAll(/<a:p>(.*?)<\/a:p>/gs)].map((m) => ({
				lvl: Number(/<a:pPr\b[^>]*\blvl="(\d)"/.exec(m[1])?.[1] ?? 0),
				marL: /<a:pPr\b[^>]*\bmarL=/.test(m[1]),
				text: [...m[1].matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join(''),
			}));
		};
		const lvls = (z) => paras(z).map((p) => p.lvl).join('');
		await saved(page, (z) => paras(z).length, (n) => n === 3, 'three paragraphs typed');
		const stillInBox = () => page.evaluate(() => document.activeElement === document.querySelector('nitro-pptx') || document.querySelector('nitro-pptx').contains(document.activeElement));

		// Catches: Tab with the caret at the start of paragraph 3 moving focus to the status bar, or changing paragraph 1 (the old
		// first-paragraph indent) instead of paragraph 3's a:pPr/@lvl.
		await pressK(page, 'Home');
		await pressK(page, 'Tab');
		await saved(page, lvls, (v) => v !== '000', 'Tab demotes');
		const afterTab = await savedZip(page);
		check('tab-level', lvls(afterTab) === '001', `Tab at the start of paragraph 3 gave levels ${lvls(afterTab)}`);
		check('tab-drops-marL', !paras(afterTab)[2].marL, 'a demoted paragraph kept an explicit marL');
		check('tab-focus', await stillInBox(), 'Tab moved focus out of the text box');

		// Catches: Shift+Tab not promoting the paragraph back, and Shift+Tab at level 0 doing something.
		await pressK(page, 'Shift+Tab');
		await saved(page, lvls, (v) => v === '000', 'Shift+Tab promotes');
		await pressK(page, 'Shift+Tab');
		await settle(page);
		check('shift-tab-level', lvls(await savedZip(page)) === '000' && (await stillInBox()), 'Shift+Tab at level 0 changed something or left the box');

		// Catches: Alt+Shift+Right / Left (PowerPoint's other demote / promote chord) doing nothing, or changing the wrong paragraph.
		await pressK(page, 'Alt+Shift+ArrowRight');
		await saved(page, lvls, (v) => v === '001', 'Alt+Shift+Right demotes');
		await pressK(page, 'Alt+Shift+ArrowLeft');
		const alt = await saved(page, lvls, (v) => v === '000', 'Alt+Shift+Left promotes');
		check('alt-shift-level', alt === '000', `Alt+Shift+Left left levels ${alt}`);

		// Catches: Tab in the middle of a paragraph demoting it (PowerPoint types a tab character there).
		await pressK(page, 'End');
		await pressK(page, 'Tab');
		await saved(page, (z) => paras(z)[2].text, (t) => t.includes('\t'), 'Tab mid-text types a tab');
		check('tab-mid-text', lvls(await savedZip(page)) === '000', `Tab mid-paragraph changed levels to ${lvls(await savedZip(page))}`);
		await pressK(page, 'Backspace');
		await saved(page, (z) => paras(z)[2].text, (t) => t === 'Third', 'the tab is removed');

		// Catches: the ribbon's Increase List Level hitting paragraph 1 (or all of them) when the caret is in paragraph 2, and a
		// whole multi-paragraph selection needing more than one Ctrl+Z to undo.
		await pressK(page, 'ArrowUp');
		await pressK(page, 'Home');
		await page.getByRole('button', { name: 'Increase List Level', exact: true }).click();
		await saved(page, lvls, (v) => v !== '000', 'ribbon Increase List Level');
		check('ribbon-level', lvls(await savedZip(page)) === '010', `ribbon Increase List Level gave ${lvls(await savedZip(page))}`);
		await pressK(page, 'Control+a');
		await pressK(page, 'Tab');
		await saved(page, lvls, (v) => v === '121', 'Tab over a three-paragraph selection');
		check('tab-selection', lvls(await savedZip(page)) === '121', `Tab over three paragraphs gave ${lvls(await savedZip(page))}`);
		await pressK(page, 'Control+z');
		await saved(page, lvls, (v) => v === '010', 'one Ctrl+Z undoes the whole selection change');
		check('tab-selection-undo', lvls(await savedZip(page)) === '010', `Ctrl+Z gave ${lvls(await savedZip(page))}`);

		// Catches: the ribbon tooltips advertising a different shortcut from the one that works.
		const tips = await page.evaluate(() => Object.fromEntries([...document.querySelectorAll('button[title]')].map((b) => [b.getAttribute('aria-label') || b.textContent, b.title])));
		check('tooltips', /Ctrl\+Shift\+>/.test(tips['Increase Font Size'] || '') && /Ctrl\+E/.test(tips.Center || '') && /Shift\+Tab/.test(tips['Decrease List Level'] || ''), `tooltips ${JSON.stringify(tips)}`);
		check('1205-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- #1205: Tab in a table keeps focus and leaves the slide alone ----
	{
		const page = await open(TABLE);
		const n = await page.evaluate(() => window.__k.n());
		let found = false;
		for (let i = 0; i < n && !found; i++) {
			await clickThumb(page, i);
			await settle(page);
			found = await page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-pptx-kind=table]'));
		}
		check('table-found', found, 'no slide with a table in the fixture');
		if (found) {
			const before = await savedZip(page);
			await page.locator('nitro-pptx:not([aria-hidden])').locator('[data-pptx-kind=table]').first().click();
			await page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel[data-for]'), null, WAIT);
			// Catches: Tab from a selected table walking focus off the slide (the status bar) and Enter then opening Notes.
			await pressK(page, 'Tab');
			await settle(page);
			check('table-tab-focus', await page.evaluate(() => document.querySelector('nitro-pptx').contains(document.activeElement) || document.activeElement === document.querySelector('nitro-pptx')), 'Tab in a table moved focus out of the slide');
			const after = await savedZip(page);
			check('table-tab-noop', Object.keys(before).filter((k) => /^ppt\/slides\/slide\d+\.xml$/.test(k)).every((k) => part(before, k) === part(after, k)), 'Tab in a table changed a slide');
		}
		await page.context().close();
	}

	// ---- #1205 rail keys and #1207 stale rail ----
	{
		const page = await open();
		const base = slideOrder(await savedZip(page));
		const titles = [];
		for (let i = 0; i < 5; i++) {
			await clickThumb(page, i);
			// The canvas repaints a moment after the rail's highlight moves: wait for the slide to differ from the last one.
			const prev = titles[i - 1] ?? '';
			await page.waitForFunction((p) => window.__k.canvas().length > 0 && (p === '' || !window.__k.canvas().startsWith(p)), prev, WAIT);
			titles.push(await page.evaluate(() => window.__k.canvas().slice(0, 16)));
		}
		// Every thumbnail has rendered (visible in the rail), so a stale one can be told from a fresh one.
		await page.waitForFunction(() => [0, 1, 2, 3, 4].every((i) => window.__k.thumb(i).length > 0), null, WAIT);
		const railMatches = async (want, label) => {
			await page.waitForFunction(([w]) => w.every((t, i) => window.__k.thumb(i).startsWith(t)), [want], WAIT).catch(() => {});
			const got = await page.evaluate(() => [0, 1, 2, 3, 4].map((i) => window.__k.thumb(i).slice(0, 16)));
			check(label, got.every((t, i) => t.startsWith(want[i])), `rail shows ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
		};
		const clicksOpen = async (want, label) => {
			for (const i of [4, 0, 2]) {
				await clickThumb(page, i);
				await page.waitForFunction(([w, k]) => window.__k.canvas().startsWith(w[k]), [want, i], WAIT).catch(() => {});
				const shown = await page.evaluate(() => window.__k.canvas().slice(0, 16));
				check(label, shown.startsWith(want[i]), `thumbnail ${i} opened "${shown}", want "${want[i]}"`);
			}
		};

		// Catches: the ribbon's Move Slide Down leaving the rail thumbnails, highlight and click target on the old order (#1207).
		await clickThumb(page, 1);
		await page.getByRole('tab', { name: 'Home', exact: true }).click();
		await page.getByRole('button', { name: 'New Slide options', exact: true }).click();
		await page.getByRole('menuitem', { name: 'Move Slide Down', exact: true }).click();
		const want1 = [titles[0], titles[2], titles[1], titles[3], titles[4]];
		const o1 = await saved(page, slideOrder, (v) => v[1] === base[2], 'ribbon move down');
		check('ribbon-move-xml', o1[1] === base[2] && o1[2] === base[1], `saved order ${o1}`);
		await page.waitForFunction(() => window.__k.current() === 2, null, WAIT);
		await railMatches(want1, 'ribbon-move-rail');
		check('ribbon-move-highlight', (await page.evaluate(() => window.__k.current())) === 2 && (await page.evaluate(() => window.__k.canvas().startsWith(window.__k.thumb(2).slice(0, 12)))), 'the highlighted thumbnail is not the slide on the canvas');
		await clicksOpen(want1, 'ribbon-move-click');

		// Catches: Ctrl+Up / Ctrl+Down on the rail doing nothing, or moving the slide while the rail keeps the old order (#1205, #1207).
		await clickThumb(page, 2);
		await page.locator('.pl > button').nth(2).focus();
		await pressK(page, 'Control+ArrowUp');
		const o2 = await saved(page, slideOrder, (v) => v[1] === base[1], 'rail Ctrl+Up');
		check('rail-ctrl-up-xml', o2.join() === base.join(), `saved order ${o2}, want ${base}`);
		await page.waitForFunction(() => window.__k.current() === 1, null, WAIT);
		await railMatches(titles, 'rail-ctrl-up-rail');
		check('rail-ctrl-up-focus', (await page.evaluate(() => window.__k.focused())) === 1, 'focus did not follow the moved slide');
		await pressK(page, 'Control+ArrowDown');
		await saved(page, slideOrder, (v) => v[1] === base[2], 'rail Ctrl+Down');
		await page.waitForFunction(() => window.__k.current() === 2, null, WAIT);
		await railMatches(want1, 'rail-ctrl-down-rail');
		await clicksOpen(want1, 'rail-ctrl-down-click');

		// Catches: Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z doing nothing while the rail has focus (right after a reorder).
		await page.locator('.pl > button').nth(2).focus();
		await pressK(page, 'Control+z');
		await saved(page, slideOrder, (v) => v.join() === base.join(), 'rail Ctrl+Z');
		await page.waitForFunction(() => window.__k.current() === 1 || window.__k.current() === 2, null, WAIT);
		await page.locator('.pl > button').nth(1).focus();
		await pressK(page, 'Control+y');
		await saved(page, slideOrder, (v) => v[1] === base[2], 'rail Ctrl+Y');
		await page.locator('.pl > button').nth(2).focus();
		await pressK(page, 'Control+z');
		await saved(page, slideOrder, (v) => v.join() === base.join(), 'rail Ctrl+Z again');
		await page.locator('.pl > button').nth(1).focus();
		await pressK(page, 'Control+Shift+z');
		const o3 = await saved(page, slideOrder, (v) => v[1] === base[2], 'rail Ctrl+Shift+Z');
		check('rail-undo-redo', o3[1] === base[2], `order after redo ${o3}`);
		await railMatches(want1, 'rail-undo-redo-rail');

		// Catches: Enter on a rail thumbnail doing nothing, or adding the slide at the end instead of after the focused one.
		await clickThumb(page, 0);
		await page.locator('.pl > button').nth(0).focus();
		await pressK(page, 'Enter');
		const o4 = await saved(page, slideOrder, (v) => v.length === 6, 'rail Enter adds a slide');
		check('rail-enter-xml', o4[0] === base[0] && o4[2] === base[2], `order after Enter ${o4}`);
		await page.waitForFunction(() => window.__k.n() === 6 && window.__k.current() === 1, null, WAIT);
		check('1207-errors', page.errors.length === 0, `page errors ${JSON.stringify(page.errors)}`);
		await page.context().close();
	}

	// ---- #1205: undo and redo right after a rail drag-reorder, with no click in between ----
	{
		const page = await open();
		const base = slideOrder(await savedZip(page));
		const r0 = await page.evaluate(() => [0, 2].map((i) => { const r = document.querySelectorAll('.pl > button')[i].getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; }));
		await page.mouse.move(r0[0].x, r0[0].y);
		await page.mouse.down();
		await page.mouse.move(r0[0].x, r0[0].y + 20, { steps: 4 });
		await page.mouse.move(r0[1].x, r0[1].y + 20, { steps: 20 });
		await page.mouse.up();
		const dragged = await saved(page, slideOrder, (v) => v.join() !== base.join(), 'rail drag reorders');
		await page.waitForFunction(() => !document.querySelector('.nx-ghost') && !document.querySelector('.pl[data-lift]'), null, WAIT);
		// Catches: Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z doing nothing right after a rail drag, where focus is not on a thumbnail.
		await pressK(page, 'Control+z');
		const undone = await saved(page, slideOrder, (v) => v.join() === base.join(), 'Ctrl+Z after a rail drag');
		check('rail-drag-undo', undone.join() === base.join(), `order after Ctrl+Z ${undone}`);
		await pressK(page, 'Control+y');
		await saved(page, slideOrder, (v) => v.join() === dragged.join(), 'Ctrl+Y after a rail drag');
		await pressK(page, 'Control+z');
		await saved(page, slideOrder, (v) => v.join() === base.join(), 'Ctrl+Z again');
		await pressK(page, 'Control+Shift+z');
		const redone = await saved(page, slideOrder, (v) => v.join() === dragged.join(), 'Ctrl+Shift+Z after a rail drag');
		check('rail-drag-redo', redone.join() === dragged.join(), `order after Ctrl+Shift+Z ${redone}`);
		await page.context().close();
	}

	// ---- #1206: wheel changes slide when the slide fits; zoomed in it scrolls; Fit scales a small deck up ----
	{
		const page = await open();
		const over = async () => {
			const r = await page.evaluate(() => {
				const b = document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom').getBoundingClientRect();
				return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
			});
			await page.mouse.move(r.x, r.y);
		};
		await clickThumb(page, 0);
		await over();
		// Catches: the wheel over a slide that fits doing nothing, or one swipe (a run of wheel events) skipping several slides.
		for (let i = 0; i < 12; i++) await page.mouse.wheel(0, 40);
		await page.waitForFunction(() => window.__k.current() === 1, null, WAIT);
		await page.waitForFunction(() => window.__k.wheelQuiet(), null, WAIT);
		await settle(page);
		check('wheel-one-slide', (await page.evaluate(() => window.__k.current())) === 1, `a 12-event swipe landed on slide ${(await page.evaluate(() => window.__k.current())) + 1}`);
		// Catches: a second gesture being swallowed, or the wheel going up not going back.
		await page.mouse.wheel(0, 40);
		await page.waitForFunction(() => window.__k.current() === 2, null, WAIT);
		await page.waitForFunction(() => window.__k.wheelQuiet(), null, WAIT);
		for (let i = 0; i < 3; i++) await page.mouse.wheel(0, -40);
		await page.waitForFunction(() => window.__k.current() === 1, null, WAIT);
		await page.waitForFunction(() => window.__k.wheelQuiet(), null, WAIT);
		check('wheel-back', (await page.evaluate(() => window.__k.current())) === 1, 'a swipe up from slide 3 did not land on slide 2');
		// Catches: the wheel changing slide while zoomed in with a scroll range (it must scroll the slide).
		await page.waitForFunction(() => window.__k.wheelQuiet(), null, WAIT);
		await page.keyboard.down('Control');
		for (let i = 0; i < 12; i++) await page.mouse.wheel(0, -100);
		await page.keyboard.up('Control');
		await page.waitForFunction(() => window.__k.scroll().range > 40, null, WAIT);
		await page.waitForFunction(() => window.__k.wheelQuiet(), null, WAIT);
		const s0 = await page.evaluate(() => window.__k.scroll());
		await page.mouse.wheel(0, 100);
		await page.waitForFunction((t) => window.__k.scroll().top > t, s0.top, WAIT).catch(async (e) => {
			throw new Error(`${e.message.split('\n')[0]} before ${JSON.stringify(s0)} now ${JSON.stringify(await page.evaluate(() => [window.__k.scroll(), window.__k.current()]))}`);
		});
		check('wheel-zoomed-scrolls', (await page.evaluate(() => window.__k.current())) === 1, 'the wheel changed slide while the zoomed slide could scroll');
		await page.context().close();
	}
	{
		// Catches: Fit capped at 100% on a small deck, leaving a postage stamp on the desk (PowerPoint fits up as well as down).
		const page = await open(SMALL);
		// This deck is 10 x 5.625 in (960 x 540 px); the demo deck it replaced is 1280 wide.
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide]').offsetWidth === 960, null, WAIT);
		// The editor unlocks just after the first paint (which is the viewer's, capped at 100%) and refits.
		await page.waitForFunction(() => window.__k.fit().scale > 1.05, null, { timeout: 5000, polling: 'raf' }).catch(() => {});
		const f = await page.evaluate(() => window.__k.fit());
		// Catches: the first painted frame using the viewer's capped scale and then jumping to the editor's fit-up scale: the painted
		// scale, sampled every frame from the first visible one of the new deck, must be a single value.
		await settle(page);
		const seen = await page.evaluate(() => window.__k.scales);
		check('fit-no-jump', seen.length === 1 && seen[0] > 1.05, `painted scales from the first visible frame: ${JSON.stringify(seen)}`);
		check('fit-up',f.scale > 1.05 && (f.gapX < 30 || f.gapY < 30), `Fit scale ${f.scale.toFixed(2)}, gaps ${f.gapX.toFixed(0)}/${f.gapY.toFixed(0)}`);
		await page.context().close();
	}
} catch (e) {
	failures.push(`aborted: ${String(e.message || e).split('\n')[0]} at ${String(e.stack || '').split('\n').find((l) => l.includes('pptx-everyday-keys.mjs')) ?? '?'}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx everyday keys:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx everyday keys: Tab level, font and align keys, rail undo / move / Enter, stale rail, wheel and Fit up');
