// SPDX-License-Identifier: MIT
/**
 * PowerPoint text that fits its box, on the pptx-full demo, real mouse and keyboard:
 *  - "Shrink text on overflow" (`a:normAutofit`): the demo's one-line "Files never leave the device" box is set to it (the
 *    deck is rewritten on the way in); lines typed into it make the text smaller instead of running out of the box, the
 *    scale is saved, one text undo takes it back with the text, and deleting the lines brings the size back;
 *  - Calibri without Calibri: the page's fallback is as wide as Calibri is (#1478, #1480), with no web font.
 *  - equations saved in the file are drawn, and a 4:3 deck's thumbnails show whole slides.
 * Waits are on state only. Run: node tests/interaction/pptx-text-fit.mjs  (needs scripts/build-wasm.sh output).
 */
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { findDiag, openDemo, pollUntil, trackErrors, zipEntries } from './lib.mjs';
import { zip } from './pptx-show-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 20_000;
const SLIDE = 'ppt/slides/slide2.xml';
const BOX = `${SLIDE}-shape-4`;
const TEXT = 'Files never leave the device';
const LINES = 4;

/** The demo deck with the text boxes of slide 2 shrinking their text on overflow. */
const deck = () => {
	const z = zipEntries(readFileSync(join(HERE, '../../demo/samples/deck.pptx')));
	const files = {};
	for (const name of Object.keys(z)) files[name] = z[name]();
	files[SLIDE] = Buffer.from(files[SLIDE].toString('utf8').replace(/<a:spAutoFit\/>/g, '<a:normAutofit/>'));
	return zip(files);
};

/** One synchronous read of the box: its frame, its paragraphs and the size its text is painted at. */
const readBox = (id) => {
	const box = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id="${id}"]`);
	if (!box) return null;
	const f = box.getBoundingClientRect();
	const paras = [...box.querySelectorAll('.pptxv-para')];
	const run = paras[0]?.querySelector('span');
	return {
		text: paras.map((p) => p.textContent),
		size: run ? parseFloat(getComputedStyle(run).fontSize) : 0,
		room: f.height,
		used: paras.length ? paras[paras.length - 1].getBoundingClientRect().bottom - f.top : 0,
	};
};
const savedScale = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const shape = zipEntries(bytes)[SLIDE]().toString('utf8').split('<p:sp>').find((sp) => sp.includes(`${TEXT}</a:t>`));
	return Number((/<a:normAutofit[^>]*fontScale="(\d+)"/.exec(shape) || [])[1] || 100_000);
};

const openBox = async (page) => {
	const thumb = await page.evaluate(() => {
		const b = document.querySelectorAll('.pl > button')[1].getBoundingClientRect();
		return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
	});
	await page.mouse.click(thumb.x, thumb.y);
	const at = await pollUntil(page, readBox, BOX, (b) => b && b.text[0] === TEXT, { timeout: T, label: 'slide 2 painted' });
	await page.locator('nitro-pptx').first().getByText('Files never leave').first().click();
	await page.keyboard.press('Control+End');
	return at;
};
const typeLines = async (page) => {
	for (let i = 1; i <= LINES; i++) {
		await page.keyboard.press('Enter');
		await page.keyboard.type(`Line ${i}`);
	}
};

const CHECKS = [
	{
		id: 'pptx.text-fit.typed-lines-shrink-the-text-and-deleting-them-brings-it-back',
		// Catches: "Shrink text on overflow" doing nothing while text is typed (it runs out of the box), the scale missing from
		// the saved file, or the text staying small once the lines are gone.
		async fn(page) {
			const before = await openBox(page);
			await typeLines(page);
			const full = await pollUntil(page, readBox, BOX, (b) => b.text.length === LINES + 1 && b.text[LINES] === `Line ${LINES}` && b.size < before.size && (b.used <= b.room + 2 || b.size <= before.size * 0.3), {
				timeout: T,
				label: `${LINES} typed lines fitted (first painted at ${before.size}px in ${before.room}px)`,
			});
			if (Math.abs(full.room - before.room) > 1) return `the box went from ${before.room}px to ${full.room}px high`;
			const scale = await savedScale(page);
			const painted = await page.evaluate(readBox, BOX);
			if (Math.abs(painted.size / before.size - scale / 100_000) > 0.06) return `saved at ${scale / 1000}%, painted at ${painted.size}px of ${before.size}px`;
			// Every line goes again, a character at a time as a person does it.
			const typed = `\n${Array.from({ length: LINES }, (_, i) => `Line ${i + 1}`).join('\n')}`.length;
			for (let i = 0; i < typed; i++) await page.keyboard.press('Backspace');
			await pollUntil(page, readBox, BOX, (b) => b.text.length === 1 && b.text[0] === TEXT && Math.abs(b.size - before.size) < 0.6, { timeout: T, label: `the text back at ${before.size}px` });
			return '';
		},
	},
	{
		id: 'pptx.text-fit.undo-takes-the-size-back-with-the-text',
		// Catches: a shrink that is an undo step of its own, so Ctrl+Z changes the size and leaves the text.
		async fn(page) {
			const before = await openBox(page);
			await typeLines(page);
			await pollUntil(page, readBox, BOX, (b) => b.text.length === LINES + 1 && b.size < before.size, { timeout: T, label: 'the typed lines shrunk' });
			// Each Enter and each line is a step: no more presses than those.
			for (let i = 0; i < LINES * 2; i++) await page.keyboard.press('Control+z');
			await pollUntil(page, readBox, BOX, (b) => b.text.length === 1 && b.text[0] === TEXT && Math.abs(b.size - before.size) < 0.6, { timeout: T, label: `the text and ${before.size}px back after ${LINES * 2} undos` });
			return '';
		},
	},
	{
		id: 'pptx.text-fit.calibri-text-is-as-wide-as-calibri-without-the-font',
		// Catches: #1478 and #1480, Calibri text drawn in a font about 8% wider on a machine with no Calibri, so lines wrap that
		// fit in PowerPoint and labels break inside a word.
		async fn(page) {
			const text = 'The board reviewed total revenue for the last three quarters and expects growth of 12.5% in 2026';
			const width = (t) => {
				const s = document.createElement('span');
				s.style.cssText = 'position:absolute;white-space:pre;font:100px Calibri, Carlito, Arial, sans-serif';
				s.textContent = t;
				document.body.append(s);
				const w = s.getBoundingClientRect().width;
				s.remove();
				return w;
			};
			const want = 3983;
			await pollUntil(page, width, text, (w) => Math.abs(w / want - 1) < 0.015, { timeout: T, label: `the sample about ${want}px wide at 100px` });
			return '';
		},
	},
	{
		id: 'pptx.text-fit.equations-of-the-file-are-drawn',
		deck: () => readFileSync(join(HERE, '../../fixtures/product-test/pptx/equations.pptx')),
		// Catches: equations put on the slide as SVG elements, which no browser draws: the lines are there and look empty.
		async fn(page) {
			const read = () =>
				[...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-equation-math')].map((e) => {
					const m = e.querySelector('math');
					const b = m && m.getBoundingClientRect();
					return { ns: m && m.namespaceURI, w: b ? b.width : 0, h: b ? b.height : 0 };
				});
			await pollUntil(page, read, null, (all) => all.length > 0 && all.every((m) => m.ns === 'http://www.w3.org/1998/Math/MathML' && m.w > 5 && m.h > 5), { timeout: T, label: 'every equation drawn' });
			return '';
		},
	},
	{
		id: 'pptx.thumbnails.a-4-3-deck-shows-whole-slides',
		deck: () => readFileSync(join(HERE, '../../fixtures/product-test/pptx/analytics_review.pptx')),
		// Catches: 4:3 slides in 16:9 thumbnails, which cut off the bottom quarter of every slide.
		async fn(page) {
			const read = () =>
				[...document.querySelectorAll('.pl .th[data-live]')].slice(0, 3).map((th) => {
					const box = th.getBoundingClientRect();
					const slide = th.shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect();
					return { box: box.height, slide: slide.height, wide: box.width / box.height };
				});
			await pollUntil(page, read, null, (all) => all.length === 3 && all.every((t) => Math.abs(t.wide - 4 / 3) < 0.05 && Math.abs(t.box - t.slide) < 3), { timeout: T, label: 'thumbnails as high as their 4:3 slides' });
			return '';
		},
	},
];

export async function runPptxTextFitChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await trackErrors(page);
						await page.route('**/samples/deck.pptx', (route) => route.fulfill({ body: (c.deck || deck)(), contentType: 'application/octet-stream' }));
						await openDemo(page, server.url, 'pptx');
						msg = await c.fn(page);
						const errs = await page.evaluate(() => window.__nxErrs || []);
						if (!msg && errs.length) msg = `errors: ${errs.join('; ')}`;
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
	const summary = `pptx text fit: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxTextFitChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
