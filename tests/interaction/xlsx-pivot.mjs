// SPDX-License-Identifier: MIT
/**
 * PivotTables of a file in a real browser (made and changed by hand: xlsx-pivot-edit.mjs): the header fill and bold grand totals are painted from the pivot's
 * built-in style, field buttons and expand/collapse boxes are drawn and take presses, the status bar names the
 * PivotTable while the active cell is inside one, typing into a pivot cell is refused with Excel's message and leaves
 * the cell alone, Insert Sheet Rows through a pivot is refused and moves nothing, and save then reopen keeps every pivot part byte for byte. Real fixtures from fixtures/real/xlsx.
 * Every wait is on page state, polled with a sync predicate.
 * Run: node tests/interaction/xlsx-pivot.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg;
 * NITRO_CHROME=/path/to/chrome picks a browser binary).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil, zipEntries, dirtyText } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const REAL = join(HERE, '../../fixtures/real/xlsx');
const REFUSAL = "We can't change this part of the PivotTable.";
const WOULD_MOVE = "We can't make this change for the selected cells because it will affect a PivotTable.";

const loadBytes = (page, bytes, name) =>
	inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a.bytes).buffer, a.name); }, { bytes: [...bytes], name });

/** Header rects locate a grid cell; the painted `.xg-c` (or its text span) under its centre carries the styles. */
const cellAt = (page, c, r) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((e) => +e.dataset.index === a.c)?.getBoundingClientRect();
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((e) => +e.dataset.index === a.r)?.getBoundingClientRect();
		if (!hc || !hr) return null;
		const x = hc.x + hc.width / 2, y = hr.y + hr.height / 2;
		const stack = sr.elementsFromPoint(x, y);
		const box = stack.find((n) => n.classList.contains('xg-c'));
		if (!box) return { x, y, text: '', fill: 'rgba(0, 0, 0, 0)', weight: 400, top: '0px', bottom: '0px' };
		const s = getComputedStyle(box);
		const inner = stack.find((n) => n.classList.contains('xg-tx'));
		const w = (e) => Number(getComputedStyle(e).fontWeight) || (getComputedStyle(e).fontWeight === 'bold' ? 700 : 400);
		return {
			x, y,
			text: (inner || box).textContent,
			fill: s.backgroundColor,
			weight: Math.max(w(box), inner ? w(inner) : 0),
			// Edges are a child `.xg-b` of the cell box.
			top: box.querySelector('.xg-b') ? getComputedStyle(box.querySelector('.xg-b')).borderTopWidth : '0px',
			bottom: box.querySelector('.xg-b') ? getComputedStyle(box.querySelector('.xg-b')).borderBottomWidth : '0px',
			rect: box.getBoundingClientRect().toJSON(),
		};
	}, { c, r });

const gridReady = (page) =>
	pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, (v) => v, { label: 'grid painted' });
/** Poll (state, not time) until the grid cell at header column `c` / header row `r` shows `want`. */
const cellText = async (page, c, r, want) => {
	const deadline = Date.now() + 10_000;
	for (;;) {
		const v = await cellAt(page, c, r);
		if (v && v.text === want) return v;
		if (Date.now() > deadline) throw new Error(`cell ${c},${r} is ${JSON.stringify(v && v.text)}, want ${JSON.stringify(want)}`);
		await new Promise((res) => setTimeout(res, 50));
	}
};
const openSheet = async (page, name, probe) => {
	await page.locator('.shbar .sheets [role=tab]', { hasText: new RegExp(`^${name}$`) }).click();
	await cellText(page, probe.c, probe.r, probe.text);
};
const waitHint = (page, match, label) =>
	pollUntil(page, () => {
		const h = document.querySelector('[data-pivot-hint]');
		return h && !h.hidden ? h.textContent : '';
	}, null, match, { label });
const clickCell = async (page, c, r) => {
	const v = await cellAt(page, c, r);
	await page.mouse.click(v.x, v.y);
};
const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const pivotParts = (buf) => {
	const z = zipEntries(buf);
	return Object.fromEntries(
		Object.keys(z).filter((n) => /^xl\/(pivotTables|pivotCache)\//.test(n)).sort().map((n) => [n, z[n]().toString('base64')]),
	);
};
const sameParts = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const CHECKS = [
	{
		id: 'xlsx.pivot-paint-refuse-save',
		// Catches: a pivot painted as plain cells (no header fill, grand total not bold), field buttons or boxes missing or
		// taking no press, the status bar not naming the PivotTable, typing into a pivot cell going through (or refused
		// without Excel's message), the refused cell still changing the document, and save/reopen rewriting a pivot part.
		fn: async (page) => {
			const file = join(REAL, 'poi-ExcelPivotTableSample.xlsx');
			const original = readFileSync(file);
			await loadBytes(page, original, 'pivot.xlsx');
			await gridReady(page);
			await openSheet(page, 'Tabelle2', { c: 0, r: 3, text: 'Zeilenbeschriftungen' });

			// Paint: A4 is in the header band, A7 is the grand-total row, B5 is a data cell, F5 is outside the pivot.
			const header = await cellAt(page, 0, 3);
			if (header.fill === 'rgba(0, 0, 0, 0)' || header.weight < 600) return `header A4 is fill ${header.fill} weight ${header.weight}`;
			const total = await cellAt(page, 0, 6);
			if (total.text !== 'Gesamtergebnis' || total.weight < 600) return `grand total A7 ${JSON.stringify(total.text)} weight ${total.weight}`;
			if (total.top === '0px') return 'no rule above the grand total row';
			const data = await cellAt(page, 1, 4);
			if (data.weight >= 600 || data.fill !== 'rgba(0, 0, 0, 0)') return `data cell B5 is styled: fill ${data.fill} weight ${data.weight}`;

			// Field buttons are drawn (Row Labels / Column Labels headers) and can be pressed; Alt+Down is their way for the keyboard.
			const buttons = await pollUntil(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-pv-field')].map((b) => ({ pe: getComputedStyle(b).pointerEvents, hidden: b.getAttribute('aria-hidden') })), null, (b) => b.length > 0 && b.every((x) => x.pe === 'auto'), { label: 'field buttons that take a press' });
			if (buttons.length < 2) return `${buttons.length} field buttons drawn on the pivot header, want 2 or more`;
			if (buttons.some((b) => b.hidden !== 'true')) return `field buttons are read out twice: ${JSON.stringify(buttons)}`;

			// Status bar: named while the active cell is in the pivot, gone outside it.
			await clickCell(page, 1, 4);
			await waitHint(page, (t) => /PivotTable1/.test(t) && !/read-only/.test(t), 'status hint on a pivot cell');
			await clickCell(page, 5, 9);
			await waitHint(page, (t) => t === '', 'status hint cleared outside the pivot');

			// Typing into the pivot is refused with Excel's message; the cell and the document stay as they were.
			await clickCell(page, 1, 4);
			await page.keyboard.type('9');
			const msg = await pollUntil(page, () => {
				const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=pivot-refusal-message]');
				return m ? m.textContent : '';
			}, null, (t) => t !== '', { label: 'refusal dialog' });
			if (msg !== REFUSAL) return `refusal message ${JSON.stringify(msg)}`;
			await page.locator('[data-testid=pivot-refusal-ok]').click();
			await pollUntil(page, () => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=pivot-refusal]'), null, (v) => v, { label: 'dialog closed' });
			const after = await cellAt(page, 1, 4);
			if (after.text !== data.text) return `typing changed B5 from ${JSON.stringify(data.text)} to ${JSON.stringify(after.text)}`;
			if ((await dirtyText(page)) !== 'clean') return 'a refused edit dirtied the document';
			await page.keyboard.press('Delete');
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=pivot-refusal]'), null, (v) => v, { label: 'Delete refused' });
			await page.locator('[data-testid=pivot-refusal-ok]').click();
			if ((await cellAt(page, 1, 4)).text !== data.text) return 'Delete cleared a pivot cell';

			// Beside the pivot a cell still edits; save keeps every pivot part byte for byte, and so does a second round.
			await clickCell(page, 5, 9);
			await page.keyboard.type('beside');
			await page.keyboard.press('Enter');
			await cellText(page, 5, 9, 'beside');
			const first = await saved(page);
			if (!sameParts(pivotParts(original), pivotParts(first))) return 'save rewrote a pivot part';
			if (Object.keys(pivotParts(first)).length < 4) return `saved package has ${Object.keys(pivotParts(first)).length} pivot parts`;
			await loadBytes(page, first, 'pivot-saved.xlsx');
			await gridReady(page);
			await openSheet(page, 'Tabelle2', { c: 0, r: 3, text: 'Zeilenbeschriftungen' });
			const again = await cellAt(page, 0, 3);
			if (again.fill === 'rgba(0, 0, 0, 0)' || again.weight < 600) return 'the reopened file lost the pivot header look';
			const second = await saved(page);
			if (!sameParts(pivotParts(original), pivotParts(second))) return 'save after reopen rewrote a pivot part';
			return null;
		},
	},
	{
		id: 'xlsx.pivot-compact-drill-boxes-and-indent',
		// Catches: expand/collapse boxes drawn on leaf rows or missing on parent rows of a two-level compact pivot, boxes
		// that take no press, and level-1 labels not indented.
		fn: async (page) => {
			await loadBytes(page, readFileSync(join(REAL, 'poi-WithChartSheet.xlsx')), 'chart-sheet.xlsx');
			await gridReady(page);
			await openSheet(page, 'Sheet4', { c: 0, r: 3, text: 'Row Labels' });
			const boxes = await pollUntil(
				page,
				() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-pv-drill')].map((b) => ({ state: b.dataset.pivotDrill, pe: getComputedStyle(b).pointerEvents })),
				null,
				(b) => b.length > 0 && b.every((x) => x.pe === 'auto'),
				{ label: 'expand/collapse boxes' },
			);
			if (boxes.length !== 4 || boxes.some((b) => b.state !== 'expanded')) return `drill boxes ${JSON.stringify(boxes)}, want 4 expanded`;
			const parent = await cellAt(page, 0, 4), leaf = await cellAt(page, 0, 5);
			// The label's left padding is the inline padding of the text box inside the cell.
			const padding = (at) => inEl(page, 'xlsx', (el, sr, a) => {
				const box = sr.elementsFromPoint(a.x, a.y).find((n) => n.style && n.style.paddingLeft);
				return box ? parseFloat(box.style.paddingLeft) : -1;
			}, at);
			const pLeaf = await padding(leaf), pParent = await padding(parent);
			if (!(pLeaf > 2) || !(pParent > 2)) return `label indent leaf ${pLeaf}px, parent ${pParent}px`;
			return null;
		},
	},
	{
		id: 'xlsx.pivot-insert-row-refused',
		// Catches: Insert Sheet Rows through a PivotTable moving its cached cells while the pivot part keeps the old
		// location (Excel then asks to repair the file), a refusal that does not say why, or one that still edits.
		fn: async (page) => {
			const original = readFileSync(join(REAL, 'poi-ExcelPivotTableSample.xlsx'));
			await loadBytes(page, original, 'pivot.xlsx');
			await gridReady(page);
			await openSheet(page, 'Tabelle2', { c: 0, r: 3, text: 'Zeilenbeschriftungen' });
			await clickCell(page, 1, 4);
			await waitHint(page, (t) => /PivotTable1/.test(t), 'status hint on a pivot cell');
			// The message box is awaited inside shellAction, so the call is not awaited here.
			await inEl(page, 'xlsx', (el) => { void el.shellAction('cmd', 'cells.insert-rows'); });
			const msg = await pollUntil(page, () => {
				const d = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-cs-msg');
				return d ? d.textContent : '';
			}, null, (t) => t !== '', { label: 'refusal message box' });
			if (msg !== WOULD_MOVE) return `refusal message ${JSON.stringify(msg)}`;
			// A real pointer click: the message box must receive it (the grid must not capture the pointer from the press).
			await page.locator('[data-testid=cells-shift-ok]').click();
			await pollUntil(page, () => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-cs-trap'), null, (v) => v, { label: 'message box closed' });
			const total = await cellAt(page, 0, 6);
			if (total.text !== 'Gesamtergebnis') return `grand total moved: A7 is ${JSON.stringify(total.text)}`;
			// The workbook is as it was: every part of the saved package equals the original's.
			const z0 = zipEntries(original), z1 = zipEntries(await saved(page));
			const changed = Object.keys(z0).filter((n) => !z1[n] || z0[n]().compare(z1[n]()) !== 0).concat(Object.keys(z1).filter((n) => !z0[n]));
			if (changed.length) return `a refused insert changed ${changed.join(', ')}`;
			if ((await dirtyText(page)) !== 'clean') return 'a refused insert dirtied the document';
			return null;
		},
	},
];

export async function runXlsxPivotChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch(name === 'chromium' ? { args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined } : {});
			try {
				for (const c of CHECKS.filter((k) => !process.env.PIVOT_ONLY || k.id.includes(process.env.PIVOT_ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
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
	const summary = `xlsx pivot tables: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxPivotChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
