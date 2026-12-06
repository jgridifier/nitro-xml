// SPDX-License-Identifier: MIT
/**
 * pptx Format Painter (#589): Home > Clipboard copies a shape's fill, line and first-run text format and paints it onto
 * the next shape clicked (once on click, until Esc on double-click), Ctrl+Shift+C / Ctrl+Shift+V do the same from the
 * keyboard, a text selection carries only the run formatting, and each paint is one undo step. Real mouse and keyboard
 * against the pptx demo deck (Chromium by default). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/pptx-format-painter.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const BUTTON = 'ribbon-command-home.format-painter';

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base) => {
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(
		() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
		// Count finished chrome commands, so a test can wait for a keyboard shortcut's command to land.
		window.__done = {};
		const el = document.querySelector('nitro-pptx');
		const act = el.shellAction.bind(el);
		el.shellAction = (op, arg) => {
			const p = act(op, arg);
			if (op === 'cmd') {
				const note = () => { window.__done[arg] = (window.__done[arg] || 0) + 1; };
				p.then(note, note);
			}
			return p;
		};
	});
};

const button = (page) => page.getByTestId(BUTTON).locator('visible=true');

/** Centre of a shape's box on the page, by its position in the deck. */
const shapePoint = (page, index, fx = 0.5, fy = 0.5) =>
	page.evaluate(([i, x, y]) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const n = sr.querySelector(`[data-element-id$="shape-${i}"]`) || [...sr.querySelectorAll('[data-pptx-element]')][i];
		const r = n.getBoundingClientRect();
		return { x: r.x + r.width * x, y: r.y + r.height * y };
	}, [index, fx, fy]);

const TITLE = 0;
const SUBTITLE = 1;
const RECT = 2;

const selected = (page) => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length);

/** Select a shape. The first click of a session starts the edit session, so click again until the selection shows. */
const select = async (page, index, fx, fy) => {
	for (let attempt = 0; attempt < 6; attempt++) {
		const p = await shapePoint(page, index, fx, fy);
		await page.mouse.click(p.x, p.y);
		const ok = await page
			.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: 2500, polling: 'raf' })
			.then(() => true, () => false);
		if (ok) {
			// A click on text edits it (PowerPoint); the painter tests start from the shape selected.
			if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) {
				await page.keyboard.press('Escape');
				await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-mode=select]').length === 1, null, { timeout: 2500, polling: 'raf' });
			}
			return;
		}
	}
	throw new Error(`could not select shape ${index}`);
};

const slideXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
};
/** The saved `<p:sp>` of a shape by its name. */
const spOf = (xml, name) => xml.split('<p:sp>').find((sp) => sp.includes(`name="${name}"`)) || '';
const SUB = 'TextBox 2';
const TTL = 'TextBox 1';
const RCT = 'Rectangle 3';
/** Poll the saved file until `pred(xml)` holds; each try waits a frame, not a fixed time. */
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	let xml = '';
	for (;;) {
		xml = await slideXml(page);
		if (pred(xml)) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};
const runs = (sp) => [...sp.matchAll(/<a:rPr\b[^>]*>(?:[\s\S]*?<\/a:rPr>)?/g)].map((m) => m[0]);
const texts = (sp) => [...sp.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join('');
const isTitleStyle = (sp) => runs(sp).length > 0 && runs(sp).every((r) => /sz="6600"/.test(r) && /b="1"/.test(r) && /srgbClr val="FFFFFF"/.test(r));
const isSubtitleStyle = (sp) => runs(sp).length > 0 && runs(sp).every((r) => /sz="2800"/.test(r) && !/b="1"/.test(r) && /srgbClr val="FFE3D9"/.test(r));

const brushOn = (page, on) =>
	step(`brush ${on ? 'armed' : 'off'}`, page.waitForFunction(
		(want) => document.querySelector('[data-testid="ribbon-command-home.format-painter"]')?.getAttribute('aria-pressed') === want,
		String(on),
		{ timeout: TIMEOUT, polling: 'raf' },
	));
const brushMode = (page) =>
	page.evaluate(() => {
		const el = document.querySelector('nitro-pptx');
		const cell = el.shadowRoot.querySelector('[data-pptx-element]');
		return { mode: el.getAttribute('data-painter'), cursor: cell ? getComputedStyle(cell).cursor : '' };
	});
const waitMessage = (page, source) =>
	step(`message ${source}`, page.waitForFunction(
		(s) => {
			const m = document.querySelector('[data-testid="painter-message"]');
			return !!m && !m.hidden && new RegExp(s, 'i').test(m.textContent);
		},
		source,
		{ timeout: TIMEOUT, polling: 'raf' },
	).catch(async (e) => {
		throw new Error(e.message.split('\n')[0] + ' ' + JSON.stringify(await page.evaluate(() => ({ errs: window.__errors, done: window.__done, m: document.querySelector('[data-testid="painter-message"]')?.outerHTML }))));
	}));
const waitCommand = (page, id, n = 1) =>
	step(`${id} finished`, page.waitForFunction(([c, k]) => (window.__done[c] || 0) >= k, [id, n], { timeout: TIMEOUT, polling: 'raf' }));
const waitFocus = (page) =>
	step('focus in the document', page.waitForFunction(() => {
		const el = document.querySelector('nitro-pptx');
		const a = document.activeElement;
		return !!a && (a === el || el.contains(a) || (el._v && el._v.contains(a)));
	}, null, { timeout: TIMEOUT, polling: 'raf' }));

const CHECKS = [
	{
		id: 'pptx.paint-once-copies-text-format-and-is-one-undo-step',
		// Catches: the first run's font, size, weight and colour not reaching every run of the target, the target's own
		// text changing, the brush staying armed after one paint (or no brush cursor / aria-pressed), and a paint that
		// needs more than one Undo.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).click();
			await brushOn(page, true);
			const armed = await brushMode(page);
			if (armed.mode !== 'once') return `armed mode is ${armed.mode}, want once`;
			if (!armed.cursor.includes('url(')) return `armed cursor is ${armed.cursor}, want the brush image`;
			const p = await shapePoint(page, SUBTITLE, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await brushOn(page, false);
			const xml = await waitSaved(page, 'subtitle takes the title text format', (x) => isTitleStyle(spOf(x, SUB)));
			if (texts(spOf(xml, SUB)) !== 'Open Office files in the browser') return `the subtitle text changed: ${texts(spOf(xml, SUB))}`;
			if (!isTitleStyle(spOf(xml, TTL))) return 'the source title changed';
			// The brush is spent: another click paints nothing more.
			if ((await brushMode(page)).mode !== null) return 'the brush mode attribute stayed after one paint';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo restores the subtitle', (x) => isSubtitleStyle(spOf(x, SUB)));
			if (!isTitleStyle(spOf(await slideXml(page), TTL))) return 'Undo changed the title too';
			return null;
		},
	},
	{
		id: 'pptx.shape-fill-and-line-paint-onto-another-shape',
		// Catches: a shape's fill (or "no line") not carried to the target, the target's text format changing when the
		// source has no text, and the paint not being one undo step.
		fn: async (page) => {
			await select(page, RECT, 0.5, 0.5);
			await button(page).click();
			await brushOn(page, true);
			const p = await shapePoint(page, SUBTITLE, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await brushOn(page, false);
			const xml = await waitSaved(page, 'subtitle gets the rectangle fill', (x) => /<a:solidFill><a:srgbClr val="FFFFFF"\/><\/a:solidFill>/.test(spOf(x, SUB).split('<p:txBody>')[0]));
			if (!isSubtitleStyle(spOf(xml, SUB))) return 'a text-less source changed the target text format';
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Undo takes the fill back', (x) => /<a:noFill\/>/.test(spOf(x, SUB).split('<p:txBody>')[0]));
			return null;
		},
	},
	{
		id: 'pptx.double-click-is-sticky-until-escape',
		// Catches: a double-click that paints once and stops, Esc leaving the brush armed or the focus on the ribbon, and
		// a click painting after Esc.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).dblclick();
			await step('sticky', page.waitForFunction(() => document.querySelector('nitro-pptx').getAttribute('data-painter') === 'sticky', null, { timeout: TIMEOUT, polling: 'raf' }));
			let p = await shapePoint(page, SUBTITLE, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'first sticky paint', (x) => isTitleStyle(spOf(x, SUB)));
			// The second paint of the sticky brush: back to the rectangle's neighbour is not needed, repaint the subtitle
			// after it was restyled by hand.
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'undo of the first sticky paint', (x) => isSubtitleStyle(spOf(x, SUB)));
			if ((await brushMode(page)).mode !== 'sticky') return 'the sticky brush turned off after Undo';
			p = await shapePoint(page, SUBTITLE, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'second sticky paint', (x) => isTitleStyle(spOf(x, SUB)));
			if ((await brushMode(page)).mode !== 'sticky') return 'the sticky brush turned off after two paints';
			await page.keyboard.press('Escape');
			await brushOn(page, false);
			await waitFocus(page);
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'undo of the second paint', (x) => isSubtitleStyle(spOf(x, SUB)));
			p = await shapePoint(page, SUBTITLE, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await step('selection after Esc', page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: TIMEOUT, polling: 'raf' }));
			if (!isSubtitleStyle(spOf(await slideXml(page), SUB))) return 'a click painted after Esc';
			return null;
		},
	},
	{
		id: 'pptx.ctrl-shift-c-v-and-a-refusal-with-nothing-copied',
		// Catches: Ctrl+Shift+C / Ctrl+Shift+V not wired (or arming the brush), a paste with nothing copied failing
		// silently (no message, no coded error event) or taking the viewer down, and the paste going to the wrong shape.
		fn: async (page) => {
			await select(page, SUBTITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+V');
			await waitCommand(page, 'home.format-paste');
			await waitMessage(page, 'copy formatting first');
			if (!(await page.evaluate(() => window.__errors)).some((e) => e.code === 'painter_nothing_copied')) return 'no painter_nothing_copied error event';
			await select(page, TITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+C');
			await waitCommand(page, 'home.format-copy');
			if ((await brushMode(page)).mode !== null) return 'Ctrl+Shift+C armed the brush';
			await select(page, SUBTITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+V');
			await waitSaved(page, 'Ctrl+Shift+V paints the selected shape', (x) => isTitleStyle(spOf(x, SUB)));
			if (!isTitleStyle(spOf(await slideXml(page), TTL))) return 'the source changed';
			return null;
		},
	},
	{
		id: 'pptx.text-selection-carries-run-formatting-only',
		// Catches: a text selection painting the shape's fill and line too, the run format not reaching the target text,
		// and the brush needing the shape selected instead of the caret in its text.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			let p = await shapePoint(page, TITLE, 0.1, 0.5);
			await page.mouse.dblclick(p.x, p.y);
			await step('text caret in the title', page.waitForFunction(() => !!document.querySelector('nitro-pptx')._nxPptxEditing && document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT, polling: 'raf' }));
			await button(page).click();
			await brushOn(page, true);
			p = await shapePoint(page, SUBTITLE, 0.1, 0.5);
			await page.mouse.click(p.x, p.y);
			await brushOn(page, false);
			const xml = await waitSaved(page, 'subtitle takes the title run format', (x) => isTitleStyle(spOf(x, SUB)));
			if (!/<a:noFill\/>/.test(spOf(xml, SUB).split('<p:txBody>')[0])) return 'a text selection changed the target fill';
			return null;
		},
	},
	{
		id: 'pptx.painting-part-of-a-text-box-is-refused',
		// Catches: a partial text selection silently restyling the whole target text, a refusal with no message or no
		// painter_text_range_unsupported error event, and a select-all target no longer being painted.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await page.keyboard.press('Control+Shift+C');
			await waitCommand(page, 'home.format-copy');
			let p = await shapePoint(page, SUBTITLE, 0.1, 0.5);
			await page.mouse.dblclick(p.x, p.y);
			await step('text caret in the subtitle', page.waitForFunction(() => !!document.querySelector('nitro-pptx')._nxPptxEditing && document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT, polling: 'raf' }));
			await page.keyboard.press('Control+Shift+V');
			await waitCommand(page, 'home.format-paste');
			await waitMessage(page, "part of a text box");
			if (!(await page.evaluate(() => window.__errors)).some((e) => e.code === 'painter_text_range_unsupported')) return 'no painter_text_range_unsupported error event';
			if (!isSubtitleStyle(spOf(await slideXml(page), SUB))) return 'a partial text selection restyled the text';
			// The whole text selected: painted.
			await page.keyboard.press('Home');
			await page.keyboard.press('Shift+End');
			await page.keyboard.press('Control+Shift+V');
			await waitSaved(page, 'a whole-text selection is painted', (x) => isTitleStyle(spOf(x, SUB)));
			return null;
		},
	},
	{
		id: 'pptx.two-quick-paints-are-not-a-double-click',
		// Catches: a second paint click within the double-click interval being read as a word select, which paints a
		// partial text selection, is refused and turns the sticky brush off.
		fn: async (page) => {
			await select(page, TITLE, 0.5, 0.5);
			await button(page).dblclick();
			await step('sticky', page.waitForFunction(() => document.querySelector('nitro-pptx').getAttribute('data-painter') === 'sticky', null, { timeout: TIMEOUT, polling: 'raf' }));
			const p = await shapePoint(page, SUBTITLE, 0.5, 0.5);
			await page.mouse.click(p.x, p.y);
			await page.mouse.click(p.x, p.y);
			await waitSaved(page, 'the subtitle takes the title text format', (x) => isTitleStyle(spOf(x, SUB)));
			if ((await brushMode(page)).mode !== 'sticky') return 'the sticky brush turned off after two quick paints';
			if ((await page.evaluate(() => window.__errors)).length) return 'two quick paints raised an error';
			return null;
		},
	},
];

export async function runPptxFormatPainterChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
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
	const summary = `pptx format painter: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxFormatPainterChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
