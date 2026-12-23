// SPDX-License-Identifier: MIT
/**
 * Excel comments by hand (#1466): Ctrl+Shift+F2 and the cell menu, the Comments pane beside the grid (draft, reply, edit,
 * resolve, delete), Previous / Next, undo, the box beside the cell, a cut that takes the conversation along, and save then
 * reopen. The fixture was written by Excel: sheet 1 has a note on A2 and a comment with one reply on A3.
 * (Chromium by default; SELECTION_BROWSERS=chromium,webkit,firefox). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-comments.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { inEl, pollUntil, zipEntries } from './lib.mjs';
import { geom, runChecks, select, snap, step } from './xlsx-data-tools.mjs';

const TIMEOUT = 15_000;
const FIXTURE = readFileSync(new URL('../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx', import.meta.url));

const tab = (page, name) => page.getByRole('tab', { name, exact: true });
const button = (page, id) => page.locator(`[data-testid="ribbon-command-${id}"]`).locator('visible=true').first();
const pane = (page) => page.locator('.cm-pane');
const cards = (page) => pane(page).locator('.cm-card[data-id]');
/** The pane's cards as text, once `ok` holds for them. */
const waitCards = (page, label, ok) =>
	step(label, pollUntil(page, () => [...document.querySelectorAll('.cm-pane:not([hidden]) .cm-card[data-id]')].map((n) => n.innerText), null, ok, { timeout: TIMEOUT, label }));
const waitMark = (page, ref, want) =>
	step(`${ref} ${want ? 'has' : 'has no'} mark`, pollUntil(page, (r) => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"] .xg-cm`), ref, (v) => v === want, { timeout: TIMEOUT, label: `mark on ${ref}` }));
const comments = (page) => page.evaluate(async () => (await document.querySelector('nitro-xlsx').getComments()).comments);

const upload = (page, buffer) => page.locator('input[type=file]').setInputFiles({ name: 'comments.xlsx', mimeType: 'application/octet-stream', buffer });
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	const ready = () => page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.xfb-name'));
	}, null, { timeout: 60_000, polling: 'raf' });
	await ready();
	await page.evaluate(() => {
		const el = document.querySelector('nitro-xlsx');
		el.reviewAuthor = 'Tester';
		window.__changes = [];
		el.addEventListener('nitro-comment-change', (e) => window.__changes.push(e.detail.action));
	});
	await upload(page, FIXTURE);
	await waitMark(page, 'A3', true);
	await ready();
};

const CHECKS = [
	{
		id: 'xlsx.comments-new-reply-edit-resolve-undo-delete',
		// Catches: Ctrl+Shift+F2 that opens nothing or is about another cell, a draft Post drops, a reply that lands on the wrong
		// comment, an undo that takes back more than one step or leaves the pane as it was, and a Delete that keeps the mark.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'C6');
			await page.keyboard.press('Control+Shift+F2');
			const draft = pane(page).locator('.cm-draft');
			await step('the draft opens', draft.waitFor({ timeout: TIMEOUT }));
			if (!(await draft.innerText()).includes('Cell C6')) return `the draft is about ${JSON.stringify(await draft.innerText())}`;
			await page.keyboard.type('Is this net of tax?');
			await page.keyboard.press('Control+Enter');
			await waitCards(page, 'the comment is listed', (t) => t.length === 2 && /Tester[\s\S]*Is this net of tax\?/.test(t[1]));
			await waitMark(page, 'C6', true);
			await snap(page, 'comments');

			await cards(page).nth(1).getByRole('button', { name: /^Reply to comment/ }).click();
			await page.keyboard.type('Yes, it is.');
			await page.keyboard.press('Control+Enter');
			await waitCards(page, 'the reply is under it', (t) => /Yes, it is\./.test(t[1]) && !/Yes, it is\./.test(t[0]));
			await cards(page).nth(1).getByRole('button', { name: /^Edit comment/ }).first().click();
			await page.keyboard.press('Control+a');
			await page.keyboard.type('Net or gross?');
			await page.keyboard.press('Control+Enter');
			await waitCards(page, 'the text is replaced', (t) => /Net or gross\?/.test(t[1]) && !/net of tax/.test(t[1]));
			await cards(page).nth(1).getByRole('button', { name: /^Resolve/ }).click();
			await waitCards(page, 'it reads resolved', (t) => /Resolved/.test(t[1]));

			await select(page, g, 'E8');
			await page.keyboard.press('Control+z');
			await waitCards(page, 'undo reopens it', (t) => t.length === 2 && !/Resolved/.test(t[1]));
			await page.keyboard.press('Control+z');
			await waitCards(page, 'undo brings the first text back', (t) => /net of tax/.test(t[1]));

			// Delete on the ribbon is about the active cell's comment.
			await select(page, g, 'C6');
			await tab(page, 'Review').click();
			await button(page, 'delete').click();
			await waitCards(page, 'one is left', (t) => t.length === 1 && /Threaded root/.test(t[0]));
			await waitMark(page, 'C6', false);
			const seen = await page.evaluate(() => window.__changes.join());
			return seen === 'add,reply,edit,resolve,delete' ? null : `the host was told ${seen}`;
		},
	},
	{
		id: 'xlsx.comments-from-excel-move-step-save-and-reopen',
		// Catches: a comment from Excel that can't be answered, a cut and paste that leaves the conversation behind, Next that does
		// not select the comment's cell, a note offered as a comment, and a save that loses an author, a reply or the date.
		fn: async (page) => {
			const g = await geom(page);
			await select(page, g, 'A3');
			await page.keyboard.press('Shift+F2');
			await step('Edit Note on a comment answers it', pane(page).locator('.cm-card .cm-ed textarea').waitFor({ timeout: TIMEOUT }));
			await page.keyboard.type('From here');
			await page.keyboard.press('Control+Enter');
			await waitCards(page, 'the reply is listed', (t) => t.length === 1 && /A reply[\s\S]*From here/.test(t[0]));

			await select(page, g, 'A3');
			await page.keyboard.press('Control+x');
			await step('cut outline shows', pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-sel-cut'), null, (v) => v === true, { timeout: TIMEOUT, label: 'cut outline' }));
			await select(page, g, 'D9');
			await page.keyboard.press('Control+v');
			await waitMark(page, 'D9', true);
			await waitMark(page, 'A3', false);
			await waitCards(page, 'the card names the new cell', (t) => /Cell D9/.test(t[0]));

			await select(page, g, 'B2');
			await tab(page, 'Review').click();
			await button(page, 'next').click();
			await step('Next selects its cell', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').value, null, (v) => v === 'D9', { timeout: TIMEOUT, label: 'the active cell' }));

			const box = await page.evaluate(() => {
				const r = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-A2"]').getBoundingClientRect();
				return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
			});
			await page.mouse.click(box.x, box.y, { button: 'right' });
			const menu = await step('the cell menu opens', pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[role=menu] [role=menuitem]')].map((n) => n.textContent.trim()), null, (v) => v.length > 0, { timeout: TIMEOUT, label: 'menu' }));
			if (!menu.includes('Edit Note') || menu.includes('Reply to Comment')) return `a cell with a note offers ${menu.filter((m) => /Note|Comment/.test(m))}`;
			await page.keyboard.press('Escape');

			const before = await comments(page);
			const bytes = Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
			const names = Object.keys(zipEntries(bytes));
			for (const part of ['xl/persons/person.xml', 'xl/threadedComments/threadedComment1.xml']) if (!names.includes(part)) return `the saved file lacks ${part}`;
			await upload(page, bytes);
			await waitMark(page, 'D9', true);
			await step('the reopened file has the same comments', pollUntil(page, async () => JSON.stringify((await document.querySelector('nitro-xlsx').getComments()).comments), null, (t) => t === JSON.stringify(before), { timeout: TIMEOUT, label: 'comments after reopening' }));
			return before[0].replies.map((r) => r.author).join() === 'Fixture Person,Tester' ? null : `the replies are by ${before[0].replies.map((r) => r.author)}`;
		},
	},
];

export const runXlsxCommentsChecks = (browserNames) => runChecks(browserNames, 'xlsx comments', CHECKS, open);

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxCommentsChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
