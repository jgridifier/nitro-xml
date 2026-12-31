// SPDX-License-Identifier: MIT
/**
 * PowerPoint right-click context menus (#557) on the built pptx-full demo (Chromium): a shape, empty slide area and a
 * slide thumbnail.
 * Run: node tests/interaction/pptx-context-menu.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a right-click on an unselected shape that leaves it unselected (the menu would act on nothing or on the
 * old shape); a right-click on a selected shape that collapses a multi-selection; Shift+F10 / the Menu key opening
 * nothing, arrows not moving over rows, or focus not returning to the slide on close; a row that does not run its
 * command (Duplicate, Cut and Paste, Bring to Front, Delete) or is not aria-disabled when it cannot run; a thumbnail
 * menu that acts on the slide that was current before the right-click (New / Duplicate / Delete Slide).
 * Every wait is on state (a page predicate or a frame), never a fixed delay.
 */
import { pathToFileURL, fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { startServer } from './server.mjs';
import { inEl, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r())));
const until = async (page, fn, ms = 10_000) => {
	const end = Date.now() + ms;
	let v;
	do {
		v = await fn();
		if (v) return v;
		await frame(page);
	} while (Date.now() < end);
	return v;
};

const menuState = (page) =>
	page.evaluate(() => {
		const el = document.querySelector('nitro-pptx');
		const sr = el.shadowRoot;
		const m = sr.querySelector('.nx-cx') || document.querySelector('.ox .nx-cx');
		if (!m) return null;
		const root = m.getRootNode();
		return {
			role: m.getAttribute('role'),
			label: m.getAttribute('aria-label'),
			rows: [...m.querySelectorAll('[role=menuitem]')].map((b) => ({ label: b.textContent, disabled: b.getAttribute('aria-disabled') === 'true' })),
			focusRow: root.activeElement && root.activeElement.getAttribute('role') === 'menuitem' ? root.activeElement.textContent : null,
		};
	});
const pick = (page, label) =>
	page.evaluate((l) => {
		const m = document.querySelector('nitro-pptx').shadowRoot.querySelector('.nx-cx') || document.querySelector('.ox .nx-cx');
		const b = m && [...m.querySelectorAll('[role=menuitem]')].find((x) => x.textContent === l);
		if (!b) return false;
		b.click();
		return true;
	}, label);
const selCount = (page) => inEl(page, 'pptx', (el, sr) => sr.querySelectorAll('.pptx-sel').length);
const slideFocused = (page) => inEl(page, 'pptx', (el, sr) => !!sr.activeElement && sr.activeElement.tagName === 'TEXTAREA');
const slideRect = (page) =>
	inEl(page, 'pptx', (el, sr) => {
		const r = sr.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { x: r.x, y: r.y, w: r.width, h: r.height };
	});
const saved = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
/** Shape names / texts of the saved slide 1, in z-order. */
const shapes = async (page) => {
	const xml = (await saved(page))['ppt/slides/slide1.xml']().toString('utf8');
	return xml.split('<p:sp>').slice(1).map((sp) => [...sp.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join(''));
};
const slideCount = async (page) => [...(await saved(page))['ppt/presentation.xml']().toString('utf8').matchAll(/<p:sldId\b/g)].length;
const railCount = (page) => page.evaluate(() => document.querySelectorAll('.pl > button').length);
const current = (page) => page.evaluate(() => [...document.querySelectorAll('.pl > button')].findIndex((b) => b.getAttribute('aria-current') === 'true'));

export async function runPptxContextMenuChecks() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const browser = await pw.chromium.launch();
	const failures = [];
	const check = (ok, msg) => ok || failures.push(msg);
	try {
		const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage();
		await page.addInitScript(() => {
			let held = '';
			Object.defineProperty(navigator, 'clipboard', {
				configurable: true,
				value: { writeText: (t) => ((held = t), Promise.resolve()), readText: () => Promise.resolve(held) },
			});
		});
		await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const el = document.querySelector('nitro-pptx');
			return !!(el && el.document && el._nxPptxCtx && el.shadowRoot.querySelector('[aria-roledescription=slide]') && document.querySelectorAll('.pl > button').length >= 5);
		}, null, { timeout: 60_000 });
		await page.evaluate(() => document.querySelector('nitro-pptx').document.whenEditReady());
		await page.waitForFunction(() => {
			const el = document.querySelector('nitro-pptx');
			return !!(el._ch && el._ch.querySelector('[data-g="home.duplicate"]'));
		}, null, { timeout: 60_000 });
		const r = await slideRect(page);
		const title = { x: r.x + r.w * 0.5, y: r.y + r.h * 0.41 };
		const sub = { x: r.x + r.w * 0.5, y: r.y + r.h * 0.59 };
		const empty = { x: r.x + r.w * 0.03, y: r.y + r.h * 0.9 };
		const rightClick = async (p) => {
			await page.mouse.click(p.x, p.y, { button: 'right' });
			return until(page, () => menuState(page));
		};
		const n0 = (await shapes(page)).length;
		check(n0 === 3, `expected 3 shapes on slide 1, got ${n0}`);

		// ---- empty slide area: Paste, Layout ----
		let m = await rightClick(empty);
		check(!!m && m.role === 'menu' && m.label === 'Slide', `right-click on the empty slide: menu ${JSON.stringify(m)}`);
		check(m && JSON.stringify(m.rows.map((x) => x.label)) === JSON.stringify(['Paste', 'Layout']), `empty-area rows: ${m && m.rows.map((x) => x.label)}`);
		check(m && m.rows.every((x) => !x.disabled), `empty-area menu has a disabled row: ${m && JSON.stringify(m.rows)}`);
		check((await selCount(page)) === 0, 'right-click on the empty slide selected something');
		await page.keyboard.press('Escape');
		check((await until(page, async () => !(await menuState(page)))) && (await until(page, () => slideFocused(page))), 'Escape did not close the menu and return focus to the slide');

		// ---- a shape that is not selected becomes the selection ----
		m = await rightClick(title);
		check(!!m && m.label === 'Shape', `right-click on a shape: menu ${JSON.stringify(m)}`);
		check((await selCount(page)) === 1, `right-click on an unselected shape left ${await selCount(page)} selected`);
		const want = ['Cut', 'Copy', 'Paste', 'Edit Text', 'Bring to Front', 'Send to Back', 'Duplicate', 'Delete', 'Format Shape'];
		check(m && JSON.stringify(m.rows.map((x) => x.label)) === JSON.stringify(want), `shape menu rows: ${m && m.rows.map((x) => x.label)}`);
		check(m && m.rows.every((x) => !x.disabled), `shape menu has a disabled row: ${m && JSON.stringify(m.rows.filter((x) => x.disabled))}`);
		check(m && m.focusRow === 'Cut', `focus is not on the first row: ${m && m.focusRow}`);
		await pick(page, 'Duplicate');
		check(await until(page, async () => (await shapes(page)).length === n0 + 1), 'Duplicate did not add a shape');
		await page.keyboard.press('Control+z');
		check(await until(page, async () => (await shapes(page)).length === n0), 'Ctrl+Z did not take back the Duplicate');

		// ---- a right-click on a selected shape keeps a multi-selection ----
		await page.mouse.click(title.x, title.y);
		await page.keyboard.down('Shift');
		await page.mouse.click(sub.x, sub.y);
		await page.keyboard.up('Shift');
		check(await until(page, async () => (await selCount(page)) === 2), 'Shift+click did not make a two-shape selection');
		await rightClick(title);
		check((await selCount(page)) === 2, `right-click on a selected shape changed the selection to ${await selCount(page)} shapes`);
		await page.keyboard.press('Escape');
		await until(page, async () => !(await menuState(page)));

		// ---- the first right-click on a text box just drawn and typed into is on the box, not the slide ----
		await page.locator('.ox [role=tab][data-t="Insert"]').click();
		await page.locator('.ox .rbn [data-testid="ribbon-command-insert.text-box"]').click();
		const box = { x: r.x + r.w * 0.55, y: r.y + r.h * 0.72 };
		await page.mouse.move(box.x, box.y);
		await page.mouse.down();
		await page.mouse.move(box.x + 200, box.y + 80, { steps: 4 });
		await page.mouse.up();
		await page.waitForFunction(() => document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: 10_000 });
		await page.keyboard.type('New box');
		await until(page, async () => (await shapes(page)).includes('New box'));
		await page.keyboard.press('Escape');
		await until(page, () => page.evaluate(() => !document.querySelector('nitro-pptx')._nxPptxEditing()));
		m = await rightClick({ x: box.x + 150, y: box.y + 50 });
		check(!!m && m.label === 'Shape', `first right-click on a new text box: menu ${JSON.stringify(m)}`);
		check((await selCount(page)) === 1, `first right-click on a new text box left ${await selCount(page)} selected`);
		await pick(page, 'Delete');
		check(await until(page, async () => (await shapes(page)).length === n0), 'the new text box was not deleted from its menu');

		// ---- Cut, then Paste from the empty-area menu; Bring to Front; Delete ----
		await page.mouse.click(empty.x, empty.y);
		await rightClick(title);
		await pick(page, 'Cut');
		check(await until(page, async () => (await shapes(page)).length === n0 - 1), 'Cut did not remove the shape');
		await rightClick(empty);
		await pick(page, 'Paste');
		check(await until(page, async () => (await shapes(page)).length === n0), 'Paste did not put the cut shape back');
		const order = await shapes(page);
		await rightClick(title);
		await pick(page, 'Send to Back');
		check(await until(page, async () => JSON.stringify(await shapes(page)) !== JSON.stringify(order)), 'Send to Back did not change the z-order');
		await rightClick(title);
		await pick(page, 'Delete');
		check(await until(page, async () => (await shapes(page)).length === n0 - 1), 'Delete did not remove the shape');
		await page.keyboard.press('Control+z');
		check(await until(page, async () => (await shapes(page)).length === n0), 'Ctrl+Z did not take back the Delete');

		// ---- keyboard: Shift+F10 and the Menu key open it at the selection ----
		// (A second click on a selected shape would start editing its text, which keeps the browser's own menu.)
		await page.mouse.click(empty.x, empty.y);
		await until(page, async () => (await selCount(page)) === 0);
		await page.mouse.click(title.x, title.y);
		await until(page, async () => (await selCount(page)) === 1);
		// A click on text edits it; Escape leaves the shape selected, which is what the shape menu acts on.
		await page.keyboard.press('Escape');
		await until(page, () => page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel[data-mode=select]')));
		await page.keyboard.press('Shift+F10');
		m = await until(page, () => menuState(page));
		check(!!m && m.label === 'Shape', `Shift+F10 on a selected shape: menu ${JSON.stringify(m)}`);
		await page.keyboard.press('ArrowDown');
		check(await until(page, async () => (await menuState(page)).focusRow === 'Copy'), 'ArrowDown did not move focus to Copy');
		await page.keyboard.press('Escape');
		check((await until(page, async () => !(await menuState(page)))) && (await until(page, () => slideFocused(page))), 'Escape after Shift+F10 did not close the menu and refocus the slide');
		await page.keyboard.press('ContextMenu');
		check(!!(await until(page, () => menuState(page))), 'the Menu key opened no menu');
		await page.keyboard.press('Escape');
		await until(page, async () => !(await menuState(page)));

		// ---- thumbnail rail: the thumbnail under the pointer becomes the current slide, then the menu acts on it ----
		const thumb = (i) => page.evaluate((k) => { const b = document.querySelectorAll('.pl > button')[k].getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 }; }, i);
		const slides0 = await slideCount(page);
		check((await railCount(page)) === slides0, `rail lists ${await railCount(page)} thumbnails for ${slides0} slides`);
		m = await rightClick(await thumb(2));
		check(!!m && m.label === 'Slide' && JSON.stringify(m.rows.map((x) => x.label)) === JSON.stringify(['Cut', 'Copy', 'Paste', 'New Slide', 'Duplicate Slide', 'Delete Slide', 'Layout', 'Add Section']), `thumbnail menu: ${JSON.stringify(m)}`);
		check((await current(page)) === 2, `right-click on thumbnail 3 made slide ${(await current(page)) + 1} current`);
		// Paste is off until a slide is copied, as in PowerPoint; every other row is on.
		check(m && m.rows.every((x) => x.disabled === (x.label === 'Paste')), `thumbnail menu has a disabled row, or Paste is on with nothing copied: ${m && JSON.stringify(m.rows)}`);
		await pick(page, 'Duplicate Slide');
		check(await until(page, async () => (await slideCount(page)) === slides0 + 1 && (await railCount(page)) === slides0 + 1), 'Duplicate Slide did not add a slide');
		await rightClick(await thumb(3));
		check((await current(page)) === 3, `right-click on the duplicate made slide ${(await current(page)) + 1} current`);
		await pick(page, 'Delete Slide');
		check(await until(page, async () => (await slideCount(page)) === slides0 && (await railCount(page)) === slides0), 'Delete Slide did not remove the slide');
		await rightClick(await thumb(1));
		await pick(page, 'New Slide');
		check(await until(page, async () => (await slideCount(page)) === slides0 + 1), 'New Slide did not add a slide');
		// Keyboard on the rail.
		await page.evaluate(() => document.querySelectorAll('.pl > button')[0].focus());
		await page.keyboard.press('Shift+F10');
		m = await until(page, () => menuState(page));
		check(!!m && m.label === 'Slide', `Shift+F10 on a thumbnail: menu ${JSON.stringify(m)}`);
		await page.keyboard.press('Escape');
		check(await until(page, () => page.evaluate(() => !document.querySelector('.ox .nx-cx') && !!document.activeElement && document.activeElement.closest('.pl') !== null)), 'Escape did not return focus to the thumbnail rail');
		await page.close();
	} finally {
		await browser.close();
		server.close();
	}
	return failures;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const failures = await runPptxContextMenuChecks();
	console.log(failures.length ? `pptx context menu FAIL\n  ${failures.join('\n  ')}` : 'pptx context menu: ok');
	process.exit(failures.length ? 1 : 0);
}
