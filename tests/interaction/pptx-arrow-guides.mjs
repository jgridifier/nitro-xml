// SPDX-License-Identifier: MIT
/**
 * PowerPoint arrow keys and drag smart guides on slide 2 of the built pptx-full demo (Chromium), #871.
 * Real mouse and keyboard. Waits on state only: no fixed sleeps, and every waitForFunction predicate is synchronous.
 * Run: node tests/interaction/pptx-arrow-guides.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: an arrow key that nudges the shape while the caret is in its text (PowerPoint moves the caret there, and
 * Esc steps to the selected shape, whose arrows nudge by one 8 px step per press), a nudge that is lost or applied
 * twice, and a drag that shows no dashed smart guide or does not snap the top edge to a neighbour within 5 px.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const WAIT = { timeout: 15_000, polling: 'raf' };
const NUDGE = 8; // slide px per plain arrow press (rs/crates/nitro-xml-wasm/src/pptx_drag.rs)

const HELPERS = () => {
	const sr = () => document.querySelector('nitro-pptx').shadowRoot;
	// Slide 2 holds the title and, per card, a header and a body text box: bodies are every second text after the title.
	const texts = () => [...sr().querySelectorAll('.pptxv-text')];
	const box = (r) => ({ x: r.x, y: r.y, w: r.width, h: r.height });
	window.__t = {
		texts,
		ready: () => texts().length === 7,
		body: (i) => box(texts()[2 + 2 * i].getBoundingClientRect()),
		sel: () => {
			const e = sr().querySelector('.pptx-sel');
			return e ? { ...box(e.getBoundingClientRect()), mode: e.dataset.mode } : null;
		},
		guides: () => sr().querySelectorAll('.pptx-guide').length,
		live: () => !!sr().querySelector('[data-pptx-live]'),
	};
};

const near = (a, b, tol) => Math.abs(a - b) <= tol;
const frames = (page, n) =>
	page.evaluate((k) => new Promise((r) => { const t = (i) => (i ? requestAnimationFrame(() => t(i - 1)) : r()); t(k); }), n);

async function open(page, base) {
	await page.addInitScript(HELPERS);
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => document.querySelectorAll('.pane .pl button').length >= 2, null, { timeout: 60_000, polling: 'raf' });
	await page.locator('.pane .pl button').nth(1).click();
	await page.waitForFunction(() => window.__t.ready(), null, { timeout: 60_000, polling: 'raf' });
}

/** waitForFunction that, on timeout, names the step and the editor state so a CI log says why (Firefox cannot be run locally). */
async function until(page, step, fn, arg) {
	try {
		await page.waitForFunction(fn, arg, WAIT);
	} catch (e) {
		const st = await page
			.evaluate(() => {
				const a = document.querySelector('nitro-pptx')?.shadowRoot?.activeElement;
				return { sel: window.__t.sel(), active: a ? `${a.tagName.toLowerCase()}.${a.className}` : String(document.activeElement?.tagName) };
			})
			.catch((x) => ({ unreadable: String(x.message || x).split('\n')[0] }));
		throw new Error(`timed out waiting for ${step}; state ${JSON.stringify(st)}; ${String(e.message || e).split('\n')[0]}`);
	}
}

/** Wait until the card has stood at one place for four frames (a nudge or snap has been painted). */
async function settled(page, i) {
	await page.evaluate(() => { window.__pk = ''; window.__pn = 0; });
	await page.waitForFunction((k) => {
		const r = window.__t.body(k);
		const key = `${r.x.toFixed(2)},${r.y.toFixed(2)}`;
		window.__pn = window.__pk === key ? window.__pn + 1 : 0;
		window.__pk = key;
		return window.__pn >= 4 && !window.__t.live();
	}, i, WAIT);
	return page.evaluate((k) => window.__t.body(k), i);
}

const cases = [
	{
		id: 'arrows-move-the-caret-until-esc-selects-the-shape',
		fn: async (page) => {
			const r0 = await page.evaluate(() => window.__t.body(1));
			// A click on a glyph edits it: dashed outline, caret, and the arrows belong to the text. Press on the middle of the first
			// word, not at a fixed offset in the box: a point in the box's 6 px edge band or between words only selects the shape
			// (pptx-caret.js BORDER_PX), and where a line wraps depends on the browser's fonts (Firefox wraps this card differently).
			const word = await page.evaluate(() => {
				const sp = [...window.__t.texts()[4].querySelectorAll('.pptxv-para span')].find((s) => s.textContent.trim());
				const q = sp.getBoundingClientRect();
				return { x: q.x + q.width / 2, y: q.y + q.height / 2 };
			});
			await page.mouse.click(word.x, word.y);
			await until(page, "mode 'edit' after the click in the text", () => window.__t.sel()?.mode === 'edit');
			await page.keyboard.press('ArrowRight');
			await frames(page, 4);
			const still = await settled(page, 1);
			if (!near(still.x, r0.x, 0.5) || !near(still.y, r0.y, 0.5)) throw new Error(`ArrowRight in text edit moved the shape: ${JSON.stringify(still)} vs ${JSON.stringify(r0)}`);
			// Esc steps to the selected shape (solid outline); one press then nudges it one step.
			await page.keyboard.press('Escape');
			await until(page, "mode 'select' after Escape", () => window.__t.sel()?.mode === 'select');
			const slide = await page.evaluate(() => {
				const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]');
				return s.getBoundingClientRect().width / s.offsetWidth;
			});
			await page.keyboard.press('ArrowRight');
			await until(page, 'the card to move after ArrowRight on the selected shape', (x) => window.__t.body(1).x > x + 1, r0.x);
			const end = await settled(page, 1);
			const want = NUDGE * slide;
			if (!near(end.x - r0.x, want, 1.2)) throw new Error(`one ArrowRight on the selected shape moved ${end.x - r0.x}px, expected ${want}`);
			if (!near(end.y, r0.y, 0.5)) throw new Error(`the nudge moved the shape vertically: ${end.y} vs ${r0.y}`);
		},
	},
	{
		id: 'drag-shows-a-dashed-guide-and-snaps-the-top',
		fn: async (page) => {
			const a = await page.evaluate(() => window.__t.body(0));
			const c = await page.evaluate(() => window.__t.body(2));
			if (!near(a.y, c.y, 0.5)) throw new Error(`the sample cards no longer share a top: ${a.y} vs ${c.y}`);
			await page.mouse.click(c.x + c.w / 2, c.y + 6);
			await page.waitForFunction(() => window.__t.sel() !== null, null, WAIT);
			const sel = await page.evaluate(() => window.__t.sel());
			// Press inside the shape box, below the text line, so the drag moves the shape instead of selecting text.
			const sx = sel.x + sel.w / 2;
			const sy = sel.y + sel.h - 8;
			await page.mouse.move(sx, sy);
			await page.mouse.down();
			await page.mouse.move(sx, sy + 8, { steps: 6 });
			await page.waitForFunction(() => window.__t.live(), null, WAIT);
			await page.mouse.move(sx, sy + 3, { steps: 4 });
			await page.waitForFunction(() => window.__t.guides() >= 1, null, WAIT);
			await page.mouse.up();
			const end = await settled(page, 2);
			if (!near(end.y, a.y, 1)) throw new Error(`the drag did not snap its top to the neighbour: ${end.y} vs ${a.y}`);
			if (await page.evaluate(() => window.__t.guides())) throw new Error('a guide stayed on screen after the drop');
		},
	},
];

export async function runPptxArrowGuidesChecks(browsers) {
	const server = await startServer();
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const rows = [];
	try {
		for (const name of browsers) {
			const browser = await pw[name].launch(process.env.HOST_API_CHROME && name === 'chromium' ? { executablePath: process.env.HOST_API_CHROME } : {});
			try {
				for (const c of cases) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					const errors = [];
					page.on('pageerror', (e) => errors.push(String(e)));
					let msg = '';
					try {
						await open(page, server.url);
						await c.fn(page);
						if (errors.length) msg = `page errors: ${errors.join(' | ').slice(0, 200)}`;
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg });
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
	const summary = `pptx arrow keys and guides: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxArrowGuidesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
