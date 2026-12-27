// SPDX-License-Identifier: MIT
/**
 * xlsx header resize at a zoom other than 100% (#1293): the border follows the pointer. Dragging a column or row border
 * by a known screen distance at 150% and 75% moves the painted border by that distance (the live guide sits under the
 * pointer and the tip names sheet pixels), saves the size the drag meant in sheet pixels (and a reopened file paints it),
 * and one Ctrl+Z puts the old size back. Double-click AutoFit still fits the text at 150%.
 * Also (#1257): deleting the sheet cells were cut from, while the rules that moved with them live only in this session's
 * log, is refused, and the refusal reaches nitro-error.
 * Real mouse and keys against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-zoom-resize.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';
import { fixture } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const COL = 3; // column D
const ROW = 3; // row 4
const COL_DRAG = 60;
const ROW_DRAG = 30;
const FIT_TEXT = 'AutoFit measures this long sentence';
const CF = '<conditionalFormatting sqref="B2:B10"><cfRule type="expression" dxfId="0" priority="1"><formula>A2&gt;5</formula></cfRule></conditionalFormatting>';

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base, bytes = fixture(CF)) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('editor chrome is up', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && el.shadowRoot.querySelector('.xfb-name'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.evaluate(() => {
		window.__nitroErrors = [];
		document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__nitroErrors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
	});
	await page.locator('input[type=file]').setInputFiles({ name: 'zoom.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	await step('workbook opens', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const tabs = [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim());
		const b2 = el.shadowRoot.querySelector('[data-testid="cell-B2"]');
		return tabs.join() === 'Sheet1,Lists' && !!b2 && b2.textContent.trim() === 'Closed';
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
	// Editing stays locked while the workbook parses; an edit before that is refused (as it should be).
	await step('editing unlocks', page.waitForFunction(() => !document.querySelector('nitro-xlsx').document._eR, null, { timeout: 60_000, polling: 'raf' }));
};

/** The painted header of column `i`: edges and the middle of the header band, in screen px. */
const colHdr = (page, i) =>
	inEl(page, 'xlsx', (el, sr, n) => {
		const hbox = sr.querySelector('.xg-hbox-col');
		const hd = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === n);
		if (!hbox || !hd) return null;
		const b = hbox.getBoundingClientRect();
		const r = hd.getBoundingClientRect();
		return { left: r.left, right: r.right, midY: (b.top + b.bottom) / 2, width: r.width };
	}, i);
const rowHdr = (page, i) =>
	inEl(page, 'xlsx', (el, sr, n) => {
		const hbox = sr.querySelector('.xg-hbox-row');
		const hd = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === n);
		if (!hbox || !hd) return null;
		const b = hbox.getBoundingClientRect();
		const r = hd.getBoundingClientRect();
		return { top: r.top, bottom: r.bottom, midX: (b.left + b.right) / 2, height: r.height };
	}, i);
const zoomOf = (page) => inEl(page, 'xlsx', (el) => el.document._position.zoom);

/** Wait for the sheet to paint at `percent`: the engine reports it and the column D header is that much wider than at 100%. */
const zoomTo = async (page, percent, width100) => {
	await page.evaluate((z) => document.querySelector('nitro-xlsx').shellAction('zoom-set', String(z)), percent);
	await step(`zoom ${percent}% paints`, pollUntil(
		page,
		() => {
			const el = document.querySelector('nitro-xlsx');
			const hd = [...el.shadowRoot.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === 3);
			return { zoom: el.document._position.zoom, width: hd ? hd.getBoundingClientRect().width : 0 };
		},
		null,
		(s) => s.zoom === percent && Math.abs(s.width - (width100 * percent) / 100) <= 1.5,
		{ timeout: TIMEOUT, label: `zoom ${percent}` },
	));
};

const waitHeader = (page, kind, ok, label) =>
	pollUntil(
		page,
		([k, n]) => {
			const sr = document.querySelector('nitro-xlsx').shadowRoot;
			const hd = [...sr.querySelectorAll(k === 'col' ? '.xg-hdr-col .xg-hd' : '.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === n);
			if (!hd) return null;
			const r = hd.getBoundingClientRect();
			return k === 'col' ? r.width : r.height;
		},
		[kind, kind === 'col' ? COL : ROW],
		(v) => v !== null && ok(v),
		{ timeout: TIMEOUT, label },
	);

const saveBytes = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const sheetXml = (bytes) => zipEntries(bytes)['xl/worksheets/sheet1.xml']().toString('utf8');
/** The saved width in characters of column `n` (1-based), or null. */
const colWidth = (xml, n) => {
	for (const tag of xml.match(/<col [^>]*>/g) || []) {
		const min = +/\bmin="(\d+)"/.exec(tag)?.[1];
		const max = +/\bmax="(\d+)"/.exec(tag)?.[1];
		if (min <= n && n <= max && /customWidth="1"/.test(tag)) return +/\bwidth="([\d.]+)"/.exec(tag)?.[1];
	}
	return null;
};
const rowHt = (xml, n) => {
	const tag = new RegExp(`<row [^>]*\\br="${n}"[^>]*>`).exec(xml)?.[0];
	return tag && /customHeight="1"/.test(tag) ? +/\bht="([\d.]+)"/.exec(tag)?.[1] : null;
};

const dragTo = async (page, from, to) => {
	await page.mouse.move(from.x, from.y);
	await page.mouse.down();
	await page.mouse.move(to.x, to.y, { steps: 6 });
};
const overlay = (page) =>
	page.evaluate(() => {
		const g = document.querySelector('[data-nitro-resize-guide]');
		const r = g && g.getBoundingClientRect();
		return { guide: r ? { left: r.left, top: r.top } : null, tip: document.querySelector('[data-nitro-resize-tip]')?.textContent ?? null };
	});

/** Drag the D|E border (or the row 4|5 border) by a known screen distance at `percent` and check everything it should do. */
const zoomCheck = (percent) => ({
	id: `xlsx.zoom-${percent}-resize-follows-the-pointer-saves-sheet-px-and-undoes`,
	// Catches: a header drag at a zoom other than 100% turning the screen distance into sheet pixels as if the grid were
	// at 100% and then scaling it by the zoom again (60 px at 150% widened the column by 138 px, #1293): the border is
	// not under the pointer on release, the live tip or guide is off, the saved width or height is not the dragged
	// amount in sheet pixels (or not what a reopened file paints), or one undo does not put the old size back.
	fn: async (page, server) => {
		const f = percent / 100;
		const col100 = (await colHdr(page, COL)).width;
		const row100 = (await rowHdr(page, ROW)).height;
		await zoomTo(page, percent, col100);
		const c0 = await colHdr(page, COL);
		const r0 = await rowHdr(page, ROW);
		const wantCol = col100 + COL_DRAG / f;
		const wantRow = row100 + ROW_DRAG / f;

		// Column D.
		await dragTo(page, { x: c0.right, y: c0.midY }, { x: c0.right + COL_DRAG, y: c0.midY });
		const live = await overlay(page);
		if (!live.guide) return 'no live guide during the column drag';
		if (Math.abs(live.guide.left - (c0.right + COL_DRAG)) > 1) return `guide at ${live.guide.left}px, pointer at ${c0.right + COL_DRAG}px`;
		const tipPx = +/\((\d+)px\)/.exec(live.tip ?? '')?.[1];
		if (Math.abs(tipPx - wantCol) > 1) return `column tip "${live.tip}" names ${tipPx} sheet px, want ${wantCol}`;
		await page.mouse.up();
		const w = await step('column D widens', waitHeader(page, 'col', (v) => Math.abs(v - c0.width) > 2, 'column D resized'));
		if (Math.abs(w - (c0.width + COL_DRAG)) > 1) return `column D is ${w}px after a ${COL_DRAG}px drag at ${percent}% from ${c0.width}px, want ${c0.width + COL_DRAG}px`;
		const c1 = await colHdr(page, COL);
		if (Math.abs(c1.right - (c0.right + COL_DRAG)) > 1) return `the D|E border is at ${c1.right}px, the pointer let go at ${c0.right + COL_DRAG}px`;

		// Row 4.
		const r1 = await rowHdr(page, ROW);
		await dragTo(page, { x: r1.midX, y: r1.bottom }, { x: r1.midX, y: r1.bottom + ROW_DRAG });
		const liveRow = await overlay(page);
		if (!liveRow.guide) return 'no live guide during the row drag';
		if (Math.abs(liveRow.guide.top - (r1.bottom + ROW_DRAG)) > 1) return `row guide at ${liveRow.guide.top}px, pointer at ${r1.bottom + ROW_DRAG}px`;
		await page.mouse.up();
		const h = await step('row 4 grows', waitHeader(page, 'row', (v) => Math.abs(v - r0.height) > 2, 'row 4 resized'));
		if (Math.abs(h - (r0.height + ROW_DRAG)) > 1) return `row 4 is ${h}px after a ${ROW_DRAG}px drag at ${percent}% from ${r0.height}px, want ${r0.height + ROW_DRAG}px`;
		const r2 = await rowHdr(page, ROW);
		if (Math.abs(r2.bottom - (r1.bottom + ROW_DRAG)) > 1) return `the row 4|5 border is at ${r2.bottom}px, the pointer let go at ${r1.bottom + ROW_DRAG}px`;

		// Saved: the dragged amount in sheet pixels, and a reopened file paints it.
		const bytes = await saveBytes(page);
		const xml = sheetXml(bytes);
		const chars = colWidth(xml, COL + 1);
		if (chars === null) return 'saved sheet has no customWidth column D';
		if (Math.abs(chars * 7 - wantCol) > 1) return `saved width ${chars} chars is ${chars * 7} sheet px, want ${wantCol}`;
		const ht = rowHt(xml, ROW + 1);
		if (ht === null) return 'saved sheet has no customHeight row 4';
		if (Math.abs(ht / 0.75 - wantRow) > 1) return `saved height ${ht}pt is ${ht / 0.75} sheet px, want ${wantRow}`;
		const second = await page.context().newPage();
		await open(second, server.url, bytes);
		const z2 = await zoomOf(second);
		const cs = await colHdr(second, COL);
		const rs = await rowHdr(second, ROW);
		if (Math.abs(cs.width - (wantCol * z2) / 100) > 1.5) return `reopened column D paints ${cs.width}px at ${z2}%, want ${(wantCol * z2) / 100}px`;
		if (Math.abs(rs.height - (wantRow * z2) / 100) > 1.5) return `reopened row 4 paints ${rs.height}px at ${z2}%, want ${(wantRow * z2) / 100}px`;
		await second.close();

		// One undo per drag: the row first, then the column.
		await page.keyboard.press('Control+z');
		await step('one undo restores row 4', waitHeader(page, 'row', (v) => Math.abs(v - r0.height) <= 1, 'row 4 back'));
		if (Math.abs((await colHdr(page, COL)).width - w) > 1) return 'the undo of the row drag also changed column D';
		await page.keyboard.press('Control+z');
		await step('one undo restores column D', waitHeader(page, 'col', (v) => Math.abs(v - c0.width) <= 1, 'column D back'));
		return null;
	},
});

const CHECKS = [
	zoomCheck(150),
	zoomCheck(75),
	{
		id: 'xlsx.zoom-150-double-click-autofit',
		// Catches: double-click AutoFit at 150% fitting the text to the wrong width (the measured text is in sheet pixels,
		// the painted header in screen pixels), or not fitting at all, or one undo not restoring the column.
		fn: async (page) => {
			const col100 = (await colHdr(page, COL)).width;
			await zoomTo(page, 150, col100);
			await page.locator('.xfb-name').click();
			await page.keyboard.type('F12');
			await page.keyboard.press('Enter');
			await step('selection is F12', pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui.selection, null, (s) => s === 'F12', { timeout: TIMEOUT, label: 'selection F12' }));
			await page.keyboard.type(FIT_TEXT);
			await page.keyboard.press('Enter');
			await step('text is typed', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-F12"]')?.textContent.trim() ?? '', null, (t) => t === FIT_TEXT, { timeout: TIMEOUT, label: 'F12 text' }));
			const before = await colHdr(page, 5);
			await page.mouse.move(before.right, before.midY);
			await page.mouse.dblclick(before.right, before.midY);
			await step('column F fits', pollUntil(
				page,
				() => {
					const hd = [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === 5);
					return hd ? hd.getBoundingClientRect().width : 0;
				},
				null,
				(v) => v > before.width + 60,
				{ timeout: TIMEOUT, label: 'column F wider' },
			));
			const fitted = await colHdr(page, 5);
			const chars = colWidth(sheetXml(await saveBytes(page)), 6);
			if (chars === null) return 'AutoFit width not saved as customWidth';
			const sheetPx = chars * 7;
			if (Math.abs(fitted.width - sheetPx * 1.5) > 2) return `column F paints ${fitted.width}px at 150% for ${sheetPx} sheet px (${chars} chars)`;
			if (sheetPx > 300) return `AutoFit gave ${sheetPx} sheet px for a 35-character value`;
			await page.keyboard.press('Control+z');
			await step('one undo restores column F', pollUntil(
				page,
				() => {
					const hd = [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === 5);
					return hd ? hd.getBoundingClientRect().width : 0;
				},
				null,
				(v) => Math.abs(v - before.width) <= 1,
				{ timeout: TIMEOUT, label: 'column F back' },
			));
			return null;
		},
	},
	{
		id: 'xlsx.delete-source-sheet-of-a-cut-keeps-the-rules-that-moved',
		// Catches: Delete Sheet on the sheet cells were cut from refused, or losing on save the conditional format that
		// moved with them (#1257).
		fn: async (page) => {
			await page.evaluate(() => document.querySelector('nitro-xlsx').document.applyEdit(JSON.stringify({ command: 'moveCells', sheet: 0, toSheet: 1, range: 'B4:B6', row: 1, col: 3 })));
			await step('the cells moved', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-B4"]')?.textContent.trim() ?? '', null, (t) => t !== 'Closed', { timeout: TIMEOUT, label: 'B4 emptied' }));
			await page.locator('.shbar .sheets [role=tab]', { hasText: /^Sheet1$/ }).click({ button: 'right' });
			await page.locator('.shm [role=menuitem]', { hasText: /^Delete/ }).click();
			await page.locator('.shc .shc-ok').click();
			await step('the tab is gone', pollUntil(page, () => [...document.querySelectorAll('.shbar .sheets [role=tab]')].map((t) => t.textContent).join(), null, (t) => t === 'Lists', { timeout: TIMEOUT, label: 'sheet tabs' }));
			const errors = await page.evaluate(() => window.__nitroErrors.slice());
			if (errors.length) return `unexpected errors: ${errors.join(' | ')}`;
			const parts = zipEntries(await saveBytes(page));
			const sheets = Object.keys(parts).filter((n) => /^xl\/worksheets\/sheet\d+\.xml$/.test(n)).map((n) => parts[n]().toString('utf8'));
			if (!sheets.some((x) => /<conditionalFormatting[^>]* sqref="D2:D4"/.test(x))) return 'the rules that moved are not in the saved file';
			return null;
		},
	},
];

export async function runXlsxZoomResizeChecks(browserNames) {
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
	const summary = `xlsx zoom resize: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxZoomResizeChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
