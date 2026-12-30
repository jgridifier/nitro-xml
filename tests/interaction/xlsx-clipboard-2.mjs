// SPDX-License-Identifier: MIT
/**
 * xlsx copy, paste and move inside the workbook (#778): real Ctrl+C / Ctrl+V, the Paste Options button and a drag of
 * the selection border, on a block with a number format, a fill and a merge.
 * - Copy and paste brings the formats and the merge (the text clipboard carries none) and re-bases the formula.
 * - Paste Formatting writes formats only, as one undo step.
 * - Paste Options (button, or Ctrl then a letter) replaces the paste in one undo step; Escape and typing hide it.
 * - Dragging the border moves the cells (references follow), Ctrl+drag copies, a drop onto data asks first (Cancel
 *   changes nothing), Escape cancels, and a refusal of the engine is shown.
 * Waits on state only: nothing here sleeps. The system clipboard is not used: the editor's own copy pastes.
 * Run: node tests/interaction/xlsx-clipboard-2.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

const YELLOW = 'rgb(255, 255, 0)';

/**
 * `Data`: A1 = 1, B1 = 2, A2 = 1.5 and B2 = `A2*2` (3) in the style "0.00, bold, yellow fill, border", A3:B3 merged in
 * that style (text "wide"), G2 = 5 (plain).
 */
const workbook = () => {
	const sheet =
		`${XML}<worksheet ${NS}><sheetData>` +
		'<row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c></row>' +
		'<row r="2"><c r="A2" s="1"><v>1.5</v></c><c r="B2" s="1"><f>A2*2</f><v>3</v></c><c r="G2"><v>5</v></c></row>' +
		'<row r="3"><c r="A3" s="1" t="inlineStr"><is><t>wide</t></is></c><c r="B3" s="1"/></row>' +
		'</sheetData><mergeCells count="1"><mergeCell ref="A3:B3"/></mergeCells></worksheet>';
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/><bgColor indexed="64"/></patternFill></fill></fills><borders count="2"><border/><border><left style="thin"><color auto="1"/></left><right style="thin"><color auto="1"/></right><top style="thin"><color auto="1"/></top><bottom style="thin"><color auto="1"/></bottom></border></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf numFmtId="2" fontId="1" fillId="2" borderId="1" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1"/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', sheet],
	]);
};

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const ready = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);

/** The demo with this test's workbook loaded, an editor, with the host's `error` events recorded. */
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		window.__copies = 0;
		document.querySelector('nitro-xlsx').addEventListener('nitro-copy', () => window.__copies++);
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'clip.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', page.waitForFunction(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const b2 = sr.querySelector('[data-testid="cell-B2"]');
		return !!b2 && b2.textContent.trim() === '3.00';
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
};

const textOf = (r) => {
	const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
	return c ? c.textContent.trim() : '';
};
const shown = (page, ref) => page.evaluate(textOf, ref);
const waitShown = (page, ref, want) => pollUntil(page, textOf, ref, (t) => t === want, { timeout: TIMEOUT, label: `${ref} shows ${JSON.stringify(want)}` });
const fillOf = (page, ref) =>
	page.evaluate((r) => {
		const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
		return c ? getComputedStyle(c).backgroundColor : '';
	}, ref);
const waitFill = (page, ref, want) => pollUntil(page, (r) => {
	const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
	return c ? getComputedStyle(c).backgroundColor : '';
}, ref, (f) => f === want, { timeout: TIMEOUT, label: `${ref} is filled ${want}` });
const widthOf = (page, ref) =>
	page.evaluate((r) => {
		const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
		return c ? c.getBoundingClientRect().width : 0;
	}, ref);
const waitFormulaBar = (page, want) => pollUntil(page, () => {
	const f = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-field');
	return f ? f.textContent.trim() : '';
}, null, (t) => t === want, { timeout: TIMEOUT, label: `formula bar reads ${want}` });
const errors = (page) => page.evaluate(() => window.__errors.slice());
const noErrors = async (page) => {
	const e = await errors(page);
	return e.length ? `errors: ${JSON.stringify(e)}` : null;
};
const present = (page, testid) => page.evaluate((t) => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="${t}"]`), testid);
const waitPresent = (page, testid, want) => pollUntil(page, (t) => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="${t}"]`), testid, (v) => v === want, { timeout: TIMEOUT, label: `${testid} ${want ? 'shown' : 'gone'}` });

/** Where grid cell (col, row) is on screen, from the cells A1, B1 and A3, which this workbook always paints. */
const grids = new WeakMap();
const grid = async (page) => {
	if (grids.has(page)) return grids.get(page);
	const rects = await pollUntil(page, () => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		return ['A1', 'B1', 'A2'].map((r) => {
			const c = sr.querySelector(`[data-testid="cell-${r}"]`);
			if (!c) return null;
			const b = c.getBoundingClientRect();
			return { x: b.x, y: b.y, width: b.width, height: b.height };
		});
	}, null, (rs) => rs.every((b) => b && b.width > 0 && b.height > 0), { timeout: TIMEOUT, label: 'A1, B1 and A2 are not painted' });
	const [a1, b1, a2] = rects;
	const w = b1.x - a1.x;
	const h = a2.y - a1.y;
	const at = (col, row) => ({ x: a1.x + w * col + w / 2, y: a1.y + h * row + h / 2 });
	at.w = w;
	at.h = h;
	grids.set(page, at);
	return at;
};
const click = async (page, col, row) => {
	const p = (await grid(page))(col, row);
	await page.mouse.click(p.x, p.y);
};
/** Selects the cells from (c0, r0) to (c1, r1) with the mouse. */
const select = async (page, [c0, r0], [c1, r1]) => {
	await click(page, c0, r0);
	if (c1 === c0 && r1 === r0) return;
	const at = await grid(page);
	const q = at(c1, r1);
	await page.keyboard.down('Shift');
	await page.mouse.click(q.x, q.y);
	await page.keyboard.up('Shift');
};
/** Real Ctrl+C on the selection. The editor has the copy once the engine reports it; a paste before that has nothing to paste. */
const copy = async (page) => {
	const before = await page.evaluate(() => window.__copies);
	await page.keyboard.press('Control+c');
	await step('the copy is taken', pollUntil(page, () => window.__copies, null, (n) => n > before, { timeout: TIMEOUT, label: 'the editor announces the copy' }));
};
/** Real Ctrl+C on the cells, then real Ctrl+V on the cell at `to`. */
const copyPaste = async (page, from, to) => {
	await select(page, ...from);
	await copy(page);
	await click(page, ...to);
	await page.keyboard.press('Control+v');
};

/** The point on the left border of cell (col, row), where a press grabs the selection. */
const borderPoint = async (page, col, row) => {
	const at = await grid(page);
	const p = at(col, row);
	return { x: p.x - at.w / 2 + 1, y: p.y };
};
const moving = (page) => page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.v').classList.contains('nx-move-cur'));
/** Presses the border of the selected cell (col, row) and drags to the middle of (toCol, toRow), without letting go. */
const dragTo = async (page, [col, row], [toCol, toRow]) => {
	const at = await grid(page);
	const from = await borderPoint(page, col, row);
	await page.mouse.move(from.x, from.y);
	await step('the border shows the move cursor', pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.v').classList.contains('nx-move-cur'), null, (v) => v, { timeout: TIMEOUT, label: 'move cursor over the border' }));
	await page.mouse.down();
	const to = at(toCol, toRow);
	await page.mouse.move(to.x, to.y, { steps: 6 });
};
const tipText = (page) => page.evaluate(() => {
	const t = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="move-tip"]');
	return t ? t.textContent.trim() : '';
});
const waitTip = (page, want) => pollUntil(page, () => {
	const t = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="move-tip"]');
	return t ? t.textContent.trim() : '';
}, null, (v) => v === want, { timeout: TIMEOUT, label: `drag tooltip reads ${want}` });

export { open, grid, select, copyPaste };

const CHECKS = [
	{
		id: 'xlsx.copy-paste-in-workbook-keeps-formats-and-merge',
		// Catches: #778, a Ctrl+C / Ctrl+V inside the workbook that brings only the text: 1.5 without the number format,
		// no fill, no merge, or a formula still reading the cells it was copied from.
		fn: async (page) => {
			await copyPaste(page, [[0, 1], [1, 2]], [3, 5]);
			await step('D6 shows the number format', waitShown(page, 'D6', '1.50'));
			await step('E6 shows its sum', waitShown(page, 'E6', '3.00'));
			await step('D6 keeps the fill', waitFill(page, 'D6', YELLOW));
			await step('D7 keeps the text', waitShown(page, 'D7', 'wide'));
			const one = await widthOf(page, 'D6');
			const merged = await widthOf(page, 'D7');
			if (!(merged > one * 1.5)) return `D7 is ${merged}px wide next to a ${one}px cell: the merge did not come along`;
			await click(page, 4, 5);
			await step('E6 is re-based', waitFormulaBar(page, '=D6*2'));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.paste-over-a-larger-selection-fills-it',
		// Catches: a copied cell pasted over a selection (D6:D9) landing in the first cell only, the copies without the
		// number format and fill, a selection that is not a whole multiple of the block being tiled anyway, and a fill that
		// takes more than one undo step.
		fn: async (page) => {
			await select(page, [0, 1], [0, 1]);
			await copy(page);
			await select(page, [3, 5], [3, 8]);
			await page.keyboard.press('Control+v');
			for (const r of ['D6', 'D7', 'D8', 'D9']) {
				await step(`${r} takes the copy`, waitShown(page, r, '1.50'));
				await step(`${r} takes the fill`, waitFill(page, r, YELLOW));
			}
			if ((await shown(page, 'D10')) !== '') return `D10 shows ${await shown(page, 'D10')}: the fill went past the selection`;
			await page.keyboard.press('Control+z');
			await step('one undo empties the selection', waitShown(page, 'D9', ''));
			await step('one undo empties D6 too', waitShown(page, 'D6', ''));
			// A 2 by 2 block over 2 rows is a whole multiple; over 3 rows it is not: the block lands once.
			await select(page, [0, 1], [1, 2]);
			await copy(page);
			await select(page, [3, 5], [4, 7]);
			await page.keyboard.press('Control+v');
			await step('the block lands once', waitShown(page, 'E6', '3.00'));
			if ((await shown(page, 'D8')) !== '') return `D8 shows ${await shown(page, 'D8')}: a selection that is not a whole multiple was tiled`;
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.paste-formatting-changes-formats-only',
		// Catches: Paste Formatting that also writes the copied value or formula, that leaves the target unformatted, or
		// that takes more than one undo step.
		fn: async (page) => {
			await select(page, [0, 1], [0, 1]);
			await copy(page);
			await click(page, 6, 1);
			await page.evaluate(() => document.querySelector('nitro-xlsx').shellAction('cmd', 'home.paste-formatting'));
			await step('G2 takes the number format', waitShown(page, 'G2', '5.00'));
			await step('G2 takes the fill', waitFill(page, 'G2', YELLOW));
			await step('G2 keeps its value', waitFormulaBar(page, '5'));
			await page.keyboard.press('Control+z');
			await step('one undo takes the formats back', waitShown(page, 'G2', '5'));
			if ((await fillOf(page, 'G2')) === YELLOW) return 'G2 still has the fill after one undo';
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.paste-options-replaces-the-paste-in-one-undo-step',
		// Catches: a Paste Options choice that stacks a second undo step on the first paste, or does not replace it; a
		// button without a name or missing after a paste; and Ctrl then a letter that does nothing.
		fn: async (page) => {
			await copyPaste(page, [[0, 1], [1, 1]], [3, 5]);
			await step('paste lands', waitShown(page, 'E6', '3.00'));
			await step('Paste Options button shows', waitPresent(page, 'paste-options', true));
			const name = await page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="paste-options"]').getAttribute('aria-label'));
			if (!/Paste Options/.test(name || '')) return `the button's accessible name is ${JSON.stringify(name)}`;
			const where = await page.evaluate(() => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				const b = sr.querySelector('[data-testid="paste-options"]').getBoundingClientRect();
				const e6 = sr.querySelector('[data-testid="cell-E6"]').getBoundingClientRect();
				return { dx: b.left - e6.right, dy: b.top - e6.bottom };
			});
			if (where.dx < -2 || where.dx > 30 || where.dy < -2 || where.dy > 30) return `the button is not at the bottom-right of the pasted range: ${JSON.stringify(where)}`;
			await page.locator('[data-testid="paste-options"]').click();
			await step('menu opens', waitPresent(page, 'paste-options-menu', true));
			await page.locator('[data-testid="paste-option-values"]').click();
			await step('Values drops the formats', waitFill(page, 'D6', 'rgba(0, 0, 0, 0)'));
			await step('Values keeps the number', waitShown(page, 'D6', '1.5'));
			// Ctrl on its own, then V: the keyboard way to the same option.
			await step('the button follows the new paste', waitPresent(page, 'paste-options', true));
			await page.keyboard.press('Control');
			await step('Ctrl opens the options', waitPresent(page, 'paste-options-menu', true));
			await page.keyboard.press('p');
			await step('Paste (keep source formatting) brings the fill back', waitFill(page, 'D6', YELLOW));
			await page.keyboard.press('Control+z');
			await step('one undo returns to before the paste', waitShown(page, 'D6', ''));
			await step('one undo empties the rest', waitShown(page, 'E6', ''));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.paste-special-link-no-borders-widths-and-operations',
		// Catches: a Paste Link that writes the value, or that doesn't follow the cell it reads; No Borders that keeps them or
		// drops the fill; Keep Column Widths that leaves the columns; a dialog that opens without its options, takes no letter
		// keys, or adds to the cells with the wrong number; and any of them taking more than one undo step.
		fn: async (page) => {
			const cmd = (id) => page.evaluate((c) => void document.querySelector('nitro-xlsx').shellAction('cmd', c), `home.${id}`);
			const borderOf = (r) => {
				const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
				return c ? !!c.querySelector('.xg-b') : null;
			};
			await select(page, [0, 1], [1, 1]);
			await copy(page);
			await click(page, 3, 5);
			await cmd('paste-link');
			await step('the link shows the value', waitShown(page, 'E6', '3.00'));
			await click(page, 3, 5);
			await step('the link is a formula', waitFormulaBar(page, '=A2'));
			await click(page, 0, 1);
			await page.keyboard.type('4');
			await page.keyboard.press('Enter');
			await step('the link follows its cell', waitShown(page, 'D6', '4.00'));

			await select(page, [0, 1], [1, 1]);
			await copy(page);
			await click(page, 3, 7);
			await page.keyboard.press('Control+v');
			await step('a plain paste keeps the borders', pollUntil(page, borderOf, 'D8', (b) => b === true, { timeout: TIMEOUT, label: 'D8 has a border' }));
			await click(page, 3, 9);
			await cmd('paste-no-borders');
			await step('No Borders keeps the fill', waitFill(page, 'D10', YELLOW));
			if ((await page.evaluate(borderOf, 'D10')) !== false) return 'No Borders pasted the borders';

			await page.evaluate(() => document.querySelector('nitro-xlsx').document.applyEdit(JSON.stringify({ command: 'setColumnWidth', sheet: 0, cols: [6], width: 20 })));
			await click(page, 6, 1);
			await copy(page);
			const narrow = await widthOf(page, 'E12');
			await click(page, 4, 11);
			await cmd('paste-column-widths');
			await step('the column is as wide as the copied one', pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.getBoundingClientRect().width, 'E12', (w) => w > narrow * 1.5, { timeout: TIMEOUT, label: 'E12 is wide' }));
			await step('with the value', waitShown(page, 'E12', '5'));
			await page.keyboard.press('Control+z');
			await step('one undo takes the value back', waitShown(page, 'E12', ''));
			await step('and the width', pollUntil(page, (r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.getBoundingClientRect().width, 'E12', (w) => Math.abs(w - narrow) < 1, { timeout: TIMEOUT, label: 'E12 is narrow again' }));

			// G2 (5) added to A1 (1) from the dialog, by its letters.
			await click(page, 0, 0);
			await page.keyboard.press('Control+Alt+v');
			await step('the dialog opens', page.getByTestId('paste-special-dialog').waitFor({ timeout: TIMEOUT }));
			await page.keyboard.press('v');
			await page.keyboard.press('d');
			const picked = await page.evaluate(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('[data-testid=paste-special-dialog] input:checked')].map((i) => i.value).join());
			if (picked !== 'values,add') return `the letters V and D pick ${picked}`;
			await page.keyboard.press('Enter');
			await step('Add adds', waitShown(page, 'A1', '6'));
			await page.keyboard.press('Control+z');
			await step('one undo takes it back', waitShown(page, 'A1', '1'));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.paste-options-hides-on-escape-and-typing',
		// Catches: a Paste Options button that stays after Escape or after the next edit.
		fn: async (page) => {
			await copyPaste(page, [[0, 1], [0, 1]], [3, 5]);
			await step('Paste Options button shows', waitPresent(page, 'paste-options', true));
			await page.keyboard.press('Escape');
			await step('Escape hides it', waitPresent(page, 'paste-options', false));
			await copyPaste(page, [[0, 1], [0, 1]], [3, 7]);
			await step('Paste Options button shows again', waitPresent(page, 'paste-options', true));
			await page.keyboard.type('9');
			await step('typing hides it', waitPresent(page, 'paste-options', false));
			await page.keyboard.press('Escape');
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.drag-move-by-the-border-updates-references',
		// Catches: a border that does not show the move cursor; a drag that copies instead of moving; a formula reading
		// the moved cell that still points at the old place; no outline or address while dragging; a move that takes
		// more than one undo step.
		fn: async (page) => {
			await select(page, [0, 1], [0, 1]);
			await dragTo(page, [0, 1], [3, 8]);
			await step('the tooltip names the target', waitTip(page, 'D9'));
			if (!(await present(page, 'move-target'))) return 'no target outline while dragging';
			await page.mouse.up();
			await step('D9 holds the moved cell', waitShown(page, 'D9', '1.50'));
			await step('A2 left', waitShown(page, 'A2', ''));
			await step('B2 still shows 3.00', waitShown(page, 'B2', '3.00'));
			await click(page, 1, 1);
			await step('B2 follows the move', waitFormulaBar(page, '=D9*2'));
			if (await present(page, 'move-target')) return 'the outline stays after the drop';
			await page.keyboard.press('Control+z');
			await step('one undo puts A2 back', waitShown(page, 'A2', '1.50'));
			await step('one undo empties D9', waitShown(page, 'D9', ''));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.ctrl-drag-copies',
		// Catches: Ctrl+drag moving the cells, or copying them with the formulas that read the source rewritten.
		fn: async (page) => {
			await select(page, [0, 1], [0, 1]);
			await page.keyboard.down('Control');
			await dragTo(page, [0, 1], [3, 8]);
			await page.mouse.up();
			await page.keyboard.up('Control');
			await step('D9 holds the copy', waitShown(page, 'D9', '1.50'));
			await step('D9 keeps the fill', waitFill(page, 'D9', YELLOW));
			await step('A2 stays', waitShown(page, 'A2', '1.50'));
			await click(page, 1, 1);
			await step('B2 still reads A2', waitFormulaBar(page, '=A2*2'));
			await page.keyboard.press('Control+z');
			await step('one undo takes the copy back', waitShown(page, 'D9', ''));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.drag-onto-data-asks-and-cancel-changes-nothing',
		// Catches: a drop that overwrites data without asking, or that still changes cells after Cancel.
		fn: async (page) => {
			await select(page, [0, 1], [0, 1]);
			await dragTo(page, [0, 1], [6, 1]);
			await page.mouse.up();
			await step('the question shows', waitPresent(page, 'clip-replace', true));
			const text = await page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="clip-replace-text"]').textContent.trim());
			if (text !== "There's already data here. Do you want to replace it?") return `the question reads ${JSON.stringify(text)}`;
			await page.locator('[data-testid="clip-replace-cancel"]').click();
			await step('the question closes', waitPresent(page, 'clip-replace', false));
			if ((await shown(page, 'G2')) !== '5') return `G2 shows ${await shown(page, 'G2')} after Cancel`;
			if ((await shown(page, 'A2')) !== '1.50') return `A2 shows ${await shown(page, 'A2')} after Cancel`;
			await select(page, [0, 1], [0, 1]);
			await dragTo(page, [0, 1], [6, 1]);
			await page.mouse.up();
			await step('the question shows again', waitPresent(page, 'clip-replace', true));
			await page.locator('[data-testid="clip-replace-ok"]').click();
			await step('G2 takes the cell', waitShown(page, 'G2', '1.50'));
			await step('A2 left', waitShown(page, 'A2', ''));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.drag-escape-cancels',
		// Catches: a drag that still moves the cells after Escape, or leaves the outline or tooltip on screen.
		fn: async (page) => {
			await select(page, [0, 1], [0, 1]);
			await dragTo(page, [0, 1], [3, 8]);
			await step('the outline shows', waitPresent(page, 'move-target', true));
			await page.keyboard.press('Escape');
			await step('the outline goes', waitPresent(page, 'move-target', false));
			await page.mouse.up();
			if ((await shown(page, 'A2')) !== '1.50') return `A2 shows ${await shown(page, 'A2')} after Escape`;
			if ((await shown(page, 'D9')) !== '') return `D9 shows ${await shown(page, 'D9')} after Escape`;
			if ((await tipText(page)) !== '') return 'the tooltip stays after Escape';
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.drag-refused-move-says-why-and-changes-nothing',
		// Catches: an engine refusal swallowed (no message, nothing reported) or one that leaves the cells half moved.
		fn: async (page) => {
			// B2 onto A3, a cell of the merged A3:B3: the engine refuses to cover half a merge.
			await select(page, [1, 1], [1, 1]);
			await dragTo(page, [1, 1], [0, 2]);
			await page.mouse.up();
			await step('the question shows', waitPresent(page, 'clip-replace', true));
			await page.locator('[data-testid="clip-replace-ok"]').click();
			await step('the refusal is shown', waitPresent(page, 'name-box-alert', true));
			const said = await page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="name-box-alert-text"]').textContent);
			if (!/merged cell/i.test(said)) return `the message is ${JSON.stringify(said)}`;
			await page.locator('[data-testid="name-box-alert-ok"]').click();
			await step('the message closes', waitPresent(page, 'name-box-alert', false));
			if ((await shown(page, 'B2')) !== '3.00') return `B2 shows ${await shown(page, 'B2')} after the refusal`;
			if ((await shown(page, 'A3')) !== 'wide') return `A3 shows ${await shown(page, 'A3')} after the refusal`;
			const e = await errors(page);
			if (!e.some((x) => x.code === 'move_cells_merge')) return `the host was not told: ${JSON.stringify(e)}`;
			return null;
		},
	},
	{
		id: 'xlsx.cut-paste-refused-says-why-and-changes-nothing',
		// Catches: a refused Ctrl+X / Ctrl+V (the engine would not move the cells) that shows nothing, so the paste looks like it did nothing; or one that leaves the cells half moved.
		fn: async (page) => {
			// B2 cut, pasted onto A3, a cell of the merged A3:B3: the engine refuses to cover half a merge.
			await select(page, [1, 1], [1, 1]);
			await page.keyboard.press('Control+x');
			await step('the cut is marked', pollUntil(page, () => !!document.querySelector('nitro-xlsx')._nxCut, null, (v) => v === true, { timeout: TIMEOUT, label: 'the cut is marked' }));
			await click(page, 0, 2);
			await page.keyboard.press('Control+v');
			await step('the refusal is shown', waitPresent(page, 'name-box-alert', true));
			const said = await page.evaluate(() => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				return { text: sr.querySelector('[data-testid="name-box-alert-text"]').textContent, box: sr.querySelector('[data-testid="name-box-alert"]').textContent };
			});
			if (!/merged cell/i.test(said.text)) return `the message is ${JSON.stringify(said.text)}`;
			if (!said.box.includes('Paste')) return `the box is not titled Paste: ${JSON.stringify(said.box)}`;
			await page.locator('[data-testid="name-box-alert-ok"]').click();
			await step('the message closes', waitPresent(page, 'name-box-alert', false));
			if ((await shown(page, 'B2')) !== '3.00') return `B2 shows ${await shown(page, 'B2')} after the refusal`;
			if ((await shown(page, 'A3')) !== 'wide') return `A3 shows ${await shown(page, 'A3')} after the refusal`;
			const e = await errors(page);
			if (!e.some((x) => x.code === 'move_cells_merge')) return `the host was not told: ${JSON.stringify(e)}`;
			return null;
		},
	},
];

export async function runXlsxClipboard2Checks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						await grid(page);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
						const seen = await page.evaluate(() => ({ errors: window.__errors, bar: (document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-field') || {}).textContent, cells: ['A2', 'B2', 'D6', 'E6', 'D9', 'G2'].map((r) => { const n = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`); return `${r}=${n ? n.textContent.trim() : '-'}`; }) })).catch(() => null);
						msg += ` (page: ${JSON.stringify(seen)})`;
					}
					if (msg && process.env.SHOT) await page.screenshot({ path: join(process.env.SHOT, `${c.id}.png`) });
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
	const summary = `xlsx clipboard 2: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxClipboard2Checks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
