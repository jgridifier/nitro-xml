// SPDX-License-Identifier: MIT
/**
 * The unsaved-changes indicator read "No changes" for a whole session when the first edit landed before the tracker had
 * its baseline (xlsx, about 2 runs in 10; docx shares the tracker). Chromium.
 *
 * The race is forced, not waited for: the ribbon frame's first `edit-pos` read (picked from the stack: it is asked by the
 * frame's `doc`, which the demo calls after the paint has settled, when the user can already type) is held on the main
 * thread, the user edits, the engine has the edit, and only then is the read released. Then the plain flow: one typed cell flips the indicator and the `beforeunload` guard, undo back to the
 * opened state reads clean, redo dirty, Save clean. The guard is read by dispatching `beforeunload` (no dialog).
 * Run: node tests/interaction/xlsx-dirty-race.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, pollUntil, TAGS } from './lib.mjs';
import { EDIT, expectDirty, save } from './dirty-state.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));

/** Does a `beforeunload` event get cancelled, as the ribbon's guard does when there are unsaved edits. */
const warns = (page) =>
	page.evaluate(() => {
		const e = new Event('beforeunload', { cancelable: true });
		window.dispatchEvent(e);
		return e.defaultPrevented;
	});

/**
 * What cell B3 holds in the engine, by a `cell-text` request (its replies pair with its own requests, so a held `edit-pos` read
 * does not take it). The typed text on the page is not proof the engine has the edit: the cell editor shows it before Enter.
 */
const engineCell = async () => {
	const d = document.querySelector('nitro-xlsx')._d;
	return String((await d._request('cell-text', () => d._worker.postMessage({ type: 'cell-text', sheet: 0, range: 'B3' }))).result);
};

const indicator = (page) => page.evaluate(() => document.querySelector('[data-state]')?.textContent || '');

async function expectGuard(page, fmt, want, label) {
	await expectDirty(page, fmt, want, label);
	const w = await warns(page);
	if (w !== want) throw new Error(`${label}: beforeunload warns ${w}, want ${want}`);
	const text = await indicator(page);
	if (/Unsaved/.test(text) !== want) throw new Error(`${label}: indicator reads "${text}", want ${want ? 'unsaved' : 'no changes'}`);
}

/**
 * Catches: the first edit made before the ribbon frame's baseline read reaches the worker (the frame learns of the open once the
 * paint has settled, after the user can type) being taken as the saved state, so the document read clean and `beforeunload` stayed
 * silent while the edit was unsaved. Shared by xlsx and docx. The frame's first `edit-pos` read (and any later one, in order) is
 * held until the engine has the edit.
 */
const heldBaseline = (fmt) => async (page) => {
	await pollUntil(page, () => window.__hold.held.length, null, (n) => n > 0, { label: 'the frame baseline read, held', timeout: 30_000 });
	await EDIT[fmt](page);
	if (fmt === 'xlsx') await pollUntil(page, engineCell, null,(t) => t.includes('abcdefghijklmnopqrst'), { label: 'the engine to hold the typed cell', timeout: 30_000 });
	await page.evaluate(() => window.__hold.held.splice(0).forEach((send) => send()));
	await expectGuard(page, fmt, true, 'an edit made before the baseline read');
	await page.keyboard.press('Control+z');
	await expectGuard(page, fmt, false, 'undo back to the opened state');
};

/** Catches: one typed cell not flipping the indicator and the guard, undo back not clearing them, redo not setting them, or a save not clearing them. */
const plainFlow = (fmt) => async (page) => {
	await expectGuard(page, fmt, false, 'the opened document');
	await EDIT[fmt](page);
	await expectGuard(page, fmt, true, 'one typed cell');
	await page.keyboard.press('Control+z');
	await expectGuard(page, fmt, false, 'undo back to the opened state');
	await page.keyboard.press('Control+y');
	await expectGuard(page, fmt, true, 'redo');
	await save(page, fmt);
	await expectGuard(page, fmt, false, 'save');
};

const CASES = {
	'xlsx-race-frame': ['xlsx', 'Object.doc', heldBaseline('xlsx')],
	'docx-race-frame': ['docx', 'Object.doc', heldBaseline('docx')],
	'xlsx-flow': ['xlsx', null, plainFlow('xlsx')],
};

export async function runXlsxDirtyRace() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const browser = await pw.chromium.launch();
	try {
		for (const [name, [fmt, marker, run]] of Object.entries(CASES)) {
			const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, acceptDownloads: true });
			await context.addInitScript((m) => {
				window.__hold = { held: [] };
				const post = Worker.prototype.postMessage;
				Worker.prototype.postMessage = function (msg, ...rest) {
					// Replies pair with requests by type, oldest first: once one read is held, the ones after it wait behind it.
					if (m && msg && msg.type === 'edit-pos' && (window.__hold.held.length || new Error().stack.includes(m))) {
						window.__hold.held.push(() => post.call(this, msg, ...rest));
						return;
					}
					return post.call(this, msg, ...rest);
				};
			}, marker);
			const page = await context.newPage();
			let detail = '';
			try {
				await openDemo(page, server.url, fmt);
				await run(page);
			} catch (e) {
				detail = String(e.message || e).split('\n')[0];
			}
			rows.push({ case: `${name}@chromium`, ok: !detail, detail });
			await context.close();
		}
	} finally {
		await browser.close();
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `xlsx dirty race: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxDirtyRace();
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
