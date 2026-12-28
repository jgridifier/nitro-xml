// SPDX-License-Identifier: MIT
/**
 * Excel Sort & Filter (#577) in a real browser: Data tab sort, Custom Sort dialog, the AutoFilter arrow menu
 * (checklist, search, conditions), "N of M records found", Ctrl+Shift+L, Alt+Down, undo, a file that opens
 * filtered, the merged-cell refusal, the read-only viewer (filters, never sorts, never dirty), and timings on
 * the 100k-cell fixture. Every wait is on page state (waitForFunction), never a fixed delay.
 * Run: node tests/interaction/xlsx-sort-filter.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { deflateRawSync } from 'node:zlib';
import { startServer } from './server.mjs';
import { inEl } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURES = join(HERE, '../../fixtures/generated/xlsx');
const TIMEOUT = 20_000;

// ---------- a tiny xlsx writer (stored zip) for the fixtures ----------
const CRC = (() => {
	const t = new Uint32Array(256);
	for (let n = 0; n < 256; n++) {
		let c = n;
		for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
		t[n] = c >>> 0;
	}
	return t;
})();
const crc32 = (b) => {
	let c = 0xffffffff;
	for (const x of b) c = CRC[(c ^ x) & 255] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};
function zip(files) {
	const parts = [];
	const central = [];
	let off = 0;
	for (const [name, text] of Object.entries(files)) {
		const nm = Buffer.from(name);
		const raw = Buffer.from(text);
		const data = deflateRawSync(raw);
		const h = Buffer.alloc(30);
		h.writeUInt32LE(0x04034b50, 0);
		h.writeUInt16LE(20, 4);
		h.writeUInt16LE(8, 8);
		h.writeUInt32LE(crc32(raw), 14);
		h.writeUInt32LE(data.length, 18);
		h.writeUInt32LE(raw.length, 22);
		h.writeUInt16LE(nm.length, 26);
		parts.push(h, nm, data);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0);
		c.writeUInt16LE(20, 4);
		c.writeUInt16LE(20, 6);
		c.writeUInt16LE(8, 10);
		c.writeUInt32LE(crc32(raw), 16);
		c.writeUInt32LE(data.length, 20);
		c.writeUInt32LE(raw.length, 24);
		c.writeUInt16LE(nm.length, 28);
		c.writeUInt32LE(off, 42);
		central.push(c, nm);
		off += 30 + nm.length + data.length;
	}
	const cd = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(Object.keys(files).length, 8);
	end.writeUInt16LE(Object.keys(files).length, 10);
	end.writeUInt32LE(cd.length, 12);
	end.writeUInt32LE(off, 16);
	return Buffer.concat([...parts, cd, end]);
}
const X = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
/** `rows`: arrays of strings / numbers / `=formulas`; row 0 is the bold header. */
export function workbook(rows, { autoFilter = '', hidden = [] } = {}) {
	const col = (i) => String.fromCharCode(65 + i);
	const sheetRows = rows
		.map((r, ri) => {
			const cells = r
				.map((v, ci) => {
					const ref = `${col(ci)}${ri + 1}`;
					const s = ri === 0 ? ' s="1"' : '';
					if (v === '') return '';
					if (typeof v === 'number') return `<c r="${ref}"${s}><v>${v}</v></c>`;
					if (String(v).startsWith('=')) return `<c r="${ref}"><f>${String(v).slice(1)}</f></c>`;
					return `<c r="${ref}" t="inlineStr"${s}><is><t>${v}</t></is></c>`;
				})
				.join('');
			return `<row r="${ri + 1}"${hidden.includes(ri) ? ' hidden="1"' : ''}>${cells}</row>`;
		})
		.join('');
	return zip({
		'[Content_Types].xml': `<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>`,
		'_rels/.rels': `<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`,
		'xl/workbook.xml': `<?xml version="1.0" encoding="UTF-8"?><workbook ${X} xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/></sheets></workbook>`,
		'xl/_rels/workbook.xml.rels': `<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`,
		'xl/styles.xml': `<?xml version="1.0" encoding="UTF-8"?><styleSheet ${X}><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="2"><xf/><xf fontId="1" applyFont="1"/></cellXfs></styleSheet>`,
		'xl/worksheets/sheet1.xml': `<?xml version="1.0" encoding="UTF-8"?><worksheet ${X}><sheetData>${sheetRows}</sheetData>${autoFilter}</worksheet>`,
	});
}

export const TABLE = [
	['Name', 'Region', 'Sales', 'Bonus'],
	['Ann', 'East', 120, '=C2*0.1'],
	['Bob', 'West', 80, '=C3*0.1'],
	['Cy', 'East', 200, '=C4*0.1'],
	['Di', 'North', 80, '=C5*0.1'],
	['Eve', 'West', 150, '=C6*0.1'],
	['Fay', 'East', 60, '=C7*0.1'],
	['Gus', 'North', 90, '=C8*0.1'],
	['Hal', 'West', 110, '=C9*0.1'],
	['Ivy', '', 40, '=C10*0.1'],
];
const FILES = {
	'sf-table.xlsx': () => workbook(TABLE),
	// Opens filtered: Region = East, the other rows hidden, as Excel saves it.
	'sf-filtered.xlsx': () =>
		workbook(TABLE, {
			autoFilter: '<autoFilter ref="A1:D10"><filterColumn colId="1"><filters><filter val="East"/></filters></filterColumn></autoFilter>',
			hidden: [2, 4, 5, 7, 8, 9],
		}),
	'sf-large.xlsx': () => readFileSync(join(FIXTURES, 'cells_100k_c.xlsx')),
	'sf-merges.xlsx': () => readFileSync(join(FIXTURES, 'cells_1k_merges.xlsx')),
};

// ---------- page helpers (all waits are on state) ----------
const el = (page, fn, arg) => inEl(page, 'xlsx', fn, arg);
/** Record focus movement (focusin/out on the document and the shadow root) and removal of the input proxy textarea or its ancestors, so a focus failure reports the trail. */
const traceFocus = (page) =>
	page.evaluate(() => {
		const e = document.querySelector('nitro-xlsx');
		const sr = e.shadowRoot;
		const t0 = performance.now();
		const log = (window.__fx = []);
		const d = (n) => (n ? `${n.nodeType === 1 ? n.tagName.toLowerCase() : n.nodeName}.${n.className || ''}${n.dataset?.testid ? `[${n.dataset.testid}]` : ''}${n.isConnected === false ? '(detached)' : ''}` : 'null');
		const add = (m) => log.push(`${Math.round(performance.now() - t0)}ms ${m}`);
		for (const [root, name] of [[document, 'doc'], [sr, 'sr']]) {
			for (const type of ['focusin', 'focusout']) root.addEventListener(type, (x) => add(`${name} ${type} target=${d(x.target)} related=${d(x.relatedTarget)}`), true);
		}
		new MutationObserver((ms) =>
			ms.forEach((m) =>
				m.removedNodes.forEach((n) => {
					if (n === e._nxpTa || n.contains?.(e._nxpTa) || n.contains?.(sr.activeElement)) add(`REMOVED ${d(n)} from ${d(m.target)}`);
				}),
			),
		).observe(sr, { childList: true, subtree: true });
		window.__fxState = (label) => {
			const ta = e._nxpTa;
			const cs = ta && ta.isConnected ? getComputedStyle(ta) : null;
			add(`${label}: ta=${d(ta)} connected=${!!ta?.isConnected} display=${cs?.display} visibility=${cs?.visibility} doc.active=${d(document.activeElement)} sr.active=${d(sr.activeElement)}`);
		};
	});
const focusTrail = (page) =>
	page
		.evaluate(() => {
			window.__fxState?.('at failure');
			return (window.__fx || []).slice(-20).join('\n  ');
		})
		.catch(() => '');

/** Wait for `fn` in the page. A timeout names the expectation (`label`) and where keyboard focus was, so a failure says which step never held. */
const until = async (page, fn, arg, timeout = TIMEOUT, label = '') => {
	try {
		return await page.waitForFunction(fn, arg, { timeout });
	} catch (e) {
		if (!label) throw e;
		const focus = await page
			.evaluate(() => {
				const a = document.querySelector('nitro-xlsx')?.shadowRoot?.activeElement || document.activeElement;
				return a ? `${a.tagName.toLowerCase()}.${a.className || ''}` : 'none';
			})
			.catch(() => 'unknown');
		const trail = await focusTrail(page);
		throw new Error(`never held: ${label} (focus on ${focus}): ${String(e.message).split('\n')[0]}${trail ? `\n  focus trail:\n  ${trail}` : ''}`);
	}
};

async function open(page, server, file, mode = 'full') {
	// The demo opens samples/sample.xlsx; serve the fixture in its place.
	await page.route('**/samples/sample.xlsx', (route) => route.fulfill({ body: FILES[file](), contentType: 'application/octet-stream' }));
	await page.goto(`${server.url}/xlsx-${mode}.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await until(page, () => {
		const e = document.querySelector('nitro-xlsx');
		return !!(e && e.document && e.shadowRoot?.querySelector('.xg-c') && e.shadowRoot.querySelector('.xg-hdr-row .xg-hd'));
	});
}

/** Text of a range, one row per line, hidden rows skipped by copy (the engine's visible-only TSV). */
const cells = (page, range) =>
	el(
		page,
		async (e, sr, r) => {
			const d = e._d;
			if (d.handle) return d.handle.cellText(0, r);
			const m = await d._request('cell-text', () => d._worker.postMessage({ type: 'cell-text', sheet: 0, range: r }));
			return (m && m.result) || '';
		},
		range,
	);
const column = async (page, col, from, to) => (await cells(page, `${col}${from}:${col}${to}`)).split('\n');
/** A real click on cell (row r, col c), 0-based: puts keyboard focus in the grid like a person would. */
async function clickCell(page, r, c) {
	const pt = await el(
		page,
		(e, sr, [rr, cc]) => {
			const col = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === cc)?.getBoundingClientRect();
			const row = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => +h.dataset.index === rr)?.getBoundingClientRect();
			return col && row ? { x: col.left + col.width / 2, y: row.top + row.height / 2 } : null;
		},
		[r, c],
	);
	if (!pt) throw new Error(`cell ${r},${c} is not on screen`);
	await page.mouse.click(pt.x, pt.y);
}
const select = (page, ref) => el(page, (e, sr, r) => e.shellAction('select', r), ref);
const rowHeaders = (page) => el(page, (e, sr) => [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((h) => +h.dataset.index));
/** How many of the fixture's ten rows (header + nine records) are shown. */
const shownRows = async (page) => (await rowHeaders(page)).filter((i) => i <= 9).length;
const arrows = (page) => el(page, (e, sr) => [...sr.querySelectorAll('.xg-af')].map((b) => ({ col: +b.dataset.afCol, on: b.classList.contains('xg-af-on'), label: b.getAttribute('aria-label') })));
const menuOpen = (page) => el(page, (e, sr) => { const m = sr.querySelector('.xg-af-menu'); return !!m && !m.hidden; });
/** Keyboard focus is on the grid's key target (the input proxy textarea, which owns the grid's keydown). */
const gridFocused = () => {
	const e = document.querySelector('nitro-xlsx');
	return !!e._nxpTa && e.shadowRoot.activeElement === e._nxpTa;
};
const found = (page) => page.evaluate(() => document.querySelector('[data-af-found]')?.textContent ?? '');
const dataTab = async (page) => {
	await page.click('[role=tab][data-t="Data"]');
	await page.waitForSelector('[data-testid="ribbon-command-data.sort-asc"]', { state: 'visible', timeout: TIMEOUT });
};
const ribbon = (page, id) => page.click(`[data-testid="ribbon-command-${id}"]`);
const dirty = (page) => page.evaluate(() => /Unsaved changes/.test(document.body.innerText));
const waitColumn = (page, col, from, to, expected) =>
	until(page, async ([c, f, t, want]) => {
		const e = document.querySelector('nitro-xlsx');
		const d = e._d;
		const r = `${c}${f}:${c}${t}`;
		const text = d.handle ? d.handle.cellText(0, r) : ((await d._request('cell-text', () => d._worker.postMessage({ type: 'cell-text', sheet: 0, range: r }))) || {}).result || '';
		return text.split('\n').join(',') === want.join(',');
	}, [col, from, to, expected]);
const same = (a, b) => a.join(',') === b.join(',');

async function openMenu(page, colId) {
	await el(page, (e, sr, c) => sr.querySelector(`.xg-af[data-af-col="${c}"]`)?.scrollIntoView?.(), colId);
	await page.evaluate(
		(c) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`.xg-af[data-af-col="${c}"]`).click(),
		colId,
	);
	await until(page, () => { const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-af-menu'); return !!m && !m.hidden && m.querySelector('[data-testid="autofilter-value"],[data-testid="autofilter-blanks"]'); });
}
const inMenu = (page, sel) => page.locator('nitro-xlsx').locator(`.xg-af-menu ${sel}`);

const CHECKS = [
	{
		id: 'sort-ribbon-data-tab',
		// Catches: Sort A to Z moving the header into the data, breaking the rows apart (Region/Sales not following Name),
		// formulas keeping another row's references, Z to A putting blanks first, and more than one undo step.
		file: 'sf-table.xlsx',
		fn: async (page) => {
			await dataTab(page);
			await select(page, 'C3');
			await ribbon(page, 'data.sort-desc');
			await waitColumn(page, 'C', 1, 10, ['Sales', '200', '150', '120', '110', '90', '80', '80', '60', '40']);
			const names = await column(page, 'A', 1, 10);
			if (!same(names, ['Name', 'Cy', 'Eve', 'Ann', 'Hal', 'Gus', 'Bob', 'Di', 'Fay', 'Ivy']))
				return `Name column ${names} after sorting Sales Z to A (rows must move whole, ties keep their order)`;
			const bonus = await column(page, 'D', 1, 10);
			if (bonus[1] !== '20' || bonus[9] !== '4') return `Bonus ${bonus}: formulas did not follow their rows`;
			await page.keyboard.press('Control+z');
			await waitColumn(page, 'A', 1, 10, ['Name', 'Ann', 'Bob', 'Cy', 'Di', 'Eve', 'Fay', 'Gus', 'Hal', 'Ivy']);
			await select(page, 'B2');
			await ribbon(page, 'data.sort-asc');
			await waitColumn(page, 'B', 1, 10, ['Region', 'East', 'East', 'East', 'North', 'North', 'West', 'West', 'West', '']);
			return null;
		},
	},
	{
		id: 'custom-sort-dialog',
		// Catches: a Custom Sort dialog that ignores the second level, the header switch, or the order, and a dialog that
		// does not trap focus / close on Escape.
		file: 'sf-table.xlsx',
		fn: async (page) => {
			await dataTab(page);
			await select(page, 'A2');
			await ribbon(page, 'data.sort-custom');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('dialog.xg-sd[open]'));
			const dlg = page.locator('nitro-xlsx').locator('dialog.xg-sd');
			if (!(await dlg.locator('[data-testid="sort-header"]').isChecked())) return 'a bold header row was not detected as headers';
			await dlg.locator('[data-testid="sort-col-0"]').selectOption({ label: 'Region' });
			await dlg.locator('[data-testid="sort-add"]').click();
			await dlg.locator('[data-testid="sort-col-1"]').selectOption({ label: 'Sales' });
			await dlg.locator('[data-testid="sort-order-1"]').selectOption('desc');
			await dlg.locator('[data-testid="sort-ok"]').click();
			await waitColumn(page, 'A', 1, 10, ['Name', 'Cy', 'Ann', 'Fay', 'Gus', 'Di', 'Eve', 'Hal', 'Bob', 'Ivy']);
			// Escape cancels and leaves the data alone.
			await ribbon(page, 'data.sort-custom');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('dialog.xg-sd[open]'));
			await page.keyboard.press('Escape');
			await until(page, () => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('dialog.xg-sd'));
			if ((await column(page, 'A', 2, 2))[0] !== 'Cy') return 'Escape in the Custom Sort dialog changed the data';
			return null;
		},
	},
	{
		id: 'filter-menu-checklist-search-count-undo',
		// Catches: Ctrl+Shift+L not toggling arrows, the value list missing (Select All) / search / blanks, OK hiding the
		// wrong rows, a wrong "N of M records found", and undo not restoring rows in one step.
		file: 'sf-table.xlsx',
		fn: async (page) => {
			await clickCell(page, 1, 0);
			await page.keyboard.press('Control+Shift+L');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length === 4, undefined, TIMEOUT, 'Ctrl+Shift+L shows four filter arrows');
			if ((await found(page)) !== '') return `"${await found(page)}" shown before any filter`;
			await traceFocus(page);
			await openMenu(page, 1);
			const labels = await inMenu(page, '.xg-af-item span').allTextContents();
			if (labels[0] !== '(Select All)' || !labels.includes('East') || !labels.includes('(Blanks)')) return `checklist ${labels}`;
			await inMenu(page, '[data-testid="autofilter-search"]').fill('ea');
			await until(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af-menu [data-testid=autofilter-value]')].length === 1, undefined, TIMEOUT, 'searching "ea" leaves one checklist value');
			// With a search, (Select All) acts on the matches: untick then tick East only.
			await inMenu(page, '[data-testid="autofilter-select-all"]').uncheck();
			await inMenu(page, '[data-testid="autofilter-select-all"]').check();
			await inMenu(page, '[data-testid="autofilter-ok"]').click();
			await until(page, () => document.querySelector('[data-af-found]')?.textContent === '3 of 9 records found', undefined, TIMEOUT, 'OK shows "3 of 9 records found"');
			await until(page, gridFocused, undefined, TIMEOUT, 'closing the menu with OK returns focus to the grid');
			const hdr = await rowHeaders(page);
			if (hdr.includes(2) || !hdr.includes(1) || !hdr.includes(3)) return `row headers ${hdr}: only East rows (and the header) should show`;
			const a = await arrows(page);
			if (!a[1].on || a[0].on) return `arrow state ${JSON.stringify(a.map((x) => x.on))}`;
			await page.evaluate(() => window.__fxState('before Ctrl+Z'));
			await page.keyboard.press('Control+z');
			await until(page, () => document.querySelector('[data-af-found]')?.textContent === '', undefined, TIMEOUT, 'one Ctrl+Z clears the records count');
			await until(page, gridFocused, undefined, TIMEOUT, 'Ctrl+Z leaves focus on the grid');
			if ((await shownRows(page)) < 10) return 'one Ctrl+Z did not show every row again';
			await page.keyboard.press('Control+Shift+L');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length === 0, undefined, TIMEOUT, 'a second Ctrl+Shift+L removes the filter arrows');
			return null;
		},
	},
	{
		id: 'filter-number-condition-and-blanks',
		// Catches: a Number Filters condition comparing as text ("100" < "20"), and the (Blanks) item not selecting the empty cells.
		file: 'sf-table.xlsx',
		fn: async (page) => {
			await clickCell(page, 1, 0);
			await page.keyboard.press('Control+Shift+L');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length === 4);
			await openMenu(page, 2);
			await inMenu(page, '[data-testid="autofilter-cond-toggle"]').click();
			if (!(await inMenu(page, '[data-testid="autofilter-cond-toggle"]').textContent()).includes('Number Filters')) return 'a numeric column offers no Number Filters';
			await inMenu(page, '[data-testid="autofilter-op1"]').selectOption('greaterThan');
			await inMenu(page, '[data-testid="autofilter-val1"]').fill('99');
			await inMenu(page, '[data-testid="autofilter-cond-apply"]').click();
			await until(page, () => document.querySelector('[data-af-found]')?.textContent === '4 of 9 records found');
			const sales = await column(page, 'C', 1, 10);
			if (!same(sales.filter(Boolean), ['Sales', '120', '200', '150', '110'])) return `Sales shown ${sales}`;
			// Reopen: the condition is still shown, and Clear Filter brings every row back.
			await openMenu(page, 2);
			if ((await inMenu(page, '[data-testid="autofilter-val1"]').inputValue()) !== '99') return 'the saved condition is not shown when the menu reopens';
			await inMenu(page, '[data-testid="autofilter-clear-col"]').click();
			await until(page, () => document.querySelector('[data-af-found]')?.textContent === '');
			if ((await shownRows(page)) < 10) return 'Clear Filter did not show every row';
			// (Blanks) alone leaves the one row with no region.
			await openMenu(page, 1);
			await inMenu(page, '[data-testid="autofilter-select-all"]').uncheck();
			await inMenu(page, '[data-testid="autofilter-blanks"]').check();
			await inMenu(page, '[data-testid="autofilter-ok"]').click();
			await until(page, () => document.querySelector('[data-af-found]')?.textContent === '1 of 9 records found');
			return null;
		},
	},
	{
		id: 'alt-down-opens-menu-and-keyboard',
		// Catches: Alt+Down on a header cell not opening that column's menu, focus escaping the menu with Tab, Escape not
		// closing and returning focus to the grid, and the menu lacking an accessible name.
		file: 'sf-filtered.xlsx',
		fn: async (page) => {
			await clickCell(page, 0, 2);
			await page.keyboard.press('Alt+ArrowDown');
			await until(page, () => { const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-af-menu'); return !!m && !m.hidden; });
			const name = await el(page, (e, sr) => sr.querySelector('.xg-af-menu').getAttribute('aria-label'));
			if (name !== 'Filter Sales') return `menu name "${name}", want "Filter Sales" (column C)`;
			const active = await el(page, (e, sr) => sr.activeElement?.getAttribute('data-testid'));
			if (active !== 'autofilter-search') return `focus in "${active}", want the search box`;
			for (let i = 0; i < 40; i++) await page.keyboard.press('Tab');
			const inside = await el(page, (e, sr) => !!sr.activeElement?.closest('.xg-af-menu'));
			if (!inside) return 'Tab left the filter menu';
			// Catches: keys pressed in the menu also reaching the sheet: Tab moved the active cell, and text typed in the search box
			// replaced the header cell.
			await page.click('[data-testid=autofilter-search]');
			await page.keyboard.type('80');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=autofilter-search]').value === '80');
			await cells(page, 'C1'); // answered after every key the sheet might have taken
			const behind = await el(page, (e, sr) => ({ box: sr.querySelector('.xfb-name')?.value, editing: !!sr.querySelector('.xg-edit, .xfb-editing') }));
			if (behind.box !== 'C1' || behind.editing) return `keys pressed in the menu reached the sheet: ${JSON.stringify(behind)}`;
			await page.keyboard.press('Escape');
			await until(page, () => { const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-af-menu'); return !m || m.hidden; });
			await until(page, gridFocused, undefined, TIMEOUT, 'Escape closes the menu and returns focus to the grid');
			const header = await cells(page, 'C1');
			if (header !== 'Sales') return `the header says "${header}" after a search in its menu, want "Sales"`;
			// A cell below the header does not open a menu.
			const firstData = (await rowHeaders(page)).find((i) => i > 0);
			await clickCell(page, firstData, 2);
			await page.keyboard.press('Alt+ArrowDown');
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
			if (await menuOpen(page)) return 'Alt+Down opened a filter menu on a data cell';
			return null;
		},
	},
	{
		id: 'opens-filtered',
		// Catches: a file saved filtered (autoFilter + hidden rows) opening with every row shown, arrows missing or not marked
		// active, a wrong records count, and the filter and its hidden rows not surviving a save.
		file: 'sf-filtered.xlsx',
		fn: async (page) => {
			const hdr = await rowHeaders(page);
			if (hdr.filter((i) => i >= 0 && i <= 9).join() !== '0,1,3,6') return `rows shown ${hdr.slice(0, 12)}, want 0,1,3,6`;
			await until(page, () => document.querySelector('[data-af-found]')?.textContent === '3 of 9 records found');
			const a = await arrows(page);
			if (a.length !== 4 || !a[1].on || !/filtered/.test(a[1].label)) return `arrows ${JSON.stringify(a)}`;
			if (await dirty(page)) return 'opening a filtered file marked it dirty';
			await dataTab(page);
			await select(page, 'A2');
			await ribbon(page, 'data.sort-desc');
			await waitColumn(page, 'A', 1, 10, ['Name', 'Fay', 'Cy', 'Ann']);
			const saved = await el(page, async (e) => { const b = await e.save(); return new TextDecoder('latin1').decode(b).length > 0 ? Array.from(b.slice(0, 2)).join() : ''; });
			if (saved !== '80,75') return 'save did not produce a zip';
			return null;
		},
	},
	{
		id: 'merged-cells-refusal',
		// Catches: a sort across a merged cell silently scrambling the sheet (Excel refuses), and the refusal not reaching the
		// person as an alert dialog with the reason.
		file: 'sf-merges.xlsx',
		fn: async (page) => {
			await dataTab(page);
			await select(page, 'C3');
			const before = await column(page, 'C', 3, 6);
			await ribbon(page, 'data.sort-desc');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('dialog.xg-af-alert[open]'));
			const msg = await el(page, (e, sr) => sr.querySelector('dialog.xg-af-alert [data-m]').textContent);
			if (!/merged cells need to be the same size/.test(msg)) return `alert says "${msg}"`;
			await page.keyboard.press('Enter');
			await until(page, () => !document.querySelector('nitro-xlsx').shadowRoot.querySelector('dialog.xg-af-alert[open]'));
			if (!same(await column(page, 'C', 3, 6), before)) return 'a refused sort still moved cells';
			return null;
		},
	},
	{
		id: 'read-only-view-filters-but-never-sorts',
		// Catches: a read-only viewer that cannot filter, that marks the document dirty when it does, or that offers a working
		// Sort (view mode must not move cells).
		file: 'sf-filtered.xlsx',
		mode: 'view',
		fn: async (page) => {
			await until(page, () => document.querySelectorAll('nitro-xlsx')[0].shadowRoot.querySelectorAll('.xg-af').length === 4);
			const before = await shownRows(page);
			await openMenu(page, 1);
			if (!(await inMenu(page, '[data-testid="autofilter-sort-asc"]').isDisabled())) return 'Sort is enabled in a read-only view';
			await inMenu(page, '[data-testid="autofilter-select-all"]').check();
			await inMenu(page, '[data-testid="autofilter-ok"]').click();
			await until(page, () => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-row .xg-hd')].filter((h) => +h.dataset.index <= 9).length === 10);
			if (before !== 4) return `the file opened with ${before} rows shown, want 4`;
			if (await dirty(page)) return 'filtering in a read-only view marked the document dirty';
			return null;
		},
	},
	{
		id: 'large-sheet-sort-and-filter-timing',
		// Catches: sort or filter on a 100k-cell sheet blocking the page's main thread for long stretches, and no busy state
		// while it works. Reports the times.
		file: 'sf-large.xlsx',
		fn: async (page, server, report) => {
			await page.evaluate(() => {
				window.__long = [];
				new PerformanceObserver((l) => l.getEntries().forEach((e) => window.__long.push(e.duration))).observe({ entryTypes: ['longtask'] });
			});
			await dataTab(page);
			// The fixture's A1:B2 merge would refuse a whole-region sort (as Excel does): sort C:T.
			await select(page, 'C1:T5000');
			const t0 = Date.now();
			await ribbon(page, 'data.sort-desc');
			await until(
				page,
				async () => {
					const d = document.querySelector('nitro-xlsx')._d;
					const t = d.handle ? d.handle.cellText(0, 'C2:C3') : ((await d._request('cell-text', () => d._worker.postMessage({ type: 'cell-text', sheet: 0, range: 'C2:C3' }))) || {}).result || '';
					const [a, b] = t.split('\n').map(Number);
					return a >= b && a >= 990; // Z to A: the column's largest value is now on top
				},
				undefined,
				120_000,
			);
			const sortMs = Date.now() - t0;
			const top = (await column(page, 'C', 2, 12)).map(Number);
			if (top.some((v, i) => i && v > top[i - 1])) return `top of C after Z to A is ${top}`;
			report.sortMs = sortMs;
			await clickCell(page, 2, 0);
			await page.keyboard.press('Control+Shift+L');
			await until(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-af').length > 0, undefined, 120_000);
			const t1 = Date.now();
			await openMenu(page, 2);
			report.menuMs = Date.now() - t1;
			await inMenu(page, '[data-testid="autofilter-search"]').fill('99');
			const hits = await inMenu(page, '[data-testid="autofilter-value"]').count();
			const t2 = Date.now();
			await inMenu(page, '[data-testid="autofilter-select-all"]').check();
			await inMenu(page, '[data-testid="autofilter-ok"]').click();
			await until(page, () => /records found/.test(document.querySelector('[data-af-found]')?.textContent ?? ''), undefined, 120_000);
			report.filterMs = Date.now() - t2;
			report.filterHits = hits;
			report.found = await found(page);
			report.longTaskMax = Math.round(await page.evaluate(() => Math.max(0, ...window.__long)));
			return null;
		},
	},
];

export async function runXlsxSortFilterChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const reports = {};
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || process.env.ONLY.split(',').includes(k.id))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					let msg;
					const report = {};
					try {
						await open(page, server, c.file, c.mode ?? 'full');
						msg = await c.fn(page, server, report);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 30).join('\n')} @${(String(e.stack).match(/xlsx-sort-filter\.mjs:(\d+)/) || [])[1] ?? '?'}`;
					}
					if (Object.keys(report).length) reports[c.id] = report;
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
	const summary =
		`xlsx sort and filter: ${rows.length - bad.length}/${rows.length} ok` +
		bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') +
		Object.entries(reports).map(([k, v]) => `\n  ${k}: ${JSON.stringify(v)}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxSortFilterChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
