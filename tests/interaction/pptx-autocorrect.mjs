// SPDX-License-Identifier: MIT
/**
 * PowerPoint AutoCorrect as you type on the built pptx-full demo (Chromium), with the real keyboard.
 * Run: node tests/interaction/pptx-autocorrect.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: AutoCorrect not on by default in a deck just opened; the caret left behind by a correction that changes the
 * length, so the next letters land inside the word; one Ctrl+Z after a correction taking the typing with it, or leaving the
 * caret elsewhere; "* " at the start of a paragraph staying text; characters lost or reordered when typed at full speed
 * with corrections in between; the first word typed in a deck going uncorrected because the options are still loading; and an
 * option turned off in the dialog still correcting.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: 'en-US' })).newPage();
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e)));
	// The options script arrives late: the first word typed is still corrected.
	await page.route(/pptx-autocorrect[^/]*\.js/, async (route) => {
		await new Promise((r) => setTimeout(r, 300));
		await route.continue();
	});
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span') && document.querySelectorAll('.ox [role=tab]').length >= 4;
	}, null, { timeout: 60_000 });
	/** The first shape's paragraphs in the saved slide, a bulleted one with its marker in front. */
	const title = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
		const body = /<p:txBody>([\s\S]*?)<\/p:txBody>/.exec(xml)[1];
		return [...body.matchAll(/<a:p>([\s\S]*?)<\/a:p>/g)].map((p) => (/<a:buChar/.test(p[1]) ? '• ' : '') + [...p[1].matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join('')).join('|');
	};
	const waitTitle = async (label, want) => {
		const end = Date.now() + TIMEOUT;
		let got;
		do {
			got = await title();
			if (got === want) return;
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r())));
		} while (Date.now() < end);
		failures.push(`${label}: want ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
	};

	const at = await page.evaluate(() => {
		const span = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')].find((s) => s.textContent.startsWith('Nitro'));
		const b = span.getBoundingClientRect();
		return { x: b.left + 20, y: b.top + b.height / 2 };
	});
	await page.mouse.dblclick(at.x, at.y);
	await page.waitForFunction(() => document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT });
	await page.keyboard.press('Control+a');
	await page.keyboard.press('Delete');

	// At full speed: the queue folds keys together, and each correction still lands where it belongs.
	await page.keyboard.type('teh plan. alot of "work" ', { delay: 0 });
	await waitTitle('typed at full speed', 'The plan. A lot of “work” ');
	await page.keyboard.type('dont ');
	await waitTitle('a slip corrected', 'The plan. A lot of “work” don’t ');
	await page.keyboard.press('Control+z');
	await waitTitle('one Ctrl+Z after a correction', 'The plan. A lot of “work” dont ');
	await page.keyboard.type('x');
	await waitTitle('typing on after the undo', 'The plan. A lot of “work” dont x');

	await page.keyboard.press('Enter');
	await page.keyboard.type('* first');
	await page.keyboard.press('Enter');
	await page.keyboard.type('second');
	await waitTitle('a list started by "* "', 'The plan. A lot of “work” dont x|• First|• second');

	// Review > AutoCorrect Options: sentences off, and it stays off for what is typed next.
	await page.locator('.ox [role=tab][data-t="Review"]').click();
	await page.locator('.ox .rbn [data-testid="ribbon-command-autocorrect-options"]').click();
	await page.locator('[data-testid="autocorrect-sentences"]').uncheck();
	await page.locator('[data-testid="autocorrect-ok"]').click();
	await page.waitForFunction(() => !document.querySelector('[data-testid="autocorrect-dialog"]'), null, { timeout: TIMEOUT });
	await page.keyboard.press('Enter');
	await page.keyboard.type('third teh ');
	await waitTitle('capitals off, slips on', 'The plan. A lot of “work” dont x|• First|• second|• third the ');
	check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
} catch (e) {
	failures.push(String((e && e.message) || e).split('\n')[0]);
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx autocorrect: ok');
process.exit(failures.length ? 1 : 0);
