// SPDX-License-Identifier: MIT
/**
 * xlsx Freeze Panes (#547): View > Freeze Panes / Top Row / First Column / Unfreeze, the frozen band staying put under
 * wheel and keyboard navigation (measured on bounding rects), selection / editing / header resize across the boundary,
 * a file that opens frozen (edit and view mode), the saved `<pane>` element and its reopen, and a fast scroll of the
 * 100k-cell fixture. Real mouse, wheel and keyboard events against the xlsx demos (Chromium).
 * Run: bun tests/interaction/xlsx-freeze.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg;
 * NITRO_CHROME=/path/to/chrome picks a browser binary, as in view-mode.mjs).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { readFileSync } from 'node:fs';
import { startServer } from './server.mjs';
import { openDemo, inEl, uiState, zipEntries, savedContains, dirtyText } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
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

// ---- a stored-zip writer, so a frozen workbook can be made from the sample without a new binary fixture ----
const CRC = new Uint32Array(256).map((_, n) => {
	for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
	return n >>> 0;
});
const crc32 = (b) => ~b.reduce((c, x) => CRC[(c ^ x) & 255] ^ (c >>> 8), ~0) >>> 0;
function zipStore(files) {
	const out = [], cen = [];
	let off = 0;
	for (const [name, d] of Object.entries(files)) {
		const nb = Buffer.from(name);
		const c = crc32(d);
		const h = Buffer.alloc(30);
		h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt32LE(c, 14);
		h.writeUInt32LE(d.length, 18); h.writeUInt32LE(d.length, 22); h.writeUInt16LE(nb.length, 26);
		const g = Buffer.alloc(46);
		g.writeUInt32LE(0x02014b50, 0); g.writeUInt16LE(20, 4); g.writeUInt16LE(20, 6); g.writeUInt32LE(c, 16);
		g.writeUInt32LE(d.length, 20); g.writeUInt32LE(d.length, 24); g.writeUInt16LE(nb.length, 28); g.writeUInt32LE(off, 42);
		out.push(h, nb, d);
		cen.push(g, nb);
		off += 30 + nb.length + d.length;
	}
	const e = Buffer.alloc(22);
	e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(cen.length / 2, 8); e.writeUInt16LE(cen.length / 2, 10);
	e.writeUInt32LE(cen.reduce((a, b) => a + b.length, 0), 12); e.writeUInt32LE(off, 16);
	return Buffer.concat([...out, ...cen, e]);
}
const SAMPLE = join(ROOT, 'demo/samples/sample.xlsx');
const LARGE = join(ROOT, 'fixtures/generated/xlsx/cells_100k_c.xlsx');
/** The demo workbook with its `sheetView` replaced: a file authored frozen by another application. */
function withSheetView(sheetView) {
	const z = zipEntries(readFileSync(SAMPLE));
	const files = {};
	for (const [name, get] of Object.entries(z)) files[name] = get();
	const sheet = files['xl/worksheets/sheet1.xml'].toString('utf8');
	const next = sheet.replace(/<sheetViews>.*?<\/sheetViews>/, `<sheetViews>${sheetView}</sheetViews>`);
	if (next === sheet) throw new Error('sample sheetViews not found');
	files['xl/worksheets/sheet1.xml'] = Buffer.from(next);
	return zipStore(files);
}
const FROZEN_C4 = () =>
	withSheetView('<sheetView tabSelected="1" workbookViewId="0"><pane xSplit="2" ySplit="3" topLeftCell="C4" activePane="bottomRight" state="frozen"/><selection pane="topRight"/><selection pane="bottomLeft"/><selection pane="bottomRight" activeCell="C4" sqref="C4"/></sheetView>');

// ---- page helpers ----
const hdr = (page, axis, i) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const h = [...sr.querySelectorAll(`.xg-hdr-${a.axis} .xg-hd`)].find((e) => +e.dataset.index === a.i);
		return h ? h.getBoundingClientRect().toJSON() : null;
	}, { axis, i });
/** Rect and text of the painted cell under header column `c` / header row `r` (blank when nothing is painted there). */
const cell = (page, c, r) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((e) => +e.dataset.index === a.c)?.getBoundingClientRect();
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((e) => +e.dataset.index === a.r)?.getBoundingClientRect();
		if (!hc || !hr) return null;
		const e = sr.elementsFromPoint(hc.x + hc.width / 2, hr.y + hr.height / 2).find((n) => n.classList.contains('xg-c'));
		if (!e) return null;
		const b = e.getBoundingClientRect();
		return { x: b.x, y: b.y, w: b.width, h: b.height, text: e.textContent };
	}, { c, r });
const lines = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const rect = (s) => sr.querySelector(s)?.getBoundingClientRect().toJSON() ?? null;
		return { h: rect('.xg-freeze-h'), v: rect('.xg-freeze-v') };
	});
const settled = async (page) => {
	if (!(await until(page, async () => (await hdr(page, 'col', 4)) && (await hdr(page, 'row', 4)), 8000))) throw new Error('grid headers never painted');
	await sleep(page, 300);
};
const clickCell = async (page, c, r) => {
	const hc = await hdr(page, 'col', c), hr = await hdr(page, 'row', r);
	await page.mouse.click(hc.x + hc.width / 2, hr.y + hr.height / 2);
};
const ribbonTab = (page) => page.getByRole('tab', { name: 'View', exact: true }).click();
/** View > Freeze Panes > `item` (the first entry reads Unfreeze Panes while frozen). */
async function freezeMenu(page, item) {
	await ribbonTab(page);
	await page.getByRole('button', { name: 'Freeze Panes', exact: true }).first().click();
	await page.getByRole('menuitem', { name: item, exact: true }).click();
	await sleep(page, 400);
}
const menuItems = async (page) => {
	await ribbonTab(page);
	await page.getByRole('button', { name: 'Freeze Panes', exact: true }).first().click();
	const items = await page.getByRole('menuitem').allTextContents();
	await page.keyboard.press('Escape');
	await page.mouse.click(5, 5);
	await sleep(page, 150);
	return items;
};
const savedSheet = async (page) => {
	const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
	return zipEntries(Buffer.from(arr))['xl/worksheets/sheet1.xml']().toString('utf8');
};
const paneOf = (xml) => {
	const m = /<pane\b([^>]*)\/>/.exec(xml);
	return m ? Object.fromEntries([...m[1].matchAll(/(\w+)="([^"]*)"/g)].map((a) => [a[1], a[2]])) : null;
};
const pos = (page) => inEl(page, 'xlsx', (el) => el.getPosition());
const selection = async (page) => (await uiState(page, 'xlsx')).selection;
const near = (a, b, tol = 0.6) => Math.abs(a - b) <= tol;
const same = (a, b) => a && b && near(a.x, b.x) && near(a.y, b.y) && near(a.w, b.w) && near(a.h, b.h);
const loadBytes = (page, bytes, name) =>
	inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a.bytes).buffer, a.name); }, { bytes: [...bytes], name });
const wheel = async (page, dx, dy, steps = 1) => {
	await page.mouse.move(700, 480);
	for (let i = 0; i < steps; i++) await page.mouse.wheel(dx, dy);
};

/** Index of the first row / column whose header is at least partly under the corner (the first visible one). */
const firstVisible = (page, axis) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const col = sr.querySelector('.xg-hdr-col').getBoundingClientRect();
		const row = sr.querySelector('.xg-hdr-row').getBoundingClientRect();
		const hs = [...sr.querySelectorAll(`.xg-hdr-${a.axis} .xg-hd`)].filter((e) => {
			const r = e.getBoundingClientRect();
			return r.width > 1 && r.height > 1 && (a.axis === 'row' ? r.bottom > col.bottom + 1 : r.right > row.right + 1);
		});
		return hs.length ? Math.min(...hs.map((e) => +e.dataset.index)) : null;
	}, { axis });
const sheetViewTopLeft = (xml) => /<sheetView\b[^>]*\btopLeftCell="([^"]*)"/.exec(xml)?.[1];

const CHECKS = [
	{
		id: 'xlsx.freeze-modes-unfreeze-undo-dirty',
		// Catches: a Freeze Panes menu missing a mode, Freeze at A1 freezing or dirtying nothing-to-do, a mode that adds to the old
		// pane instead of replacing it, the first entry not flipping to Unfreeze Panes, a freeze that leaves the document clean,
		// and Unfreeze / freeze needing more than one undo step.
		fn: async (page) => {
			await settled(page);
			if ((await menuItems(page)).join('|') !== 'Freeze Panes|Freeze Top Row|Freeze First Column') return `unfrozen menu is ${(await menuItems(page)).join('|')}`;
			await freezeMenu(page, 'Freeze Panes'); // A1 is selected: nothing above or left of it
			if (paneOf(await savedSheet(page))) return 'Freeze Panes at A1 wrote a pane';
			if ((await dirtyText(page)) !== 'clean') return 'Freeze Panes at A1 dirtied the document';

			await clickCell(page, 2, 3);
			await freezeMenu(page, 'Freeze Panes');
			const p = paneOf(await savedSheet(page));
			if (!p || p.xSplit !== '2' || p.ySplit !== '3' || p.topLeftCell !== 'C4' || p.activePane !== 'bottomRight' || p.state !== 'frozen')
				return `Freeze Panes at C4 saved ${JSON.stringify(p)}`;
			if (!(await until(page, async () => (await dirtyText(page)) === 'dirty'))) return 'freezing did not mark the document dirty';
			const l = await lines(page), c3 = await hdr(page, 'col', 2), r4 = await hdr(page, 'row', 3);
			if (!l.h || !l.v) return 'no freeze line drawn';
			if (!near(l.v.x + 1, c3.x) || !near(l.h.y + 1, r4.y)) return `freeze lines at x=${l.v.x} y=${l.h.y}, want just before C (${c3.x}) and row 4 (${r4.y})`;
			if ((await menuItems(page))[0] !== 'Unfreeze Panes') return `frozen menu starts with ${(await menuItems(page))[0]}`;

			await freezeMenu(page, 'Unfreeze Panes');
			if (paneOf(await savedSheet(page))) return 'Unfreeze Panes left a pane in the file';
			if ((await lines(page)).h || (await lines(page)).v) return 'freeze line left after Unfreeze';
			await page.getByRole('button', { name: 'Undo', exact: true }).first().click();
			if (!(await until(page, async () => (await lines(page)).h && (await lines(page)).v))) return 'one Undo did not bring the freeze back';
			await page.getByRole('button', { name: 'Undo', exact: true }).first().click();
			if (!(await until(page, async () => !(await lines(page)).h && !(await lines(page)).v))) return 'second Undo did not undo the freeze itself';

			await freezeMenu(page, 'Freeze Top Row');
			let q = paneOf(await savedSheet(page));
			if (!q || q.ySplit !== '1' || q.xSplit !== undefined || q.topLeftCell !== 'A2' || q.activePane !== 'bottomLeft') return `Freeze Top Row saved ${JSON.stringify(q)}`;
			await freezeMenu(page, 'Freeze First Column');
			q = paneOf(await savedSheet(page));
			if (!q || q.xSplit !== '1' || q.ySplit !== undefined || q.topLeftCell !== 'B1' || q.activePane !== 'topRight') return `Freeze First Column over Top Row saved ${JSON.stringify(q)}`;
			return null;
		},
	},
	{
		id: 'xlsx.freeze-top-row-and-first-column-follow-scroll',
		// Catches: Freeze Top Row / First Column freezing row 1 / column A while the view is scrolled, instead of the first visible
		// row / column (Excel keeps the rows above hidden behind the pane and writes the band start as the sheet's topLeftCell).
		fn: async (page) => {
			await settled(page);
			await wheel(page, 0, 400, 1);
			if (!(await until(page, async () => (await pos(page)).scrollTop > 0))) return 'the wheel did not scroll the grid down';
			await sleep(page, 400);
			const top = await firstVisible(page, 'row');
			if (!(top >= 10)) return `scrolled grid starts at row index ${top}`;
			await freezeMenu(page, 'Freeze Top Row');
			if (!(await until(page, async () => paneOf(await savedSheet(page))))) return 'Freeze Top Row on a scrolled grid wrote no pane';
			const xml = await savedSheet(page), q = paneOf(xml);
			if (!q || q.ySplit !== '1' || q.xSplit !== undefined || q.topLeftCell !== `A${top + 2}` || q.activePane !== 'bottomLeft' || q.state !== 'frozen')
				return `scrolled Freeze Top Row (top row ${top + 1}) saved ${JSON.stringify(q)}`;
			if (sheetViewTopLeft(xml) !== `A${top + 1}`) return `sheetView topLeftCell ${sheetViewTopLeft(xml)}, want A${top + 1}`;
			const frozen = await until(page, async () => (await cell(page, 0, top)) && !(await hdr(page, 'row', 0)));
			if (!frozen) return `the frozen row is not row ${top + 1}, or the rows above it are still shown`;
			const hr = await hdr(page, 'row', top), hc = await hdr(page, 'col', 0), l = await lines(page);
			if (!near(hr.y, hc.y + hc.height, 2) || !l.h || !near(l.h.y + 1, hr.y + hr.height, 2.5)) return `frozen row ${top + 1} sits at y=${hr.y}, freeze line ${l.h?.y}`;
			await freezeMenu(page, 'Unfreeze Panes');
			if (paneOf(await savedSheet(page))) return 'Unfreeze Panes left the pane in the file';
			if (!(await until(page, async () => await hdr(page, 'row', 0)))) return 'row 1 did not come back after Unfreeze';

			await wheel(page, 0, -100000, 1);
			await wheel(page, 480, 0, 1);
			if (!(await until(page, async () => (await pos(page)).scrollLeft > 0))) return 'the wheel did not scroll the grid right';
			await sleep(page, 500);
			const left = await firstVisible(page, 'col');
			if (!(left >= 3)) return `scrolled grid starts at column index ${left}`;
			await freezeMenu(page, 'Freeze First Column');
			if (!(await until(page, async () => paneOf(await savedSheet(page))))) return 'Freeze First Column on a scrolled grid wrote no pane';
			const colLetter = (i) => String.fromCharCode(65 + i);
			const x = await savedSheet(page), c = paneOf(x);
			if (!c || c.xSplit !== '1' || c.ySplit !== undefined || c.topLeftCell !== `${colLetter(left + 1)}1` || c.activePane !== 'topRight')
				return `scrolled Freeze First Column (column ${colLetter(left)}) saved ${JSON.stringify(c)}`;
			if (sheetViewTopLeft(x) !== `${colLetter(left)}1`) return `sheetView topLeftCell ${sheetViewTopLeft(x)}, want ${colLetter(left)}1`;
			if (!(await until(page, async () => (await cell(page, left, 0)) && !(await hdr(page, 'col', 0))))) return `the frozen column is not ${colLetter(left)}, or the columns before it are still shown`;
			await freezeMenu(page, 'Unfreeze Panes');
			if (paneOf(await savedSheet(page))) return 'Unfreeze Panes left the first-column pane in the file';
			return null;
		},
	},
	{
		id: 'xlsx.freeze-keyboard-never-lands-behind-band',
		// Catches: a key that leaves the selection on a row or column scrolled out of view behind the frozen band (ArrowUp / ArrowLeft
		// from the band's first row / column, Ctrl+arrows, PageUp), and Ctrl+Home / Shift+Ctrl+Home aiming at the sheet origin.
		fn: async (page) => {
			await settled(page);
			await wheel(page, 0, 400, 1);
			await wheel(page, 480, 0, 1);
			if (!(await until(page, async () => (await pos(page)).scrollTop > 0 && (await pos(page)).scrollLeft > 0))) return 'the grid did not scroll';
			const top = await until(page, async () => { const t = await firstVisible(page, 'row'); return t >= 10 ? t : 0; });
			const left = await firstVisible(page, 'col');
			if (!top || !(left >= 3)) return `scrolled grid starts at row index ${top}, column index ${left}`;
			await clickCell(page, left + 2, top + 3);
			await freezeMenu(page, 'Freeze Panes');
			if (!(await until(page, async () => !(await hdr(page, 'row', top - 1)) && (await hdr(page, 'row', top))))) return 'the scrolled Freeze Panes did not hide the rows above the band';
			const a1 = (c, r) => `${String.fromCharCode(65 + c)}${r + 1}`;
			const home = a1(left + 2, top + 3);
			// Arrow cases end with a plain arrow whose result depends on where the key under test left the selection, so waiting for
			// the final state also waits for the key; the engine-handled keys (Ctrl+arrows, PageUp) wait for the selection to settle.
			const cases = [
				['ArrowUp', 'ArrowDown', a1(left, top + 1)],
				['ArrowLeft', 'ArrowRight', a1(left + 1, top)],
				['Control+ArrowUp', 'settle', a1(left, top)],
				['Control+ArrowLeft', 'settle', a1(left, top)],
				['PageUp', 'settle', a1(left, top)],
				['Shift+Control+Home', null, `${a1(left, top)}:${home}`],
				['Control+Home', null, home],
			];
			for (const [key, then, want] of cases) {
				let picked = false;
				for (let attempt = 0; attempt < 3 && !picked; attempt++) {
					await clickCell(page, left, top);
					picked = await until(page, async () => (await selection(page)) === a1(left, top), 1500);
				}
				if (!picked) return `could not select the band's first cell ${a1(left, top)} before ${key} (selection ${await selection(page)})`;
				await page.keyboard.press(key);
				if (then === 'settle') {
					// The engine's answer to Ctrl+arrows lands after a tick: wait until the selection has held still for 5 polls.
					let last, held = 0;
					await until(page, async () => { const now = await selection(page); held = now === last ? held + 1 : 0; last = now; return held >= 5; }, 8000);
				} else if (then) await page.keyboard.press(then);
				if (!(await until(page, async () => (await selection(page)) === want))) return `${key}${then ? ` then ${then}` : ''} from ${a1(left, top)} selected ${await selection(page)}, want ${want}`;
			}
			return null;
		},
	},
	{
		id: 'xlsx.freeze-wheel-keeps-band-in-place',
		// Catches: a frozen row or column scrolling away with the grid (cells or headers), the corner moving on either axis, a
		// frozen row not following horizontal scroll (or a frozen column not following vertical scroll), and a blank gap under the band.
		fn: async (page) => {
			await settled(page);
			await clickCell(page, 2, 3);
			await freezeMenu(page, 'Freeze Panes');
			const spots = { corner: [1, 1], top: [9, 1], left: [1, 14], main: [9, 14] };
			const before = {};
			for (const [k, [c, r]] of Object.entries(spots)) before[k] = await cell(page, c, r);
			const hb = { col: await hdr(page, 'col', 1), row: await hdr(page, 'row', 1) };
			if (Object.values(before).some((b) => !b)) return `cells not painted before scrolling: ${JSON.stringify(before)}`;
			await wheel(page, 192, 160, 1);
			await sleep(page, 700);
			const p = await pos(page);
			if (p.scrollLeft !== 192 || p.scrollTop !== 160) return `wheel scrolled to ${p.scrollLeft},${p.scrollTop}, want 192,160`;
			const after = {};
			for (const [k, [c, r]] of Object.entries(spots)) after[k] = await cell(page, c, r);
			if (Object.values(after).some((b) => !b)) return `a cell is blank after scrolling: ${JSON.stringify(after)}`;
			if (!same(before.corner, after.corner)) return `frozen corner cell moved ${JSON.stringify(before.corner)} -> ${JSON.stringify(after.corner)}`;
			if (!near(after.top.y, before.top.y) || !near(after.top.x, before.top.x - 192)) return `frozen-row cell: ${JSON.stringify(before.top)} -> ${JSON.stringify(after.top)}, want x-192 and the same y`;
			if (!near(after.left.x, before.left.x) || !near(after.left.y, before.left.y - 160)) return `frozen-column cell: ${JSON.stringify(before.left)} -> ${JSON.stringify(after.left)}, want y-160 and the same x`;
			if (!near(after.main.x, before.main.x - 192) || !near(after.main.y, before.main.y - 160)) return `scrolling cell: ${JSON.stringify(before.main)} -> ${JSON.stringify(after.main)}`;
			const ha = { col: await hdr(page, 'col', 1), row: await hdr(page, 'row', 1) };
			if (!near(ha.col.x, hb.col.x) || !near(ha.row.y, hb.row.y)) return 'frozen column / row headers moved with the scroll';
			// A row under a frozen column header, and the sliding headers, never overlap the band.
			const under = await inEl(page, 'xlsx', (el, sr) => {
				const fv = sr.querySelector('.xg-freeze-v').getBoundingClientRect();
				return [...sr.querySelectorAll('.xg-hdr-col .xg-hd:not(.xg-hd-fz)')].some((h) => {
					const r = h.getBoundingClientRect();
					return r.x < fv.x && r.right > fv.x + 1 && sr.elementFromPoint(fv.x - 1, r.y + 2)?.classList.contains('xg-hd-fz') === false;
				});
			});
			if (under) return 'a scrolling column header shows through the frozen headers';
			// Back to the origin: scroll offsets are measured from the band, so the same cells return.
			await wheel(page, -400, -400, 1);
			await sleep(page, 600);
			if (!same(before.main, await cell(page, 9, 14))) return 'scrolling back did not restore the scrolling cell';
			return null;
		},
	},
	{
		id: 'xlsx.freeze-keyboard-navigation',
		// Catches: arrows or PageDown that scroll the frozen band away, an active cell left hidden under it, PageDown doing nothing,
		// and Ctrl+Home going to A1 inside the band instead of the first unfrozen cell.
		fn: async (page) => {
			await settled(page);
			await clickCell(page, 2, 3);
			await freezeMenu(page, 'Freeze Panes');
			const a1 = await cell(page, 0, 0), top = await cell(page, 5, 1);
			await clickCell(page, 4, 5);
			// Paced like held-key repeat: the loader reveals from the painted scroll, so a burst faster than a frame overshoots (also unfrozen).
			for (let i = 0; i < 40; i++) {
				await page.keyboard.press('ArrowDown');
				await sleep(page, 70);
			}
			await sleep(page, 500);
			if ((await selection(page)) !== 'E46') return `40 ArrowDown from E6 selected ${await selection(page)}, want E46`;
			const p1 = await pos(page);
			if (p1.scrollTop <= 0) return 'the grid did not scroll to follow the active cell';
			if (!same(a1, await cell(page, 0, 0))) return 'frozen A1 moved under keyboard navigation';
			if (!near((await cell(page, 5, 1)).y, top.y)) return 'a frozen-row cell moved vertically under keyboard navigation';
			const outline = await inEl(page, 'xlsx', (el, sr) => {
				const o = sr.querySelector('.xg-q-main .xg-outline:not([hidden])')?.getBoundingClientRect();
				const q = sr.querySelector('.xg-q-main').getBoundingClientRect();
				return o ? { top: o.top, bottom: o.bottom, qTop: q.top, qBottom: q.bottom } : null;
			});
			if (!outline || outline.top < outline.qTop - 1 || outline.bottom > outline.qBottom + 1) return `active cell not inside the scrolling pane: ${JSON.stringify(outline)}`;

			await page.keyboard.press('PageUp');
			await sleep(page, 500);
			const afterUp = await selection(page);
			const rowOf = (s) => parseInt(/\d+/.exec(s)[0], 10);
			if (!(rowOf(afterUp) < 46 - 5)) return `PageUp from E46 selected ${afterUp}`;
			await page.keyboard.press('PageDown');
			await sleep(page, 500);
			await page.keyboard.press('PageDown');
			await sleep(page, 500);
			const afterDown = await selection(page);
			if (!(rowOf(afterDown) > rowOf(afterUp) + 5)) return `PageDown twice from ${afterUp} selected ${afterDown}`;
			if (!same(a1, await cell(page, 0, 0))) return 'frozen A1 moved under PageDown';

			await page.keyboard.press('Control+Home');
			await sleep(page, 500);
			if ((await selection(page)) !== 'C4') return `Ctrl+Home selected ${await selection(page)}, want C4 (first unfrozen cell)`;
			const p2 = await pos(page);
			if (p2.scrollTop !== 0 || p2.scrollLeft !== 0) return `Ctrl+Home left the view at ${p2.scrollLeft},${p2.scrollTop}`;
			await page.keyboard.press('ArrowUp');
			await page.keyboard.press('ArrowLeft');
			await sleep(page, 300);
			if ((await selection(page)) !== 'B3') return `arrows into the band selected ${await selection(page)}, want B3`;
			if ((await pos(page)).scrollTop !== 0) return 'moving into the frozen band scrolled the grid';
			return null;
		},
	},
	{
		id: 'xlsx.freeze-selection-edit-resize-across-boundary',
		// Catches: a drag selection that stops at the frozen boundary, an editor opened over the wrong place for a frozen cell on a
		// scrolled sheet, typing in the band not saving, a frozen column that cannot be resized (or resizes the wrong column), and
		// hiding a frozen column leaving the freeze line behind.
		fn: async (page) => {
			await settled(page);
			await clickCell(page, 2, 3);
			await freezeMenu(page, 'Freeze Panes');
			await wheel(page, 192, 160, 1);
			await sleep(page, 600);
			const from = await cell(page, 0, 0), to = await cell(page, 9, 12);
			await page.mouse.move(from.x + 8, from.y + 8);
			await page.mouse.down();
			await page.mouse.move(to.x + 8, to.y + 8, { steps: 8 });
			await page.mouse.up();
			await sleep(page, 400);
			const sel = await selection(page);
			if (!/^A1:[J-K]1[2-3]$/.test(sel)) return `drag from frozen A1 across the boundary selected ${sel}, want A1:J13-ish`;

			const a2 = await cell(page, 0, 1);
			await page.mouse.click(a2.x + 8, a2.y + 8);
			await page.keyboard.type('frozen-hello');
			await sleep(page, 400);
			const box = await inEl(page, 'xlsx', (el, sr) => sr.querySelector('.xg-edit')?.getBoundingClientRect().toJSON() ?? null);
			if (!box || !near(box.x, a2.x, 2) || !near(box.y, a2.y, 2)) return `editor over a frozen cell at ${JSON.stringify(box)}, want the cell at ${a2.x},${a2.y}`;
			await page.keyboard.press('Enter');
			await sleep(page, 400);
			if (!(await savedContains(page, 'xlsx', 'frozen-hello'))) return 'text typed in a frozen cell was not saved';
			const p = paneOf(await savedSheet(page));
			if (!p || p.xSplit !== '2' || p.ySplit !== '3') return `pane after editing: ${JSON.stringify(p)}`;

			// Widen frozen column A by dragging its right border; the line and every column after it follow.
			const l0 = await lines(page), ha = await hdr(page, 'col', 0), hb = await hdr(page, 'col', 1), hy = ha.y + ha.height / 2;
			await page.mouse.move(ha.right - 2, hy);
			await sleep(page, 150);
			await page.mouse.down();
			await page.mouse.move(ha.right + 38, hy, { steps: 6 });
			await page.mouse.up();
			if (!(await until(page, async () => near((await lines(page)).v.x, l0.v.x + 40, 3)))) return `widening frozen column A by 40 moved the line to ${(await lines(page)).v.x}, want ${l0.v.x + 40}`;
			await clickCell(page, 9, 14); // the press on A's border selected it; B must be resized alone
			await sleep(page, 300);
			const hb2 = await hdr(page, 'col', 1);
			if (!near(hb2.x, hb.x + 40, 3)) return `column B moved ${hb.x} -> ${hb2.x}, want +40`;
			// Hide frozen column B by dragging its border to its left edge.
			await page.mouse.move(hb2.right - 2, hb2.y + hb2.height / 2);
			await sleep(page, 150);
			await page.mouse.down();
			await page.mouse.move(hb2.x - 20, hb2.y + hb2.height / 2, { steps: 8 });
			await page.mouse.up();
			if (!(await until(page, async () => { const h = await hdr(page, 'col', 1); return !h || h.width < 2; }))) return 'column B was not hidden';
			const ha3 = await hdr(page, 'col', 0), l1 = await lines(page);
			if (!l1.v || !near(l1.v.x + 1, ha3.right, 2.5)) return `freeze line at ${l1.v?.x} after hiding B, want right after A (${ha3.right})`;
			if (!(await savedContains(page, 'xlsx', 'hidden="1"'))) return 'hidden frozen column not saved';
			return null;
		},
	},
	{
		id: 'xlsx.freeze-file-opens-frozen-and-view-mode-honours-it',
		// Catches: a file saved with xSplit/ySplit/topLeftCell opening unfrozen (or frozen at the wrong row/column), the menu not
		// reading Unfreeze Panes for it, view mode ignoring the file's panes, and view mode offering to change them.
		fn: async (page, server, browser) => {
			await settled(page);
			await loadBytes(page, FROZEN_C4(), 'frozen.xlsx');
			if (!(await until(page, async () => (await lines(page)).v && (await lines(page)).h, 8000))) return 'a file with state="frozen" opened without a freeze line';
			await sleep(page, 400);
			const l = await lines(page), c3 = await hdr(page, 'col', 2), r4 = await hdr(page, 'row', 3);
			if (!near(l.v.x + 1, c3.x) || !near(l.h.y + 1, r4.y)) return `opened frozen at x=${l.v.x} y=${l.h.y}, want columns A:B and rows 1:3 (${c3.x}, ${r4.y})`;
			const a1 = await cell(page, 0, 0), top = await cell(page, 6, 1);
			await wheel(page, 192, 160, 1);
			await sleep(page, 700);
			if (!same(a1, await cell(page, 0, 0))) return 'a file opened frozen scrolled its frozen A1 away';
			if (!near((await cell(page, 6, 1)).x, top.x - 192)) return 'frozen row of an opened file did not follow horizontal scroll';
			if ((await menuItems(page))[0] !== 'Unfreeze Panes') return `opened-frozen menu starts with ${(await menuItems(page))[0]}`;
			await freezeMenu(page, 'Unfreeze Panes');
			if (paneOf(await savedSheet(page))) return 'Unfreeze Panes on an opened file left the pane in the save';

			const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
			const v = await ctx.newPage();
			try {
				await v.route('**/_fx/*', (r) => r.fulfill({ body: FROZEN_C4(), contentType: 'application/octet-stream' }));
				await v.goto(`${server.url}/xlsx-view.html?bare&src=${encodeURIComponent(`${server.url}/_fx/frozen.xlsx`)}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
				await v.waitForFunction(() => !!document.querySelector('nitro-xlsx')?.shadowRoot?.querySelector('.xg-c'), null, { timeout: 60_000 });
				if (!(await until(v, async () => (await lines(v)).v && (await lines(v)).h, 20_000))) return 'view mode did not draw the file\'s freeze lines';
				await sleep(v, 600);
				const va = await cell(v, 0, 0);
				await v.mouse.move(600, 400);
				await v.mouse.wheel(192, 160);
				await sleep(v, 700);
				if (!same(va, await cell(v, 0, 0))) return 'view mode scrolled the frozen corner away';
				if (await v.getByRole('button', { name: /Freeze|Unfreeze/ }).count()) return 'view mode offers a Freeze Panes control';
			} finally {
				await ctx.close();
			}
			return null;
		},
	},
	{
		id: 'xlsx.freeze-save-and-reopen',
		// Catches: a saved pane Excel would repair or read differently (wrong xSplit/ySplit/topLeftCell/activePane, no state="frozen",
		// selection not tied to the pane), a reopened save that is not frozen at the same place, and a second save that drifts.
		fn: async (page) => {
			await settled(page);
			await clickCell(page, 1, 2);
			await freezeMenu(page, 'Freeze Panes');
			const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
			const bytes = Buffer.from(arr);
			const xml = zipEntries(bytes)['xl/worksheets/sheet1.xml']().toString('utf8');
			const p = paneOf(xml);
			if (!p || p.xSplit !== '1' || p.ySplit !== '2' || p.topLeftCell !== 'B3' || p.activePane !== 'bottomRight' || p.state !== 'frozen') return `saved pane ${JSON.stringify(p)}`;
			if (!/<selection[^>]*pane="bottomRight"/.test(xml)) return 'saved selection is not tied to the active pane';
			const l0 = await lines(page);
			await loadBytes(page, bytes, 'saved.xlsx');
			if (!(await until(page, async () => (await lines(page)).v && (await lines(page)).h, 8000))) return 'the saved file reopened without its freeze';
			await sleep(page, 400);
			const l1 = await lines(page);
			if (!near(l1.v.x, l0.v.x, 1) || !near(l1.h.y, l0.h.y, 1)) return `reopened freeze at ${l1.v.x},${l1.h.y}, was ${l0.v.x},${l0.h.y}`;
			if (JSON.stringify(paneOf(await savedSheet(page))) !== JSON.stringify(p)) return `second save pane ${JSON.stringify(paneOf(await savedSheet(page)))} differs from ${JSON.stringify(p)}`;
			return null;
		},
	},
	{
		id: 'xlsx.freeze-large-fixture-fast-scroll',
		// Catches: a frozen band that drifts or lags during a fast scroll of the 100k-cell workbook, blank tiles (rows or columns with
		// no cells) in the scrolling pane or under the band, and frozen painting making scrolling slower than the unfrozen grid.
		fn: async (page) => {
			await settled(page);
			await loadBytes(page, readFileSync(LARGE), 'cells_100k_c.xlsx');
			if (!(await until(page, async () => (await hdr(page, 'col', 6)) && (await cell(page, 3, 5)), 30_000))) return 'the 100k workbook did not paint';
			await sleep(page, 600);
			const run = async (frozen) => {
				await page.evaluate(() => {
					const sr = document.querySelector('nitro-xlsx').shadowRoot;
					const w = (window.__fz = { frames: 0, blank: 0, drift: 0, maxGap: 0 });
					let last = performance.now();
					const spot = () => {
						const root = sr.querySelector('.xg-q-main')?.getBoundingClientRect();
						const hc = sr.querySelector('.xg-hdr-col .xg-hd[data-index="0"]')?.getBoundingClientRect();
						const hr = sr.querySelector('.xg-hdr-row .xg-hd[data-index="0"]')?.getBoundingClientRect();
						return { root, hc, hr };
					};
					const base = spot();
					const tick = () => {
						const now = performance.now();
						w.maxGap = Math.max(w.maxGap, now - last);
						last = now;
						const s = spot();
						w.frames++;
						if (s.root && base.root) {
							// Four spread points over the filled columns of the scrolling pane must each land on a painted cell.
							for (const [fx, fy] of [[0.1, 0.1], [0.4, 0.1], [0.1, 0.9], [0.4, 0.9]]) {
								const hit = sr.elementsFromPoint(s.root.x + s.root.width * fx, s.root.y + s.root.height * fy);
								if (!hit.some((n) => n.classList.contains('xg-c'))) w.blank++;
							}
						}
						if (base.hc && s.hc && (Math.abs(s.hc.x - base.hc.x) > 0.6 || Math.abs(s.hr.y - base.hr.y) > 0.6)) w.drift++;
						if (window.__fzRun) requestAnimationFrame(tick);
					};
					window.__fzRun = true;
					requestAnimationFrame(tick);
				});
				const t0 = Date.now();
				await page.mouse.move(700, 480);
				for (let i = 0; i < 140; i++) await page.mouse.wheel(i % 20 === 0 ? 40 : 0, 300);
				const gotThere = await until(page, async () => (await pos(page)).scrollTop >= 41000, 15_000);
				const ms = Date.now() - t0;
				await sleep(page, 600);
				const out = await page.evaluate(() => { window.__fzRun = false; return window.__fz; });
				const end = await pos(page);
				// At rest every quadrant is full of cells, and the frozen row / column show the first row / column.
				out.rest = await inEl(page, 'xlsx', (el, sr) => {
					const n = (q) => sr.querySelectorAll(`.xg-q-${q} .xg-c`).length;
					const txt = (q) => [...sr.querySelectorAll(`.xg-q-${q} .xg-c`)].map((e) => e.textContent);
					return { main: n('main'), top: n('top'), left: n('left'), corner: n('corner'), topText: txt('top').slice(0, 2), cornerText: txt('corner').slice(0, 2) };
				});
				await wheel(page, -100000, -1000000, 1);
				await sleep(page, 1200);
				return { ...out, ms, ok: !!gotThere, end: end.scrollTop };
			};
			const open = await run(false);
			await clickCell(page, 2, 2); // C3: the file merges A1:B2, so the band holds a merged cell
			await freezeMenu(page, 'Freeze Panes');
			if (!(await until(page, async () => (await lines(page)).h && (await lines(page)).v))) return 'no freeze on the 100k workbook';
			await sleep(page, 800);
			const fz = await run(true);
			const corner = await cell(page, 0, 0);
			if (!fz.ok) return `fast scroll reached only ${fz.end}px frozen (unfrozen ${open.end}px)`;
			if (fz.drift) return `frozen headers drifted on ${fz.drift} of ${fz.frames} frames during the fast scroll`;
			if (fz.blank > open.blank) return `blank tiles in ${fz.blank} sampled points frozen vs ${open.blank} unfrozen`;
			if (!corner) return 'frozen corner cell blank after the fast scroll back';
			const r = fz.rest;
			if (!r.main || !r.top || !r.left || !r.corner) return `a quadrant is empty at the bottom of the 100k sheet: ${JSON.stringify(r)}`;
			// After settling at the bottom the frozen row and column still agree with the pane next to them.
			console.log(`    large fixture: unfrozen ${open.ms}ms/${open.frames} frames (blank ${open.blank}, max frame gap ${Math.round(open.maxGap)}ms); frozen ${fz.ms}ms/${fz.frames} frames (blank ${fz.blank}, drift ${fz.drift}, max frame gap ${Math.round(fz.maxGap)}ms)`);
			if (fz.ms > open.ms * 1.5 + 400) return `frozen fast scroll took ${fz.ms}ms vs ${open.ms}ms unfrozen`;
			return null;
		},
	},
];

export async function runXlsxFreezeChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
			try {
				for (const c of CHECKS.filter((k) => !process.env.FREEZE_ONLY || k.id.includes(process.env.FREEZE_ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page, server, browser);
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
	const summary = `xlsx freeze panes: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFreezeChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
