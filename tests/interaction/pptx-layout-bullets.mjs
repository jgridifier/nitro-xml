// SPDX-License-Identifier: MIT
/**
 * pptx Change Layout and the Bullets / Numbering toggle on the built pptx-full demo (Chromium), part of #1213. Real
 * clicks and keys; waits are on page state only (synchronous predicates), never on a fixed delay.
 * Run: node tests/interaction/pptx-layout-bullets.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Layout ▾ → Two Content leaving the Title and Content body at its old size, over the new empty prompts;
 * Bullets / Numbering on a title drawing two markers (one from the button, one typed into the text); a button that
 * cannot turn its list off or does not read as pressed; Ctrl+Z needing more than one step.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const T = { timeout: 30_000, polling: 'raf' };
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

/** Page-side read of the slide. `sr` is the viewer's shadow root; boxes are fractions of the slide. */
const SNAP = () => {
	const sr = document.querySelector('nitro-pptx').shadowRoot;
	const slide = sr.querySelector('.dom [aria-roledescription=slide]');
	if (!slide) return null;
	const s = slide.getBoundingClientRect();
	const frac = (r) => ({ l: (r.left - s.left) / s.width, t: (r.top - s.top) / s.height, r: (r.right - s.left) / s.width, b: (r.bottom - s.top) / s.height });
	const shapes = [...slide.querySelectorAll('[data-pptx-element]')].map((e) => ({
		text: e.textContent.trim(),
		box: frac(e.getBoundingClientRect()),
		markers: [...e.querySelectorAll('.pptxv-para')].map((p) => ({ n: p.querySelectorAll('[data-pptx-bullet-marker]').length, marker: p.querySelector('[data-pptx-bullet-marker]')?.textContent ?? '', text: p.textContent })),
	}));
	const prompts = [...sr.querySelectorAll('.pptx-ph-prompt')].filter((p) => getComputedStyle(p).visibility !== 'hidden').map((p) => ({ text: p.textContent.replace(/\s+/g, ' ').trim(), box: frac(p.getBoundingClientRect()) }));
	const btn = (c) => document.querySelector(`.ox .rbn [data-testid="ribbon-command-${c}"]`)?.getAttribute('aria-pressed');
	return {
		shapes,
		prompts,
		selected: sr.querySelectorAll('.pptx-sel').length,
		bullets: btn('home.bullets'),
		numbering: btn('home.numbering'),
		layout: document.querySelector('nitro-pptx')._ch?.querySelector('[data-playername]')?.dataset.playername ?? null,
	};
};
const snap = (page) => page.evaluate(SNAP);
/** Wait until `pred(snapshot)` (a sync, self-contained function) holds; on timeout report the last snapshot. */
const waitState = async (page, pred, what) => {
	try {
		await page.waitForFunction(([snapSrc, predSrc]) => new Function('s', `return (${predSrc})((${snapSrc})())`)(null), [SNAP.toString(), pred.toString()], T);
	} catch (e) {
		throw new Error(`${what}: not reached; last state ${JSON.stringify(await snap(page))}`, { cause: e });
	}
};
const shapeWith = (s, re) => s.shapes.find((x) => re.test(x.text));

const open = async (page, name) => {
	const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.locator('[data-q=open]').click()]);
	await chooser.setFiles(join(ROOT, 'fixtures', name));
	await page.waitForFunction((n) => document.querySelector('[data-doc]')?.textContent.includes(n), name.split('/').pop().replace(/\.pptx$/, ''), T);
	await page.waitForFunction(() => {
		const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide]');
		return s && s.querySelector('.pptxv-para span') && document.querySelectorAll('.pl > button').length >= 1 && !document.querySelector('.over:not([hidden])');
	}, null, T);
};

const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage();
const errors = [];
page.on('pageerror', (e) => errors.push(String(e)));
// Opening another deck over one with unsaved changes asks first.
page.on('dialog', (d) => d.accept());

try {
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, T);

	// ---- Layout ▾ → Two Content on a Title and Content slide ----
	await open(page, 'agent-generated/python-pptx.pptx');
	await waitState(page, (s) => s && s.shapes.some((x) => /First bullet/.test(x.text)) && s.prompts.length === 0, 'the Title and Content slide');
	const before = shapeWith(await snap(page), /First bullet/);
	check(before.box.r - before.box.l > 0.8, `the body should span the Title and Content layout, not ${JSON.stringify(before.box)}`);
	await page.waitForFunction((s) => !document.querySelector(s)?.disabled, BTN('home.layout'), T);
	await page.locator(BTN('home.layout')).click();
	await page.getByRole('menuitemradio', { name: 'Two Content', exact: true }).click();
	await waitState(page, (s) => s && s.prompts.length === 1 && s.prompts[0].text === 'Click to add text', 'the second content placeholder prompt');
	const after = await snap(page);
	const body = shapeWith(after, /First bullet/);
	const [prompt] = after.prompts;
	// Two Content's left placeholder (the fixture's layout 4): x 0.05..0.492 of the slide, from y 0.233.
	check(body.box.l > 0.04 && body.box.r < 0.5 && body.box.t > 0.22, `the body text is not in the left placeholder: ${JSON.stringify(body.box)}`);
	check(prompt.box.l >= body.box.r - 0.002 || prompt.box.t >= body.box.b || prompt.box.b <= body.box.t, `the empty prompt overlaps the body text: ${JSON.stringify([body.box, prompt.box])}`);
	check(shapeWith(after, /Agent fixture/)?.box.t < 0.2, 'the title left the top of the slide');
	await page.keyboard.press('Control+z');
	await waitState(page, (s) => s && s.prompts.length === 0 && s.shapes.some((x) => /First bullet/.test(x.text) && x.box.r > 0.8), 'Ctrl+Z back to Title and Content');

	// ---- A master-bulleted body: add a line, then one click on Bullets turns every bullet off ----
	const body0 = shapeWith(await snap(page), /First bullet/);
	const slideRect = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide]').getBoundingClientRect().toJSON());
	const bodyMid = { x: slideRect.x + slideRect.width * ((body0.box.l + body0.box.r) / 2), y: slideRect.y + slideRect.height * ((body0.box.t + body0.box.b) / 2) };
	await page.mouse.click(bodyMid.x, bodyMid.y);
	await waitState(page, (s) => s && s.selected > 0, 'the body selected');
	await page.mouse.click(bodyMid.x, bodyMid.y);
	await page.keyboard.press('Control+End');
	await page.keyboard.press('Enter');
	await page.keyboard.type('Added line');
	await waitState(page, (s) => { const b = s && s.shapes.find((x) => /First bullet/.test(x.text)); return b && b.markers.length === 4 && b.markers.every((m) => m.n === 1); }, 'four bulleted body paragraphs');
	check((await snap(page)).bullets === 'true', 'Bullets does not read as pressed over the master bullets after Enter');
	// Bullets act on the paragraphs the selection touches (#1241): select the whole text, then one click turns them all off.
	await page.keyboard.press('Control+a');
	await page.locator(BTN('home.bullets')).click();
	await waitState(page, (s) => { const b = s && s.shapes.find((x) => /First bullet/.test(x.text)); return b && b.markers.length === 4 && b.markers.every((m) => m.n === 0); }, 'one click on Bullets removes every bullet');

	// ---- Bullets and Numbering on the poi-60810 title ----
	await open(page, 'real/pptx/poi-60810.pptx');
	await waitState(page, (s) => s && s.shapes.some((x) => /Today/.test(x.text)), 'the poi-60810 title');
	const title = shapeWith(await snap(page), /Today/);
	const sr = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide]').getBoundingClientRect().toJSON());
	const click = (f) => page.mouse.click(sr.x + sr.width * f.x, sr.y + sr.height * f.y);
	const mid = { x: (title.box.l + title.box.r) / 2, y: (title.box.t + title.box.b) / 2 };
	await click(mid);
	await waitState(page, (s) => s && s.selected > 0, 'the title selected');
	// Click again for a caret, then add a second paragraph: the case where the marker used to be saved as text too.
	await click(mid);
	await page.keyboard.press('End');
	await page.keyboard.press('Enter');
	await page.keyboard.type('New item');
	await waitState(page, (s) => s && s.shapes.some((x) => x.markers.length === 2 && /New item/.test(x.text)), 'two title paragraphs');

	const one = (s) => s && s.shapes.find((x) => /Today/.test(x.text) && x.markers.length === 2);
	await page.keyboard.press('Control+a'); // both paragraphs touched: Bullets, Numbering and their toggles act on the selection (#1241)
	await page.locator(BTN('home.bullets')).click();
	await waitState(page, (s) => { const t = s && s.shapes.find((x) => /Today/.test(x.text)); return t && t.markers.every((m) => m.n === 1); }, 'one bullet per title paragraph');
	let s = await snap(page);
	check(one(s).markers.every((m) => m.marker.trim() === '•' && !/^•/.test(m.text.replace(m.marker, ''))), `the bullets doubled: ${JSON.stringify(one(s).markers)}`);
	check(s.bullets === 'true', `Bullets does not read as pressed: ${s.bullets}`);

	await page.locator(BTN('home.bullets')).click();
	await waitState(page, (s) => { const t = s && s.shapes.find((x) => /Today/.test(x.text)); return t && t.markers.every((m) => m.n === 0); }, 'bullets off');
	check((await snap(page)).bullets === 'false', 'Bullets still reads as pressed after turning off');

	await page.locator(BTN('home.numbering')).click();
	await waitState(page, (s) => { const t = s && s.shapes.find((x) => /Today/.test(x.text)); return t && t.markers.every((m) => m.n === 1); }, 'one number per title paragraph');
	s = await snap(page);
	check(one(s).markers.map((m) => m.marker.trim()).join('|') === '1.|2.', `the numbering is not 1. then 2.: ${JSON.stringify(one(s).markers)}`);
	check(s.numbering === 'true', `Numbering does not read as pressed: ${s.numbering}`);

	await page.keyboard.press('Control+z');
	await waitState(page, (s) => { const t = s && s.shapes.find((x) => /Today/.test(x.text)); return t && t.markers.every((m) => m.n === 0); }, 'Ctrl+Z undoes the numbering in one step');
} catch (e) {
	failures.push(process.env.DEBUG_STACK ? e.stack : e.message);
}

check(errors.length === 0, `page errors: ${errors.join('; ')}`);
await browser.close();
server.close();
if (failures.length) {
	console.error(`pptx-layout-bullets FAIL\n- ${failures.join('\n- ')}`);
	process.exit(1);
}
console.log('pptx-layout-bullets OK');
