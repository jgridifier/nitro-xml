// SPDX-License-Identifier: MIT
/**
 * The contextual Table Layout tab follows the settled selection (#1295), on the built pptx-full demo (Chromium).
 * Looped 30 times: the caret in a table cell, a click on the empty slide, a click on the table's left edge. After each step
 * the tab must match the selection once it has settled: shown while a table or a cell of one is selected, gone after the
 * click on the empty slide. Before the fix the engine's chrome for an earlier step could be painted after a later one (a
 * frame is painted after an await, a `ui` read is not), so the tab lagged the selection about one iteration in ten.
 * The table stays selected between rounds so each cell click is followed at once by the click on the empty slide, while the
 * caret's frame may still be in flight. Real mouse; waits on state only.
 * Run: node tests/interaction/pptx-tab-sync.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const TIMEOUT = 15_000;
const ROUNDS = 30;
const DECK = readFileSync(join(ROOT, 'fixtures/agent-generated/pptxgenjs.pptx'));

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch();
const failures = [];

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.setDefaultTimeout(15_000);
	const pageErrors = [];
	page.on('pageerror', (e) => pageErrors.push(String(e)));
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	await page.waitForFunction(() => {
		const veil = document.querySelector('.over');
		const name = document.querySelector('[data-doc]');
		return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0) && !!name && name.textContent === 'deck.pptx';
	}, null, { timeout: 60_000 });

	/** Poll `read` until `want` accepts its value; a frame between reads, never a fixed wait. */
	const until = async (read, want = (v) => !!v) => {
		const end = Date.now() + TIMEOUT;
		for (;;) {
			const value = await read();
			if (want(value)) return true;
			if (Date.now() > end) return false;
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
		}
	};
	await page.evaluate(async (b64) => {
		const bin = atob(b64);
		const u8 = new Uint8Array(bin.length);
		for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
		await document.querySelector('nitro-pptx').loadBuffer(u8.buffer, 'table.pptx');
	}, DECK.toString('base64'));
	if (!(await until(() => page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('td[data-row-index="1"][data-cell-index="0"]'))))) throw new Error('the table never painted');

	const rect = (sel) =>
		page.evaluate((s) => {
			const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
			if (!n) return null;
			const r = n.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		}, sel);
	const selectedId = () => page.evaluate(() => document.querySelector('nitro-pptx').getSelection().shapeId || null);
	/** The selection outline is drawn on the table (a selected whole table has no caret, and `getSelection` reads the text selection). */
	const tableOutlined = () =>
		page.evaluate(() => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const box = sr.querySelector('.pptx-sel[data-for]');
			return !!box && sr.querySelector(`[data-element-id="${CSS.escape(box.dataset.for)}"]`)?.getAttribute('data-pptx-kind') === 'table';
		});
	const hasTab = () => page.evaluate(() => [...document.querySelectorAll('.ox [role=tab][data-t]')].some((t) => t.dataset.t === 'Table Layout'));
	const chromeSays = () => page.evaluate(() => document.querySelector('nitro-pptx')._ch?.querySelector('[data-ptable]')?.dataset.ptable ?? null);
	/** Wait for the tab to be `shown`; the failure names the selection and what the engine's chrome last said. */
	const tabIs = async (shown, step) => {
		// Each read asks the engine for the selection too, as a user-facing API client would while it waits.
		const read = async () => {
			await selectedId();
			return hasTab();
		};
		if (await until(read, (v) => v === shown)) return true;
		failures.push(`${step}: Table Layout is ${shown ? 'missing' : 'still shown'} with ${(await selectedId()) ? 'a shape' : 'nothing'} selected (chrome data-ptable=${JSON.stringify(await chromeSays())})`);
		return false;
	};

	/** The slide is fitted and repainted after a load: a click lands once the box holds still between two frames. */
	const stillRect = async (sel) => {
		let box = null;
		const held = await until(async () => {
			const now = await rect(sel);
			const still = !!now && !!box && JSON.stringify(now) === JSON.stringify(box);
			box = now;
			return still;
		});
		if (!held) throw new Error(`${sel} never held still`);
		return box;
	};
	for (let i = 0; i < ROUNDS; i++) {
		// Only the first click waits for the fitted slide to hold still; the rest follow each other as quickly as the tab allows.
		const cell = i === 0 ? await stillRect('td[data-row-index="1"][data-cell-index="0"]') : await rect('td[data-row-index="1"][data-cell-index="0"]');
		await page.mouse.click(cell.x + 6 + (i % 7) * 9, cell.y + cell.h / 2);
		// Catches: Table Layout missing while the caret sits in a table cell.
		if (!(await tabIs(true, `round ${i} after the cell click`))) break;

		const slide = await rect('[aria-roledescription=slide]');
		await page.mouse.click(slide.x + slide.w - 8 - (i % 8) * 12, slide.y + slide.h - 8 - (i % 5) * 12);
		if (!(await until(selectedId, (id) => !id))) {
			failures.push(`round ${i}: a click on the empty slide did not clear the selection`);
			break;
		}
		// Catches: Table Layout staying after the selection left the table, because an older chrome was painted after the newer one.
		if (!(await tabIs(false, `round ${i} after the click on the empty slide`))) break;

		const frame = await rect('[data-pptx-kind="table"]');
		await page.mouse.click(frame.x + 2, frame.y + frame.h / 2 + ((i % 9) - 4) * 8);
		if (!(await until(tableOutlined))) {
			failures.push(`round ${i}: a click on the table's edge did not select it`);
			break;
		}
		// Catches: Table Layout missing while the table is selected as a whole.
		if (!(await tabIs(true, `round ${i} after the click on the table edge`))) break;

		// The table stays selected into the next round, so its cell click finds the tab already shown and the empty-slide click
		// follows at once, while the engine may still be answering the caret: that is the race.
	}
	// Catches: any of this throwing an uncaught page error.
	if (pageErrors.length) failures.push(`uncaught page errors: ${pageErrors}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx tab sync:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log(`ok pptx tab sync: Table Layout matched the settled selection in ${ROUNDS} rounds of cell caret, empty slide and table edge`);
