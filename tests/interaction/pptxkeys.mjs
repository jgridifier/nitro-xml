// SPDX-License-Identifier: MIT
/**
 * PowerPoint shape keyboard gate (run from tests/selection/run.mjs, so it rides the `selection-parity` job).
 * Real mouse and keyboard events against the full pptx demo. Each check names the bug it catches (#536).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, rectOf, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const sleep = (page, ms) => page.waitForTimeout(ms);

/** Saved bytes of the open deck: `{ shapes, text }` of slide `n` (1-based part name). */
const slide = async (page, n) => {
	const arr = await inEl(page, 'pptx', async (el) => Array.from(await el.save()));
	const entry = zipEntries(Buffer.from(arr))[`ppt/slides/slide${n}.xml`];
	const xml = entry ? entry().toString('utf8') : '';
	return { shapes: (xml.match(/<p:sp[ >]/g) || []).length, xml };
};
const until = async (page, fn, ms = 4000) => {
	let v;
	for (let t = 0; t < ms; t += 150) {
		v = await fn();
		if (v) return v;
		await sleep(page, 150);
	}
	return v;
};
/** Key press, then let the frame's layout read-back settle: a second edit while it is in flight trips an unrelated loader race. */
const press = async (page, combo) => {
	await page.keyboard.press(combo);
	await sleep(page, 1500);
};
/** Ribbon Undo. Ctrl+Z after a structural edit can collapse the painted slide (separate bug, see PR), so it is not used here. */
const undo = async (page) => {
	await page.getByRole('button', { name: 'Undo', exact: true }).first().click();
	await sleep(page, 1500);
};
const clickTitle = async (page) => {
	const r = await rectOf(page, 'pptx', '.pptxv-text', 0);
	await page.mouse.click(r.x + r.w / 2, r.y + r.h / 2);
	await sleep(page, 1500);
};
const shapesIs = (page, n, want) => until(page, async () => (await slide(page, n)).shapes === want);
const openThumb = async (page, i) => {
	const r = await page.evaluate((i) => {
		const e = document.querySelectorAll('.pl .th')[i];
		if (!e) return null;
		const b = e.getBoundingClientRect();
		return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
	}, i);
	if (!r) throw new Error(`no thumbnail ${i}`);
	await page.mouse.click(r.x, r.y);
	await sleep(page, 500);
};

const CHECKS = [
	{
		id: 'pptx.keys-delete-backspace-shape',
		// Catches: Delete/Backspace on a selected shape doing nothing (the ribbon Delete worked), or undo needing more than one step.
		fn: async (page) => {
			const n0 = (await slide(page, 1)).shapes;
			for (const key of ['Delete', 'Backspace']) {
				await clickTitle(page);
				await press(page, key);
				if (!(await shapesIs(page, 1, n0 - 1))) return `${key} left ${(await slide(page, 1)).shapes} shapes, want ${n0 - 1}`;
				await undo(page);
				if (!(await shapesIs(page, 1, n0))) return `one Ctrl+Z after ${key} did not restore the shape`;
			}
			return null;
		},
	},
	{
		id: 'pptx.keys-cut-shape',
		// Catches: Ctrl+X on a selected shape leaving it in place, or undo needing more than one step.
		fn: async (page) => {
			const n0 = (await slide(page, 1)).shapes;
			await clickTitle(page);
			await press(page, 'Control+x');
			if (!(await shapesIs(page, 1, n0 - 1))) return `Ctrl+X left ${(await slide(page, 1)).shapes} shapes, want ${n0 - 1}`;
			await undo(page);
			if (!(await shapesIs(page, 1, n0))) return 'one Ctrl+Z after Ctrl+X did not restore the shape';
			return null;
		},
	},
	{
		id: 'pptx.keys-copy-paste-same-and-other-slide',
		// Catches: Ctrl+C only copying text, so Ctrl+V pastes no shape on the same slide or another slide.
		fn: async (page) => {
			const { shapes: s1, xml: slide1Xml } = await slide(page, 1);
			const s2 = (await slide(page, 2)).shapes;
			await clickTitle(page);
			await press(page, 'Control+c');
			await sleep(page, 300);
			await press(page, 'Control+v');
			if (!(await shapesIs(page, 1, s1 + 1))) return `same-slide Ctrl+V left ${(await slide(page, 1)).shapes} shapes, want ${s1 + 1}`;
			// A pasted copy keeps the source shape's name; a new text box would not.
			const title = (xml) => (xml.match(/<p:cNvPr id="2" name="([^"]*)"/) || [])[1];
			const named = (xml, name) => xml.split(`name="${name}"`).length - 1;
			const name = title(slide1Xml);
			if (!name || named((await slide(page, 1)).xml, name) !== named(slide1Xml, name) + 1) return 'Ctrl+V did not paste a copy of the shape';
			await undo(page);
			if (!(await shapesIs(page, 1, s1))) return 'one Ctrl+Z after paste did not remove the pasted shape';
			await openThumb(page, 1);
			const box = await until(page, () => inEl(page, 'pptx', (el, sr) => { const b = sr.querySelector('[aria-roledescription=slide]')?.getBoundingClientRect(); return b && b.width > 0 ? { x: b.x + b.width - 8, y: b.y + b.height - 8 } : null; }));
			if (!box) return 'slide 2 never painted after opening it from the rail';
			await page.mouse.click(box.x, box.y);
			await sleep(page, 300);
			await press(page, 'Control+v');
			if (!(await shapesIs(page, 2, s2 + 1))) return `cross-slide Ctrl+V left ${(await slide(page, 2)).shapes} shapes on slide 2, want ${s2 + 1}`;
			if (!(await slide(page, 2)).xml.includes('Nitro')) return 'slide2.xml has no pasted "Nitro" text';
			return null;
		},
	},
	{
		id: 'pptx.keys-paste-external-text-box',
		// Catches: pasting plain text from outside the deck onto the slide doing nothing instead of making a text box.
		fn: async (page) => {
			const n0 = (await slide(page, 1)).shapes;
			await page.evaluate(() => navigator.clipboard.writeText('Pasted from outside'));
			const r = await rectOf(page, 'pptx', '.pptxv-text', 0);
			await page.mouse.click(r.x + r.w / 2, r.y + r.h / 2);
			await press(page, 'Escape');
			await press(page, 'Control+v');
			if (!(await shapesIs(page, 1, n0 + 1))) return `Ctrl+V of outside text left ${(await slide(page, 1)).shapes} shapes, want ${n0 + 1}`;
			if (!(await slide(page, 1)).xml.includes('Pasted from outside')) return 'new text box lacks the pasted text';
			await undo(page);
			if (!(await shapesIs(page, 1, n0))) return 'one Ctrl+Z did not remove the pasted text box';
			return null;
		},
	},
	{
		id: 'pptx.keys-backspace-edits-text-while-typing',
		// Catches: Backspace after typing into a shape deleting the whole shape instead of one character.
		fn: async (page) => {
			const n0 = (await slide(page, 1)).shapes;
			await clickTitle(page);
			await page.keyboard.type('ZQ', { delay: 40 });
			await press(page, 'Backspace');
			await sleep(page, 500);
			const s = await slide(page, 1);
			if (s.shapes !== n0) return `Backspace while typing changed the shape count to ${s.shapes}`;
			if (!s.xml.includes('Z') || s.xml.includes('ZQ')) return 'Backspace did not remove exactly the last typed character';
			return null;
		},
	},
];

export async function runPptxKeyChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.PPTXKEYS_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((x) => x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					if (name === 'chromium') await context.grantPermissions(['clipboard-read', 'clipboard-write']);
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'pptx');
						msg = await c.fn(page);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`; if (process.env.PPTXKEYS_DEBUG) console.log(e.stack);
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
	const summary = `pptx keys: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxKeyChecks((process.env.SELECTION_BROWSERS || 'chromium,webkit,firefox').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
