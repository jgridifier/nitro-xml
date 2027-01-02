// SPDX-License-Identifier: MIT
/**
 * Word AutoCorrect as you type on the built docx-full demo (Chromium), with the real keyboard.
 * Run: node tests/interaction/docx-autocorrect.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: AutoCorrect not on by default in a document just opened, or forgotten once Enter rebuilds the page; the caret left
 * behind by a correction that changes the length; one Ctrl+Z after a correction taking the typing with it; "* " at the start of
 * a paragraph staying text; an address that is no link; "---" and Enter drawing no line; and an option turned off in the
 * dialog still correcting.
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
	await page.goto(`${server.url}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelectorAll('.dve-print-line').length > 5 && document.querySelectorAll('.ox [role=tab]').length >= 4;
	}, null, { timeout: 60_000 });
	const docXml = async () => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save()))))['word/document.xml']().toString('utf8');
	/** The paragraphs after the subtitle until the one the test typed before, a list item with a bullet in front. */
	const typed = async () => {
		const all = (await docXml()).split('</w:p>').map((p) => (/<w:numPr>/.test(p) ? '• ' : '') + [...p.matchAll(/<w:t(?: [^>]*)?>([^<]*)<\/w:t>/g)].map((m) => m[1]).join(''));
		const from = all.findIndex((t) => t.startsWith('Prepared for'));
		return all.slice(from + 1, all.findIndex((t) => t.startsWith('This sample'))).join('|');
	};
	const waitTyped = async (label, want) => {
		const end = Date.now() + TIMEOUT;
		let got;
		do {
			got = await typed();
			if (got === want) return;
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r())));
		} while (Date.now() < end);
		failures.push(`${label}: want ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
	};
	const at = await page.evaluate(() => {
		const line = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')].find((n) => n.textContent.includes('Prepared for'));
		const r = (line.querySelector('span') || line).getBoundingClientRect();
		return { x: r.x + 20, y: r.y + r.height / 2 };
	});
	await page.mouse.click(at.x, at.y);
	await page.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.activeElement?.classList.contains('nxp'), null, { timeout: TIMEOUT });
	await page.keyboard.press('End');
	await page.keyboard.press('Enter');

	// At full speed, right after the page was rebuilt by Enter.
	await page.keyboard.type('teh plan. alot of "work" ', { delay: 0 });
	await waitTyped('typed at full speed', 'The plan. A lot of “work” ');
	await page.keyboard.type('dont ');
	await waitTyped('a slip corrected', 'The plan. A lot of “work” don’t ');
	await page.keyboard.press('Control+z');
	await waitTyped('one Ctrl+Z after a correction', 'The plan. A lot of “work” dont ');
	await page.keyboard.type('x');
	await waitTyped('typing on after the undo', 'The plan. A lot of “work” dont x');

	await page.keyboard.press('Enter');
	await page.keyboard.type('* first');
	await page.keyboard.press('Enter');
	await page.keyboard.type('second');
	await page.keyboard.press('Enter');
	await page.keyboard.press('Enter');
	await page.keyboard.type('see www.example.com. ');
	await page.keyboard.press('Enter');
	await page.keyboard.type('---');
	await page.keyboard.press('Enter');
	await page.keyboard.type('last');
	await waitTyped('a list, a link and a line', 'The plan. A lot of “work” dont x|• First|• Second|See www.example.com. |last');
	const xml = await docXml();
	check(/<w:hyperlink [^>]*>(?:(?!<\/w:hyperlink>).)*www\.example\.com<\/w:t>/.test(xml), 'the address is no link, or takes the full stop in');
	const see = xml.split('</w:p>').find((p) => p.includes('www.example.com'));
	check(/<w:pBdr>.*<w:bottom /.test(see || ''), '"---" and Enter drew no line under the paragraph');

	// Review > AutoCorrect Options: sentences off, and it stays off for what is typed next.
	await page.locator('.ox [role=tab][data-t="Review"]').click();
	await page.locator('.ox .rbn [data-testid="ribbon-command-autocorrect-options"]').click();
	await page.locator('[data-testid="autocorrect-sentences"]').uncheck();
	await page.locator('[data-testid="autocorrect-ok"]').click();
	await page.waitForFunction(() => !document.querySelector('[data-testid="autocorrect-dialog"]'), null, { timeout: TIMEOUT });
	await page.keyboard.press('Enter');
	await page.keyboard.type('third teh ');
	await waitTyped('capitals off, slips on', 'The plan. A lot of “work” dont x|• First|• Second|See www.example.com. |last|third the ');
	check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
} catch (e) {
	failures.push(String((e && e.message) || e).split('\n')[0]);
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'docx autocorrect: ok');
process.exit(failures.length ? 1 : 0);
