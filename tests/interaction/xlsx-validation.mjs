// SPDX-License-Identifier: MIT
/**
 * Excel data-validation gate (issue #777, phase 1): the ▾ button, Alt+Down list, picking, Stop /
 * Warning / Information alerts, the `nitro-validation` host event and the save round trip, driven
 * through the real grid. The workbook is built here so each rule is visible next to its check.
 * Run: node tests/interaction/xlsx-validation.mjs   (XLSX_VALIDATION_ONLY=<id substring> to filter)
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const sleep = (page, ms) => page.waitForTimeout(ms);

// ---------- fixture: a stored zip with two sheets and the rules under test ----------
const CRC = (() => {
	const t = new Uint32Array(256);
	for (let n = 0; n < 256; n++) {
		let c = n;
		for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
		t[n] = c >>> 0;
	}
	return t;
})();
const crc32 = (buf) => {
	let c = 0xffffffff;
	for (const b of buf) c = CRC[(c ^ b) & 0xff] ^ (c >>> 8);
	return (c ^ 0xffffffff) >>> 0;
};
function zip(parts) {
	const chunks = [];
	const central = [];
	let offset = 0;
	for (const [name, body] of parts) {
		const data = Buffer.from(body, 'utf8');
		const nameB = Buffer.from(name, 'utf8');
		const head = Buffer.alloc(30);
		head.writeUInt32LE(0x04034b50, 0);
		head.writeUInt16LE(20, 4);
		head.writeUInt32LE(crc32(data), 14);
		head.writeUInt32LE(data.length, 18);
		head.writeUInt32LE(data.length, 22);
		head.writeUInt16LE(nameB.length, 26);
		chunks.push(head, nameB, data);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0);
		c.writeUInt16LE(20, 4);
		c.writeUInt16LE(20, 6);
		c.writeUInt32LE(crc32(data), 16);
		c.writeUInt32LE(data.length, 20);
		c.writeUInt32LE(data.length, 24);
		c.writeUInt16LE(nameB.length, 28);
		c.writeUInt32LE(offset, 42);
		central.push(c, nameB);
		offset += 30 + nameB.length + data.length;
	}
	const cd = Buffer.concat(central);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(parts.length, 8);
	end.writeUInt16LE(parts.length, 10);
	end.writeUInt32LE(cd.length, 12);
	end.writeUInt32LE(offset, 16);
	return Buffer.concat([...chunks, cd, end]);
}
const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const str = (r, t) => `<c r="${r}" t="inlineStr"><is><t>${t}</t></is></c>`;
const RULES =
	'<dataValidations count="6">' +
	'<dataValidation type="list" allowBlank="1" showInputMessage="1" showErrorMessage="1" errorTitle="Invalid status" error="Pick one of the four statuses." promptTitle="Status" prompt="Choose a status." sqref="B2"><formula1>"Open,In review,On hold,Closed"</formula1></dataValidation>' +
	'<dataValidation type="list" showErrorMessage="1" sqref="B3"><formula1>Lists!$A$1:$A$3</formula1></dataValidation>' +
	'<dataValidation type="list" showDropDown="1" showErrorMessage="1" sqref="B5"><formula1>"x,y"</formula1></dataValidation>' +
	'<dataValidation type="whole" operator="between" errorStyle="warning" showErrorMessage="1" errorTitle="Check quantity" error="Quantity should be 1 to 10." sqref="C2"><formula1>1</formula1><formula2>10</formula2></dataValidation>' +
	'<dataValidation type="whole" operator="between" errorStyle="information" showErrorMessage="1" sqref="C3"><formula1>1</formula1><formula2>10</formula2></dataValidation>' +
	'<dataValidation type="custom" showErrorMessage="1" sqref="C4"><formula1>AND(ISNUMBER(C4),C4&gt;0)</formula1></dataValidation>' +
	'</dataValidations>';
function fixture() {
	const sheet1 = `${XML}<worksheet ${NS}><sheetData><row r="1">${str('A1', 'Task')}${str('B1', 'Status')}${str('C1', 'Qty')}</row><row r="2">${str('A2', 'Ship')}${str('B2', 'Open')}</row></sheetData>${RULES}</worksheet>`;
	const lists = `${XML}<worksheet ${NS}><sheetData>${['Low', 'Mid', 'High'].map((v, i) => `<row r="${i + 1}">${str(`A${i + 1}`, v)}</row>`).join('')}</sheetData></worksheet>`;
	const ct = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${ct}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${ct}.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="${ct}.worksheet+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/><sheet name="Lists" sheetId="2" r:id="rId2"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>`],
		['xl/worksheets/sheet1.xml', sheet1],
		['xl/worksheets/sheet2.xml', lists],
	]);
}

// ---------- page helpers ----------
const geom = (page) =>
	page.evaluate(() => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const m = (s, a, b) => [...sr.querySelectorAll(s)].map((e) => { const r = e.getBoundingClientRect(); return [r[a], r[b]]; });
		return { cols: m('.xg-hdr-col .xg-hd', 'x', 'width'), rows: m('.xg-hdr-row .xg-hd', 'y', 'height') };
	});
const at = (g, c, r) => ({ x: g.cols[c][0] + g.cols[c][1] / 2, y: g.rows[r][0] + g.rows[r][1] / 2, right: g.cols[c][0] + g.cols[c][1], top: g.rows[r][0], h: g.rows[r][1] });
const until = async (page, fn, ms = 5000) => {
	let v;
	for (let t = 0; t < ms; t += 100) {
		v = await fn();
		if (v) return v;
		await sleep(page, 100);
	}
	return v;
};
const q = (page, sel) => page.locator(sel);
const btn = (page) => q(page, '.nx-dv-btn');
const list = (page) => q(page, '.nx-dv-list');
const alertBox = (page) => q(page, '[data-testid=validation-alert]');
const options = (page) => page.evaluate(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.nx-dv-list [role=option]')].map((o) => o.textContent));
const events = (page) => page.evaluate(() => window.__dv.map((d) => `${d.action}:${d.cell}:${d.value}`));
const cellText = (page, p) =>
	page.evaluate((pt) => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		return sr.elementsFromPoint(pt.x, pt.y).filter((e) => e.classList.contains('xg-c') || e.classList.contains('xg-tx')).map((e) => e.textContent)[0] ?? '';
	}, p);
const editorText = (page) => page.evaluate(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'));

/** Load the fixture into the demo's editable viewer, record host events, and return settled grid geometry. */
async function loadFixture(page, bytes = fixture()) {
	await page.evaluate(async (arr) => {
		const el = document.querySelector('nitro-xlsx');
		if (!window.__dv) {
			window.__dv = [];
			window.__err = [];
			el.addEventListener('nitro-error', (e) => window.__err.push(`${e.detail.code}: ${e.detail.message}`));
			el.addEventListener('nitro-validation', (e) => window.__dv.push(e.detail));
		}
		await el.loadBuffer(new Uint8Array(arr).buffer, 'validation.xlsx');
	}, [...bytes]);
	await until(page, async () => (await cellText(page, { x: 200, y: 120 })) !== undefined && page.evaluate(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c')));
	await sleep(page, 500);
	const g0 = await geom(page);
	const p = at(g0, 5, 6);
	await page.mouse.click(p.x, p.y);
	await page.keyboard.press('ArrowDown');
	let last = null, same = 0;
	for (let i = 0; i < 40 && same < 4; i++) {
		await sleep(page, 150);
		const y = (await geom(page)).rows[0]?.[0];
		same = last === y ? same + 1 : 0;
		last = y;
	}
	return geom(page);
}
/** Resolves once the ▾ sits on the row of the cell just selected (the previous cell's arrow is not it). */
const arrowOnRow = (page, p) =>
	until(page, async () => {
		const b = await btn(page).boundingBox();
		return b && b.y >= p.top - 1 && b.y + b.height <= p.top + p.h + 1 && b.x + b.width <= p.right + 1 && b.x + b.width >= p.right - 6;
	});
const select = async (page, g, c, r) => {
	const p = at(g, c, r);
	await page.mouse.click(p.x, p.y);
	await sleep(page, 350);
	return p;
};
const savedXml = async (page) => {
	const arr = await page.evaluate(async () => Array.from(await document.querySelector('nitro-xlsx').save()));
	const z = zipEntries(Buffer.from(arr));
	return { bytes: arr, sheet: z['xl/worksheets/sheet1.xml']().toString('utf8') };
};

const CHECKS = [
	{
		id: 'xlsx.validation.arrow-only-on-list-cells-and-input-message',
		// Catches: no ▾ on a validated cell, a ▾ on every cell, showDropDown="1" (which HIDES the arrow) read the wrong way round, and the input message never shown.
		fn: async (page) => {
			const g = await loadFixture(page);
			const p = await select(page, g, 1, 1);
			if (!(await until(page, () => btn(page).isVisible()))) return 'no ▾ button on B2, a cell with a list rule';
			const b = await btn(page).boundingBox();
			if (!b || b.x + b.width > p.right + 1 || b.x + b.width < p.right - 6) return `▾ is not at the cell's right edge: ${JSON.stringify(b)} vs right ${p.right}`;
			const tip = await q(page, '.nx-dv-tip').textContent();
			if (!/Status/.test(tip) || !/Choose a status\./.test(tip)) return `input message missing: ${tip}`;
			await select(page, g, 0, 1);
			if (!(await until(page, async () => !(await btn(page).isVisible())))) return '▾ still shown on A2, which has no rule';
			await select(page, g, 1, 4);
			await sleep(page, 400);
			if (await btn(page).isVisible()) return '▾ shown on B5 although the rule has showDropDown="1"';
			await select(page, g, 2, 3);
			await sleep(page, 400);
			if (await btn(page).isVisible()) return '▾ shown on C4, a custom-formula rule';
			return null;
		},
	},
	{
		id: 'xlsx.validation.alt-down-opens-list-and-pick-is-one-undo-step',
		// Catches: Alt+Down doing nothing, Enter not writing the highlighted item, Esc not closing, the pick bypassing undo, and a cross-sheet list showing no items.
		fn: async (page) => {
			const g = await loadFixture(page);
			const p = await select(page, g, 1, 1);
			if (!(await arrowOnRow(page, p))) return '▾ did not appear on B2';
			await page.keyboard.press('Alt+ArrowDown');
			if (!(await until(page, () => list(page).isVisible()))) return 'Alt+Down did not open the list';
			const items = await options(page);
			if (JSON.stringify(items) !== JSON.stringify(['Open', 'In review', 'On hold', 'Closed'])) return `inline items: ${JSON.stringify(items)}`;
			await page.keyboard.press('Escape');
			if (!(await until(page, async () => !(await list(page).isVisible())))) return 'Esc did not close the list';
			if ((await cellText(page, p)) !== 'Open') return `Esc changed the cell: ${await cellText(page, p)}`;
			await btn(page).click();
			if (!(await until(page, () => list(page).isVisible()))) return 'clicking ▾ did not open the list';
			await page.keyboard.press('ArrowDown');
			await page.keyboard.press('ArrowDown');
			await page.keyboard.press('Enter');
			if (!(await until(page, async () => (await cellText(page, p)) === 'On hold'))) return `pick did not write: ${await cellText(page, p)}`;
			await page.keyboard.press('Control+z');
			if (!(await until(page, async () => (await cellText(page, p)) === 'Open'))) return `one Ctrl+Z should undo the pick: ${await cellText(page, p)}`;
			const p3 = await select(page, g, 1, 2);
			if (!(await arrowOnRow(page, p3))) return '▾ did not move to B3';
			await page.keyboard.press('Alt+ArrowDown');
			await until(page, () => list(page).isVisible());
			const cross = await options(page);
			if (JSON.stringify(cross) !== JSON.stringify(['Low', 'Mid', 'High'])) return `cross-sheet items: ${JSON.stringify(cross)}`;
			await page.keyboard.press('Enter');
			if (!(await until(page, async () => (await cellText(page, p3)) === 'Low'))) return `cross-sheet pick: ${await cellText(page, p3)}`;
			return null;
		},
	},
	{
		id: 'xlsx.validation.stop-blocks-retry-keeps-text-cancel-reverts',
		// Catches: a Stop rule letting "Pending" through, the file's title/message ignored, Retry dropping the typed text, Cancel not reverting, and no nitro-validation event.
		fn: async (page) => {
			const g = await loadFixture(page);
			const p = await select(page, g, 1, 1);
			await page.keyboard.type('Pending');
			await page.keyboard.press('Enter');
			if (!(await until(page, () => alertBox(page).isVisible()))) return 'no alert for a value outside the list';
			const text = await alertBox(page).innerText();
			if (!/Invalid status/.test(text) || !/Pick one of the four statuses\./.test(text)) return `alert wording: ${text}`;
			if ((await cellText(page, p)) === 'Pending') return 'the refused value was committed';
			await q(page, '[data-testid=validation-retry]').click();
			if (!(await until(page, async () => !(await alertBox(page).isVisible())))) return 'Retry left the alert up';
			if (!/Pending/.test(await editorText(page))) return `Retry lost the typed text: "${await editorText(page)}"`;
			await page.keyboard.press('Enter');
			if (!(await until(page, () => alertBox(page).isVisible()))) return 'the second Enter was not refused';
			await q(page, '[data-testid=validation-cancel]').click();
			if (!(await until(page, async () => !(await alertBox(page).isVisible())))) return 'Cancel left the alert up';
			if (!(await until(page, async () => (await editorText(page)) === ''))) return 'Cancel left the editor open';
			if ((await cellText(page, p)) !== 'Open') return `Cancel did not revert: ${await cellText(page, p)}`;
			const ev = await events(page);
			if (ev.filter((e) => e === 'blocked:B2:Pending').length !== 2) return `events: ${JSON.stringify(ev)}`;
			const d = await page.evaluate(() => window.__dv[0]);
			if (!d.rule || d.rule.type !== 'list' || d.rule.errorStyle !== 'stop') return `event rule: ${JSON.stringify(d.rule)}`;
			return null;
		},
	},
	{
		id: 'xlsx.validation.valid-entry-and-clear-pass-without-alert',
		// Catches: a listed value or an empty entry (delete) raising the alert.
		fn: async (page) => {
			const g = await loadFixture(page);
			const p = await select(page, g, 1, 1);
			await page.keyboard.type('Closed');
			await page.keyboard.press('Enter');
			if (!(await until(page, async () => (await cellText(page, p)) === 'Closed'))) return `listed value not committed: ${await cellText(page, p)}`;
			if (await alertBox(page).isVisible()) return 'alert raised for a listed value';
			await select(page, g, 1, 1);
			await page.keyboard.press('Delete');
			await sleep(page, 400);
			if (await alertBox(page).isVisible()) return 'alert raised for clearing the cell';
			if ((await events(page)).length) return `events fired for valid input: ${JSON.stringify(await events(page))}`;
			return null;
		},
	},
	{
		id: 'xlsx.validation.warning-and-information-allow-after-confirm',
		// Catches: Warning/Information blocking like Stop, the value being dropped after Yes, a missing warned/accepted event, and a custom-formula rule blocking.
		fn: async (page) => {
			const g = await loadFixture(page);
			const p = await select(page, g, 2, 1);
			await page.keyboard.type('99');
			await page.keyboard.press('Enter');
			if (!(await until(page, () => alertBox(page).isVisible()))) return 'no Warning alert for 99';
			const text = await alertBox(page).innerText();
			if (!/Check quantity/.test(text) || !/Quantity should be 1 to 10\./.test(text) || !/continue/i.test(text)) return `warning wording: ${text}`;
			await q(page, '[data-testid=validation-yes]').click();
			if (!(await until(page, async () => (await cellText(page, p)) === '99'))) return `Yes did not keep the value: ${await cellText(page, p)}`;
			const p2 = await select(page, g, 2, 2);
			await page.keyboard.type('50');
			await page.keyboard.press('Enter');
			if (!(await until(page, () => alertBox(page).isVisible()))) return 'no Information alert for 50';
			if (!/This value doesn't match the data validation restrictions/.test(await alertBox(page).innerText())) return "Excel's default wording missing when the file has no error text";
			await q(page, '[data-testid=validation-ok]').click();
			if (!(await until(page, async () => (await cellText(page, p2)) === '50'))) return `OK did not keep the value: ${await cellText(page, p2)}`;
			const p3 = await select(page, g, 2, 3);
			await page.keyboard.type('-4');
			await page.keyboard.press('Enter');
			await sleep(page, 500);
			if (await alertBox(page).isVisible()) return 'a custom-formula rule blocked an entry';
			if ((await cellText(page, p3)) !== '-4') return `custom-rule cell: ${await cellText(page, p3)}`;
			const ev = await events(page);
			const want = ['warned:C2:99', 'accepted:C2:99', 'warned:C3:50', 'accepted:C3:50'];
			if (JSON.stringify(ev) !== JSON.stringify(want)) return `events ${JSON.stringify(ev)}`;
			return null;
		},
	},
	{
		id: 'xlsx.validation.save-reopen-keeps-rules-byte-for-byte',
		// Catches: save re-serialising dataValidations, and a reopened file losing the ▾ or the Stop alert.
		fn: async (page) => {
			const g = await loadFixture(page);
			await select(page, g, 1, 1);
			await page.keyboard.type('Closed');
			await page.keyboard.press('Enter');
			await sleep(page, 400);
			const saved = await savedXml(page);
			if (!saved.sheet.includes(RULES)) return `dataValidations changed on save: ${saved.sheet.slice(saved.sheet.indexOf('<dataValidations'), saved.sheet.indexOf('<dataValidations') + 300)}`;
			if (!saved.sheet.includes('Closed')) return 'the edit did not reach the saved sheet';
			const g2 = await loadFixture(page, Buffer.from(saved.bytes));
			const p = await select(page, g2, 1, 1);
			if (!(await until(page, () => btn(page).isVisible()))) return 'reopened file: no ▾ on B2';
			await page.keyboard.type('Pending');
			await page.keyboard.press('Enter');
			if (!(await until(page, () => alertBox(page).isVisible()))) return 'reopened file: Stop no longer enforced';
			await q(page, '[data-testid=validation-cancel]').click();
			await until(page, async () => !(await alertBox(page).isVisible()));
			if ((await cellText(page, p)) !== 'Closed') return `reopened value: ${await cellText(page, p)}`;
			return null;
		},
	},
];

export async function runXlsxValidationChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.XLSX_VALIDATION_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch({ executablePath: process.env.NITRO_CHROME || process.env.HOST_API_CHROME || undefined });
			try {
				for (const c of CHECKS.filter((x) => !only || x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					if (process.env.XLSX_VALIDATION_DEBUG) {
						page.on('console', (m) => console.log('console:', m.text()));
					}
					// Catches: the engine or the loader throwing behind a dialog that still looks fine.
					const errors = [];
					page.on('pageerror', (e) => errors.push(String(e.message || e).split('\n')[0]));
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page);
						// Catches: loader failures reported as nitro-error (a failed pick, rule query or alert answer) behind a UI that looks fine.
						const reported = await page.evaluate(() => window.__err || []);
						if (!msg && reported.length) msg = `nitro-error: ${reported[0]}`;
						if (msg && reported.length) msg += ` [nitro-error: ${reported[0]}]`;
						if (!msg && errors.length) msg = `page error: ${errors[0]}`;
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
	const summary = `xlsx validation: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxValidationChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
