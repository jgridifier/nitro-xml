// SPDX-License-Identifier: MIT
/**
 * Ctrl+1 opens Format Cells only in the xlsx editor (#538, #1059). In Word it is single line spacing and in PowerPoint
 * it is unbound: neither may open the dialog or even fetch its lazy chunk (xlsx-format-cells.js).
 * Real keyboard against the docx and pptx demos (Chromium). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/ctrl1-scoping.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, openDemo, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const savedPart = async (page, fmt, name) => {
	const bytes = Buffer.from(await inEl(page, fmt, async (el) => Array.from(await el.save())));
	return zipEntries(bytes)[name]().toString('utf8');
};
/** `w:line` of every paragraph in the saved document, in order (null when a paragraph has none). */
const lines = async (page) =>
	(await savedPart(page, 'docx', 'word/document.xml'))
		.split('</w:p>')
		.slice(0, -1)
		.map((p) => /<w:spacing\b[^>]*\bw:line="(\d+)"/.exec(p)?.[1] ?? null);
/** Resolve with the lines once `test(lines)` holds. Saving is async, so this polls from node rather than in the page. */
const waitLines = async (label, page, test) => {
	const deadline = Date.now() + TIMEOUT;
	for (;;) {
		const seen = await lines(page);
		if (test(seen)) return seen;
		if (Date.now() >= deadline) throw new Error(`${label}: not met; last ${JSON.stringify(seen)}`);
	}
};
const noDialog = (page, chunks) =>
	page.getByTestId('format-cells-dialog').count().then((n) => (n || chunks.length ? `Format Cells opened (${n} dialog, chunk requests ${chunks.join()})` : null));
/** Collect requests for the Format Cells chunk: a keydown that opens the dialog imports it. */
const watchChunk = (page) => {
	const seen = [];
	page.on('request', (r) => /xlsx-format-cells/.test(r.url()) && seen.push(r.url()));
	return seen;
};

const CHECKS = [
	{
		id: 'docx.ctrl-1-is-single-line-spacing-not-format-cells',
		// Catches: Ctrl+1 in Word opening Excel's Format Cells (the xlsx shortcut table leaking, #538), or doing nothing
		// instead of setting single line spacing on the caret's paragraph.
		fn: async (page, server) => {
			const chunks = watchChunk(page);
			await openDemo(page, server.url, 'docx');
			const at = await page.evaluate(() => {
				const r = document.querySelector('nitro-docx').shadowRoot.querySelector('.dve-print-line').getBoundingClientRect();
				return { x: r.x + Math.min(40, r.width / 2), y: r.y + r.height / 2 };
			});
			await page.mouse.click(at.x, at.y);
			const before = await lines(page);
			await page.keyboard.press('Control+2');
			const doubled = await waitLines('Ctrl+2 sets double spacing', page, (l) => JSON.stringify(l) !== JSON.stringify(before));
			const i = doubled.findIndex((v, k) => v !== before[k]);
			if (doubled[i] !== '480') return `Ctrl+2 set line ${doubled[i]}, not 480`;
			await page.keyboard.press('Control+1');
			await waitLines('Ctrl+1 sets single spacing', page, (l) => l[i] === '240');
			return noDialog(page, chunks);
		},
	},
	{
		id: 'pptx.ctrl-1-does-nothing',
		// Catches: Ctrl+1 in PowerPoint opening Excel's Format Cells, or changing the slide.
		fn: async (page, server) => {
			const chunks = watchChunk(page);
			await openDemo(page, server.url, 'pptx');
			const slide = await inEl(page, 'pptx', (el, sr) => {
				const r = sr.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
				return { x: r.x + r.width * 0.03, y: r.y + r.height * 0.97 };
			});
			await page.mouse.click(slide.x, slide.y);
			const before = await savedPart(page, 'pptx', 'ppt/slides/slide1.xml');
			await page.keyboard.press('Control+1');
			// The shell answering after the key means the key was processed.
			await pollUntil(page, async () => (await document.querySelector('nitro-pptx').shellAction('ui')).ui ? 'ui' : '', null, (s) => s === 'ui', { timeout: TIMEOUT, label: 'shell answers' });
			if ((await savedPart(page, 'pptx', 'ppt/slides/slide1.xml')) !== before) return 'Ctrl+1 changed the slide';
			return noDialog(page, chunks);
		},
	},
];

export async function runCtrl1Checks() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const browser = await pw.chromium.launch();
	try {
		for (const c of CHECKS) {
			const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
			const page = await context.newPage();
			let msg;
			try {
				msg = await c.fn(page, server);
			} catch (e) {
				msg = `error: ${String(e.message || e).split('\n')[0]}`;
			}
			rows.push({ case: c.id, ok: !msg, detail: msg || '' });
			await context.close();
		}
	} finally {
		await browser.close();
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	return { ok: !bad.length, summary: `ctrl+1 scoping: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runCtrl1Checks();
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
