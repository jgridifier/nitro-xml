// SPDX-License-Identifier: MIT
/**
 * Excel editor interaction gate (run from tests/selection/run.mjs, so it rides the `selection-parity` job).
 * Real mouse, keyboard and ribbon-button events against the full xlsx demo. Each check names the bug it catches.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { readFileSync } from 'node:fs';
import { openDemo, inEl, uiState, zipEntries, savedContains, dirtyText, clipPng } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const sleep = (page, ms) => page.waitForTimeout(ms);
const geom = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const m = (s, a, b) => [...sr.querySelectorAll(s)].map((e) => { const r = e.getBoundingClientRect(); return [r[a], r[b]]; });
		return { cols: m('.xg-hdr-col .xg-hd', 'x', 'width'), rows: m('.xg-hdr-row .xg-hd', 'y', 'height') };
	});
const at = (g, c, r) => ({ x: g.cols[c][0] + g.cols[c][1] / 2, y: g.rows[r][0] + g.rows[r][1] / 2 });
const selection = async (page) => (await uiState(page, 'xlsx')).selection;
const nameBox = (page) =>
	inEl(page, 'xlsx', (el, sr) => sr.querySelector('.xfb-name')?.value?.trim() ?? '');
const activeBox = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const a = sr.querySelector('.xg-outline:not([hidden])');
		if (!a) return null;
		const r = a.getBoundingClientRect();
		return { x: r.x, y: r.y, w: r.width, h: r.height };
	});
/** Box of the selection outline the user sees: the overlay's while a press is live (the engine's is display:none then, a zero rect), else the engine's. */
const visibleOutline = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		for (const q of ['.nx-sel-outline', '.xg-outline:not([hidden])']) {
			for (const a of sr.querySelectorAll(q)) {
				const r = a.getBoundingClientRect();
				if (r.width && r.height) return { x: r.x, y: r.y, w: r.width, h: r.height };
			}
		}
		return null;
	});
/** Value of cell D7 in the saved workbook (any worksheet part), or null if absent. */
const savedD7 = async (page) => {
	const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
	const z = zipEntries(Buffer.from(arr));
	for (const [name, get] of Object.entries(z)) {
		if (!/^xl\/worksheets\/[^/]+\.xml$/.test(name)) continue;
		const m = /<c r="D7"[^>]*>(?:<v>([^<]*)<\/v>|<is><t>([^<]*)<\/t><\/is>)/.exec(get().toString('utf8'));
		if (m) return m[1] ?? m[2] ?? null;
	}
	return null;
};
const text = (page, p) =>
	inEl(page, 'xlsx', (el, sr, q) => sr.elementsFromPoint(q.x, q.y).filter((e) => e.classList.contains('xg-c') || e.classList.contains('xg-tx')).map((e) => e.textContent).join('|'), p);
const until = async (page, fn, ms = 3000) => {
	let v;
	for (let t = 0; t < ms; t += 100) {
		v = await fn();
		if (v) return v;
		await sleep(page, 100);
	}
	return v;
};

/** Text of the in-cell editor(s), '' while no cell is being edited. */
const editorText = (page) => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'));
/**
 * Resolves once the in-cell editor shows `want`: the engine has processed the double-click's F2 and loaded the
 * cell's existing text. The loader sends F2 to the worker asynchronously, so a key typed right after
 * dblclick() can otherwise reach the engine first and start a replace-edit.
 */
const waitEditing = (page, want) => until(page, async () => (await editorText(page)) === want, 5000);

/** Opt-in event trace for the double-click checks: raw pointer/mouse events, the editor mounting, focus moves, and the loader's own steps (window.__nxTrace). */
const traceOn = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		window.__nxTraceOn = true;
		window.__nxTrace = [];
		if (window.__nxTraceInstalled) return;
		window.__nxTraceInstalled = true;
		const t = (k, d) => window.__nxTrace.push({ k, t: Math.round(performance.now()), nm: sr.querySelector('.xfb-name')?.value?.trim() ?? '', ...d });
		const desc = (n) => (n && n.tagName ? `${n.tagName.toLowerCase()}.${String(n.className || '').split(' ').join('.')}` : String(n));
		for (const type of ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click', 'dblclick']) {
			const f = (e) => t(`dom.${type}`, { detail: e.detail, pt: e.pointerType, b: e.button, tg: desc(e.composedPath()[0]) });
			sr.addEventListener(type, f, true);
		}
		for (const type of ['focusin', 'focusout']) sr.addEventListener(type, (e) => t(`dom.${type}`, { tg: desc(e.composedPath()[0]) }), true);
		let n = 0;
		new MutationObserver(() => { const m = sr.querySelectorAll('.xg-edit').length; if (m !== n) { n = m; t('dom.edit', { editors: m }); } }).observe(sr, { childList: true, subtree: true });
	});
const traceDump = async (page) => {
	const tr = await page.evaluate(() => window.__nxTrace || []);
	const focus = await inEl(page, 'xlsx', (el, sr) => { const a = sr.activeElement; return a ? `${a.tagName.toLowerCase()}.${String(a.className || '').split(' ').join('.')}` : 'none'; });
	return ` focus=${focus} trace=` + tr.slice(0, 80).map((e) => { const { k, t, ...r } = e; return `${t} ${k} ${JSON.stringify(r)}`; }).join(' | ');
};
/** Why a double-click did not open the editor on the clicked cell: the engine's selection and what the editor holds instead. */
const dblclickWhy = async (page, label, want) => {
	const trace = await traceDump(page);
	const shown = await editorText(page);
	const sel = await selection(page);
	return `double-click did not open the in-cell editor on "${label}": editor shows "${shown}" (want "${want}"), engine selection ${sel}, ` +
		(shown === '' ? 'no editor is open' : 'the editor opened on a different cell than the one double-clicked') + trace;
};
/** The first keystroke mounts the formula bar and shifts the grid; prime it, then return the settled geometry. */
async function settledGrid(page) {
	const g0 = await untilGeom(page, 13, 11);
	if (!g0) throw new Error(`grid painted fewer than 13 columns x 11 rows of header cells (${JSON.stringify(await geomSize(page))})`);
	const p = at(g0, 12, 10);
	await page.mouse.click(p.x, p.y);
	await page.keyboard.press('ArrowDown');
	let last = null, same = 0;
	for (let i = 0; i < 40 && same < 4; i++) {
		await sleep(page, 150);
		const y = (await geom(page)).rows[0]?.[0];
		same = last === y ? same + 1 : 0;
		last = y;
	}
	const g = await untilGeom(page, 13, 11);
	if (!g) throw new Error(`grid shrank below 13 columns x 11 rows after settling (${JSON.stringify(await geomSize(page))})`);
	return g;
}
/** Painted gridline lines and column/row heading cells in the grid. */
const counts = (page) =>
	inEl(page, 'xlsx', (el, sr) => ({ gl: sr.querySelectorAll('.xg-gl').length, hd: sr.querySelectorAll('.xg-hdr-col .xg-hd, .xg-hdr-row .xg-hd').length }));
/** True once the grid paints enough header cells to click around (a reloaded document paints late). */
const gridReady = async (page) => { const g = await geom(page); return g.cols.length > 12 && g.rows.length > 10; };
const geomSize = async (page) => { const g = await geom(page); return { cols: g.cols.length, rows: g.rows.length }; };
/**
 * Waits until one geom() read has at least `minCols` x `minRows` header cells and returns THAT read (null on timeout).
 * Clicking with `at(g, c, r)` needs col c and row r in the very geometry it indexes, so never re-measure after the wait:
 * the grid repaints after a heading, gridline or zoom toggle and a second read can be smaller than the first.
 */
const untilGeom = (page, minCols, minRows) =>
	until(page, async () => { const g = await geom(page); return g.cols.length >= minCols && g.rows.length >= minRows ? g : null; });
/** Selects cols c0..c1 x rows r0..r1 by dragging, like a user. */
async function dragSelect(page, g, [c0, r0], [c1, r1]) {
	const a = at(g, c0, r0), b = at(g, c1, r1);
	await page.mouse.move(a.x, a.y);
	await page.mouse.down();
	await page.mouse.move(b.x, b.y, { steps: 6 });
	await page.mouse.up();
	await sleep(page, 200);
}
/** Home > Borders caret, then a menu entry by name. */
async function pickBorder(page, name) {
	await page.getByTestId('ribbon-command-borders-menu').click();
	await page.getByRole('menuitem', { name, exact: true }).click();
	await sleep(page, 300);
}
/** The saved `<border>` element behind a cell (cell -> cellXfs xf -> borderId -> borders), '' when the cell has no style. */
async function savedBorder(page, ref) {
	const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
	const z = zipEntries(Buffer.from(arr));
	const styles = z['xl/styles.xml']().toString('utf8');
	const sheet = Object.entries(z).find(([n]) => /^xl\/worksheets\/sheet1\.xml$/.test(n))[1]().toString('utf8');
	const m = new RegExp(`<c r="${ref}"[^>]*?\\bs="(\\d+)"`).exec(sheet);
	if (!m) return '';
	const xfs = /<cellXfs[^>]*>([\s\S]*?)<\/cellXfs>/.exec(styles)[1].match(/<xf\b[^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g);
	const bid = /borderId="(\d+)"/.exec(xfs[Number(m[1])])?.[1];
	const borders = /<borders[^>]*>([\s\S]*?)<\/borders>/.exec(styles)[1].match(/<border\b[^>]*?(?:\/>|>[\s\S]*?<\/border>)/g);
	return bid === undefined ? '' : borders[Number(bid)];
}
/** Sides of a saved `<border>` that carry a line: e.g. "left top". */
const lines = (xml) => ['left', 'right', 'top', 'bottom'].filter((k) => new RegExp(`<${k}\\b[^>]*style="`).test(xml)).join(' ');
const SHOTS = process.env.BORDER_SHOTS || '';
const shot = async (page, name) => {
	if (!SHOTS) return false;
	await sleep(page, 700);
	await page.mouse.click(900, 650);
	await sleep(page, 300);
	await page.screenshot({ path: join(SHOTS, name) });
	return true;
};
/**
 * An entry of Home > Cells > Insert or Delete (`menu` "insert" | "delete"): the dropdown arrow, then the item, as a person does
 * now that the four sheet row / column buttons live in those menus. A folded group opens its chip first.
 */
const cellsMenuItem = (page, menu, id) => ({
	click: async () => {
		const arrow = page.getByTestId(`ribbon-command-${menu}-options`).locator('visible=true');
		if (!(await arrow.count())) {
			const chip = page.locator('.ox .rbn .rg').filter({ has: page.getByTestId(`ribbon-command-${menu}-options`) }).locator('.rgc');
			await chip.first().click();
		}
		await arrow.click({ timeout: 15_000 });
		await page.locator('.dm:not([hidden])').getByTestId(`ribbon-command-${id}`).click({ timeout: 15_000 });
	},
});
/** A ribbon button by accessible name. When its group is folded into a dropdown chip (narrow window) the click opens the chip first, as a person would. */
const ribbon = (page, name) => {
	const target = page.getByRole('button', { name, exact: true }).first();
	const chip = page.locator('.ox .rbn .rg').filter({ has: page.getByRole('button', { name, exact: true, includeHidden: true }) }).locator('.rgc');
	return {
		click: async () => {
			try {
				if (!(await target.isVisible()) && (await chip.first().isVisible())) await chip.first().click();
				await target.click({ timeout: 15_000 });
			} catch (e) {
				// Diagnostics only: say where every Home group sits and what the target looked like, so a CI-only failure explains itself.
				const state = await page.evaluate((label) => {
					const box = (el) => {
						const r = el.getBoundingClientRect();
						return { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) };
					};
					const btn = [...document.querySelectorAll('.ox button')].find((b) => b.getAttribute('aria-label') === label);
					const g = btn?.closest('.rg');
					const body = document.querySelector('.ox .rbn');
					const at = btn && document.elementFromPoint(btn.getBoundingClientRect().x + 3, btn.getBoundingClientRect().y + 3);
					return {
						viewport: [innerWidth, innerHeight],
						rbn: body && { clientWidth: body.clientWidth, scrollWidth: body.scrollWidth },
						groups: [...document.querySelectorAll('.ox .rbn .rg')].map((x) => ({ name: x.getAttribute('aria-label'), lvl: x.dataset.lvl || '0', open: x.hasAttribute('data-open'), chipVisible: !!x.querySelector('.rgc')?.offsetParent, hidden: x.hidden })),
						target: btn && { box: box(btn), visible: !!btn.offsetParent, disabled: btn.disabled, hiddenAttr: btn.hidden, group: g?.getAttribute('aria-label'), hitTest: at ? `${at.localName}.${at.className}` : null },
					};
				}, name).catch((x) => ({ evaluateFailed: String(x) }));
				throw new Error(`ribbon click "${name}" failed: ${String(e.message).split('\n')[0]}; state ${JSON.stringify(state)}`);
			}
		},
	};
};

const CHECKS = [
	{
		id: 'xlsx.ribbon-borders-all-outside-none-undo',
		// Catches: the Home > Borders menu missing or dead, Outside Borders drawing the inner grid, All Borders only touching the active cell,
		// No Border leaving lines behind, a border that never reaches styles.xml (borders + cellXfs), or one Undo not reverting a whole preset.
		fn: async (page) => {
			const g = await settledGrid(page);
			await dragSelect(page, g, [1, 11], [3, 13]); // B12:D14 (below the sample's colour-scale block)
			if ((await selection(page)) !== 'B12:D14') return `selection ${await selection(page)}, want B12:D14`;
			await pickBorder(page, 'All Borders');
			if (await shot(page, '01-all-borders.png')) await dragSelect(page, g, [1, 11], [3, 13]);
			for (const ref of ['B12', 'C13', 'D14']) {
				const got = lines(await savedBorder(page, ref));
				if (got !== 'left right top bottom') return `All Borders: saved ${ref} has lines "${got}", want all four`;
			}
			if (await savedBorder(page, 'E12') !== '' && lines(await savedBorder(page, 'E12'))) return 'All Borders leaked outside the selection (E12)';
			await ribbon(page, 'Undo').click();
			await sleep(page, 300);
			if (lines(await savedBorder(page, 'C13')) || lines(await savedBorder(page, 'B12'))) return 'one Undo should remove every border All Borders drew';
			await pickBorder(page, 'Outside Borders');
			if (await shot(page, '02-outside-borders.png')) await dragSelect(page, g, [1, 11], [3, 13]);
			const want = { B12: 'left top', C12: 'top', D12: 'right top', B13: 'left', C13: '', D13: 'right', B14: 'left bottom', C14: 'bottom', D14: 'right bottom' };
			for (const [ref, w] of Object.entries(want)) {
				const got = lines(await savedBorder(page, ref));
				if (got !== w) return `Outside Borders: saved ${ref} has lines "${got}", want "${w}"`;
			}
			await pickBorder(page, 'All Borders');
			await pickBorder(page, 'No Border');
			if (await shot(page, '03-no-border.png')) await dragSelect(page, g, [1, 11], [3, 13]);
			for (const ref of Object.keys(want)) {
				const got = lines(await savedBorder(page, ref));
				if (got) return `No Border: saved ${ref} still has lines "${got}"`;
			}
			await ribbon(page, 'Undo').click();
			await sleep(page, 300);
			if (lines(await savedBorder(page, 'C13')) !== 'left right top bottom') return 'Undo of No Border should bring the All Borders grid back';
			return null;
		},
	},
	{
		id: 'xlsx.click-then-type-lands-in-clicked-cell',
		// Catches: keys typed right after a click being applied before the press's selection reached the worker, so the value lands in the PREVIOUS cell (silent wrong data).
		fn: async (page) => {
			const g = await settledGrid(page);
			const cells = [[1, 2, '111'], [2, 3, '222'], [3, 4, '333'], [1, 5, '444'], [2, 6, '555'], [3, 2, '666']];
			const snap = async () => { const o = {}; for (let r = 1; r <= 8; r++) for (let c = 0; c <= 4; c++) o[`${c},${r}`] = await text(page, at(g, c, r)); return o; };
			const before = await snap();
			for (const [c, r, v] of cells) {
				const p = at(g, c, r);
				await page.mouse.click(p.x, p.y);
				await page.keyboard.type(v); // no wait: a user types straight after the click
				await page.keyboard.press('Enter');
			}
			const want = { ...before };
			for (const [c, r, v] of cells) want[`${c},${r}`] = v;
			let got;
			await until(page, async () => { got = await snap(); return Object.keys(want).every((k) => got[k] === want[k]); }, 8000);
			const bad = Object.keys(want).filter((k) => got[k] !== want[k]).map((k) => `col${k.split(',')[0]}/row${k.split(',')[1]}="${got[k]}" want "${want[k]}"`);
			return bad.length ? `typed values landed in the wrong cell: ${bad.join('; ')}` : null;
		},
	},
	{
		id: 'xlsx.autosum-alt-equals-and-menu',
		// Catches: Alt+= and the AutoSum menu doing nothing, summing past a blank, or needing two undos (issue #613).
		fn: async (page) => {
			const g = await settledGrid(page);
			const click = async (c, r) => { const p = at(g, c, r); await page.mouse.click(p.x, p.y); };
			const put = async (c, r, v) => {
				await click(c, r);
				await page.keyboard.type(v);
				await page.keyboard.press('Enter');
				// State wait: the commit must have landed before the next cell is touched (WebKit once summed unsettled cells).
				if (!(await until(page, async () => (await text(page, at(g, c, r))) === v))) throw new Error(`typing "${v}" into row ${r + 1} never committed: shows "${await text(page, at(g, c, r))}"`);
			};
			const column = async () => { const o = []; for (let r = 1; r <= 6; r++) o.push(`B${r + 1}=${await text(page, at(g, 1, r))}`); return `${o.join(' ')} sel=${await selection(page)}`; };
			// Column B (overwritten): 5, text stops the run, then 10, 20, 30.
			await put(1, 1, '5'); await put(1, 2, 'stop');
			await put(1, 3, '10'); await put(1, 4, '20'); await put(1, 5, '30');
			await click(1, 6);
			await page.keyboard.press('Alt+=');
				// Excel opens the formula for editing and Enter commits it (xlsx-formula-entry.mjs covers the editing state).
				await page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit'), null, { timeout: 15_000, polling: 'raf' });
				await page.keyboard.press('Enter');
			const sum = at(g, 1, 6);
			if (!(await until(page, async () => (await text(page, sum)).includes('60')))) return `Alt+= gave "${await text(page, sum)}", want 60 (SUM(B4:B6), stopping at the blank); ${await column()}`;
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => !(await text(page, sum)).includes('60')))) return 'one Ctrl+Z did not remove the AutoSum total';
			await click(1, 6);
			await ribbon(page, 'AutoSum').click();
			await page.getByRole('menuitem', { name: 'Average', exact: true }).click();
				await page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-edit'), null, { timeout: 15_000, polling: 'raf' });
				await page.keyboard.press('Enter');
			if (!(await until(page, async () => (await text(page, sum)).includes('20')))) return `AutoSum > Average gave "${await text(page, sum)}", want 20`;
			return null;
		},
	},
	{
		id: 'xlsx.cells-shift-dialog-arrows-move-the-radio-not-the-sheet',
		// Catches: the Insert Cells dialog losing its data-nx-ui guard, so ArrowDown moves the sheet selection instead of the checked radio.
		fn: async (page) => {
			const g = await settledGrid(page);
			await dragSelect(page, g, [3, 12], [4, 13]); // D13:E14, a block (not whole rows or columns), so Insert asks
			const before = await selection(page);
			await page.keyboard.press('Control+Shift+Equal');
			const dlg = page.getByTestId('cells-shift-dialog');
			await dlg.waitFor({ state: 'visible', timeout: 15000 });
			const focused = await until(page, () => inEl(page, 'xlsx', (el, sr) => sr.activeElement?.dataset?.testid ?? ''));
			if (focused !== 'cells-shift-right') return `focus on "${focused}" when the dialog opened, want the checked radio cells-shift-right`;
			await page.keyboard.press('ArrowDown');
			const checked = await until(page, () => inEl(page, 'xlsx', (el, sr) => sr.querySelector('.nx-cs-dlg input:checked')?.dataset?.testid ?? ''));
			if (checked !== 'cells-shift-down') return `after ArrowDown the checked radio is "${checked}", want cells-shift-down`;
			await sleep(page, 200);
			const after = await selection(page);
			if (after !== before) return `ArrowDown moved the sheet selection from ${before} to ${after} while the dialog was open`;
			await page.keyboard.press('Escape');
			await dlg.waitFor({ state: 'detached', timeout: 15000 });
			return null;
		},
	},
	{
		id: 'xlsx.kit-dialog-arrows-move-the-field-not-the-sheet',
		// Catches: arrow keys in a dialog built with openDialog (Go To's reference box) moving the sheet selection, because the viewer's key handler does not skip the dialog's own UI.
		fn: async (page) => {
			const g = await settledGrid(page);
			const d = at(g, 3, 12);
			await page.mouse.click(d.x, d.y);
			const before = await selection(page);
			await page.keyboard.press('Control+g');
			await page.getByTestId('goto-ref').waitFor({ state: 'visible', timeout: 15000 });
			await page.getByTestId('goto-ref').focus();
			await page.keyboard.press('ArrowLeft');
			await sleep(page, 200);
			const after = await selection(page);
			if (after !== before) return `ArrowLeft in Go To moved the sheet selection from ${before} to ${after}`;
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.ribbon-insert-delete-rows-columns',
		// Catches: Insert/Delete rows and columns missing from the Excel ribbon (or dead), or acting on one line when several are selected.
		fn: async (page) => {
			const g = await settledGrid(page);
			const a3 = at(g, 0, 2), a4 = at(g, 0, 3), a5 = at(g, 0, 4), c3 = at(g, 2, 2), d3 = at(g, 3, 2);
			const [t3, t4] = [await text(page, a3), await text(page, a4)];
			if (!t3 || !t4 || t3 === t4) return `fixture cells not distinct: "${t3}" "${t4}"`;
			// Select A3:A4 (two rows), insert -> two blank rows, old A3 lands on A5.
			await page.mouse.move(a3.x, a3.y);
			await page.mouse.down();
			await page.mouse.move(a4.x, a4.y, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 200);
			await cellsMenuItem(page, 'insert', 'cells.insert-rows').click();
			if (!(await until(page, async () => (await text(page, a5)) === t3))) return `after Insert rows A5="${await text(page, a5)}", want "${t3}"`;
			if (await text(page, a3)) return `A3 not blank after inserting two rows: "${await text(page, a3)}"`;
			await cellsMenuItem(page, 'delete', 'cells.delete-rows').click();
			if (!(await until(page, async () => (await text(page, a3)) === t3))) return `after Delete rows A3="${await text(page, a3)}", want "${t3}"`;
			// Columns: select C3:D3, insert two columns, old C3 lands in E3.
			const e3 = at(g, 4, 2);
			const [tc, td] = [await text(page, c3), await text(page, d3)];
			await page.mouse.move(c3.x, c3.y);
			await page.mouse.down();
			await page.mouse.move(d3.x, d3.y, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 200);
			await cellsMenuItem(page, 'insert', 'cells.insert-columns').click();
			if (!(await until(page, async () => (await text(page, e3)) === tc))) return `after Insert columns E3="${await text(page, e3)}", want "${tc}"`;
			await cellsMenuItem(page, 'delete', 'cells.delete-columns').click();
			if (!(await until(page, async () => (await text(page, c3)) === tc && (await text(page, d3)) === td))) return `after Delete columns C3="${await text(page, c3)}" D3="${await text(page, d3)}", want "${tc}" "${td}"`;
			return null;
		},
	},
	{
		id: 'xlsx.conditional-format-presets',
		// Catches: Home > Conditional Formatting being a dead stub (menu never opens, or a preset paints nothing),
		// one rule needing several Undos, or Clear Rules from Entire Sheet leaving bars/icons behind.
		fn: async (page) => {
			const g = await settledGrid(page);
			const count = (sel) => inEl(page, 'xlsx', (el, sr, s) => sr.querySelectorAll(s).length, sel);
			// The menu is Excel's: each preset sits under its submenu (Data Bars, Icon Sets, Clear Rules).
			const sub = { 'Data Bar: Blue': 'Data Bars', 'Icon Set: 3 Arrows': 'Icon Sets', 'Clear Rules from Entire Sheet': 'Clear Rules' };
			const pick = async (name) => {
				await page.locator('button[aria-haspopup="menu"][aria-label^="Conditional Formatting"]').click();
				if (sub[name]) await page.getByRole('menuitem', { name: sub[name], exact: true }).click();
				await page.getByRole('menuitem', { name, exact: true }).click();
			};
			// Select a block of numbers (columns B..C, rows 3..9).
			const a = at(g, 1, 2), b = at(g, 2, 8);
			await page.mouse.move(a.x, a.y);
			await page.mouse.down();
			await page.mouse.move(b.x, b.y, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 200);
			await pick('Clear Rules from Entire Sheet');
			await sleep(page, 300);
			const [bars0, icons0] = [await count('.xg-db'), await count('.xg-ic')];
			if (bars0 || icons0) return `Clear Rules from Entire Sheet left ${bars0} bars and ${icons0} icons`;
			await pick('Data Bar: Blue');
			if (!(await until(page, async () => (await count('.xg-db')) > 0))) return 'Blue Data Bar painted no bars on the selection';
			await pick('Icon Set: 3 Arrows');
			if (!(await until(page, async () => (await count('.xg-ic')) > 0))) return '3 Arrows painted no icons on the selection';
			await ribbon(page, 'Undo').click();
			if (!(await until(page, async () => (await count('.xg-ic')) === 0))) return 'one Undo did not remove the icon set';
			if ((await count('.xg-db')) === 0) return 'Undo removed the data bar as well as the icon set';
			await pick('Clear Rules from Entire Sheet');
			if (!(await until(page, async () => (await count('.xg-db')) === 0))) return 'Clear Rules from Entire Sheet left data bars';
			return null;
		},
	},
	{
		id: 'xlsx.conditional-format-highlight-rules',
		// Catches: a Highlight Cells rule that never asks for its value (or applies with none), paints nothing, needs
		// several Undos, saves anything but a standard cellIs/containsText cfRule, or New Rule... being a dead stub.
		fn: async (page) => {
			const g = await settledGrid(page);
			// Light Red Fill (FFC7CE) painted on grid cells.
			const hot = () =>
				inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-c')].filter((c) => getComputedStyle(c).backgroundColor === 'rgb(255, 199, 206)').length);
			const sub = { 'Greater Than…': 'Highlight Cells Rules', 'Between…': 'Highlight Cells Rules', 'Clear Rules from Entire Sheet': 'Clear Rules' };
			const pick = async (name) => {
				await page.locator('button[aria-haspopup="menu"][aria-label^="Conditional Formatting"]').click();
				if (sub[name]) await page.getByRole('menuitem', { name: sub[name], exact: true }).click();
				await page.getByRole('menuitem', { name, exact: true }).click();
			};
			const dialog = page.getByTestId('cf-dialog');
			const a = at(g, 1, 2), b = at(g, 2, 8);
			await page.mouse.move(a.x, a.y);
			await page.mouse.down();
			await page.mouse.move(b.x, b.y, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 200);
			await pick('Clear Rules from Entire Sheet');
			await sleep(page, 300);
			if (await hot()) return 'Clear Rules from Entire Sheet left highlighted cells';
			// Greater Than: the value is prompted; OK stays disabled until one is typed; Escape applies nothing.
			await pick('Greater Than…');
			if (!(await dialog.isVisible())) return 'Greater Than… opened no value dialog';
			if (!(await page.getByTestId('cf-ok').isDisabled())) return 'OK enabled with no value typed';
			await page.keyboard.press('Escape');
			if (await dialog.count()) return 'Escape left the dialog open';
			if (await hot()) return 'cancelled dialog still applied a rule';
			await pick('Greater Than…');
			await page.getByTestId('cf-value').fill('-1000000000');
			await page.getByTestId('cf-ok').click();
			if (!(await until(page, async () => (await hot()) > 0))) return 'Greater Than painted no highlighted cells';
			const n = await hot();
			await ribbon(page, 'Undo').click();
			if (!(await until(page, async () => (await hot()) === 0))) return `one Undo left ${await hot()} of ${n} highlighted cells`;
			await ribbon(page, 'Redo').click();
			if (!(await until(page, async () => (await hot()) === n))) return 'Redo did not bring the rule back';
			// Between takes two values.
			await pick('Between…');
			if (!(await page.getByTestId('cf-value2').isVisible())) return 'Between… shows no second value';
			await page.getByTestId('cf-value').fill('-1000000000');
			await page.getByTestId('cf-value2').fill('1000000000');
			await page.getByTestId('cf-ok').click();
			await until(page, async () => (await savedContains(page, 'xlsx', 'operator="between"')));
			if (!(await savedContains(page, 'xlsx', 'operator="greaterThan"'))) return 'saved file has no standard cellIs greaterThan rule';
			if (!(await savedContains(page, 'xlsx', '<formula>-1000000000</formula>'))) return 'saved cellIs formula is not the typed value';
			if (!(await savedContains(page, 'xlsx', 'operator="between"'))) return 'saved file has no between rule';
			// New Rule...: pick Specific text, saved as containsText.
			await pick('New Rule…');
			await page.getByTestId('cf-type').selectOption('text');
			await page.getByTestId('cf-text').fill('e');
			await page.getByTestId('cf-ok').click();
			await until(page, async () => (await savedContains(page, 'xlsx', 'type="containsText"')));
			if (!(await savedContains(page, 'xlsx', 'type="containsText"'))) return 'New Rule... text rule did not save as containsText';
			await pick('Clear Rules from Entire Sheet');
			if (!(await until(page, async () => (await hot()) === 0))) return 'Clear Rules left highlighted cells';
			return null;
		},
	},
	{
		id: 'xlsx.tab-navigation',
		// Catches: Tab not moving the active cell, WebKit focus leaving the grid on Tab (every later key dead), Enter after a Tab run not returning to the start column, Ctrl+Home doing nothing.
		fn: async (page) => {
			const g = await settledGrid(page);
			const p = at(g, 1, 1);
			await page.mouse.click(p.x, p.y);
			await sleep(page, 200);
			const seq = [];
			for (const k of ['Tab', 'Tab', 'Shift+Tab', 'ArrowDown', 'ArrowRight']) {
				const prev = await selection(page);
				await page.keyboard.press(k);
				await until(page, async () => (await selection(page)) !== prev, 1500);
				seq.push(await selection(page));
			}
			const want = ['C2', 'D2', 'C2', 'C3', 'D3'];
			if (seq.join() !== want.join()) return `got ${seq.join(' ')}; want ${want.join(' ')}`;
			// Type across a row with Tab, then Enter returns to the first column of the run.
			const q = at(g, 6, 19);
			await page.mouse.click(q.x, q.y);
			await sleep(page, 200);
			await page.keyboard.type('a'); await page.keyboard.press('Tab');
			await page.keyboard.type('b'); await page.keyboard.press('Tab');
			await page.keyboard.type('c'); await page.keyboard.press('Enter');
			if (!(await until(page, async () => (await selection(page)) === 'G21'))) return `after a,Tab,b,Tab,c,Enter selection=${await selection(page)}, want G21`;
			await sleep(page, 300);
			// Row 21 may have scrolled into view; read the cell back from the current geometry.
			const g2 = await geom(page);
			const rowIdx = await inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].findIndex((e) => e.textContent.trim() === '20'));
			const h20 = rowIdx < 0 ? null : await text(page, at(g2, 7, rowIdx));
			if (h20 !== 'b') return `H20 should hold "b", has ${JSON.stringify(h20)}`;
			await page.keyboard.press('Control+Home');
			if (!(await until(page, async () => (await selection(page)) === 'A1'))) return `Ctrl+Home selection=${await selection(page)}`;
			return null;
		},
	},
	{
		id: 'xlsx.clipboard-cut-paste',
		// Catches: the source still there after Ctrl+X + Ctrl+V (cut-paste is a move), Ctrl+V / ribbon Paste doing nothing or pasting a block cell by cell (several undo steps), ribbon Cut/Paste missing.
		fn: async (page) => {
			const g = await settledGrid(page);
			const drag = async (a, b) => {
				await page.mouse.move(a.x, a.y);
				await page.mouse.down();
				await page.mouse.move(b.x, b.y, { steps: 4 });
				await page.mouse.up();
				await sleep(page, 250);
			};
			const [a2, a3, b2, b3] = [at(g, 0, 1), at(g, 0, 2), at(g, 1, 1), at(g, 1, 2)];
			const src = [await text(page, a2), await text(page, a3), await text(page, b2), await text(page, b3)];
			if (src.some((t) => !t)) return `fixture block A2:B3 has empty cells: ${JSON.stringify(src)}`;
			const d10 = at(g, 3, 9), d11 = at(g, 3, 10), e10 = at(g, 4, 9), e11 = at(g, 4, 10);
			const dest = () => Promise.all([d10, d11, e10, e11].map((p) => text(page, p)));
			const orig = await dest();
			// Keyboard: copy a 2x2 block, paste elsewhere, source intact.
			await drag(a2, b3);
			await page.keyboard.press('Control+c');
			await sleep(page, 400);
			await page.mouse.click(d10.x, d10.y);
			await sleep(page, 200);
			await page.keyboard.press('Control+v');
			if (!(await until(page, async () => (await dest()).join() === [src[0], src[1], src[2], src[3]].join()))) return `Ctrl+V block: dest=${JSON.stringify(await dest())}, want ${JSON.stringify(src)}`;
			// One undo reverts the whole block.
			await ribbon(page, 'Undo').click();
			if (!(await until(page, async () => (await dest()).join() === orig.join()))) return `a single Ctrl+Z should revert the whole pasted block: orig=${JSON.stringify(orig)} dest=${JSON.stringify(await dest())}`;
			// Keyboard cut + paste moves the block.
			await drag(a2, b3);
			await page.keyboard.press('Control+x');
			// Excel: the cut cells stay where they are until the paste moves them.
			await page.mouse.click(d10.x, d10.y);
			await sleep(page, 200);
			await page.keyboard.press('Control+v');
			if (!(await until(page, async () => (await dest()).join() === src.join()))) return `cut+paste dest=${JSON.stringify(await dest())}, want ${JSON.stringify(src)}`;
			if (!(await until(page, async () => !(await text(page, a2)) && !(await text(page, b3))))) return `Ctrl+X then Ctrl+V left the source: ${await text(page, a2)}`;
			// Ribbon: Cut and Paste buttons.
			await drag(d10, e11);
			await ribbon(page, 'Cut').click();
			const f14 = at(g, 5, 13), g15 = at(g, 6, 14);
			await page.mouse.click(f14.x, f14.y);
			await sleep(page, 200);
			await ribbon(page, 'Paste').click();
			if (!(await until(page, async () => (await text(page, f14)) === src[0] && (await text(page, g15)) === src[3]))) return `ribbon Paste F14="${await text(page, f14)}" G15="${await text(page, g15)}"`;
			if (!(await until(page, async () => !(await text(page, d10)) && !(await text(page, e11))))) return 'ribbon Cut + Paste left the source';
			return null;
		},
	},
	{
		id: 'xlsx.paste-then-click-repaints',
		// Catches: #679 — after a paste the grid stops repainting: clicking another cell
		// leaves the painted selection, name box and formula bar on the paste target,
		// and typed values go into the model but never appear on screen. The worker-side
		// selection stays correct throughout, so this reads the PAINTED state (the
		// .xg-outline (single-cell selections have no .xg-active), the .xfb-name box, the painted cell text), not ui.selection.
		fn: async (page) => {
			const g = await settledGrid(page);
			const [b2, f2, d7] = [at(g, 1, 1), at(g, 5, 1), at(g, 3, 6)];
			const b2text = (await text(page, b2)).split('|')[0];
			const d7text = (await text(page, d7)).split('|')[0];
			if (!b2text) return `fixture B2 empty`;
			if (!d7text) return `fixture D7 empty`;
			// Copy B2, paste into F2 (the paste itself paints fine).
			await page.mouse.click(b2.x, b2.y);
			await sleep(page, 200);
			await page.keyboard.press('Control+c');
			await sleep(page, 400);
			await page.mouse.click(f2.x, f2.y);
			await sleep(page, 200);
			await page.keyboard.press('Control+v');
			if (!(await until(page, async () => (await text(page, f2)).split('|')[0] === b2text))) return `paste: F2="${await text(page, f2)}", want "${b2text}"`;
			// Click D7: the painted selection and name box must follow the click.
			await page.mouse.click(d7.x, d7.y);
			if (!(await until(page, async () => (await nameBox(page)) === 'D7'))) return `after paste, clicking D7 left the name box on "${await nameBox(page)}", want D7`;
			const box = await until(page, async () => {
				const b = await activeBox(page);
				return b && d7.x >= b.x - 1 && d7.x <= b.x + b.w + 1 && d7.y >= b.y - 1 && d7.y <= b.y + b.h + 1 ? b : null;
			});
			if (!box) return `after paste, the painted .xg-outline never moved to D7 (still ${JSON.stringify(await activeBox(page))})`;
			// Type 99, Enter: the typed value must appear on screen, not just in the model.
			await page.keyboard.type('99');
			await page.keyboard.press('Enter');
			if (!(await until(page, async () => (await text(page, d7)).split('|')[0] === '99'))) return `typed 99 into D7, screen still shows "${await text(page, d7)}" (was "${d7text}")`;
			// The file must match the screen.
			const saved = await savedD7(page);
			if (saved !== '99') return `saved file has D7=${JSON.stringify(saved)}, want "99"`;
			return null;
		},
	},
	{
		id: 'xlsx.format-repaints-first-edit',
		// Catches: Bold / Center / Percent style (first edits in a fresh workbook) saved but never repainted (#724): the painter kept the old style table or cell, so the grid showed the pre-format look until the file was reopened.
		fn: async (page) => {
			const g = await settledGrid(page);
			const paint = (p) =>
				inEl(page, 'xlsx', (el, sr, q) => {
					const els = sr.elementsFromPoint(q.x, q.y);
					const t = els.find((e) => e.classList.contains('xg-t'));
					const c = els.find((e) => e.classList.contains('xg-c'));
					const cs = t && getComputedStyle(t);
					return { text: t ? t.textContent : '', weight: cs ? cs.fontWeight : '', align: [t, c].filter(Boolean).map((e) => getComputedStyle(e).textAlign) };
				}, p);
			const bold = (w) => w === 'bold' || Number(w) >= 600;
			const [c2, a3, b4] = [at(g, 2, 1), at(g, 0, 2), at(g, 1, 3)];
			const w0 = await paint(c2);
			if (bold(w0.weight)) return `fixture C2 already bold (${w0.weight})`;
			await page.mouse.click(c2.x, c2.y);
			await page.keyboard.press('Control+b');
			if (!(await until(page, async () => bold((await paint(c2)).weight)))) return `Ctrl+B on C2 never painted bold: ${JSON.stringify(await paint(c2))}`;
			await page.mouse.click(a3.x, a3.y);
			await ribbon(page, 'Center').click();
			if (!(await until(page, async () => (await paint(a3)).align.includes('center')))) return `Center on A3 never painted: ${JSON.stringify(await paint(a3))}`;
			const before = (await paint(b4)).text;
			await page.mouse.click(b4.x, b4.y);
			await ribbon(page, 'Percent style').click();
			if (!(await until(page, async () => /%$/.test((await paint(b4)).text)))) return `Percent style on B4 never painted: "${before}" -> "${(await paint(b4)).text}"`;
			return null;
		},
	},
	{
		id: 'xlsx.format-range-repaints-every-cell',
		// Catches: Bold / Italic on a multi-cell selection saved for the whole range but repainted for the active cell only (#724), so the other cells looked unformatted until the file was reopened.
		fn: async (page) => {
			const g = await settledGrid(page);
			const style = (p) =>
				inEl(page, 'xlsx', (el, sr, q) => {
					const t = sr.elementsFromPoint(q.x, q.y).find((e) => e.classList.contains('xg-t'));
					const cs = t && getComputedStyle(t);
					return cs ? { weight: cs.fontWeight, italic: cs.fontStyle } : null;
				}, p);
			const bold = (s) => !!s && (s.weight === 'bold' || Number(s.weight) >= 600);
			const cells = [at(g, 1, 1), at(g, 2, 1), at(g, 1, 2), at(g, 2, 2)];
			// A structural edit first: it re-materialises the viewer's sheets from the edit host.
			await page.mouse.click(at(g, 0, 9).x, at(g, 0, 9).y);
			await cellsMenuItem(page, 'insert', 'cells.insert-rows').click();
			await sleep(page, 300);
			for (const c of cells) if (!(await style(c)) || bold(await style(c))) return `fixture cell ${JSON.stringify(c)} empty or already bold`;
			await dragSelect(page, g, [1, 1], [2, 2]);
			await ribbon(page, 'Bold').click();
			await ribbon(page, 'Italic').click();
			const all = async () => (await Promise.all(cells.map(style))).map((s) => bold(s) && s.italic === 'italic');
			if (!(await until(page, async () => (await all()).every(Boolean)))) return `ribbon Bold and Italic over B2:C3 painted ${JSON.stringify(await all())} (every cell should be bold italic)`;
			return null;
		},
	},
	{
		id: 'xlsx.formula-commit-then-ribbon-no-reentrant-borrow',
		// Catches: #604, a ribbon command after a formula-edit session (autocomplete Escape, click-to-reference commit) throwing wasm-bindgen's "recursive use of an object" and wedging every later command.
		fn: async (page) => {
			const errs = [];
			page.on('pageerror', (e) => errs.push(String(e.stack || e).slice(0, 900)));
			const g = await settledGrid(page);
			const click = async (c, r, mod) => {
				if (mod) await page.keyboard.down(mod);
				const p = at(g, c, r);
				await page.mouse.click(p.x, p.y);
				await sleep(page, 150);
				if (mod) await page.keyboard.up(mod);
			};
			const enter = async (c, r, f) => { await click(c, r); await page.keyboard.type(f); await page.keyboard.press('Enter'); };
			await click(6, 1); await page.keyboard.type('Hello'); await page.keyboard.press('Tab'); await page.keyboard.type('=B2*2'); await page.keyboard.press('Enter');
			const fs = ['=SUM(B2:B11)', '=AVERAGE(B2:D2)', '=IF(B2>1,"big","small")', '=VLOOKUP("row-3",A1:C10,2,FALSE)', '=ROUND(10/3,2)', '=CONCAT(A2,"-x")', '=1/0', '=TODAY()', '=SUMIF(B2:B11,">10")'];
			for (let i = 0; i < fs.length; i++) await enter(6, 2 + i, fs[i]);
			await sleep(page, 500);
			await click(7, 3); await page.keyboard.type('=SU'); await sleep(page, 300); await page.keyboard.press('Escape');
			await click(7, 4); await page.keyboard.type('='); await click(1, 1); await page.keyboard.type('+'); await click(2, 1); await page.keyboard.press('Enter');
			await sleep(page, 300);
			await click(1, 1); await click(2, 2, 'Shift'); await page.keyboard.press('Control+b');
			await ribbon(page, 'Center').click();
			await sleep(page, 500);
			if (errs.length) return `page error after Center: ${errs[0]}`;
			// The editor must not be wedged: Save still produces a workbook.
			const [dl] = await Promise.all([page.waitForEvent('download', { timeout: 10_000 }), ribbon(page, 'Save').click()]);
			if (errs.length) return `page error after Save: ${errs[0]}`;
			if (!/\.xlsx$/.test(dl.suggestedFilename())) return `Save produced "${dl.suggestedFilename()}"`;
			return null;
		},
	},
	{
		id: 'xlsx.dblclick-edit-in-place',
		// Catches: double-click replacing the cell (typing started from empty) instead of editing the existing text with the caret at its end.
		fn: async (page) => {
			const g = await settledGrid(page);
			const c = at(g, 0, 1);
			const orig = (await text(page, c)).split('|')[0];
			await traceOn(page);
			await page.mouse.dblclick(c.x, c.y);
			if (!(await waitEditing(page, orig))) return dblclickWhy(page, orig, orig);
			await page.keyboard.type('Z');
			await page.keyboard.press('Enter');
			if (!(await until(page, async () => (await text(page, c)).includes(orig + 'Z')))) return `"${orig}" -> "${await text(page, c)}", want "${orig}Z"`;
			// Escape cancels the in-place edit and keeps the original.
			const d = at(g, 0, 2);
			const origD = await text(page, d);
			await traceOn(page);
			await page.mouse.dblclick(d.x, d.y);
			if (!(await waitEditing(page, origD.split('|')[0]))) return dblclickWhy(page, origD, origD.split('|')[0]);
			await page.keyboard.type('QQ');
			if (!(await waitEditing(page, origD.split('|')[0] + 'QQ'))) return `typed QQ not shown in the editor: "${await editorText(page)}"`;
			await page.keyboard.press('Escape');
			if (!(await until(page, async () => (await editorText(page)) === ''))) return `Escape left the in-cell editor open: "${await editorText(page)}"`;
			return (await text(page, d)) === origD ? null : `Escape after dblclick-edit changed "${origD}" to "${await text(page, d)}"`;
		},
	},
	{
		id: 'xlsx.commit-then-click-selects-clicked-cell',
		// Catches: a press right after an Enter/Tab/click-away commit being ignored (the editor looked still open) or overwritten by the engine's older selection, leaving the engine and outline on a cell other than the one clicked (#918).
		fn: async (page) => {
			const g = await settledGrid(page);
			const a2 = at(g, 0, 1), c5 = at(g, 2, 4);
			const onC5 = (b) => b && b.x <= c5.x && c5.x <= b.x + b.w && b.y <= c5.y && c5.y <= b.y + b.h;
			for (const how of ['Enter', 'Tab', 'click-away']) {
				for (let i = 0; i < 10; i++) {
					await page.mouse.click(a2.x, a2.y);
					await page.keyboard.type('q');
					if (how === 'click-away') { if (!(await waitEditing(page, 'q'))) return `click-away #${i}: typed q never reached the editor: "${await editorText(page)}"`; }
					else await page.keyboard.press(how);
					await page.mouse.click(c5.x, c5.y);
					const landed = await until(page, async () => (await selection(page)) === 'C5' && (await nameBox(page)) === 'C5' && onC5(await visibleOutline(page)), 5000);
					if (!landed) return `${how} #${i}: after the commit and an immediate click on C5 the engine selection is ${await selection(page)}, name box "${await nameBox(page)}", visible outline ${JSON.stringify(await visibleOutline(page))} (want C5 at ${JSON.stringify(c5)})`;
					if (!(await until(page, async () => (await editorText(page)) === '', 5000))) return `${how} #${i}: editor still open on "${await editorText(page)}"`;
				}
			}
			return null;
		},
	},
	{
		id: 'xlsx.commit-clears-formula-editing',
		// Catches: a keyboard commit or cancel (Enter, Escape, Tab) leaving the formula bar in editing state (.xfb-editing), which the selection code reads as still editing and so skips the select for the next pointer press.
		fn: async (page) => {
			const g = await settledGrid(page);
			const c = at(g, 2, 3);
			const state = () => inEl(page, 'xlsx', (el, sr) => ({ gridEditing: sr.querySelectorAll('.xg-edit').length, xfbEditing: sr.querySelectorAll('.xfb-editing').length }));
			for (const key of ['Enter', 'Escape', 'Tab']) {
				// Select with a click, then start the edit by inserting text. insertText goes through the input proxy's beforeinput path, which applies the reply's formula-bar delta on every build (keydown typing and F2 do not), so the class is set before the commit key and no double-click timing is involved.
				await page.mouse.click(c.x, c.y);
				await sleep(page, 150);
				await page.keyboard.insertText('Z');
				if (!(await until(page, async () => { const s = await state(); return s.gridEditing > 0 && s.xfbEditing > 0; }))) return `typing before ${key}: editor or formula bar never entered editing state ${JSON.stringify(await state())}`;
				await page.keyboard.press(key);
				if (!(await until(page, async () => { const s = await state(); return s.gridEditing === 0 && s.xfbEditing === 0; }))) return `after ${key}: still in editing state ${JSON.stringify(await state())}`;
			}
			return null;
		},
	},
	{
		id: 'xlsx.formula-point-mode',
		// Catches: clicking a cell while typing a formula ending the edit and selecting that cell (formula lost) instead of inserting its reference (#601).
		fn: async (page) => {
			const g = await settledGrid(page);
			const target = at(g, 12, 12), b2 = at(g, 1, 1), c2 = at(g, 2, 1), d4 = at(g, 3, 3);
			const [vb, vc] = [await text(page, b2), await text(page, c2)];
			const want = Number(vb) + Number(vc);
			if (!Number.isFinite(want)) return `fixture B2/C2 not numeric: "${vb}" "${vc}"`;
			const editing = () => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'));
			await page.mouse.click(target.x, target.y);
			await sleep(page, 200);
			await page.keyboard.type('=');
			await sleep(page, 200);
			await page.mouse.click(b2.x, b2.y);
			await sleep(page, 200);
			await page.keyboard.type('+');
			await sleep(page, 200);
			await page.mouse.click(c2.x, c2.y);
			const live = await until(page, async () => (await editing()) === '=B2+C2');
			if (!live) return `in-cell editor shows "${await editing()}", want =B2+C2`;
			if ((await selection(page)) !== 'M13') return `selection moved to ${await selection(page)} while pointing, want M13`;
			// Drag across cells makes a range reference.
			await page.keyboard.press('Escape');
			await sleep(page, 300);
			await page.mouse.click(target.x, target.y);
			await sleep(page, 200);
			await page.keyboard.type('=SUM(');
			await sleep(page, 200);
			await page.mouse.move(b2.x, b2.y);
			await page.mouse.down();
			await page.mouse.move(d4.x, d4.y, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 200);
			if (!(await until(page, async () => (await editing()) === '=SUM(B2:D4'))) return `drag shows "${await editing()}", want =SUM(B2:D4`;
			await page.keyboard.type(')');
			await sleep(page, 200);
			await page.keyboard.press('Enter');
			await sleep(page, 300);
			await page.mouse.click(target.x, target.y);
			await sleep(page, 200);
			await page.keyboard.press('F2');
			if (!(await until(page, async () => (await editing()) === '=SUM(B2:D4)'))) return `F2 shows "${await editing()}", want =SUM(B2:D4)`;
			await page.keyboard.press('Escape');
			await sleep(page, 300);
			// Enter commits =B2+C2 computed from the pointed cells.
			const dest = at(g, 12, 14);
			await page.mouse.click(dest.x, dest.y);
			await sleep(page, 200);
			await page.keyboard.type('=');
			await sleep(page, 200);
			await page.mouse.click(b2.x, b2.y);
			await sleep(page, 200);
			await page.keyboard.type('+');
			await sleep(page, 200);
			await page.mouse.click(c2.x, c2.y);
			await sleep(page, 200);
			await page.keyboard.press('Enter');
			const got = await until(page, async () => (await text(page, dest)) === String(want) && String(want));
			return got ? null : `=B2+C2 committed as "${await text(page, dest)}", want ${want}`;
		},
	},
	{
		id: 'xlsx.formula-function-autocomplete',
		// Catches: typing =SU listing no function names, so SUM/SUMIF/SUMPRODUCT can't be picked and Tab commits instead of accepting (#601).
		fn: async (page) => {
			const g = await settledGrid(page);
			const target = at(g, 12, 12);
			const list = () => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-edit-item')].map((e) => e.textContent));
			const editing = () => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'));
			await page.mouse.click(target.x, target.y);
			await sleep(page, 200);
			await page.keyboard.type('=su');
			// Keys reach the engine one at a time, so the list is first drawn for "=s" (SCAN, SEARCH, ...) and only
			// later for "=su": wait for the list that belongs to the full prefix, not for any non-empty list.
			const names = await until(page, async () => {
				if ((await editing()) !== '=su') return null;
				const l = await list();
				return ['SUM', 'SUMIF', 'SUMPRODUCT'].every((n) => l.includes(n)) ? l : null;
			});
			if (!names) return `editor shows "${await editing()}", list for =su is ${JSON.stringify(await list())}, want SUM, SUMIF, SUMPRODUCT`;
			await page.keyboard.press('ArrowDown');
			const selected = () => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-edit-sel')].map((e) => e.textContent).join('|'));
			const sel = await until(page, async () => (await selected()) === names[1] && names[1]) || await selected();
			if (sel !== names[1]) return `ArrowDown highlighted "${sel}", want "${names[1]}"`;
			await page.keyboard.press('ArrowUp');
			await sleep(page, 200);
			const idx = names.indexOf('SUM');
			for (let i = 0; i < idx; i++) await page.keyboard.press('ArrowDown');
			await sleep(page, 200);
			await page.keyboard.press('Tab');
			if (!(await until(page, async () => (await editing()) === '=SUM('))) return `Tab left "${await editing()}", want =SUM(`;
			if ((await list()).length) return 'list still showing after Tab accepted a name';
			if ((await selection(page)) !== 'M13') return `Tab moved the selection to ${await selection(page)}`;
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.formula-arg-tooltip',
		// Catches: typing =SUM( showing no signature tooltip, the current-argument highlight not following commas, nested calls showing the outer function, or the tooltip lingering after the call closes / Escape (#601).
		fn: async (page) => {
			const g = await settledGrid(page);
			const target = at(g, 12, 12);
			const tip = () => inEl(page, 'xlsx', (el, sr) => { const t = sr.querySelector('.xg-edit-tip'); return t ? { text: t.textContent, cur: [...t.querySelectorAll('.xg-edit-arg-cur')].map((e) => e.textContent).join('|') } : null; });
			const want = async (label, text, cur) => {
				const ok = await until(page, async () => { const t = await tip(); return t && t.text === text && t.cur === cur ? t : null; });
				return ok ? null : `${label}: tooltip is ${JSON.stringify(await tip())}, want ${JSON.stringify({ text, cur })}`;
			};
			const gone = async (label) => ((await until(page, async () => (await tip()) === null)) ? null : `${label}: tooltip still ${JSON.stringify(await tip())}`);
			await page.mouse.click(target.x, target.y);
			await sleep(page, 200);
			await page.keyboard.type('=SUM(');
			let err = await want('after =SUM(', 'SUM(number1, [number2], ...)', 'number1');
			if (err) return err;
			await page.keyboard.type('1,');
			if ((err = await want('after the comma', 'SUM(number1, [number2], ...)', '[number2]'))) return err;
			await page.keyboard.type('IF(A1,"a,)",');
			if ((err = await want('nested IF past a string with , and )', 'IF(logical_test, [value_if_true], [value_if_false])', '[value_if_false]'))) return err;
			await page.keyboard.type('2)');
			if ((err = await want('after the inner ) closes', 'SUM(number1, [number2], ...)', '[number2]'))) return err;
			await page.keyboard.type(')');
			if ((err = await gone('after the outer )'))) return err;
			await page.keyboard.press('Escape');
			await page.mouse.click(target.x, target.y);
			await sleep(page, 200);
			await page.keyboard.type('=ROUND(');
			if ((err = await want('=ROUND(', 'ROUND(number, num_digits)', 'number'))) return err;
			await page.keyboard.press('Escape');
			if ((err = await gone('after Escape'))) return err;
			await page.mouse.click(target.x, target.y);
			await sleep(page, 200);
			await page.keyboard.type('="SUM(');
			await sleep(page, 300);
			if ((err = await gone('inside a string literal'))) return err;
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.fill-handle-series-and-undo',
		// Catches: no fill handle / dragging it doing nothing, a series not extended (1,3 -> 5,7), or the fill taking more than one undo step.
		fn: async (page) => {
			const g = await settledGrid(page);
			const c = (r) => at(g, 12, r);
			const [o12, o13] = [await text(page, c(12)), await text(page, c(13))];
			await page.mouse.click(c(10).x, c(10).y);
			await page.keyboard.type('1');
			await page.keyboard.press('Enter');
			await page.keyboard.type('3');
			await page.keyboard.press('Enter');
			await sleep(page, 300);
			if ((await text(page, c(11))) !== '3') return `typed fixture missing: A="${await text(page, c(10))}" B="${await text(page, c(11))}"`;
			await page.mouse.move(c(10).x, c(10).y);
			await page.mouse.down();
			await page.mouse.move(c(11).x, c(11).y, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 300);
			const hx = g.cols[12][0] + g.cols[12][1], hy = g.rows[11][0] + g.rows[11][1];
			const handle = await inEl(page, 'xlsx', (el, sr) => !!sr.querySelector('.xg-handle'));
			if (!handle) return 'no .xg-handle painted on the selection corner';
			await page.mouse.move(hx - 1, hy - 1);
			await page.mouse.down();
			await page.mouse.move(c(12).x, c(12).y, { steps: 4 });
			await page.mouse.move(c(13).x, c(13).y, { steps: 4 });
			// The preview paints on a later frame than the last pointer move (slower on WebKit), so wait for it while the button is still down.
			const preview = await until(page, () => inEl(page, 'xlsx', (el, sr) => !!sr.querySelector('.xg-fill-preview')));
			await page.mouse.up();
			if (!preview) return 'no dashed .xg-fill-preview while dragging';
			if (!(await until(page, async () => (await text(page, c(13))) === '7'))) return `fill: rows 12..14 = "${await text(page, c(12))}","${await text(page, c(13))}", want 5,7`;
			if ((await text(page, c(12))) !== '5') return `fill: row 13 = "${await text(page, c(12))}", want 5`;
			if ((await selection(page)) !== 'M11:M14') return `selection after fill = ${await selection(page)}, want M11:M14`;
			await ribbon(page, 'Undo').click();
			if (!(await until(page, async () => (await text(page, c(12))) === o12 && (await text(page, c(13))) === o13))) return `one Undo left filled cells: "${await text(page, c(12))}","${await text(page, c(13))}", want "${o12}","${o13}"`;
			if ((await text(page, c(11))) !== '3') return 'undo removed the source cells too';
			return null;
		},
	},
	{
		id: 'xlsx.ribbon-fill-font-merge',
		// Catches: Fill Color / Font Color / Merge & Center ribbon buttons dead (no style written, no repaint),
		// merge not collapsing to one painted cell, or Ctrl+Z not restoring fill and merge (#617).
		fn: async (page) => {
			const g = await settledGrid(page);
			const bg = (p) =>
				inEl(page, 'xlsx', (el, sr, q) => {
					const c = sr.elementsFromPoint(q.x, q.y).find((e) => e.classList.contains('xg-c'));
					return c ? getComputedStyle(c).backgroundColor : null;
				}, p);
			// The visible ribbon buttons (the demo's own Home tab), driven by real clicks.
			const click = (name) => ribbon(page, name).click();
			const c1 = at(g, 3, 12), c2 = at(g, 4, 12); // below the fixture's conditional-format band
			await page.mouse.click(c1.x, c1.y);
			const before = await bg(c1);
			await click('Fill color');
			if (!(await until(page, async () => (await bg(c1)) === 'rgb(255, 255, 0)'))) return `fill colour: D13 background "${await bg(c1)}" (was "${before}"), want rgb(255, 255, 0)`;
			if (!(await savedContains(page, 'xlsx', 'FFFFFF00'))) return 'saved styles.xml missing the yellow fill';
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => (await bg(c1)) === before))) return `undo fill: D13 background "${await bg(c1)}", want "${before}"`;
			// Merge & Center D13:E13 then undo.
			await page.mouse.move(c1.x, c1.y);
			await page.mouse.down();
			await page.mouse.move(c2.x, c2.y, { steps: 4 });
			await page.mouse.up();
			await click('Merge & Center');
			// D13 and E13 both hold values, so Excel's warning comes first (#1131): check its text, then OK.
			const warning = page.getByTestId('cells-shift-dialog');
			await warning.waitFor({ state: 'visible', timeout: 15000 });
			if (!/Merging cells only keeps the upper-left value and discards other values\./.test(await warning.innerText())) return `merge warning text: ${await warning.innerText()}`;
			await page.getByTestId('cells-shift-ok').click();
			if (!(await until(page, () => savedContains(page, 'xlsx', '<mergeCell ref="D13:E13"')))) return 'saved sheet XML missing <mergeCell ref="D13:E13">';
			await page.keyboard.press('Control+z');
			await sleep(page, 400);
			if (await savedContains(page, 'xlsx', '<mergeCell ref="D13:E13"')) return 'undo did not remove the D13:E13 merge';
			return null;
		},
	},
	{
		id: 'xlsx.header-col-resize',
		// Catches: setColumnWidth command not registered or its applyEdit runner not wired, so dragging a
		// column header border silently does nothing; or undo/redo not restoring the original width.
		fn: async (page) => {
			await settledGrid(page);
			const colHdr = (col) =>
				inEl(page, 'xlsx', (el, sr, c) => {
					const hbox = sr.querySelector('.xg-hbox-col');
					if (!hbox) return null;
					const hboxR = hbox.getBoundingClientRect();
					const hd = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === c);
					if (!hd) return null;
					const r = hd.getBoundingClientRect();
					return { rightX: r.right, centerY: (hboxR.top + hboxR.bottom) / 2, width: r.width };
				}, col);

			const hB = await colHdr(1);
			if (!hB) return 'column B header not found';

			// Hover near right border of col B → cursor must be col-resize.
			await page.mouse.move(hB.rightX - 2, hB.centerY);
			await sleep(page, 150);
			const cursor = await inEl(page, 'xlsx', (el, sr) => sr.querySelector('.v')?.style.cursor);
			if (cursor !== 'col-resize') return `cursor="${cursor}", want col-resize`;

			// Drag +60px.
			await page.mouse.down();
			// Guide and tip must appear while dragging.
			const guideOn = await page.evaluate(() => !!document.querySelector('[data-nitro-resize-guide]'));
			const tipOn = await page.evaluate(() => !!document.querySelector('[data-nitro-resize-tip]'));
			if (!guideOn) return 'resize guide not present during drag';
			if (!tipOn) return 'resize tip not present during drag';
			await page.mouse.move(hB.rightX + 58, hB.centerY, { steps: 6 });
			await page.mouse.up();
			await sleep(page, 500);

			// Guide and tip must be gone after release.
			if (await page.evaluate(() => !!document.querySelector('[data-nitro-resize-guide]'))) return 'guide still present after drag release';

			// The resize must flip the unsaved-changes state (nitro-change), like any other edit.
			if (!(await until(page, () => inEl(page, 'xlsx', (el) => el.dirty === true), 3000))) return 'document not marked dirty after column resize';
			if (!(await until(page, async () => (await dirtyText(page)) === 'dirty', 3000))) return 'status bar still reads No changes after column resize';
			const hB2 = await colHdr(1);
			if (!hB2 || hB2.width <= hB.width) return `col B width ${hB2?.width}px not wider than ${hB.width}px after drag`;

			// Ctrl+Z reverts.
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => { const h = await colHdr(1); return h && Math.abs(h.width - hB.width) <= 2; })))
				return `after undo col B width ${(await colHdr(1))?.width}px, want ~${hB.width}px`;

			// Ctrl+Y redoes.
			await page.keyboard.press('Control+y');
			if (!(await until(page, async () => { const h = await colHdr(1); return h && Math.abs(h.width - hB2.width) <= 2; })))
				return `after redo col B width ${(await colHdr(1))?.width}px, want ~${hB2.width}px`;

			// Save → XML must carry customWidth="1".
			if (!(await savedContains(page, 'xlsx', 'customWidth="1"'))) return 'saved XML missing customWidth="1"';
			return null;
		},
	},
	{
		id: 'xlsx.header-row-resize',
		// Catches: setRowHeight command not registered so dragging a row header border has no effect;
		// or customHeight attribute not written on save.
		fn: async (page) => {
			await settledGrid(page);
			const rowHdr = (row) =>
				inEl(page, 'xlsx', (el, sr, r) => {
					const hbox = sr.querySelector('.xg-hbox-row');
					if (!hbox) return null;
					const hboxR = hbox.getBoundingClientRect();
					const hd = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === r);
					if (!hd) return null;
					const rect = hd.getBoundingClientRect();
					return { bottomY: rect.bottom, centerX: (hboxR.left + hboxR.right) / 2, height: rect.height };
				}, row);

			const hR = await rowHdr(0);
			if (!hR) return 'row 0 header not found';

			// Hover near bottom border of row 0 → cursor must be row-resize.
			await page.mouse.move(hR.centerX, hR.bottomY - 2);
			await sleep(page, 150);
			const cursor = await inEl(page, 'xlsx', (el, sr) => sr.querySelector('.v')?.style.cursor);
			if (cursor !== 'row-resize') return `cursor="${cursor}", want row-resize`;

			// Drag +20px.
			await page.mouse.down();
			await page.mouse.move(hR.centerX, hR.bottomY + 18, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 500);

			const hR2 = await rowHdr(0);
			if (!hR2 || hR2.height <= hR.height) return `row 0 height ${hR2?.height}px not taller than ${hR.height}px after drag`;

			// Save → XML must carry customHeight="1".
			if (!(await savedContains(page, 'xlsx', 'customHeight="1"'))) return 'saved XML missing customHeight="1"';
			return null;
		},
	},
	{
		id: 'xlsx.header-col-autofit',
		// Catches: double-click on a column header border not clearing the custom width override
		// (the WASM reverts to default when customWidth is cleared).
		fn: async (page) => {
			await settledGrid(page);
			const colHdr = (col) =>
				inEl(page, 'xlsx', (el, sr, c) => {
					const hbox = sr.querySelector('.xg-hbox-col');
					if (!hbox) return null;
					const hboxR = hbox.getBoundingClientRect();
					const hd = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === c);
					if (!hd) return null;
					const r = hd.getBoundingClientRect();
					return { rightX: r.right, centerY: (hboxR.top + hboxR.bottom) / 2, width: r.width };
				}, col);

			// First set a large custom width on column C (index 2) via drag.
			const hC = await colHdr(2);
			if (!hC) return 'column C header not found';
			await page.mouse.move(hC.rightX - 2, hC.centerY);
			await sleep(page, 100);
			await page.mouse.down();
			await page.mouse.move(hC.rightX + 60, hC.centerY, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 500);
			const hC2 = await colHdr(2);
			if (!hC2 || hC2.width <= hC.width) return `drag did not widen col C: ${hC2?.width}px vs ${hC.width}px`;

			// Now double-click the right border of the (now wider) col C → clears custom width → reverts to default.
			const newEdge = await colHdr(2);
			if (!newEdge) return 'col C header not found after drag';
			await page.mouse.move(newEdge.rightX - 2, newEdge.centerY);
			await sleep(page, 100);
			await page.mouse.dblclick(newEdge.rightX - 2, newEdge.centerY);
			if (!(await until(page, async () => { const h = await colHdr(2); return h && h.width < newEdge.width - 2; })))
				return `after dblclick (AutoFit) col C width=${((await colHdr(2))?.width ?? '?')}px, want narrower than ${newEdge.width}px`;
			const fitted = await colHdr(2);
			if (fitted.width < 20) return `AutoFit collapsed col C to ${fitted.width}px; want a width that fits its numbers`;
			return null;
		},
	},
	{
		id: 'xlsx.header-row-autofit',
		// Catches: double-click on a row header border doing nothing (row AutoFit was a no-op), leaving a dragged-tall row tall.
		fn: async (page) => {
			await settledGrid(page);
			const rowHdr = () =>
				inEl(page, 'xlsx', (el, sr) => {
					const hbox = sr.querySelector('.xg-hbox-row');
					const hboxR = hbox.getBoundingClientRect();
					const hd = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === 0);
					const r = hd.getBoundingClientRect();
					return { bottomY: r.bottom, centerX: (hboxR.left + hboxR.right) / 2, height: r.height };
				});
			const h0 = await rowHdr();
			await page.mouse.move(h0.centerX, h0.bottomY - 2);
			await sleep(page, 150);
			await page.mouse.down();
			await page.mouse.move(h0.centerX, h0.bottomY + 28, { steps: 4 });
			await page.mouse.up();
			await sleep(page, 400);
			const tall = await rowHdr();
			if (tall.height <= h0.height + 10) return `drag did not grow row 1: ${tall.height}px vs ${h0.height}px`;
			await page.mouse.move(tall.centerX, tall.bottomY - 2);
			await sleep(page, 150);
			await page.mouse.dblclick(tall.centerX, tall.bottomY - 2);
			if (!(await until(page, async () => Math.abs((await rowHdr()).height - h0.height) <= 2)))
				return `after dblclick row 1 height ${(await rowHdr()).height}px, want default ${h0.height}px`;
			return null;
		},
	},
	{
		id: 'xlsx.range-drag-ctrl-multi-header',
		// Catches: range drag lagging behind the pointer (selection stuck at the anchor or an earlier cell),
		// Ctrl+click replacing instead of adding a range, and column/row header clicks not selecting whole lines (#612).
		fn: async (page) => {
			const g = await settledGrid(page);
			const a = at(g, 1, 11), b = at(g, 4, 18);
			await page.mouse.move(a.x, a.y);
			await page.mouse.down();
			await page.mouse.move(b.x, b.y, { steps: 3 });
			// Still held: the live selection must already follow the pointer.
			// The Name Box shows the dragged size while the button is down, like Excel (#1260): B12:E19 is 8 rows by 4 columns.
			if (!(await until(page, async () => (await nameBox(page)) === '8R x 4C', 1500))) return `mid-drag name box=${await nameBox(page)}, want 8R x 4C`;
			await page.mouse.up();
			if (!(await until(page, async () => (await selection(page)) === 'B12:E19'))) return `after release selection=${await selection(page)}, want B12:E19`;
			// Ctrl+click adds a second range instead of replacing.
			const c = at(g, 7, 2);
			await page.keyboard.down('Control');
			await page.mouse.click(c.x, c.y);
			await page.keyboard.up('Control');
			const hostRange = () => inEl(page, 'xlsx', async (el) => (await el.getSelection()).range);
			if (!(await until(page, async () => (await hostRange()) === 'B12:E19,H3'))) return `Ctrl+click getSelection().range=${await hostRange()}, want B12:E19,H3`;
			// Column header click selects the whole column.
			const hd = await inEl(page, 'xlsx', (el, sr) => { const r = sr.querySelectorAll('.xg-hdr-col .xg-hd')[2].getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; });
			await page.mouse.click(hd.x, hd.y);
			if (!(await until(page, async () => (await hostRange()) === 'C:C'))) return `column header click getSelection().range=${await hostRange()}, want C:C`;
			return null;
		},
	},
	{
		id: 'xlsx.ctrl-home-end-arrow',
		// Catches: Ctrl+Home / Ctrl+End doing nothing and Ctrl+Arrow stepping one cell instead of jumping to the data edge (#519).
		fn: async (page) => {
			const g = await settledGrid(page);
			await page.mouse.click(at(g, 3, 3).x, at(g, 3, 3).y);
			await page.keyboard.press('Control+ArrowRight');
			let s = await until(page, async () => (await selection(page)) === 'T4' && 'T4');
			if (s !== 'T4') return `Ctrl+Right from D4 -> ${await selection(page)}, want T4`;
			await page.keyboard.press('Control+Home');
			if (!(await until(page, async () => (await selection(page)) === 'A1'))) return `Ctrl+Home -> ${await selection(page)}, want A1`;
			await page.keyboard.press('Control+End');
			const end = await until(page, async () => { const v = await selection(page); return v && v !== 'A1' && v; });
			if (!end || !/^T\d+$/.test(end)) return `Ctrl+End -> ${end}, want the last used cell (column T)`;
			await page.keyboard.press('Control+ArrowUp');
			if (!(await until(page, async () => (await selection(page)) === 'T1'))) return `Ctrl+Up from ${end} -> ${await selection(page)}, want T1`;
			return null;
		},
	},
	{
		id: 'xlsx.fill-down-right-and-formula-paste',
		// Catches: Ctrl+D / Ctrl+R doing nothing (#520), and copy/paste of a formula cell pasting nothing instead of the formula with its relative references shifted.
		fn: async (page) => {
			const g = await settledGrid(page);
			const c = (col, r) => at(g, col, r);
			const [o11, o12] = [await text(page, c(14, 11)), await text(page, c(14, 12))];
			// Ctrl+D: 42 in the top cell of a three-cell selection fills the cells below.
			await page.mouse.click(c(14, 10).x, c(14, 10).y);
			await page.keyboard.type('42');
			await page.keyboard.press('Enter');
			await sleep(page, 200);
			await page.mouse.click(c(14, 10).x, c(14, 10).y);
			await page.keyboard.press('Shift+ArrowDown');
			await page.keyboard.press('Shift+ArrowDown');
			await sleep(page, 200); const selD = await selection(page);
			await page.keyboard.press('Control+d');
			if (!(await until(page, async () => (await text(page, c(14, 11))) === '42' && (await text(page, c(14, 12))) === '42'))) return `Ctrl+D (selection ${selD}): rows below = "${await text(page, c(14, 11))}","${await text(page, c(14, 12))}", want 42,42`;
			// One undo reverts the whole fill.
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => (await text(page, c(14, 11))) === o11 && (await text(page, c(14, 12))) === o12))) return 'one Ctrl+Z should revert the whole Ctrl+D fill';
			// Ctrl+R: fill right across a row selection.
			await page.mouse.click(c(14, 10).x, c(14, 10).y);
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Control+r');
			if (!(await until(page, async () => (await text(page, c(15, 10))) === '42' && (await text(page, c(16, 10))) === '42'))) return `Ctrl+R: cells right = "${await text(page, c(15, 10))}","${await text(page, c(16, 10))}", want 42,42`;
			// Formula copy/paste: =A2 pasted two rows down becomes =A4.
			const [a2, a4] = [await text(page, at(g, 0, 1)), await text(page, at(g, 0, 3))];
			if (!a2 || !a4 || a2 === a4) return `fixture A2/A4 not distinct: "${a2}" "${a4}"`;
			await page.mouse.click(c(18, 10).x, c(18, 10).y);
			await page.keyboard.type('=A2');
			await page.keyboard.press('Enter');
			await sleep(page, 300);
			await page.mouse.click(c(18, 10).x, c(18, 10).y);
			await sleep(page, 200);
			await page.keyboard.press('Control+c');
			await sleep(page, 400);
			await page.mouse.click(c(18, 12).x, c(18, 12).y);
			await sleep(page, 200);
			await page.keyboard.press('Control+v');
			const want = a4.split('|')[0];
			if (!(await until(page, async () => (await text(page, c(18, 12))).split('|')[0] === want))) return `formula paste: source "${await text(page, c(18, 10))}" got "${await text(page, c(18, 12))}", want A4's "${want}" (A2 is "${a2}")`;
			return null;
		},
	},
	{
		id: 'xlsx.view-show-gridlines-headings',
		// Catches: View > Show Gridlines / Headings being dead or repainting late, leaking from one sheet to another,
		// not marking the document dirty or surviving Undo wrongly, or never reaching the saved sheetView attributes;
		// and the host `gridlines="hide"` attribute dirtying the document or surviving a ribbon toggle.
		fn: async (page) => {
			// Three sheets: the toggle must be per sheet.
			const bytes = Array.from(readFileSync(join(HERE, '../../fixtures/generated/xlsx/structure_first_edit.xlsx')));
			await inEl(page, 'xlsx', async (el, sr, b) => { await el.loadBuffer(new Uint8Array(b), 'multi.xlsx'); }, bytes);
			await until(page, async () => (await counts(page)).gl > 0 && (await gridReady(page)), 8000);
			await settledGrid(page);
			const box = (name) => page.getByRole('checkbox', { name, exact: true });
			const grid = box('Show or hide the gridlines on this sheet');
			const heads = box('Show or hide the row and column headings on this sheet');
			await page.getByRole('tab', { name: 'View', exact: true }).click();
			if ((await grid.getAttribute('aria-checked')) !== 'true') return `Gridlines checkbox starts ${await grid.getAttribute('aria-checked')}, want true`;
			const c0 = await counts(page);
			if (!c0.gl || !c0.hd) return `fixture paints gl=${c0.gl} headings=${c0.hd}`;
			const area = await inEl(page, 'xlsx', (el) => { const v = el.getBoundingClientRect(); return { x: v.x + 60, y: v.y + 140, width: Math.min(500, v.width - 80), height: 260 }; });
			const lineColor = await inEl(page, 'xlsx', (el, sr) => getComputedStyle(sr.querySelector('.xg-gl')).backgroundColor);
			const lines = async () => {
				const png = await clipPng(page, area);
				const m = /(\d+)\D+(\d+)\D+(\d+)/.exec(lineColor);
				let n = 0;
				for (let i = 0; i < png.data.length; i += 4) if (png.data[i] === +m[1] && png.data[i + 1] === +m[2] && png.data[i + 2] === +m[3]) n++;
				return n;
			};
			const before = await lines();
			if (before < 200) return `only ${before} gridline-coloured pixels before the toggle`;
			await grid.click();
			if (!(await until(page, async () => (await counts(page)).gl === 0))) return `gridlines still painted after unchecking (${(await counts(page)).gl})`;
			if ((await grid.getAttribute('aria-checked')) !== 'false') return 'Gridlines checkbox still checked after the toggle';
			const after = await lines();
			if (after * 20 > before) return `gridline-coloured pixels ${before} -> ${after}`;
			if (!(await until(page, async () => (await dirtyText(page)) === 'dirty', 4000))) return 'document not marked dirty by the Gridlines toggle';
			if (!(await savedContains(page, 'xlsx', 'showGridLines="0"'))) return 'saved sheet has no showGridLines="0"';
			if (!(await savedContains(page, 'xlsx', 'workbookViewId="0"'))) return 'saved sheetView lost workbookViewId';
			// Per sheet: the second sheet still shows its gridlines, and its checkbox is checked.
			await page.getByRole('tab', { name: 'References', exact: true }).click();
			if (!(await until(page, async () => (await counts(page)).gl > 0))) return 'second sheet lost its gridlines (toggle leaked across sheets)';
			if (!(await until(page, async () => (await grid.getAttribute('aria-checked')) === 'true'))) return 'checkbox not re-synced to the second sheet';
			await page.getByRole('tab', { name: 'Sheet1', exact: true }).click();
			if (!(await until(page, async () => (await counts(page)).gl === 0 && (await grid.getAttribute('aria-checked')) === 'false'))) return 'first sheet did not come back with gridlines off';
			// Headings.
			await heads.click();
			if (!(await until(page, async () => (await counts(page)).hd === 0))) return `headings still painted (${(await counts(page)).hd})`;
			if (!(await savedContains(page, 'xlsx', 'showRowColHeaders="0"'))) return 'saved sheet has no showRowColHeaders="0"';
			await heads.click();
			if (!(await until(page, async () => (await counts(page)).hd > 0))) return 'headings did not return';
			// Undo (Ctrl+Z on the grid) brings the gridlines back and the saved attribute goes away.
			// The headings come back before the whole grid has repainted: wait for the header cells the click needs.
			const g = await untilGeom(page, 4, 4);
			if (!g) return `grid did not repaint its header cells after the headings returned (${JSON.stringify(await geomSize(page))})`;
			const p = at(g, 3, 3);
			await page.mouse.click(p.x, p.y);
			// History is [Gridlines off, Headings off, Headings on]: three Undos walk it back one step each.
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => (await counts(page)).hd === 0))) return 'Undo 1 did not hide the headings again';
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => (await counts(page)).hd > 0))) return 'Undo 2 did not restore the headings';
			if ((await counts(page)).gl !== 0) return 'Undo 2 touched the gridlines';
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => (await counts(page)).gl > 0))) return 'Undo 3 did not restore the gridlines';
			if (await savedContains(page, 'xlsx', 'showGridLines="0"')) return 'saved sheet still has showGridLines="0" after Undo';
			return null;
		},
	},
	{
		id: 'xlsx.host-gridlines-attribute',
		// Catches: the host `gridlines="hide"` option dirtying the document or being saved, not repainting when set
		// or cleared live, or the ribbon Gridlines toggle not superseding it.
		fn: async (page) => {
			await settledGrid(page);
			if (!(await counts(page)).gl) return 'demo sheet paints no gridlines';
			await inEl(page, 'xlsx', (el) => el.setAttribute('gridlines', 'hide'));
			if (!(await until(page, async () => (await counts(page)).gl === 0))) return 'gridlines="hide" did not hide the gridlines';
			await sleep(page, 700);
			if ((await dirtyText(page)) !== 'clean') return 'gridlines="hide" marked the document dirty';
			if (await savedContains(page, 'xlsx', 'showGridLines')) return 'gridlines="hide" was written into the saved sheet';
			await inEl(page, 'xlsx', (el) => el.removeAttribute('gridlines'));
			if (!(await until(page, async () => (await counts(page)).gl > 0))) return 'removing the attribute did not restore the gridlines';
			await inEl(page, 'xlsx', (el) => el.setAttribute('gridlines', 'hide'));
			await until(page, async () => (await counts(page)).gl === 0);
			await page.getByRole('tab', { name: 'View', exact: true }).click();
			const grid = page.getByRole('checkbox', { name: 'Show or hide the gridlines on this sheet', exact: true });
			if ((await grid.getAttribute('aria-checked')) !== 'false') return 'checkbox does not show the hidden state';
			await grid.click();
			if (!(await until(page, async () => (await counts(page)).gl > 0))) return 'ticking Gridlines did not show them over gridlines="hide"';
			// The same flag through the host edit API: undoable, dirty, saved.
			await inEl(page, 'xlsx', (el) => el.document.applyEdit(JSON.stringify({ command: 'setSheetView', sheet: 0, showGridLines: false })));
			if (!(await until(page, async () => (await counts(page)).gl === 0))) return 'applyEdit setSheetView did not hide the gridlines';
			if (!(await until(page, async () => (await dirtyText(page)) === 'dirty', 4000))) return 'applyEdit setSheetView did not mark the document dirty';
			if (!(await savedContains(page, 'xlsx', 'showGridLines="0"'))) return 'applyEdit setSheetView not saved';
			return null;
		},
	},
	{
		id: 'xlsx.view-formulas-gridcolor-zoom-headings-attr',
		// Catches: Show Formulas still painting values, the Gridline color menu not repainting or not reaching the saved
		// colorId, ribbon zoom lost on a sheet switch or never saved as zoomScale, and the host `headings="hide"` option
		// dirtying the document or being saved.
		fn: async (page) => {
			const bytes = Array.from(readFileSync(join(HERE, '../../fixtures/generated/xlsx/structure_first_edit.xlsx')));
			await inEl(page, 'xlsx', async (el, sr, b) => { await el.loadBuffer(new Uint8Array(b), 'multi.xlsx'); }, bytes);
			await until(page, async () => (await counts(page)).gl > 0 && (await gridReady(page)), 8000);
			await settledGrid(page);
			await page.getByRole('tab', { name: 'View', exact: true }).click();
			const cellTexts = () => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-c')].map((e) => e.textContent));
			const formulas = page.getByRole('checkbox', { name: 'Show formulas in cells instead of their values on this sheet', exact: true });
			await inEl(page, 'xlsx', (el) => el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: 0, col: 0, text: '=SUM(B1:C1)' })));
			if (!(await until(page, async () => (await cellTexts()).includes('5')))) return `formula cell shows ${(await cellTexts()).slice(0, 3)}, want its value 5`;
			await formulas.click();
			if (!(await until(page, async () => (await cellTexts()).includes('=SUM(B1:C1)')))) return 'Show Formulas painted no formula text';
			if ((await formulas.getAttribute('aria-checked')) !== 'true') return 'Formulas checkbox not checked';
			if (!(await savedContains(page, 'xlsx', 'showFormulas="1"'))) return 'saved sheet has no showFormulas="1"';
			await formulas.click();
			if (!(await until(page, async () => !(await cellTexts()).includes('=SUM(B1:C1)')))) return 'Show Formulas did not turn off';
			// Gridline colour.
			await page.getByRole('button', { name: 'Gridline color of this sheet', exact: true }).click();
			await page.locator('.dm button', { hasText: 'Red' }).first().click();
			const lineBg = () => inEl(page, 'xlsx', (el, sr) => { const e = sr.querySelector('.xg-gl'); return e ? getComputedStyle(e).backgroundColor : null; });
			if (!(await until(page, async () => (await lineBg()) === 'rgb(255, 0, 0)'))) return `gridlines are ${await lineBg()}, want red`;
			if (!(await savedContains(page, 'xlsx', 'colorId="10"'))) return 'saved sheet has no colorId="10"';
			await page.getByRole('tab', { name: 'References', exact: true }).click();
			if (!(await until(page, async () => (await lineBg()) !== null && (await lineBg()) !== 'rgb(255, 0, 0)'))) return 'gridline colour leaked to the second sheet';
			await page.getByRole('tab', { name: 'Sheet1', exact: true }).click();
			if (!(await until(page, async () => (await lineBg()) === 'rgb(255, 0, 0)'))) return 'first sheet lost its gridline colour';
			// Zoom is per sheet and saved.
			const zoomText = () => page.locator('.sb .zl').textContent();
			await page.locator('.rb[aria-label="Zoom in"]').click();
			const z = await until(page, async () => { const t = await zoomText(); return t !== '100%' ? t : null; });
			if (!z) return 'zoom in did not change the zoom';
			const zoomNum = parseInt(z, 10);
			if (!(await savedContains(page, 'xlsx', `zoomScale="${zoomNum}"`))) return `saved sheet has no zoomScale="${zoomNum}"`;
			await page.getByRole('tab', { name: 'References', exact: true }).click();
			if (!(await until(page, async () => (await zoomText()) === '100%'))) return `second sheet shows ${await zoomText()}, want 100%`;
			await page.getByRole('tab', { name: 'Sheet1', exact: true }).click();
			if (!(await until(page, async () => (await zoomText()) === z))) return `first sheet zoom came back as ${await zoomText()}, want ${z}`;
			// Host headings option.
			await inEl(page, 'xlsx', (el) => el.setAttribute('headings', 'hide'));
			if (!(await until(page, async () => (await counts(page)).hd === 0))) return 'headings="hide" did not hide the headings';
			await inEl(page, 'xlsx', (el) => el.removeAttribute('headings'));
			if (!(await until(page, async () => (await counts(page)).hd > 0))) return 'removing headings did not restore them';
			return null;
		},
	},
	{
		id: 'xlsx.host-headings-attribute',
		// Catches: the host `headings="hide"` option dirtying the document or being saved on an untouched workbook.
		fn: async (page) => {
			await settledGrid(page);
			await inEl(page, 'xlsx', (el) => el.setAttribute('headings', 'hide'));
			if (!(await until(page, async () => (await counts(page)).hd === 0))) return 'headings="hide" did not hide the headings';
			await sleep(page, 700);
			if ((await dirtyText(page)) !== 'clean') return 'headings="hide" marked the document dirty';
			if (await savedContains(page, 'xlsx', 'showRowColHeaders')) return 'headings="hide" was written into the saved sheet';
			return null;
		},
	},
];

export async function runXlsxEditChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.XLSXEDIT_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((x) => x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					if (name === 'chromium') await context.grantPermissions(['clipboard-read', 'clipboard-write']);
					const page = await context.newPage(); if (process.env.XLSXEDIT_DEBUG) { page.on('console', (m) => console.log('console:', m.text())); page.on('pageerror', (e) => console.log('pageerror:', String(e).slice(0, 300))); }
					let msg;
					try {
						if (process.env.XLSXEDIT_THROTTLE && name === 'chromium') await (await context.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: Number(process.env.XLSXEDIT_THROTTLE) });
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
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
	const summary = `xlsx edit: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxEditChecks((process.env.SELECTION_BROWSERS || 'chromium,webkit,firefox').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
