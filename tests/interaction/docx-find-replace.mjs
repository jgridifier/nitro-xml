// SPDX-License-Identifier: MIT
/**
 * docx Find & Replace (#1457): Ctrl+H opens the dialog on its Replace tab; Find Next selects the matching text (a table
 * cell's and a numbered item's too), Replace changes one match and moves on, Replace All is one undo step with a count.
 * And the keyboard after a search (#1046): Esc in the Navigation pane's search box gives it back to the text, and Ctrl+S
 * saves from the box and from the dialog. Real keyboard and mouse against the docx-full demo (Chromium by default).
 * Waits are on state, never on a fixed delay.
 * Run: node tests/interaction/docx-find-replace.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, pollUntil, trackErrors, findDiag, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;
const DLG = '[data-testid=find-replace-dialog]';
const tid = (id) => `[data-testid=${id}]`;

/** `t` holds `want`, whatever the white space: the spaces a line breaks at are not painted. */
const has = (t, want) => t.replace(/\s+/g, '').includes(want.replace(/\s+/g, ''));
const setField = (page, id, text) => page.locator(tid(id)).fill(text);
const setOption = (page, id, on) => page.locator(tid(id)).setChecked(on);
const statusText = (page) => page.locator(tid('fr-status')).textContent();
const waitStatus = (page, want) =>
	pollUntil(page, () => document.querySelector('nitro-docx').shadowRoot.querySelector('[data-testid=fr-status]').textContent, null, (t) => t.includes(want), { timeout: T, label: `status ${want}` });
/** Resolves once `text` is selected in the paragraph whose painted text holds `around`. */
const waitSelected = (page, text, around) =>
	pollUntil(
		page,
		() => {
			const el = document.querySelector('nitro-docx');
			const s = el._nxSel;
			if (!s || !s.caretK) return { sel: null, block: '' };
			const block = [...el.shadowRoot.querySelectorAll(`[data-bid="${s.caretK[0]}"]`)].map((b) => b.textContent).join('');
			return { sel: s.text, block };
		},
		null,
		(o) => o.sel === text && has(o.block, around),
		{ timeout: T, label: `selection ${JSON.stringify(text)} in ${JSON.stringify(around)}` },
	);
const pageText = (page) => page.evaluate(() => [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('[data-bid]')].map((b) => b.textContent).join('\n'));
const waitText = (page, label, want) => pollUntil(page, () => [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('[data-bid]')].map((b) => b.textContent).join('\n'), null, want, { timeout: T, label });
const savedXml = async (page) => {
	const arr = await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save()));
	return zipEntries(Buffer.from(arr))['word/document.xml']().toString('utf8');
};
const errors = (page) => page.evaluate(() => (window.__nxErrs || []).filter((e) => e.startsWith('nitro-error')));
/** Whether the keyboard is in the document (its surface or the hidden box that takes the keys). */
const inDocument = (page) =>
	page.evaluate(() => {
		const a = document.activeElement;
		return !!a && a.localName === 'nitro-docx' && !a.shadowRoot.activeElement?.closest('.nx-fr');
	});

/** A click at the start of the title: the caret is at the top of the document. */
async function start(page) {
	const at = await page.evaluate(() => {
		const line = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')].find((n) => n.textContent.includes('Quarterly field notes'));
		const r = line.querySelector('span').getBoundingClientRect();
		return { x: r.x + 1, y: r.y + r.height / 2 };
	});
	await page.mouse.click(at.x, at.y);
}

const CHECKS = [
	{
		id: 'docx.find-replace.find-next-selects-in-lists-and-cells',
		// Catches: Ctrl+H opening nothing (the browser's history), a match in a table skipped, and one in a numbered item
		// selected a few characters off because the painted number was counted.
		async fn(page) {
			await start(page);
			await page.keyboard.press('Control+h');
			await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
			if ((await page.locator(tid('fr-tab-replace')).getAttribute('aria-selected')) !== 'true') return 'Ctrl+H did not land on the Replace tab';
			await page.keyboard.type('open');
			await page.keyboard.press('Enter');
			await waitSelected(page, 'open', 'Files opened');
			await waitStatus(page, '2 matches found');
			await page.keyboard.press('Enter');
			await waitSelected(page, 'open', 'Median open time');
			await page.keyboard.press('Shift+Enter');
			await waitSelected(page, 'open', 'Files opened');
			await setField(page, 'fr-find-what', 'EDITING');
			await page.locator(tid('fr-findNext')).click();
			await waitSelected(page, 'editing', 'Land the editing commands');
			await setOption(page, 'fr-match-case', true);
			await page.locator(tid('fr-findNext')).click();
			await waitStatus(page, "couldn't find");
			await page.keyboard.press('Escape');
			await page.locator(DLG).waitFor({ state: 'hidden', timeout: T });
			if (!(await inDocument(page))) return 'Esc did not give the keyboard back to the document';
			return '';
		},
	},
	{
		id: 'docx.find-replace.replace-one-then-all-one-undo-each',
		// Catches: Replace changing every match or not moving on; Replace All with no count, or taking one undo per paragraph.
		async fn(page) {
			await start(page);
			const before = await pageText(page);
			// The ribbon's button opens it too.
			await page.locator('.ox [data-testid="ribbon-command-home.replace"]').click();
			await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
			await setField(page, 'fr-find-what', 'the');
			await setField(page, 'fr-replace-with', 'our');
			await setOption(page, 'fr-whole-word', true);
			await page.locator(tid('fr-find-what')).press('Enter');
			await waitSelected(page, 'the', 'Prepared for the product team');
			await page.locator(tid('fr-replace')).click();
			await waitSelected(page, 'the', 'written for the Nitro XML demo');
			await waitText(page, 'the first match replaced', (t) => has(t, 'Prepared for our product team'));
			await page.locator(tid('fr-replaceAll')).click();
			await waitStatus(page, 'All done. We made 3 replacements.');
			await waitText(page, 'every match replaced', (t) => has(t, 'Land our editing commands') && has(t, 'Publish our benchmark report') && has(t, 'written for our Nitro XML demo'));
			const xml = await savedXml(page);
			if (/\bthe\b/i.test(xml.replace(/<[^>]+>/g, ' '))) return 'the saved file still has the old word';
			await page.keyboard.press('Escape');
			await page.keyboard.press('Control+z');
			await waitText(page, 'one undo brings the last three back', (t) => has(t, 'Publish the benchmark report') && has(t, 'written for the Nitro XML demo') && has(t, 'Prepared for our product team'));
			await page.keyboard.press('Control+z');
			await waitText(page, 'a second undo brings the first back', (t) => t === before);
			// The next match in the very line that just grew is selected where it stands now.
			await start(page);
			await page.keyboard.press('Control+h');
			await setField(page, 'fr-find-what', 'no');
			await setField(page, 'fr-replace-with', 'without any');
			await page.locator(tid('fr-replace')).click();
			await waitSelected(page, 'no', 'browser: no server, no upload');
			await page.locator(tid('fr-replace')).click();
			await waitSelected(page, 'no', 'browser: without any server, no upload');
			await page.locator(tid('fr-replace')).click();
			await waitText(page, 'both replaced', (t) => has(t, 'without any server, without any upload'));
			if ((await errors(page)).length) return `nitro-error: ${(await errors(page)).join('; ')} (${await statusText(page)})`;
			return '';
		},
	},
	{
		id: 'docx.find-replace.keyboard-after-a-search',
		// Catches: Esc in the Navigation pane's search box leaving the keyboard there, so typing goes into the box and Ctrl+S
		// does nothing (#1046); Ctrl+S dead in the box and in the dialog.
		async fn(page) {
			await start(page);
			await page.evaluate(() => {
				window.__saves = 0;
				document.querySelector('nitro-docx').addEventListener('nitro-save', () => (window.__saves += 1));
			});
			const saved = (n) => pollUntil(page, () => window.__saves, null, (s) => s >= n, { timeout: T, label: `save ${n}` });
			await page.keyboard.press('Control+f');
			const box = page.locator('.ox .nav-pane input[type=search]');
			await box.waitFor({ state: 'visible', timeout: T });
			await pollUntil(page, () => !!document.activeElement?.closest?.('.nav-pane'), null, (x) => x, { timeout: T, label: 'the search box has the keyboard' });
			await page.keyboard.type('demo');
			await page.keyboard.press('Control+s');
			await saved(1);
			await page.keyboard.press('Escape');
			await pollUntil(page, () => document.activeElement?.localName, null, (n) => n === 'nitro-docx', { timeout: T, label: 'Esc gives the keyboard back' });
			await page.keyboard.type('zz');
			await waitText(page, 'typing goes into the document', (t) => t.includes('zz'));
			await page.keyboard.press('Control+h');
			await page.locator(DLG).waitFor({ state: 'visible', timeout: T });
			await page.keyboard.press('Control+s');
			await saved(2);
			return '';
		},
	},
];

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const rows = [];
try {
	for (const name of (process.env.SELECTION_BROWSERS || 'chromium').split(',')) {
		const browser = await pw[name].launch();
		try {
			for (const c of CHECKS) {
				const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
				const page = await context.newPage();
				let msg;
				try {
					await trackErrors(page);
					await openDemo(page, server.url, 'docx');
					msg = await c.fn(page);
				} catch (e) {
					msg = `error: ${String(e.message || e).split('\n')[0]}`;
				}
				if (msg) msg += ` | diag ${await findDiag(page, 'docx')}`;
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
const failed = rows.filter((r) => !r.ok);
console.log(`docx find-replace: ${rows.length - failed.length}/${rows.length} ok` + failed.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join(''));
process.exit(failed.length ? 1 : 0);
