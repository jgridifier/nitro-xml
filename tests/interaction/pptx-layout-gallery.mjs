// SPDX-License-Identifier: MIT
/**
 * pptx New Slide and Layout galleries (#1172). New Slide's arrow and Layout open a grid of the deck's real layouts: names
 * from each layout's `p:cSld name`, thumbnails rendered from the layout itself. Picking "Title Only" in New Slide adds a
 * slide whose saved relationship targets that layout; picking another layout through Layout repoints the current slide's
 * relationship and keeps its title text; a bad layout value is refused and the saved deck does not change; the gallery
 * works from the keyboard. Real mouse and keyboard against the pptx demo deck (Chromium). Waits on state only.
 * Run: node tests/interaction/pptx-layout-gallery.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 20_000;
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const GALLERY = '.ox [data-testid="layout-gallery"]';

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const savedPackage = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
const text = (entries, name) => (entries[name] ? entries[name]().toString('utf8') : '');
/** `{ name -> slideLayoutN.xml }` from the package's own layouts. */
const layoutFiles = (entries) => {
	const out = {};
	for (const part of Object.keys(entries).filter((n) => /^ppt\/slideLayouts\/slideLayout\d+\.xml$/.test(n))) {
		const m = /<p:cSld[^>]*\bname="([^"]*)"/.exec(text(entries, part));
		if (m) out[m[1]] = part.split('/').pop();
	}
	return out;
};
/** The layout file each slide part's relationships target, by slide part. */
const slideLayouts = (entries) => {
	const out = {};
	for (const part of Object.keys(entries).filter((n) => /^ppt\/slides\/_rels\/slide\d+\.xml\.rels$/.test(n))) {
		const m = /slideLayouts\/(slideLayout\d+\.xml)/.exec(text(entries, part));
		out[part.replace('_rels/', '').replace('.rels', '')] = m ? m[1] : null;
	}
	return out;
};
const titleText = (xml) => {
	const sp = xml.split('<p:sp>').find((s) => /<p:ph type="(?:ctrTitle|title)"/.test(s)) || '';
	return [...sp.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('');
};
const waitState = async (page, label, read, pred) => {
	const end = Date.now() + TIMEOUT;
	for (;;) {
		const value = await read();
		if (pred(value)) return value;
		if (Date.now() > end) throw new Error(`${label}: never reached the expected state`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};
const expanded = (page, sel, want, label) =>
	page.waitForFunction(([s, w]) => document.querySelector(s)?.getAttribute('aria-expanded') === w, [sel, String(want)], { timeout: TIMEOUT, polling: 'raf' }).catch(() => {
		throw new Error(`${label}: aria-expanded never became ${want}`);
	});
const strip = (page) =>
	page.evaluate(() => {
		const s = document.querySelector('nitro-pptx')._ch?.querySelector('[data-playouts]');
		return s ? { names: JSON.parse(s.dataset.playouts || '[]'), current: s.dataset.player, name: s.dataset.playername } : null;
	});
const open = async (page, cmd) => {
	await page.locator(BTN(cmd)).click();
	await expanded(page, BTN(cmd), true, cmd);
};
const thumbsRendered = (page) =>
	page.waitForFunction(
		(sel) => {
			const boxes = [...document.querySelectorAll(`${sel} .th`)];
			return boxes.length > 0 && boxes.every((b) => b.dataset.live && b.shadowRoot && b.shadowRoot.querySelector('[aria-roledescription=slide]'));
		},
		GALLERY,
		{ timeout: TIMEOUT, polling: 'raf' },
	).catch(async () => {
		const seen = await page.evaluate((sel) => [...document.querySelectorAll(`${sel} .th`)].map((b) => `${b.dataset.live || '-'}:${b.shadowRoot ? b.shadowRoot.childElementCount : 'none'}`).join(' '), GALLERY);
		const errs = await page.evaluate(() => window.__errors.join('; '));
		throw new Error(`the layout thumbnails never rendered (${seen}) ${errs}`);
	});

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 });
	const page = await context.newPage();
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000, polling: 'raf' });
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message));
	});
	const railLive = () => document.querySelectorAll('.ox .pl > button').length > 0 && document.querySelectorAll('.ox .pl [data-live]').length === document.querySelectorAll('.ox .pl > button').length;
	await page.waitForFunction(railLive, null, { timeout: TIMEOUT, polling: 'raf' });
	await page.waitForFunction((s) => !document.querySelector(s)?.disabled, BTN('insert.slide'), { timeout: TIMEOUT, polling: 'raf' });
	const geometry = () => page.evaluate(() => [document.querySelector('.ox .rbn').getBoundingClientRect().height, document.querySelector('.ox .stage').getBoundingClientRect().y]);
	const before = await geometry();
	check(before[0] <= 96, `the Home tab is ${before[0]}px tall; it must stay at one big button plus the group label`);

	const original = await savedPackage(page);
	const files = layoutFiles(original);
	const state = await strip(page);
	check(state && state.names.length > 0, 'the strip carries no layout list');
	check(JSON.stringify([...state.names].sort()) === JSON.stringify(Object.keys(files).sort()), `the strip's layouts ${JSON.stringify(state.names)} are not the deck's ${JSON.stringify(Object.keys(files))}`);
	check(Boolean(state.name) && state.names[Number(state.current)] === state.name, 'the strip does not name the current slide layout');
	check(Boolean(files['Title Only']), 'the demo deck has no "Title Only" layout');
	const slidesBefore = slideLayouts(original);

	// New Slide's arrow: the gallery lists the deck's layouts, with thumbnails rendered from them.
	check((await page.locator(BTN('slide-options')).getAttribute('aria-haspopup')) === 'menu', 'New Slide has no menu arrow');
	await open(page, 'slide-options');
	const names = await page.locator(`${GALLERY} .lgi`).evaluateAll((els) => els.map((e) => e.getAttribute('aria-label')));
	check(JSON.stringify(names) === JSON.stringify(state.names), `the gallery lists ${JSON.stringify(names)}, not the deck's layouts`);
	await thumbsRendered(page);
	const prompts = await page.evaluate((sel) => [...document.querySelectorAll(`${sel} .th`)].map((b) => b.shadowRoot.textContent).join('|'), GALLERY);
	check(prompts.includes('Click to add title'), 'the thumbnails do not show the placeholder prompts');
	check((await page.locator(`${GALLERY} .lgi[data-current]`).count()) === 1, 'the gallery highlights no current layout');
	for (const cmd of ['insert.duplicate-slide', 'home.delete-slide', 'insert.move-slide-up', 'insert.move-slide-down']) {
		check((await page.locator(`${GALLERY} [data-testid="ribbon-command-${cmd}"]`).count()) === 1, `New Slide's menu lost ${cmd}`);
	}
	check(JSON.stringify(await geometry()) === JSON.stringify(before), 'opening the gallery moved the ribbon or the canvas');

	// Title Only adds a slide whose relationship targets that layout.
	await page.getByRole('menuitemradio', { name: 'Title Only', exact: true }).click();
	await expanded(page, BTN('slide-options'), false, 'after picking Title Only');
	const added = await waitState(page, 'Title Only slide', async () => slideLayouts(await savedPackage(page)), (s) => Object.keys(s).length === Object.keys(slidesBefore).length + 1);
	const fresh = Object.keys(added).filter((p) => !(p in slidesBefore));
	check(fresh.length === 1 && added[fresh[0]] === files['Title Only'], `the new slide targets ${fresh.map((p) => added[p])}, not ${files['Title Only']}`);
	await page.waitForFunction(railLive, null, { timeout: TIMEOUT, polling: 'raf' }).catch(() => failures.push('the rail left a thumbnail as a placeholder after New Slide'));

	// Layout on the new slide (the demo deck's own slides have no title placeholder): give its title text, then check the
	// current layout is highlighted and that picking another repoints the slide and keeps the title.
	const slide1 = fresh[0];
	const first = await waitState(page, 'new slide current', () => strip(page), (s) => s && s.name === 'Title Only');
	await page.evaluate(() => document.querySelector('nitro-pptx').document.applyEdit(JSON.stringify({ command: 'setShapeText', slideIndex: 1, elementIndex: 0, text: 'Carry me over' })));
	const titleBefore = (await waitState(page, 'title typed', async () => titleText(text(await savedPackage(page), slide1)), (t) => t === 'Carry me over'));
	await open(page, 'home.layout');
	const current = await page.locator(`${GALLERY} .lgi[data-current]`).getAttribute('aria-label');
	check(current === first.name, `the Layout gallery highlights ${current}, not ${first.name}`);
	check((await page.locator(`${GALLERY} .lgi[aria-checked="true"]`).count()) === 1, 'more than one layout shows as current');
	await thumbsRendered(page);
	const other = 'Title Slide';
	await page.getByRole('menuitemradio', { name: other, exact: true }).click();
	await expanded(page, BTN('home.layout'), false, 'after picking a layout');
	await waitState(page, 'layout applied', async () => slideLayouts(await savedPackage(page))[slide1], (f) => f === files[other]);
	const after = await savedPackage(page);
	check(titleText(text(after, slide1)) === titleBefore, `the title text was ${JSON.stringify(titleBefore)} and is now ${JSON.stringify(titleText(text(after, slide1)))}`);
	check(/<p:ph type="ctrTitle"/.test(text(after, slide1)), 'the title was not retyped to the new layout\'s centred title');
	await waitState(page, 'strip follows', () => strip(page), (s) => s && s.name === other);

	// A bad layout value is refused and the saved deck does not change (the engine decides; the host hears of it).
	const kept = await savedPackage(page);
	const keptRels = JSON.stringify(slideLayouts(kept));
	for (const bad of ['home.layout=No Such Layout', 'home.layout=999', 'home.layout=', 'insert.slide=No Such Layout', 'insert.slide=999', 'insert.slide=']) {
		const refused = await page.evaluate((id) => document.querySelector('nitro-pptx').shellAction('cmd', id).then(() => false, () => true), bad);
		check(refused, `${bad} was not refused`);
	}
	const unchanged = await savedPackage(page);
	check(JSON.stringify(slideLayouts(unchanged)) === keptRels, 'a refused layout changed the slides');
	check(Object.keys(unchanged).filter((n) => /^ppt\/slides\/slide\d+\.xml$/.test(n)).length === Object.keys(kept).filter((n) => /^ppt\/slides\/slide\d+\.xml$/.test(n)).length, 'a refused layout added or removed a slide');

	// Keyboard: ArrowDown on the Layout button opens it on the current layout; arrows move over the grid; Enter picks; Escape closes.
	await page.locator(BTN('home.layout')).focus();
	await page.keyboard.press('Enter');
	await expanded(page, BTN('home.layout'), true, 'keyboard open');
	const at = () => page.evaluate(() => document.activeElement && document.activeElement.getAttribute('aria-label'));
	const start = await at();
	check(start === other, `the gallery opened on ${start}, not on the current layout ${other}`);
	await page.keyboard.press('ArrowRight');
	const right = await at();
	await page.keyboard.press('ArrowDown');
	const down = await at();
	await page.keyboard.press('Home');
	const home = await at();
	check(right !== start && down !== right && home === state.names[0], `the arrow keys did not move over the grid (${start} / ${right} / ${down} / ${home})`);
	await page.keyboard.press('End');
	const end = await at();
	check(end !== home, 'End did not move to the last layout');
	await page.keyboard.press('Escape');
	await expanded(page, BTN('home.layout'), false, 'Escape');
	// Office gives the keyboard back to the slide, not to the ribbon button.
	check(await page.evaluate(() => !!document.activeElement?.closest('nitro-pptx')), 'Escape did not give the keyboard back to the slide');
	await page.locator(BTN('home.layout')).focus();
	await page.keyboard.press('Enter');
	await expanded(page, BTN('home.layout'), true, 'keyboard reopen');
	await page.keyboard.press('Home');
	await page.keyboard.press('Enter');
	await expanded(page, BTN('home.layout'), false, 'Enter picks');
	await waitState(page, 'Enter applied the first layout', async () => slideLayouts(await savedPackage(page))[slide1], (f) => f === files[state.names[0]]);
	check(JSON.stringify(await geometry()) === JSON.stringify(before), 'the galleries moved the ribbon or the canvas');

	// The panel is opaque in every theme (once its entrance fade has ended), and the current tile has no outside checkmark.
	for (const q of ['', '?theme=quiet', '?theme=office', '?theme=dark']) {
		await page.goto(`${server.url}/pptx-full.html${q}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
		}, null, { timeout: 60_000, polling: 'raf' });
		await page.waitForFunction((s) => !document.querySelector(s)?.disabled, BTN('home.layout'), { timeout: TIMEOUT, polling: 'raf' });
		await open(page, 'home.layout');
		await page.waitForFunction((s) => document.querySelector(s).getAnimations().length === 0, GALLERY, { timeout: TIMEOUT, polling: 'raf' });
		const look = await page.evaluate((s) => {
			const p = document.querySelector(s);
			const cur = p.querySelector('.lgi[data-current]');
			return { bg: getComputedStyle(p).backgroundColor, mark: cur ? getComputedStyle(cur, '::before').content : 'no current tile' };
		}, GALLERY);
		const alpha = /^rgb\(/.test(look.bg) ? 1 : Number((/rgba\([^)]*,\s*([\d.]+)\)$/.exec(look.bg) || [])[1]);
		const label = q || 'default theme';
		check(alpha === 1, `the Layout gallery background is ${look.bg} in the ${label}; it must be fully opaque`);
		check(look.mark === 'none', `the current layout tile draws a checkmark (${look.mark}) in the ${label}`);
	}
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx layout gallery: ok');
process.exit(failures.length ? 1 : 0);
