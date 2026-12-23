// SPDX-License-Identifier: MIT
/**
 * PowerPoint: what the keyboard acts on after an object is picked or inserted, on the pptx demo deck (Chromium).
 * F2 or Enter on a selected title edits it with all its text selected, F2 again selects the shape; the font size box reads
 * the size a title inherits; a chart inserted while text is being edited is the selection (Delete removes it); a dialog
 * hands the keyboard back to the slide; a new table takes the caret in its first cell.
 * Run: node tests/interaction/pptx-object-focus.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = { timeout: 20_000 };
const server = await startServer();
const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
// Wait for the state the next assertion reads, never a fixed sleep.
const until = async (fn, ms = 10_000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await new Promise((r) => setTimeout(r, 25));
	}
	return false;
};

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.setDefaultTimeout(T.timeout);
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot?.querySelector('[aria-roledescription=slide] .pptxv-para span');
	}, null, { timeout: 60_000 });
	const inSlide = (fn, arg) => page.evaluate(`(${fn})(document.querySelector('nitro-pptx'), document.querySelector('nitro-pptx').shadowRoot, ${JSON.stringify(arg)})`);
	const count = (re) => page.evaluate(async (src) => Array.from(await document.querySelector('nitro-pptx').save()), re).then((bytes) => {
		const z = zipEntries(Buffer.from(bytes));
		return (z['ppt/slides/slide1.xml']().toString('utf8').match(new RegExp(re, 'g')) || []).length;
	});
	const kinds = () => inSlide((el, sr) => [...sr.querySelectorAll('.pptx-sel[data-for]')].map((n) => sr.querySelector(`[data-element-id="${CSS.escape(n.dataset.for)}"]`)?.getAttribute('data-pptx-kind')));
	const editing = () => inSlide((el) => el._nxPptxEditing());
	const selected = () => inSlide((el) => el._nxPptxSel?.text ?? '');

	// The first shape of the slide, by keyboard.
	await inSlide((el) => el._v.focus());
	await page.keyboard.press('Tab');
	check(await until(async () => (await kinds()).length === 1), 'Tab selected no shape');
	const text = await inSlide((el, sr) => {
		const id = sr.querySelector('.pptx-sel[data-for]').dataset.for;
		return [...sr.querySelector(`[data-element-id="${CSS.escape(id)}"]`).querySelectorAll('.pptxv-para')].map((p) => p.textContent).join('\n');
	});
	// Catches: F2 on a selected shape doing nothing.
	await page.keyboard.press('F2');
	check(await until(async () => (await editing()) && (await selected()).trim() === text.trim()), `F2 selected ${JSON.stringify(await selected())}, expected ${JSON.stringify(text)}`);
	await page.keyboard.press('F2');
	check(await until(async () => !(await editing()) && (await kinds()).length === 1), 'F2 while editing did not go back to the shape');
	// Catches: Enter on a selected shape adding an empty paragraph instead of selecting its text.
	const paras = await count('<a:p>');
	await page.keyboard.press('Enter');
	check(await until(async () => (await editing()) && (await selected()).trim() === text.trim()), 'Enter did not select the text of the shape');
	check((await count('<a:p>')) === paras, 'Enter on a selected shape changed its paragraphs');
	// Catches: the Font Size box blank on text that inherits its size.
	const size = () => page.evaluate(() => document.querySelector('.ox .rbn [data-testid="ribbon-command-home.font-size"]')?.value ?? '');
	check(await until(async () => Number(await size()) > 0), `the size box reads ${JSON.stringify(await size())} for the first shape`);

	// Catches: a chart inserted from a text edit leaving that edit on, so Delete edits text and the chart stays.
	const frames = await count('<p:graphicFrame>');
	await inSlide((el) => el.shellAction('cmd', 'insert.chart=column'));
	check(await until(async () => !(await editing()) && (await kinds()).join() === 'chart'), `after Insert Chart: editing ${await editing()}, selected ${await kinds()}`);
	check((await count('<p:graphicFrame>')) === frames + 1, 'Insert Chart added no chart');
	// Catches: a closed dialog leaving the keyboard on its ribbon button, so Delete does nothing.
	await page.getByRole('tab', { name: 'Chart Design', exact: true }).click();
	await page.locator('.ox .rbn [data-testid="ribbon-command-chart.edit-data"]').click();
	const dialog = page.locator('.ox [data-testid="chart-data-dialog"]');
	await dialog.waitFor({ state: 'visible' });
	await page.keyboard.press('Escape');
	await dialog.waitFor({ state: 'hidden' });
	await page.keyboard.press('Delete');
	check(await until(async () => (await count('<p:graphicFrame>')) === frames), 'Delete after closing Edit Data did not delete the chart');

	// Catches: a new table leaving no caret, so typing right after Insert > Table does nothing.
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	await page.getByRole('button', { name: 'Insert a table' }).click();
	await page.locator('[data-testid="table-picker-cell-3x2"]').click();
	check(await until(editing), 'the new table did not take the caret');
	await page.keyboard.type('Region');
	check(await until(async () => (await count('<a:t>Region</a:t>')) === 1), 'typing after Insert > Table did not reach the first cell');
} catch (e) {
	failures.push(String(e && e.stack ? e.stack : e));
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'pptx object focus: ok');
process.exit(failures.length ? 1 : 0);
