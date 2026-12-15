// SPDX-License-Identifier: MIT
/**
 * PowerPoint Find polish (#1214, #1254), Chromium on the pptx-full demo, real keyboard and mouse:
 *  - the header search box and Ctrl+F open the one Find dialog (one query, one match count, no second bar), the
 *    current match is selected and highlighted on its slide, and the slide changes to show it;
 *  - Ctrl+F from the notes pane opens Find too, and Find searches the speaker notes (Find Next shows the match in the
 *    notes pane, Replace All counts it);
 *  - the "Unsaved changes" indicator flips on the first edit, without waiting for the debounce;
 *  - Slide Show ends on a black "End of slide show, click to exit." screen that a click or Esc leaves;
 *  - getSelection() after typing (new empty paragraphs) answers with the live offsets instead of throwing (#1254).
 * Waits are on state only (a polled page state or a rAF-polled condition), never a fixed delay and never an async
 * predicate inside waitForFunction.
 * Run: node tests/interaction/pptx-find-polish.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, pollUntil, trackErrors, findDiag } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;
const DLG = '[data-testid=find-replace-dialog]';
const tid = (id) => `[data-testid=${id}]`;

/** What is on screen as find UI: dialogs and Rust find bars visible, the one query, the match count, the header box. */
const readUi = () => {
	const sr = document.querySelector('nitro-pptx').shadowRoot;
	const shown = (e) => !!e && !e.hidden && e.getClientRects().length > 0;
	return {
		dialogs: [...sr.querySelectorAll('[data-testid=find-replace-dialog]')].filter(shown).length,
		bars: [...sr.querySelectorAll('.f')].filter(shown).length,
		query: sr.querySelector('[data-testid=fr-find-what]')?.value ?? null,
		count: sr.querySelector('[data-testid=fr-status]')?.dataset.count ?? null,
		header: document.querySelector('.srch input')?.value ?? null,
		focusInDialog: !!sr.activeElement && !!sr.activeElement.closest('[data-testid=find-replace-dialog]'),
	};
};
const findUi = (page) => page.evaluate(readUi);
const waitUi = (page, label, match) => pollUntil(page, readUi, null, match, { timeout: T, label });
/** The active slide and the selected text range, read in one synchronous step of the page. */
const where = (page) =>
	page.evaluate(async () => {
		const el = document.querySelector('nitro-pptx');
		const tab = (await el.shellAction('ui')).ui.tabs.find((t) => t.active);
		const sr = el.shadowRoot;
		return { slide: tab ? tab.index : null, sel: el._nxPptxSel ? el._nxPptxSel.text : null, highlights: sr.querySelectorAll('.nxph-r').length };
	});
const slideCount = (page) => page.evaluate(async () => (await document.querySelector('nitro-pptx').shellAction('ui')).ui.tabs.length);
const thumb = (page, i) =>
	page.evaluate((k) => {
		const b = document.querySelectorAll('.pl > button')[k].getBoundingClientRect();
		return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
	}, i);
const clickThumb = async (page, i) => {
	const c = await thumb(page, i);
	await page.mouse.click(c.x, c.y);
	await pollUntil(page, () => [...document.querySelectorAll('.pl > button')].findIndex((b) => b.getAttribute('aria-current') === 'true'), null, (n) => n === i, { timeout: T, label: `slide ${i} current in the rail` });
};
const errors = (page) => page.evaluate(() => window.__nxErrs || []);

async function arm(page) {
	// The slide has the keyboard once it has been clicked.
	await page.locator('nitro-pptx').first().click({ position: { x: 700, y: 400 } });
}

const CHECKS = [
	{
		id: 'pptx.find-polish.header-search-opens-the-one-find-dialog',
		// Catches: the header search box opening a second in-stage find bar (its own query and count, no highlight on the
		// slide), or leaving two find UIs open, or Find Next not selecting and highlighting the match on its slide.
		async fn(page) {
			await page.locator('.srch input').click();
			await page.keyboard.type('office');
			const ui = await waitUi(page, 'the Find dialog opens from the header search', (s) => s.dialogs === 1 && s.query === 'office');
			if (ui.bars !== 0) return `${ui.bars} find bar(s) open next to the dialog`;
			if (ui.header !== '') return `the header box still holds "${ui.header}" (two queries)`;
			if (!ui.focusInDialog) return 'typing went on outside the dialog';
			await page.keyboard.press('Enter');
			await pollUntil(page, async () => {
				const el = document.querySelector('nitro-pptx');
				const tab = (await el.shellAction('ui')).ui.tabs.find((t) => t.active);
				return { slide: tab.index, sel: el._nxPptxSel ? el._nxPptxSel.text : null, count: el.shadowRoot.querySelector('[data-testid=fr-status]')?.dataset.count ?? null };
			}, null, (o) => o.slide === 0 && o.sel === 'Office' && o.count === '2', { timeout: T, label: 'the first match selected on slide 1 with a count of 2' });
			const w = await where(page);
			if (w.highlights < 1) return 'the match is selected but nothing is highlighted on the slide';
			await page.keyboard.press('Enter');
			await pollUntil(page, async () => (await document.querySelector('nitro-pptx').shellAction('ui')).ui.tabs.find((t) => t.active).index, null, (n) => n === 1, { timeout: T, label: 'Find Next shows the match on slide 2' });
			const after = await findUi(page);
			if (after.dialogs !== 1 || after.bars !== 0 || after.count !== '2') return `after Find Next: ${JSON.stringify(after)}`;
			if ((await errors(page)).length) return `errors: ${(await errors(page)).join('; ')}`;
			return '';
		},
	},
	{
		id: 'pptx.find-polish.ctrl-f-and-header-search-share-one-query',
		// Catches: Ctrl+F from the header search box or the slide opening a different find UI from the box, or the box and the
		// dialog each keeping their own query.
		async fn(page) {
			await arm(page);
			await page.keyboard.press('Control+f');
			await waitUi(page, 'Ctrl+F from the slide opens the dialog', (s) => s.dialogs === 1 && s.focusInDialog);
			await page.keyboard.type('office');
			await page.keyboard.press('Escape');
			await waitUi(page, 'Escape closes the dialog', (s) => s.dialogs === 0);
			// From the header box: Ctrl+F opens the same dialog, still holding the query.
			await page.locator('.srch input').click();
			await page.keyboard.press('Control+f');
			const ui = await waitUi(page, 'Ctrl+F from the header box opens the dialog', (s) => s.dialogs === 1 && s.focusInDialog);
			if (ui.query !== 'office') return `the dialog query is "${ui.query}", not the one typed before`;
			if (ui.bars !== 0) return `${ui.bars} find bar(s) open next to the dialog`;
			// Typing in the header box while the dialog is open feeds the same query field.
			await page.locator('.srch input').click();
			await page.keyboard.type('docs');
			const next = await waitUi(page, 'the header box feeds the one query', (s) => s.query === 'docs' && s.dialogs === 1);
			if (next.header !== '' || next.bars !== 0) return `after typing in the header box: ${JSON.stringify(next)}`;
			return '';
		},
	},
	{
		id: 'pptx.find-polish.ctrl-f-from-notes-searches-the-notes',
		// Catches: Ctrl+F in the notes pane doing nothing (the browser's find), Find not looking in speaker notes, a notes match
		// not changing slide or not selecting its text in the notes pane, and Replace All skipping the notes.
		async fn(page) {
			await page.getByTestId('status-notes').click();
			await pollUntil(page, () => { const p = document.querySelector('[data-testid=notes-pane]'); return !!p && !p.hidden; }, null, Boolean, { timeout: T, label: 'the notes pane opens' });
			await clickThumb(page, 1);
			await page.locator(tid('notes-text')).click();
			await page.keyboard.type('the zebra crossing');
			await clickThumb(page, 0);
			await pollUntil(page, () => document.querySelector('[data-testid=notes-text]').value, null, (v) => v === '', { timeout: T, label: 'the notes of slide 1 are shown' });
			await page.locator(tid('notes-text')).click();
			await page.keyboard.press('Control+f');
			const ui = await waitUi(page, 'Ctrl+F from the notes pane opens the dialog', (s) => s.dialogs === 1 && s.focusInDialog);
			if (ui.bars !== 0) return `${ui.bars} find bar(s) open next to the dialog`;
			await page.keyboard.type('zebra');
			await page.keyboard.press('Enter');
			const o = await pollUntil(page, async () => {
				const el = document.querySelector('nitro-pptx');
				const tab = (await el.shellAction('ui')).ui.tabs.find((t) => t.active);
				const box = document.querySelector('[data-testid=notes-text]');
				return { slide: tab.index, picked: box.value.slice(box.selectionStart, box.selectionEnd), count: el.shadowRoot.querySelector('[data-testid=fr-status]')?.dataset.count ?? null };
			}, null, (x) => x.slide === 1 && x.picked === 'zebra', { timeout: T, label: 'the notes match selected on slide 2' });
			if (o.count !== '1') return `match count ${o.count}, want 1`;
			// Replace All reaches the notes too.
			await page.keyboard.press('Control+h');
			await page.locator(tid('fr-replace-with')).fill('giraffe');
			await page.locator(tid('fr-replaceAll')).click();
			await pollUntil(page, () => document.querySelector('[data-testid=notes-text]').value, null, (v) => v === 'the giraffe crossing', { timeout: T, label: 'Replace All changed the notes' });
			if ((await errors(page)).length) return `errors: ${(await errors(page)).join('; ')}`;
			return '';
		},
	},
	{
		id: 'pptx.find-polish.unsaved-changes-flips-on-the-first-edit',
		// Catches: the "Unsaved changes" indicator waiting for the 350 ms debounce after the first keystroke (it read "No changes"
		// for 0.3 to 1.8 s). Timers of 100 ms or more are held for the whole check, so only a flip that does not wait on the
		// debounce can pass; the wait is on the indicator and the element's own flag.
		async fn(page) {
			await page.locator('nitro-pptx').first().getByText('Office', { exact: false }).first().click();
			const clean = await page.evaluate(() => ({ text: document.querySelector('[data-state]').textContent, dirty: document.querySelector('nitro-pptx').dirty }));
			if (clean.text !== 'No changes' || clean.dirty) return `before typing: ${JSON.stringify(clean)}`;
			await page.evaluate(() => {
				const real = window.setTimeout;
				window.__heldTimers = [];
				window.__realSetTimeout = real;
				window.setTimeout = (fn, ms, ...rest) => (ms >= 100 ? (window.__heldTimers.push(ms), 0) : real(fn, ms, ...rest));
			});
			await page.keyboard.press('x');
			try {
				await page.waitForFunction(() => document.querySelector('[data-state]').textContent === 'Unsaved changes' && document.querySelector('nitro-pptx').dirty === true, null, { timeout: T, polling: 'raf' });
			} catch (e) {
				const now = await page.evaluate(() => ({ text: document.querySelector('[data-state]').textContent, dirty: document.querySelector('nitro-pptx').dirty, held: window.__heldTimers }));
				return `the indicator did not flip without the debounce: ${JSON.stringify(now)}`;
			} finally {
				await page.evaluate(() => { window.setTimeout = window.__realSetTimeout; });
			}
			return '';
		},
	},
	{
		id: 'pptx.find-polish.slide-show-ends-on-a-black-screen',
		// Catches: the show stopping on the last slide with no end screen, an advance or click on it not leaving, Esc not leaving.
		async fn(page) {
			const n = await slideCount(page);
			const start = async () => {
				await page.evaluate((i) => document.querySelector('nitro-pptx').startSlideShow({ from: i }), n - 1);
				await pollUntil(page, () => document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss-n')?.textContent || '', null, (t) => t.startsWith(`Slide ${n} of ${n}`), { timeout: T, label: 'the show is on the last slide' });
			};
			await start();
			await page.keyboard.press('ArrowRight');
			const s = await pollUntil(page, () => {
				const sr = document.querySelector('nitro-pptx').shadowRoot;
				const e = sr.querySelector('[data-nxss-end]');
				return { shown: !!sr.querySelector('.nxss'), end: e ? e.textContent : null, bg: e ? getComputedStyle(e).backgroundColor : null };
			}, null, (x) => !!x.end, { timeout: T, label: 'the end screen shows after the last slide' });
			if (s.end !== 'End of slide show, click to exit.') return `end screen text: ${s.end}`;
			if (s.bg !== 'rgb(0, 0, 0)') return `end screen is ${s.bg}, not black`;
			const c = await page.evaluate(() => {
				const r = document.querySelector('nitro-pptx').getBoundingClientRect();
				return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
			});
			await page.mouse.click(c.x, c.y);
			await pollUntil(page, () => !document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss'), null, Boolean, { timeout: T, label: 'a click on the end screen leaves the show' });
			await start();
			await page.keyboard.press('ArrowRight');
			await pollUntil(page, () => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-nxss-end]'), null, Boolean, { timeout: T, label: 'the end screen shows again' });
			await page.keyboard.press('Escape');
			await pollUntil(page, () => !document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxss'), null, Boolean, { timeout: T, label: 'Esc leaves the show' });
			return '';
		},
	},
	{
		id: 'pptx.find-polish.get-selection-after-typing-uses-the-live-paragraphs',
		// Catches: getSelection() mapping offsets through the paragraphs as the deck was opened or as the painter lays them out
		// (no entry for the empty paragraphs Enter made), so reading the selection after typing threw "out of range" (#1254).
		async fn(page) {
			await page.locator('nitro-pptx').first().getByText('Office', { exact: false }).first().click();
			await page.keyboard.press('Control+End');
			await page.keyboard.type('A');
			await page.keyboard.press('Enter');
			await page.keyboard.press('Enter');
			await page.keyboard.press('Shift+ArrowUp');
			const o = await pollUntil(
				page,
				async () => {
					try {
						const s = await document.querySelector('nitro-pptx').getSelection();
						return { range: s.textRange ? { start: s.textRange.start, end: s.textRange.end } : null, collapsed: s.collapsed };
					} catch (e) {
						return { error: `${e.code || ''} ${e.message}` };
					}
				},
				null,
				(x) => x.error || x.range,
				{ timeout: T, label: 'getSelection() answers with a text range' },
			);
			if (o.error) return `getSelection() threw: ${o.error}`;
			if (o.collapsed) return 'the selection reads collapsed';
			if (o.range.end.paragraph !== 2) return `the range ends in paragraph ${o.range.end.paragraph}, want 2 (the last empty paragraph): ${JSON.stringify(o.range)}`;
			return '';
		},
	},
];

export async function runPptxFindPolishChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.PPTXFP_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((x) => x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await trackErrors(page);
						await openDemo(page, server.url, 'pptx');
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					if (msg) msg += ` | diag ${await findDiag(page, 'pptx')}`;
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
	const summary = `pptx find polish: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxFindPolishChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
