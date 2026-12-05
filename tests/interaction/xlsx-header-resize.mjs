// SPDX-License-Identifier: MIT
/**
 * xlsx column/row header resize (#629): drag a header border (live guide + size tip, one undo step), double-click
 * AutoFit to the widest displayed text, drag to 0 hides, multi-select resizes every selected column, and a
 * read-only viewer never offers resizing. Real mouse and keyboard against the xlsx demos (Chromium by default).
 * Run: node tests/interaction/xlsx-header-resize.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, savedContains } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const sleep = (page, ms) => page.waitForTimeout(ms);
const until = async (page, fn, ms = 4000) => {
	let v;
	for (let t = 0; t < ms; t += 100) {
		v = await fn();
		if (v) return v;
		await sleep(page, 100);
	}
	return v;
};

const colHdr = (page, c) =>
	inEl(page, 'xlsx', (el, sr, i) => {
		const hbox = sr.querySelector('.xg-hbox-col');
		const hd = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === i);
		if (!hbox || !hd) return null;
		const b = hbox.getBoundingClientRect();
		const r = hd.getBoundingClientRect();
		return { left: r.left, rightX: r.right, centerX: (r.left + r.right) / 2, centerY: (b.top + b.bottom) / 2, width: r.width };
	}, c);
const rowHdr = (page, rIdx) =>
	inEl(page, 'xlsx', (el, sr, i) => {
		const hbox = sr.querySelector('.xg-hbox-row');
		const hd = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === i);
		if (!hbox || !hd) return null;
		const b = hbox.getBoundingClientRect();
		const r = hd.getBoundingClientRect();
		return { bottomY: r.bottom, centerX: (b.left + b.right) / 2, height: r.height };
	}, rIdx);
const cursor = (page) => inEl(page, 'xlsx', (el, sr) => sr.querySelector('.v')?.style.cursor ?? '');
const overlays = (page) =>
	page.evaluate(() => ({
		guide: !!document.querySelector('[data-nitro-resize-guide]'),
		tip: document.querySelector('[data-nitro-resize-tip]')?.textContent ?? null,
	}));
const settle = async (page) => {
	if (!(await until(page, async () => (await colHdr(page, 4)) && (await rowHdr(page, 4)), 8000))) throw new Error('grid headers never painted');
	await sleep(page, 400);
};
const dragBorder = async (page, from, to, steps = 6) => {
	await page.mouse.move(from.x, from.y);
	await sleep(page, 120);
	await page.mouse.down();
	await page.mouse.move(to.x, to.y, { steps });
};

const CHECKS = [
	{
		id: 'xlsx.resize-drag-tip-guide-one-undo',
		// Catches: no col-resize/row-resize cursor on borders (or a stuck cursor off them), missing live guide or size tip
		// (width in characters and pixels, height in points and pixels), a release that is more than one undo step,
		// and sizes not saved as customWidth / customHeight.
		fn: async (page) => {
			await settle(page);
			const b = await colHdr(page, 1);
			await page.mouse.move(b.centerX, b.centerY);
			await sleep(page, 150);
			if ((await cursor(page)) !== '') return `cursor "${await cursor(page)}" in the middle of a header, want default`;
			await page.mouse.move(b.rightX - 2, b.centerY);
			await sleep(page, 150);
			if ((await cursor(page)) !== 'col-resize') return `cursor "${await cursor(page)}" on a column border, want col-resize`;
			await dragBorder(page, { x: b.rightX - 2, y: b.centerY }, { x: b.rightX + 58, y: b.centerY });
			const o = await overlays(page);
			if (!o.guide) return 'no live guide during a column drag';
			if (!/^Width: \d+\.\d\d \(\d+px\)$/.test(o.tip ?? '')) return `column tip "${o.tip}", want "Width: N.NN (Npx)"`;
			await page.mouse.up();
			const wide = await until(page, async () => { const h = await colHdr(page, 1); return h && h.width > b.width + 40 ? h : null; });
			if (!wide) return `col B did not widen by drag (${(await colHdr(page, 1))?.width}px vs ${b.width}px)`;
			if ((await overlays(page)).guide) return 'guide left behind after release';
			if (!(await savedContains(page, 'xlsx', 'customWidth="1"'))) return 'saved XML missing customWidth="1"';
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => Math.abs((await colHdr(page, 1)).width - b.width) <= 2)))
				return `one Ctrl+Z left col B at ${(await colHdr(page, 1)).width}px, want ${b.width}px`;

			const r = await rowHdr(page, 1);
			await page.mouse.move(r.centerX, r.bottomY - 2);
			await sleep(page, 150);
			if ((await cursor(page)) !== 'row-resize') return `cursor "${await cursor(page)}" on a row border, want row-resize`;
			await dragBorder(page, { x: r.centerX, y: r.bottomY - 2 }, { x: r.centerX, y: r.bottomY + 22 }, 4);
			const ro = await overlays(page);
			if (!/^Height: \d+\.\d\d pt \(\d+px\)$/.test(ro.tip ?? '') && !/^Height: \d+\.\d\dpt \(\d+px\)$/.test(ro.tip ?? '')) return `row tip "${ro.tip}", want "Height: N.NNpt (Npx)"`;
			await page.mouse.up();
			if (!(await until(page, async () => (await rowHdr(page, 1)).height > r.height + 15))) return 'row 2 did not grow by drag';
			if (!(await savedContains(page, 'xlsx', 'customHeight="1"'))) return 'saved XML missing customHeight="1"';
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => Math.abs((await rowHdr(page, 1)).height - r.height) <= 2))) return 'one Ctrl+Z did not restore row 2';
			return null;
		},
	},
	{
		id: 'xlsx.resize-dblclick-autofit-and-hide',
		// Catches: double-click AutoFit that only resets to the default instead of fitting the widest displayed text,
		// drag-to-zero not hiding the column (and not saving hidden="1"), and undo not bringing a hidden column back.
		fn: async (page) => {
			await settle(page);
			const e = await colHdr(page, 8); // an empty column: the default width
			const g = await inEl(page, 'xlsx', (el, sr) => {
				const rows = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => h.getBoundingClientRect());
				return { y: rows[3].top + rows[3].height / 2 };
			});
			const text = 'AutoFit measures this long sentence';
			await page.mouse.click(e.centerX, g.y);
			await page.keyboard.type(text);
			await page.keyboard.press('Enter');
			await sleep(page, 400);
			const before = await colHdr(page, 8);
			await page.mouse.move(before.rightX - 2, before.centerY);
			await sleep(page, 150);
			await page.mouse.dblclick(before.rightX - 2, before.centerY);
			const fitted = await until(page, async () => { const h = await colHdr(page, 8); return h && h.width > before.width + 60 ? h : null; });
			if (!fitted) return `AutoFit left col I at ${(await colHdr(page, 8)).width}px (default ${before.width}px): the long text was not measured`;
			if (fitted.width > 400) return `AutoFit gave ${fitted.width}px for a 35-character value`;
			if (!(await savedContains(page, 'xlsx', 'customWidth="1"'))) return 'AutoFit width not saved as customWidth="1"';
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => Math.abs((await colHdr(page, 8)).width - before.width) <= 2))) return 'Ctrl+Z did not undo AutoFit';

			// Drag column B's border to its left edge: width 0 hides it.
			const b = await colHdr(page, 1);
			const c0 = await colHdr(page, 2);
			await dragBorder(page, { x: b.rightX - 2, y: b.centerY }, { x: b.left - 30, y: b.centerY }, 8);
			const tip = (await overlays(page)).tip ?? '';
			await page.mouse.up();
			if (!/^Width: 0\.00 \(0px\)$/.test(tip)) return `tip "${tip}" at the left stop, want "Width: 0.00 (0px)"`;
			// A hidden column paints no header cell at all.
			if (!(await until(page, async () => { const h = await colHdr(page, 1); return !h || h.width < 2; }))) return `col B is ${(await colHdr(page, 1))?.width}px after dragging to 0, want hidden`;
			const c1 = await colHdr(page, 2);
			if (!(c1.left < c0.left - b.width + 4)) return 'col C did not move left over the hidden column';
			if (!(await savedContains(page, 'xlsx', 'hidden="1"'))) return 'saved XML missing hidden="1" for the hidden column';
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => { const h = await colHdr(page, 1); return h && Math.abs(h.width - b.width) <= 2; }))) return 'Ctrl+Z did not unhide the column';
			return null;
		},
	},
	{
		id: 'xlsx.resize-multi-select',
		// Catches: resizing one border of a selected column range changing only that column instead of every selected column.
		fn: async (page) => {
			await settle(page);
			const b = await colHdr(page, 1), d = await colHdr(page, 3);
			await page.mouse.click(b.centerX, b.centerY);
			await page.keyboard.down('Shift');
			await page.mouse.click(d.centerX, d.centerY);
			await page.keyboard.up('Shift');
			await sleep(page, 300);
			const c = await colHdr(page, 2);
			await dragBorder(page, { x: c.rightX - 2, y: c.centerY }, { x: c.rightX + 38, y: c.centerY });
			await page.mouse.up();
			const w = await until(page, async () => (await colHdr(page, 2)).width > c.width + 30);
			if (!w) return 'col C did not widen';
			await sleep(page, 300);
			const widths = [await colHdr(page, 1), await colHdr(page, 2), await colHdr(page, 3)].map((h) => Math.round(h.width));
			if (new Set(widths).size !== 1) return `selected columns B:D ended at ${widths.join(', ')}px, want the same width`;
			const a = await colHdr(page, 0), e = await colHdr(page, 4);
			if (Math.round(a.width) === widths[0] || Math.round(e.width) === widths[0]) return 'unselected columns A / E were resized too';
			return null;
		},
	},
	{
		id: 'xlsx.resize-marks-dirty',
		// Catches: a header resize that edits the workbook without telling the host or the frame: no nitro-change
		// (dirty: true), el.dirty left false, or the frame's unsaved-changes indicator left off after a drag.
		fn: async (page) => {
			await settle(page);
			await page.evaluate(() => {
				window.__dirtyEvents = [];
				document.querySelector('nitro-xlsx').addEventListener('nitro-change', (e) => window.__dirtyEvents.push(e.detail.dirty));
			});
			const b = await colHdr(page, 1);
			await dragBorder(page, { x: b.rightX - 2, y: b.centerY }, { x: b.rightX + 58, y: b.centerY });
			await page.mouse.up();
			if (!(await until(page, async () => (await colHdr(page, 1)).width > b.width + 40))) return 'col B did not widen by drag';
			const state = () => page.evaluate(() => ({
				element: document.querySelector('nitro-xlsx').dirty === true,
				frame: !!document.querySelector('.ox')?.hasAttribute('data-dirty'),
				events: window.__dirtyEvents.includes(true),
			}));
			const s = await until(page, async () => { const x = await state(); return x.element && x.frame && x.events ? x : null; }, 6000) || (await state());
			if (!s.element) return 'el.dirty is false after a column resize';
			if (!s.events) return 'no nitro-change with dirty: true after a column resize';
			if (!s.frame) return 'the frame shows no unsaved changes after a column resize';
			return null;
		},
	},
	{
		id: 'xlsx.resize-readonly-viewer',
		// Catches: a read-only viewer offering header resizing (col-resize cursor, guide, or a width change on drag).
		fn: async (page, server) => {
			await openDemo(page, server.url, 'xlsx', 'view');
			await settle(page);
			const b = await colHdr(page, 1);
			await page.mouse.move(b.rightX - 2, b.centerY);
			await sleep(page, 200);
			if ((await cursor(page)) === 'col-resize') return 'view mode shows the col-resize cursor';
			await dragBorder(page, { x: b.rightX - 2, y: b.centerY }, { x: b.rightX + 58, y: b.centerY });
			const o = await overlays(page);
			await page.mouse.up();
			await sleep(page, 300);
			if (o.guide || o.tip) return 'view mode shows a resize guide or tip';
			const a = await colHdr(page, 1);
			if (Math.abs(a.width - b.width) > 1) return `view mode width changed ${b.width} -> ${a.width}`;
			return null;
		},
	},
];

export async function runXlsxHeaderResizeChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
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
	const summary = `xlsx header resize: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxHeaderResizeChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
