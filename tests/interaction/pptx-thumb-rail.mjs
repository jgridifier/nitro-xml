// SPDX-License-Identifier: MIT
/**
 * The PowerPoint thumbnail rail stays in step with the deck on the built pptx-full demo (Chromium), #516.
 * Run: node tests/interaction/pptx-thumb-rail.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: the rail (and its hidden thumbnail renderer) keeping the old slide list after New Slide, Duplicate,
 * Delete, undo or redo in Normal view (stale thumbnails, "slide index N out of range" page errors on a deck
 * with fewer than 5 slides).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const DECK = join(ROOT, 'fixtures/real/pptx/python-pptx-cht-charts.pptx'); // one slide

const site = join(HERE, 'out/pptx-thumb-rail-site');
assemble(site);
const server = await startBuilt(site);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];

/** Slide count of the saved package. */
function savedCount(buf) {
	return [...zipEntries(buf)['ppt/presentation.xml']().toString('utf8').matchAll(/<p:sldId\b/g)].length;
}

try {
	for (const vp of [{ width: 1280, height: 800 }, { width: 1440, height: 900 }]) {
		const page = await (await browser.newContext({ viewport: vp })).newPage();
		const tag = `${vp.width}x${vp.height}`;
		const errors = [];
		page.on('pageerror', (e) => errors.push(String(e)));
		const saved = async () => savedCount(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
		const rail = () => page.evaluate(() => [...document.querySelectorAll('.pl > button')].map((b) => {
			const th = b.querySelector('.th');
			return { cur: b.getAttribute('aria-current') === 'true', live: !!th.dataset.live };
		}));
		// The rail must list one thumbnail per slide of the deck, each rendered from the current bytes, with one current slide.
		const settled = async (label) => {
			const end = Date.now() + 20_000;
			let last;
			while (Date.now() < end) {
				const [r, n] = [await rail(), await saved()];
				const sorted = n >= 2; // the pane is hidden for a one-slide deck
				last = { rail: r.map((x) => [x.cur, x.live]), slides: n };
				if (r.length === n && (!sorted || (r.filter((x) => x.cur).length === 1 && r.every((x) => x.live)))) return;
				await page.waitForTimeout(200);
			}
			failures.push(`${tag} ${label}: rail out of step ${JSON.stringify(last)}`);
		};
		const press = async (name) => {
			await page.getByRole('button', { name, exact: true }).first().click();
		};

		await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => document.querySelectorAll('.pl > button').length >= 5, null, { timeout: 60_000 });
		await page.setInputFiles('input[type=file]', DECK);
		await page.waitForFunction(() => document.querySelectorAll('.pl > button').length === 1, null, { timeout: 60_000 });
		await page.getByRole('tab', { name: 'Home', exact: true }).click();
		// Duplicate and Delete Slide live in New Slide's menu (PowerPoint's Home layout), not in the ribbon face.
		const pressMenu = async (name) => {
			await page.getByRole('button', { name: 'New Slide options', exact: true }).click();
			await page.getByRole('menuitem', { name, exact: true }).click();
		};
		const step = async (label, fn) => {
			await fn();
			await settled(label);
		};
		// Grow 1 -> 4 slides, so every deck size below 5 is covered.
		await step('New Slide (2)', () => press('New Slide'));
		await step('New Slide (3)', () => press('New Slide'));
		await step('New Slide (4)', () => press('New Slide'));
		const four = await saved();
		await step('Undo New Slide', () => press('Undo'));
		if ((await saved()) !== 3) failures.push(`${tag}: undo did not remove the new slide`);
		await step('Redo New Slide', () => press('Redo'));
		if ((await saved()) !== 4) failures.push(`${tag}: redo did not restore the new slide`);
		await step('Duplicate Slide', () => pressMenu('Duplicate Slide'));
		if ((await saved()) !== 5) failures.push(`${tag}: duplicate did not add a slide`);
		await step('Undo Duplicate', () => press('Undo'));
		await step('Redo Duplicate', () => press('Redo'));
		await step('Delete Slide', () => pressMenu('Delete Slide'));
		if ((await saved()) !== 4) failures.push(`${tag}: delete did not remove a slide`);
		await step('Undo Delete', () => press('Undo'));
		await step('Redo Delete', () => press('Redo'));
		await step('Delete Slide (3)', () => pressMenu('Delete Slide'));
		await step('Delete Slide (2)', () => pressMenu('Delete Slide'));
		if (four !== 4) failures.push(`${tag}: expected four slides after three New Slides, got ${four}`);
		if (errors.length) failures.push(`${tag}: page errors ${JSON.stringify(errors)}`);
		await page.context().close();
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx thumbnail rail:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx thumbnail rail: New Slide, Duplicate, Delete and undo/redo keep the rail in step; decks of 1-4 slides raise no page errors');
