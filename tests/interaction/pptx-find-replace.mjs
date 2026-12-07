// SPDX-License-Identifier: MIT
/**
 * pptx Find & Replace (#542): Ctrl+F / Ctrl+H open the dialog; Find Next goes to the slide and selects the matching text
 * range, whole words and Match case narrow the matches, Replace changes one match and moves on, Replace All is one undo
 * step with a count, and the replaced text keeps the formatting of the first run it replaced. Real keyboard and mouse
 * against the pptx-full demo (Chromium by default). Waits are on state, never on a fixed delay.
 * Run: node tests/interaction/pptx-find-replace.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil, trackErrors, findDiag, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;
const DLG = '[data-testid=find-replace-dialog]';
const tid = (id) => `[data-testid=${id}]`;

const setField = (page, id, text) => page.locator(tid(id)).fill(text);
const setOption = (page, id, on) => page.locator(tid(id)).setChecked(on);
const statusText = (page) => page.locator(tid('fr-status')).textContent();
const statusCount = (page) => page.locator(tid('fr-status')).getAttribute('data-count');
const slideNow = (page) => inEl(page, 'pptx', async (el) => (await el.shellAction('ui')).ui.tabs.find((t) => t.active).index);
/** Resolves once the status line carries a match count (the engine answered). */
const waitCount = (page) =>
	page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-testid=fr-status]').dataset.count !== undefined, null, { timeout: T });
/** Resolves once `text` is the selected range of text on slide `slide`. */
const waitSelected = (page, slide, text) =>
	pollUntil(
		page,
		async () => {
			const el = document.querySelector('nitro-pptx');
			const cur = (await el.shellAction('ui')).ui.tabs.find((x) => x.active).index;
			return { cur, sel: el._nxPptxSel ? el._nxPptxSel.text : null };
		},
		null,
		(o) => o.cur === slide && o.sel !== null && o.sel === text,
		{ timeout: T, label: `slide ${slide} selection ${JSON.stringify(text)}` },
	);
const slideText = (page, i) =>
	page.evaluate(async (n) => {
		const c = await document.querySelector('nitro-pptx').getContent();
		return c.slides[n].shapes.map((s) => s.text).join(' | ');
	}, i);
/** The `<a:r>` run elements of a saved slide that hold `needle`, as the saved file has them. */
const runsWith = async (page, slidePath, needle) => {
	const arr = await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()));
	const xml = zipEntries(Buffer.from(arr))[slidePath]().toString('utf8');
	return [...xml.matchAll(/<a:r>(?:(?!<\/a:r>).)*<\/a:r>/gs)].map((m) => m[0]).filter((r) => r.includes(needle));
};
const errors = (page) => page.evaluate(() => window.__frErr);

async function start(page) {
	await page.evaluate(() => {
		window.__frErr = [];
		document.querySelector('nitro-pptx').addEventListener('nitro-error', (e) => window.__frErr.push(`${e.detail.code}: ${e.detail.message}`));
	});
	// The slide has the keyboard (a click on empty stage only selects nothing): Ctrl+F reaches the dialog from there.
	await page.locator('nitro-pptx').first().click({ position: { x: 700, y: 400 } });
}

const CHECKS = [
	{
		id: 'pptx.find-replace.find-next-selects-the-text-on-its-slide',
		// Catches: Ctrl+F opening the old bar, Find Next not changing slide or not selecting the matched text (so typing would
		// not replace it), no wrap past the last match, Whole word matching inside longer words, Match case ignored.
		async fn(page) {
			await start(page);
			await page.keyboard.press('Control+f');
			await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
			if (await page.locator(tid('fr-replace-with')).isVisible()) return 'the Replace with row shows on the Find tab';
			await page.keyboard.type('office');
			await page.keyboard.press('Enter');
			await waitSelected(page, 0, 'Office');
			await page.keyboard.press('Enter');
			await waitSelected(page, 1, 'Office');
			await page.keyboard.press('Enter');
			await waitSelected(page, 0, 'Office');
			await waitCount(page);
			if ((await statusCount(page)) !== '2') return `status count ${await statusCount(page)}, want 2 (${await statusText(page)})`;
			await page.keyboard.press('Shift+Enter');
			await waitSelected(page, 1, 'Office');
			await setOption(page, 'fr-match-case', true);
			await page.locator(tid('fr-findNext')).click();
			await page.waitForFunction(() => /couldn't find/.test(document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-testid=fr-status]').textContent), null, { timeout: T });
			await setOption(page, 'fr-match-case', false);
			await setField(page, 'fr-find-what', 'off');
			await setOption(page, 'fr-whole-word', true);
			await page.locator(tid('fr-findNext')).click();
			await page.waitForFunction(() => /couldn't find/.test(document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-testid=fr-status]').textContent), null, { timeout: T });
			await page.keyboard.press('Escape');
			await page.locator(DLG).waitFor({ state: 'hidden', timeout: T });
			if ((await errors(page)).length) return `nitro-error: ${(await errors(page)).join('; ')}`;
			return '';
		},
	},
	{
		id: 'pptx.find-replace.replace-all-is-one-undo-step-and-keeps-formatting',
		// Catches: Replace All taking one undo per slide, no count, the replaced text losing the first run's formatting in the
		// saved file, and Undo leaving a slide replaced.
		async fn(page) {
			await start(page);
			const run = async () => (await runsWith(page, 'ppt/slides/slide1.xml', 'Office'))[0];
			const before = await run();
			if (!before) return 'the Office run is not in slide 1 of the demo deck';
			// size, colour and typeface of the run (the writer re-serialises `rPr`, so compare what it says, not its bytes)
			const props = (r) => [/sz="(\d+)"/.exec(r)?.[1], /srgbClr val="(\w+)"/.exec(r)?.[1], /typeface="([^"]+)"/.exec(r)?.[1], / b="1"/.test(r)].join();
			await page.keyboard.press('Control+h');
			if ((await page.locator(tid('fr-tab-replace')).getAttribute('aria-selected')) !== 'true') return 'Ctrl+H did not land on the Replace tab';
			await setField(page, 'fr-find-what', 'Office');
			await setField(page, 'fr-replace-with', 'Docs');
			await setOption(page, 'fr-match-case', true);
			await page.locator(tid('fr-replaceAll')).click();
			await pollUntil(page, () => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-testid=fr-status]').textContent, null, (t) => /All done/.test(t), { timeout: T, label: 'Replace All status' });
			if ((await statusCount(page)) !== '2') return `Replace All count ${await statusCount(page)}, want 2 (${await statusText(page)})`;
			if (!(await slideText(page, 0)).includes('Open Docs files in the browser')) return `slide 1 is "${await slideText(page, 0)}"`;
			if (!(await slideText(page, 1)).includes('Looks and behaves like Docs')) return `slide 2 is "${await slideText(page, 1)}"`;
			const after = await run();
			const kept = (await runsWith(page, 'ppt/slides/slide1.xml', 'Docs'))[0];
			if (!kept) return 'the replaced run is missing from the saved slide';
			if (props(kept) !== props(before)) return `run formatting changed: ${props(before)} -> ${props(kept)}`;
			if (after) return 'the old text is still in the saved slide';
			await page.keyboard.press('Escape');
			await page.keyboard.press('Control+z');
			await pollUntil(page, async () => (await document.querySelector('nitro-pptx').getContent()).slides[1].shapes.map((s) => s.text), null, (t) => t.some((x) => x.includes('like Office')), { timeout: T, label: 'slide 2 text restored' });
			if (!(await slideText(page, 0)).includes('Open Office files')) return 'one Ctrl+Z did not restore slide 1';
			if ((await errors(page)).length) return `nitro-error: ${(await errors(page)).join('; ')}`;
			return '';
		},
	},
	{
		id: 'pptx.find-replace.replace-one-then-move-on',
		// Catches: Replace replacing every match (it is Replace All then), or replacing without moving on to the next match.
		async fn(page) {
			await start(page);
			await page.keyboard.press('Control+h');
			await setField(page, 'fr-find-what', 'Office');
			await setField(page, 'fr-replace-with', 'Docs');
			await page.locator(tid('fr-find-what')).press('Enter');
			await waitSelected(page, 0, 'Office');
			await page.locator(tid('fr-replace')).click();
			await waitSelected(page, 1, 'Office');
			await pollUntil(page, async () => (await document.querySelector('nitro-pptx').getContent()).slides[0].shapes.map((s) => s.text), null, (t) => t.some((x) => x.includes('Open Docs files')), { timeout: T, label: 'slide 1 replaced text' });
			if (!(await slideText(page, 0)).includes('Open Docs files')) return `slide 1 is "${await slideText(page, 0)}" (${await statusText(page)})`;
			if (!(await slideText(page, 1)).includes('like Office')) return 'Replace changed slide 2 too';
			if ((await errors(page)).length) return `nitro-error: ${(await errors(page)).join('; ')}`;
			return '';
		},
	},
];

export async function runPptxFindReplaceChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.PPTXFR_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((x) => x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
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
	const summary = `pptx find-replace: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxFindReplaceChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
