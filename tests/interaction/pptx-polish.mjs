// SPDX-License-Identifier: MIT
/**
 * PowerPoint polish (#1214) on the built pptx-full demo, driven by real mouse and keyboard events. Waits on state only.
 * Run: node tests/interaction/pptx-polish.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * SELECTION_BROWSERS picks the browsers (default chromium); SHOTS names a folder for screenshots of the new menus and the end screen.
 *
 * Catches: the canvas focus frame drawn in the app accent (PowerPoint's red-orange, an error to the eye) after Tab or after the
 * font-size box's Enter; the Line Spacing menu offering one "Cycle" row, not applying a pick to every paragraph of a selected
 * shape or to the caret's paragraph only, not checking the current value, or taking more than one undo step; the shape menu
 * without Edit Text, Group, Ungroup or the shortcut hints; the browser's own menu opening on text being edited; the thumbnail
 * menu without Layout (acting on the wrong slide) or Hide Slide (no show="0", no dimming, a hidden slide still shown); a slide
 * show stopping on the last slide with no "End of slide show" screen, or not leaving on the next advance.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const WAIT = { timeout: 20_000, polling: 'raf' };
const SPACING = (v) => `.dm:not([hidden]) [data-testid="ribbon-command-home.line-spacing=${v}"]`;

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});
const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
/** Poll a state read until it holds (no async predicate inside `waitForFunction`). */
const until = async (page, label, read, ok = (v) => !!v) => {
	const end = Date.now() + 20_000;
	for (;;) {
		const v = await read();
		if (ok(v)) return v;
		if (Date.now() > end) throw new Error(`${label}: never reached the expected state (last ${JSON.stringify(v)})`);
		await frame(page);
	}
};

const saved = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
const text = (entries, name) => (entries[name] ? entries[name]().toString('utf8') : '');
/** The `a:lnSpc` percentage of each paragraph of the shape holding `needle` on slide 1 (`null` where it has none). */
const spacings = async (page, needle) => {
	const xml = text(await saved(page), 'ppt/slides/slide1.xml');
	const sp = xml.split('<p:sp>').slice(1).find((s) => s.includes(needle));
	if (!sp) return [];
	return sp
		.split('<a:p>')
		.slice(1)
		.map((p) => {
			const m = /<a:lnSpc><a:spcPct val="(\d+)"\/>/.exec(p);
			return m ? Number(m[1]) : null;
		});
};
const layoutFiles = (entries) => {
	const out = {};
	for (const part of Object.keys(entries).filter((n) => /^ppt\/slideLayouts\/slideLayout\d+\.xml$/.test(n))) {
		const m = /<p:cSld[^>]*\bname="([^"]*)"/.exec(text(entries, part));
		if (m) out[m[1]] = part.split('/').pop();
	}
	return out;
};
const slideLayout = (entries, n) => /slideLayouts\/(slideLayout\d+\.xml)/.exec(text(entries, `ppt/slides/_rels/slide${n}.xml.rels`))?.[1] || null;

const slideRect = (page) =>
	page.evaluate(() => {
		const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
		return { x: r.x, y: r.y, w: r.width, h: r.height };
	});
const points = async (page) => {
	const r = await slideRect(page);
	return { title: { x: r.x + r.w * 0.5, y: r.y + r.h * 0.41 }, sub: { x: r.x + r.w * 0.5, y: r.y + r.h * 0.59 }, empty: { x: r.x + r.w * 0.03, y: r.y + r.h * 0.9 } };
};
const thumb = (page, i) =>
	page.evaluate((k) => {
		const b = document.querySelectorAll('.pl > button')[k].getBoundingClientRect();
		return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
	}, i);
const mode = (page) => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel')?.dataset.mode || null);
const current = (page) => page.evaluate(() => [...document.querySelectorAll('.pl > button')].findIndex((b) => b.getAttribute('aria-current') === 'true'));

/** Every open context menu (slide root and the frame's root), the submenu last: rows with role, checked, disabled and shortcut. */
const menus = (page) =>
	page.evaluate(() => {
		const roots = [document.querySelector('nitro-pptx').shadowRoot, document.querySelector('.ox')];
		const out = [];
		for (const root of roots)
			for (const m of root.querySelectorAll('.nx-cx'))
				out.push({
					label: m.getAttribute('aria-label'),
					sub: m.dataset.sub === '1',
					rows: [...m.querySelectorAll('[role^=menuitem]')].map((b) => ({ label: b.textContent, role: b.getAttribute('role'), checked: b.getAttribute('aria-checked'), disabled: b.getAttribute('aria-disabled') === 'true', key: b.dataset.k || '' })),
				});
		return out;
	});
const menu = async (page, label) => (await menus(page)).find((m) => m.label === label && !m.sub) || null;
const closeMenus = async (page) => {
	await page.keyboard.press('Escape');
	await until(page, 'menu closes', async () => (await menus(page)).length === 0);
};
const clickRow = (page, label, within = '') =>
	page.evaluate(
		([l, w]) => {
			const roots = [document.querySelector('nitro-pptx').shadowRoot, document.querySelector('.ox')];
			for (const root of roots)
				for (const m of root.querySelectorAll(`.nx-cx${w}`)) {
					const b = [...m.querySelectorAll('[role^=menuitem]')].find((x) => x.textContent === l);
					if (b) return b.click(), true;
				}
			return false;
		},
		[label, within],
	);
const shot = async (page, name) => process.env.SHOTS && (await page.screenshot({ path: join(process.env.SHOTS, name) }));

/** The demo with the clipboard stubbed (the text menu's Paste reads it), an editor with its rail and ribbon up. */
const open = async (page, base) => {
	await page.addInitScript(() => {
		window.__held = '';
		Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText: (t) => ((window.__held = t), Promise.resolve()), readText: () => Promise.resolve(window.__held) } });
	});
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step(
		'editor is up',
		page.waitForFunction(() => {
			const el = document.querySelector('nitro-pptx');
			return !!(el && el.document && el._nxPptxCtx && el.shadowRoot.querySelector('[aria-roledescription=slide]') && document.querySelectorAll('.pl > button').length >= 5);
		}, null, { timeout: 60_000, polling: 'raf' }),
	);
	await step('edit ready', page.evaluate(() => document.querySelector('nitro-pptx').document.whenEditReady()));
	await step(
		'ribbon state is up',
		page.waitForFunction(() => {
			const el = document.querySelector('nitro-pptx');
			return !!(el._ch && el._ch.querySelector('[data-g="home.duplicate"]') && el._ch.querySelector('[data-pspacing]'));
		}, null, { timeout: 60_000, polling: 'raf' }),
	);
};

/** The colours the canvas focus frame is judged by, resolved in the page. */
const frameColours = (page) =>
	page.evaluate(() => {
		const el = document.querySelector('nitro-pptx');
		const v = el.shadowRoot.querySelector('.v');
		const resolve = (value) => {
			const probe = document.createElement('i');
			probe.style.color = value;
			v.appendChild(probe);
			const c = getComputedStyle(probe).color;
			probe.remove();
			return c;
		};
		return { ring: getComputedStyle(v, '::after').borderTopColor, select: resolve('var(--nx-canvas-select,#0f6cbd)'), accent: resolve('var(--nx-focus,var(--nx-accent,#185abd))') };
	});
/** An error to the eye: a strongly red colour. */
const reddish = (rgb) => {
	const [r, g, b] = rgb.match(/[\d.]+/g).map(Number);
	return r > 140 && r > g * 1.6 && r > b * 1.6;
};

const CHECKS = [
	{
		id: 'focus-frame',
		async fn(page) {
			// Tab onto the canvas: the focus frame is on, in the selection colour, not the app's red-orange accent.
			await page.evaluate(() => document.querySelector('.prs')?.focus());
			await page.keyboard.press('Tab');
			await step('canvas focused with the frame', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.v[data-nxkb]'), null, WAIT));
			let c = await frameColours(page);
			if (c.ring !== c.select) return `after Tab the frame is ${c.ring}, not the selection colour ${c.select}`;
			if (reddish(c.ring)) return `after Tab the frame ${c.ring} reads as red`;
			if (!reddish(c.accent)) return `the demo's accent ${c.accent} is not red: this case would prove nothing`;
			// The font-size box: type a size, Enter, and focus goes back to the slide; whatever frame shows is the same colour.
			const { title } = await points(page);
			await page.mouse.click(title.x, title.y);
			await step('title is being edited', until(page, 'edit mode', () => mode(page), (m) => m === 'edit'));
			await page.keyboard.press('Escape');
			await step('title is selected', until(page, 'select mode', () => mode(page), (m) => m === 'select'));
			const box = page.locator('input.fbi[data-box="size"]');
			await box.click();
			await box.fill('20');
			await page.keyboard.press('Enter');
			await step('focus is back on the slide', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.activeElement, null, WAIT));
			await step('the size reached the file', until(page, 'saved size', async () => /sz="2000"/.test(text(await saved(page), 'ppt/slides/slide1.xml'))));
			c = await frameColours(page);
			const shown = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.v').hasAttribute('data-nxkb'));
			if (shown && (c.ring !== c.select || reddish(c.ring))) return `after the font-size box's Enter the frame is ${c.ring}, not the selection colour ${c.select}`;
			return null;
		},
	},
	{
		id: 'line-spacing',
		async fn(page) {
			const { title } = await points(page);
			// Two paragraphs in the title: click into it, End, Enter, type.
			await page.mouse.click(title.x, title.y);
			await step('title is being edited', until(page, 'edit mode', () => mode(page), (m) => m === 'edit'));
			await page.keyboard.press('End');
			await page.keyboard.press('Enter');
			await page.keyboard.type('Second');
			await step('two paragraphs saved', until(page, 'two paragraphs', async () => (await spacings(page, 'Nitro XML')).length === 2));
			await page.keyboard.press('Escape');
			await step('title is selected', until(page, 'select mode', () => mode(page), (m) => m === 'select'));

			// The menu: PowerPoint's six values and Line Spacing Options…, none checked while the paragraphs inherit their spacing.
			const open = async () => {
				if ((await page.locator('.dm:not([hidden])').count()) === 0) await page.locator('.ox [data-testid="ribbon-command-spacing"]').click();
				await step('menu open', page.waitForSelector('.dm:not([hidden]) [data-testid^="ribbon-command-home.line-spacing="]', WAIT));
				return page.evaluate(() => [...document.querySelectorAll('.dm:not([hidden]) [role^=menuitem]')].map((b) => ({ label: b.textContent, checked: b.getAttribute('aria-checked') })));
			};
			let rows = await open();
			if (JSON.stringify(rows.map((r) => r.label)) !== JSON.stringify(['1.0', '1.15', '1.5', '2.0', '2.5', '3.0', 'Line Spacing Options…'])) return `Line Spacing rows: ${JSON.stringify(rows)}`;
			if (rows.some((r) => r.checked === 'true')) return `a value is checked before any is set: ${JSON.stringify(rows)}`;
			await shot(page, 'line-spacing-menu.png');
			// A selected shape: every paragraph.
			await page.locator(SPACING('2.0')).click();
			await step('both paragraphs at 2.0', until(page, 'spacing 2.0', () => spacings(page, 'Nitro XML'), (s) => JSON.stringify(s) === '[200000,200000]'));
			// The check shows it.
			await step('2.0 is checked', until(page, 'checked 2.0', async () => (await open()).find((r) => r.checked === 'true')?.label, (l) => l === '2.0'));
			await shot(page, 'line-spacing-menu-checked.png');
			await page.keyboard.press('Escape');
			// Text being edited: the caret's paragraph only.
			await page.mouse.click(title.x, title.y);
			await step('title is being edited again', until(page, 'edit mode', () => mode(page), (m) => m === 'edit'));
			await page.keyboard.press('Control+Home');
			await open();
			await page.locator(SPACING('1.15')).click();
			await step('first paragraph at 1.15, second untouched', until(page, 'spacing 1.15', () => spacings(page, 'Nitro XML'), (s) => JSON.stringify(s) === '[115000,200000]'));
			rows = await until(page, 'checked 1.15', async () => {
				const r = await open();
				return r.find((x) => x.checked === 'true')?.label === '1.15' ? r : null;
			});
			await page.keyboard.press('Escape');
			await step('menu closed', until(page, 'menu closed', async () => (await page.locator('.dm:not([hidden])').count()) === 0));
			// One undo step (the Undo button: the focus is on the ribbon, not the slide).
			await page.locator('.qat [data-testid="ribbon-command-edit.undo"]').click();
			await step('Ctrl+Z took back the one pick', until(page, 'undo', () => spacings(page, 'Nitro XML'), (s) => JSON.stringify(s) === '[200000,200000]'));
			return null;
		},
	},
	{
		id: 'shape-menu',
		async fn(page) {
			const { title, sub, empty } = await points(page);
			await page.mouse.click(empty.x, empty.y);
			await page.mouse.click(title.x, title.y, { button: 'right' });
			const m = await step('shape menu opens', until(page, 'shape menu', () => menu(page, 'Shape')));
			const keys = Object.fromEntries(m.rows.map((r) => [r.label, r.key]));
			const want = { Cut: 'Ctrl+X', Copy: 'Ctrl+C', Paste: 'Ctrl+V', 'Edit Text': '', 'Bring to Front': '', 'Send to Back': '', Duplicate: 'Ctrl+D', Delete: 'Del', 'Format Shape': '' };
			if (JSON.stringify(keys) !== JSON.stringify(want)) return `shape menu rows and shortcuts: ${JSON.stringify(keys)}`;
			await shot(page, 'shape-menu.png');
			// Edit Text puts the caret in the shape.
			await clickRow(page, 'Edit Text');
			await step('Edit Text edits', until(page, 'edit mode', () => mode(page), (x) => x === 'edit'));
			// Group and Ungroup appear when they apply: two shapes make Group; the group makes Ungroup.
			await page.mouse.click(empty.x, empty.y);
			await page.mouse.click(title.x, title.y);
			await page.keyboard.press('Escape');
			await page.keyboard.down('Shift');
			await page.mouse.click(sub.x, sub.y);
			await page.keyboard.up('Shift');
			await step('two shapes selected', until(page, 'two selected', () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length), (n) => n === 2));
			await page.mouse.click(title.x, title.y, { button: 'right' });
			const two = await step('menu for two shapes', until(page, 'two-shape menu', () => menu(page, 'Shape')));
			const g = two.rows.find((r) => r.label === 'Group');
			if (!g || g.key !== 'Ctrl+G' || two.rows.some((r) => r.label === 'Ungroup' || r.label === 'Edit Text')) return `two-shape menu: ${JSON.stringify(two.rows)}`;
			await shot(page, 'shape-menu-group.png');
			await clickRow(page, 'Group');
			await step('the group is saved', until(page, 'group', async () => /<p:grpSp>/.test(text(await saved(page), 'ppt/slides/slide1.xml'))));
			await step('the group is selected', until(page, 'group selected', () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length), (n) => n === 1));
			await page.mouse.click(title.x, title.y, { button: 'right' });
			const one = await step('menu for the group', until(page, 'group menu', () => menu(page, 'Shape')));
			const u = one.rows.find((r) => r.label === 'Ungroup');
			if (!u || u.key !== 'Ctrl+Shift+G' || one.rows.some((r) => r.label === 'Group')) return `group menu: ${JSON.stringify(one.rows)}`;
			await clickRow(page, 'Ungroup');
			await step('the group is gone', until(page, 'ungroup', async () => !/<p:grpSp>/.test(text(await saved(page), 'ppt/slides/slide1.xml'))));
			return null;
		},
	},
	{
		id: 'text-menu',
		async fn(page, browserName) {
			const { title } = await points(page);
			await page.evaluate(() => {
				window.__ctx = [];
				window.addEventListener('contextmenu', (e) => window.__ctx.push(e.defaultPrevented));
			});
			await page.mouse.click(title.x, title.y);
			await step('title is being edited', until(page, 'edit mode', () => mode(page), (m) => m === 'edit'));
			await page.mouse.click(title.x, title.y, { button: 'right' });
			const m = await step('text menu opens', until(page, 'text menu', () => menu(page, 'Text')));
			if (JSON.stringify(m.rows.map((r) => [r.label, r.key])) !== JSON.stringify([['Cut', 'Ctrl+X'], ['Copy', 'Ctrl+C'], ['Paste', 'Ctrl+V']])) return `text menu rows: ${JSON.stringify(m.rows)}`;
			if (await page.evaluate(() => window.__ctx.some((p) => !p))) return 'the browser keeps its own menu on text being edited';
			if ((await mode(page)) !== 'edit') return 'the right-click left the text edit';
			await shot(page, 'text-menu.png');
			await closeMenus(page);
			if ((await mode(page)) !== 'edit') return 'Escape from the menu left the text edit';
			// Paste reads the clipboard (stubbed here) at the caret; chromium only: the other engines ask the user first.
			if (browserName === 'chromium') {
				await page.evaluate(() => (window.__held = 'XY'));
				await page.keyboard.press('End');
				await page.mouse.click(title.x, title.y, { button: 'right' });
				await step('text menu opens again', until(page, 'text menu', () => menu(page, 'Text')));
				await clickRow(page, 'Paste');
				await step('the text was pasted', until(page, 'pasted', async () => /Nitro XMLXY/.test(text(await saved(page), 'ppt/slides/slide1.xml'))));
			}
			return null;
		},
	},
	{
		id: 'thumbnail-menu',
		async fn(page) {
			// Right-click slide 3: it becomes current, the menu lists Layout and Hide Slide.
			await page.mouse.click((await thumb(page, 2)).x, (await thumb(page, 2)).y, { button: 'right' });
			const m = await step('thumbnail menu opens', until(page, 'thumbnail menu', () => menu(page, 'Slide')));
			if ((await current(page)) !== 2) return `right-click on thumbnail 3 made slide ${(await current(page)) + 1} current`;
			const labels = m.rows.map((r) => r.label);
			if (JSON.stringify(labels) !== JSON.stringify(['Cut', 'Copy', 'Paste', 'New Slide', 'Duplicate Slide', 'Delete Slide', 'Layout', 'Add Section', 'Hide Slide'])) return `thumbnail menu rows: ${JSON.stringify(m.rows)}`;
			const hide = m.rows.find((r) => r.label === 'Hide Slide');
			if (hide.role !== 'menuitemcheckbox' || hide.checked !== 'false') return `Hide Slide is not an unchecked toggle: ${JSON.stringify(hide)}`;
			// Layout: a submenu of the deck's layouts, the slide's own checked.
			await clickRow(page, 'Layout');
			const sub = await step('layout submenu opens', until(page, 'submenu', async () => (await menus(page)).find((x) => x.sub)));
			const names = await page.evaluate(() => JSON.parse(document.querySelector('nitro-pptx')._ch.querySelector('[data-playouts]').dataset.playouts));
			if (JSON.stringify(sub.rows.map((r) => r.label)) !== JSON.stringify(names)) return `layout submenu rows ${JSON.stringify(sub.rows.map((r) => r.label))} are not the deck's layouts ${JSON.stringify(names)}`;
			const was = sub.rows.findIndex((r) => r.checked === 'true');
			if (was < 0) return 'no layout is checked for the slide';
			// The entrance animation has finished: every open menu is fully opaque (not see-through mid-fade).
			await step('menus are opaque', until(page, 'menus settle', () => page.evaluate(() => [document.querySelector('nitro-pptx').shadowRoot, document.querySelector('.ox')].flatMap((r) => [...r.querySelectorAll('.nx-cx')]).every((e) => getComputedStyle(e).opacity === '1' && e.getAnimations().length === 0))));
			// One text column: every label of the parent menu starts at the same x, checked row or not.
			const xs = await page.evaluate(() => {
				const out = [];
				for (const r of [document.querySelector('nitro-pptx').shadowRoot, document.querySelector('.ox')])
					for (const m of r.querySelectorAll('.nx-cx:not([data-sub])'))
						for (const b of m.querySelectorAll('[role^=menuitem]')) {
							const rg = document.createRange();
							rg.selectNodeContents(b.firstChild);
							out.push(Math.round(rg.getBoundingClientRect().left));
						}
				return out;
			});
			if (xs.length < 5 || new Set(xs).size !== 1) return `menu labels do not share one x: ${JSON.stringify(xs)}`;
			await shot(page, 'thumbnail-menu-layout-settled.png');
			const pick = names.find((n, i) => n === 'Title Only' && i !== was) || names.find((n, i) => i !== was);
			const before = await saved(page);
			await clickRow(page, pick, '[data-sub]');
			const files = layoutFiles(before);
			await step('slide 3 got the layout', until(page, 'layout saved', async () => slideLayout(await saved(page), 3), (f) => f === files[pick]));
			const after = await saved(page);
			if (slideLayout(after, 1) !== slideLayout(before, 1)) return 'the layout pick changed the slide that was current before the right-click';
			if ((await current(page)) !== 2) return 'the layout pick changed the current slide';
			// Hide Slide: show="0" in the file, the thumbnail dimmed, the row checked on reopening.
			await page.mouse.click((await thumb(page, 1)).x, (await thumb(page, 1)).y, { button: 'right' });
			await step('menu for slide 2', until(page, 'menu', () => menu(page, 'Slide')));
			await clickRow(page, 'Hide Slide');
			await step('show="0" saved on slide 2 only', until(page, 'hidden saved', async () => {
				const e = await saved(page);
				const head = (n) => text(e, `ppt/slides/slide${n}.xml`).split('<p:cSld')[0];
				return / show="0"/.test(head(2)) && !/ show="0"/.test(head(1)) && !/ show="0"/.test(head(3));
			}));
			await step('the thumbnail is dimmed and named hidden', until(page, 'dimmed', () => page.evaluate(() => {
				const b = document.querySelectorAll('.pl > button')[1];
				return b.hasAttribute('data-hidden') && /\(hidden\)$/.test(b.getAttribute('aria-label')) && +getComputedStyle(b.querySelector('.th')).opacity < 0.6;
			})));
			await shot(page, 'thumbnail-hidden.png');
			await page.mouse.click((await thumb(page, 1)).x, (await thumb(page, 1)).y, { button: 'right' });
			const again = await step('menu for slide 2 again', until(page, 'menu', () => menu(page, 'Slide')));
			if (again.rows.find((r) => r.label === 'Hide Slide').checked !== 'true') return `Hide Slide is not checked for a hidden slide: ${JSON.stringify(again.rows)}`;
			await shot(page, 'thumbnail-menu-hidden.png');
			await closeMenus(page);
			// The show skips it: from slide 1, the next slide is slide 3.
			await page.evaluate(() => document.querySelector('nitro-pptx').startSlideShow({ from: 0 }));
			await step('show is up on slide 1', until(page, 'show', () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n')?.textContent || ''), (t) => /^Slide 1 of/.test(t)));
			await page.keyboard.press('ArrowRight');
			await step('the hidden slide is skipped', until(page, 'skip', () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n')?.textContent || ''), (t) => /^Slide 3 of/.test(t)));
			await page.evaluate(() => document.querySelector('nitro-pptx').endSlideShow());
			// Hide Slide again shows it; one Ctrl+Z each way is one step.
			await page.mouse.click((await thumb(page, 1)).x, (await thumb(page, 1)).y, { button: 'right' });
			await step('menu for slide 2 once more', until(page, 'menu', () => menu(page, 'Slide')));
			await clickRow(page, 'Hide Slide');
			await step('slide 2 is shown again', until(page, 'shown', async () => !/ show="0"/.test(text(await saved(page), 'ppt/slides/slide2.xml').split('<p:cSld')[0])));
			await page.keyboard.press('Control+z');
			await step('Ctrl+Z hides it again', until(page, 'undo shown', async () => / show="0"/.test(text(await saved(page), 'ppt/slides/slide2.xml').split('<p:cSld')[0])));
			return null;
		},
	},
	{
		id: 'show-end',
		async fn(page) {
			const live = () => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n')?.textContent || '');
			const state = () =>
				page.evaluate(() => {
					const el = document.querySelector('nitro-pptx');
					const e = el.shadowRoot.querySelector('[data-nxss-end]');
					const ov = el.shadowRoot.querySelector('.nxss');
					return { shown: !!ov, end: e ? e.textContent : null, bg: e ? getComputedStyle(e).backgroundColor : null, covers: e && ov ? e.getBoundingClientRect().width >= ov.getBoundingClientRect().width - 1 && e.getBoundingClientRect().height >= ov.getBoundingClientRect().height - 1 : false };
				});
			const start = async () => {
				await page.evaluate(() => document.querySelector('nitro-pptx').startSlideShow({ from: 4 }));
				await step('show is on the last slide', until(page, 'last slide', live, (t) => /^Slide 5 of 5/.test(t)));
			};
			await start();
			if ((await state()).end) return 'the end screen shows on the last slide before any advance';
			// Advancing past the last slide: a black screen with the message.
			await page.keyboard.press('ArrowRight');
			const s = await step('end screen shows', until(page, 'end screen', state, (x) => !!x.end));
			if (s.end !== 'End of slide show, click to exit.') return `end screen text: ${s.end}`;
			if (s.bg !== 'rgb(0, 0, 0)') return `end screen is ${s.bg}, not black`;
			if (!s.covers) return 'the end screen does not cover the slide';
			await shot(page, 'slide-show-end.png');
			// Back returns to the last slide; Right again, then Right: leaves the show.
			await page.keyboard.press('ArrowLeft');
			await step('Back leaves the end screen', until(page, 'back', state, (x) => !x.end && x.shown));
			if (!/^Slide 5 of 5/.test(await live())) return `Back from the end screen is on ${await live()}`;
			await page.keyboard.press('ArrowRight');
			await step('end screen again', until(page, 'end screen', state, (x) => !!x.end));
			await page.keyboard.press('ArrowRight');
			await step('the next advance exits', until(page, 'exit', state, (x) => !x.shown));
			if (await page.evaluate(() => document.querySelector('nitro-pptx').hasAttribute('data-slideshow'))) return 'the show attribute is left on after exiting';
			// A click does the same: one click reaches the end screen, the next exits.
			await start();
			const c = await page.evaluate(() => {
				const r = document.querySelector('nitro-pptx').getBoundingClientRect();
				return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
			});
			await page.mouse.click(c.x, c.y);
			await step('a click reaches the end screen', until(page, 'end screen', state, (x) => !!x.end));
			await page.mouse.click(c.x, c.y);
			await step('a click exits', until(page, 'exit', state, (x) => !x.shown));
			return null;
		},
	},
];

export async function runPptxPolishChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						msg = await c.fn(page, name);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg || '' });
					await context.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `pptx polish: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxPolishChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
