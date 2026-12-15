// SPDX-License-Identifier: MIT
/**
 * Format as Table (#1145) in a real browser: select a range, Ctrl+T opens the Create Table dialog (range and "My table has
 * headers" detected), OK paints banded rows and header filter buttons, Ctrl+Z removes the table in one step, Ctrl+Shift+Z
 * brings it back, the saved file carries the table part, and Home > Format as Table > Convert to Range drops the table but keeps
 * the look. Real mouse and keyboard against the xlsx demo. Every wait is on page state (a synchronous predicate or a poll),
 * never a fixed delay.
 * Run: node tests/interaction/xlsx-format-as-table.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * SHOT_DIR=<dir> also saves 1440x900 screenshots of each state there.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil, zipEntries } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const T = 15_000;
const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const str = (r, t) => `<c r="${r}" t="inlineStr"><is><t>${t}</t></is></c>`;

/** A header row (Item, Qty, Price) over four rows of data, A1:C5. */
function workbook() {
	const rows = [['Item', 'Qty', 'Price']].map((h, i) => `<row r="1">${h.map((t, c) => str(`${'ABC'[c]}1`, t)).join('')}</row>`);
	['Bolt', 'Nut', 'Washer', 'Screw'].forEach((name, i) => rows.push(`<row r="${i + 2}">${str(`A${i + 2}`, name)}<c r="B${i + 2}"><v>${(i + 1) * 3}</v></c><c r="C${i + 2}"><v>${(i + 1) * 0.25}</v></c></row>`));
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData></worksheet>`],
	]);
}

const tid = (id) => `[data-testid="${id}"]`;
const el = (page, fn, arg) => inEl(page, 'xlsx', fn, arg);
const shot = async (page, name) => {
	if (!process.env.SHOT_DIR) return;
	// Menus and dialogs fade in: shoot once nothing is animating.
	await pollUntil(page, () => document.getAnimations({ subtree: true }).filter((a) => a.playState === 'running').length, null, (n) => n === 0, { timeout: T, label: 'animations settle' });
	await page.screenshot({ path: join(process.env.SHOT_DIR, `${name}.png`) });
};

async function load(page, bytes) {
	await el(page, async (e, sr, arr) => e.loadBuffer(new Uint8Array(arr).buffer, 'table.xlsx'), [...bytes]);
	await page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=cell-A1]'), undefined, { timeout: T, polling: 50 });
}

const cellPoint = (page, col, row) =>
	inEl(page, 'xlsx', (e, sr, [c, r]) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!hc || !hr) return null;
		const a = hc.getBoundingClientRect();
		const b = hr.getBoundingClientRect();
		return { x: a.x + a.width / 2, y: b.y + b.height / 2 };
	}, [col, row]);

async function selectRange(page, c0, r0, c1, r1, ref) {
	const a = await cellPoint(page, c0, r0);
	const b = await cellPoint(page, c1, r1);
	await page.mouse.move(a.x, a.y);
	await page.mouse.down();
	await page.mouse.move((a.x + b.x) / 2, (a.y + b.y) / 2, { steps: 2 });
	await page.mouse.move(b.x, b.y, { steps: 2 });
	await page.mouse.up();
	await pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? '', null, (s) => s === ref, { timeout: T, label: `selection ${ref}` });
}

/** The painted state the test cares about: each header's and data cell's fill, and how many table filter buttons show. */
const painted = (page) =>
	inEl(page, 'xlsx', (e, sr) => {
		const fill = (r) => {
			const c = sr.querySelector(`[data-testid=cell-${r}]`);
			return c ? getComputedStyle(c).backgroundColor : null;
		};
		return {
			A1: fill('A1'),
			A2: fill('A2'),
			A3: fill('A3'),
			A4: fill('A4'),
			buttons: sr.querySelectorAll('.xg-tb').length,
		};
	});
async function waitState(page, label, ok) {
	const deadline = Date.now() + T;
	let seen;
	for (;;) {
		seen = await painted(page);
		if (ok(seen)) return seen;
		if (Date.now() > deadline) throw new Error(`${label}: not met; last painted ${JSON.stringify(seen)}`);
		await new Promise((r) => setTimeout(r, 50));
	}
}
const NONE = 'rgba(0, 0, 0, 0)';
// Medium 2 (ECMA-376 presetTableStyles TableStyleMedium2, as Excel draws it) fills the header in the accent colour and
// tints the first row stripe only: A2 and A4 share the tint, A3 has no fill of its own (white in Excel), the header differs.
const banded = (s) => s.A2 !== NONE && s.A2 === s.A4 && s.A3 !== s.A2 && s.A1 !== NONE && s.A1 !== s.A2;
const savedEntries = async (page) => zipEntries(Buffer.from(await el(page, async (e) => Array.from(await e.save()))));

const CHECKS = [
	{
		id: 'xlsx.format-as-table.ctrl-t-creates-undoes-redoes-and-converts',
		// Catches: Ctrl+T doing nothing in the browser, a dialog that does not detect the header row, a created table that is not painted (no bands, no filter buttons), Undo needing more than one step, a save without the table part, and Convert to Range dropping the look.
		async fn(page) {
			await load(page, workbook());
			await page.evaluate(() => {
				window.__tbErr = [];
				document.querySelector('nitro-xlsx').addEventListener('nitro-error', (e) => window.__tbErr.push(`${e.detail.code}: ${e.detail.message}`));
			});
			const before = await painted(page);
			if (before.buttons !== 0) return 'filter buttons before any table';
			await selectRange(page, 0, 0, 2, 4, 'A1:C5');
			await page.keyboard.press('Control+t');
			const dlg = page.locator(tid('table-dialog'));
			await dlg.waitFor({ state: 'visible', timeout: T });
			await pollUntil(page, async () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=table-range]').value, null, (v) => v === 'A1:C5', { timeout: T, label: 'range box' });
			if (!(await page.locator(tid('table-headers')).isChecked())) return 'the header row was not detected';
			await shot(page, 'create-table-dialog');
			await page.locator(tid('table-ok')).click();
			await dlg.waitFor({ state: 'detached', timeout: T });
			const made = await waitState(page, 'banded rows and 3 filter buttons', (s) => banded(s) && s.buttons === 3);
			await shot(page, 'created-table');
			const saved = await savedEntries(page);
			const part = saved['xl/tables/table1.xml']?.().toString('utf8');
			if (!part || !/<autoFilter ref="A1:C5"/.test(part) || !/name="Table1"/.test(part)) return `the saved table part is wrong: ${part}`;
			await page.keyboard.press('Control+z');
			await waitState(page, 'one Ctrl+Z removes the table', (s) => s.buttons === 0 && s.A1 === before.A1 && s.A2 === before.A2);
			await page.keyboard.press('Control+Shift+z');
			await waitState(page, 'Ctrl+Shift+Z brings it back', (s) => banded(s) && s.buttons === 3);
			// Home > Format as Table > Convert to Range.
			await page.locator(tid('ribbon-command-home.format-as-table')).click();
			await page.locator(tid('ribbon-command-table.convert-to-range')).click();
			const flat = await waitState(page, 'Convert to Range removes the buttons', (s) => s.buttons === 0);
			if (flat.A1 === NONE || flat.A2 === NONE) return `the look was lost: ${JSON.stringify(flat)}`;
			const after = await savedEntries(page);
			if (after['xl/tables/table1.xml']) return 'the converted table part is still saved';
			const errs = await page.evaluate(() => window.__tbErr);
			return errs.length ? `errors: ${errs}` : null;
		},
	},
	{
		id: 'xlsx.format-as-table.gallery-picks-a-style-and-a-bad-range-is-refused',
		// Catches: a gallery with too few styles, a style pick that is ignored (default style used), and a refusal that closes the dialog or shows no message.
		async fn(page) {
			await load(page, workbook());
			await selectRange(page, 0, 0, 2, 4, 'A1:C5');
			await page.locator(tid('ribbon-command-home.format-as-table')).click();
			const items = await page.locator('.dm [role=menuitem]').count();
			if (items < 12) return `the gallery lists ${items} styles`;
			await shot(page, 'style-gallery');
			await page.locator(tid('ribbon-command-home.format-as-table-dark-2')).click();
			await page.locator(tid('table-dialog')).waitFor({ state: 'visible', timeout: T });
			await page.locator(tid('table-range')).fill('A1:C5');
			await page.locator(tid('table-ok')).click();
			await page.locator(tid('table-dialog')).waitFor({ state: 'detached', timeout: T });
			await waitState(page, 'the table is painted', (s) => s.buttons === 3);
			const saved = await savedEntries(page);
			if (!/TableStyleDark2/.test(saved['xl/tables/table1.xml']?.().toString('utf8') ?? '')) return 'the picked style was not saved';
			// A second table over the same cells is refused with Excel's words and the dialog stays open.
			await page.keyboard.press('Control+t');
			const alert = page.locator(`${tid('table-alert')}, ${tid('table-error')}`);
			await alert.first().waitFor({ state: 'visible', timeout: T });
			const text = await page.evaluate(() => (document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=table-alert-message],[data-testid=table-error]') || {}).textContent || '');
			if (!/table/i.test(text)) return `no refusal message: "${text}"`;
			return null;
		},
	},
];

export async function runFormatAsTableChecks(browserNames) {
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
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 12).join('\n')}`;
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
	return { ok: bad.length === 0, rows, summary: `xlsx format as table: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runFormatAsTableChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
