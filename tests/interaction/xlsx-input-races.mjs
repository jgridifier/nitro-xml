// SPDX-License-Identifier: MIT
/**
 * xlsx input timing races (#1290), Chromium. Real clicks and keys against the xlsx demo; the Name Box go-to is held by a test-only
 * wrapper on the worker channel (its request, or its reply), so each race is forced, not waited for. Waits on state only: nothing
 * here sleeps.
 * Run: node tests/interaction/xlsx-input-races.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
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

/** One sheet, A1 = 1 and nothing else. */
const workbook = () =>
	zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="One" sheetId="1" r:id="rId1"/></sheets></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', `${XML}<worksheet ${NS}><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>`],
	]);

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

/** The demo with this test's workbook loaded as an editor. */
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push(`${e.detail && e.detail.code}: ${e.detail && e.detail.message}`));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'races.xlsx', mimeType: 'application/octet-stream', buffer: workbook() });
	await step('workbook opens', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const name = el.shadowRoot.querySelector('.xfb-name');
		const tabs = [...document.querySelectorAll('.shbar .sheets [role=tab]')].map((t) => t.textContent.trim()).join();
		return tabs === 'One' && !!el.document && !el.document._eR && !!name && name.value === 'A1' && !!el.shadowRoot.querySelector('[data-testid^="cell-"]');
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
};

/** The formula bar's text, the Name Box's text, and whether a cell editor or the bar is being edited, read together. */
const observe = () => {
	const sr = document.querySelector('nitro-xlsx').shadowRoot;
	const field = sr.querySelector('.xfb-field');
	const name = sr.querySelector('.xfb-name');
	return {
		bar: field ? field.textContent : null,
		name: name ? name.value : null,
		editing: !!sr.querySelector('.xg-edit, .xfb-editing'),
		barEditing: !!sr.querySelector('.xfb-editing'),
		focus: sr.activeElement ? `${sr.activeElement.localName}.${sr.activeElement.className}` : null,
		held: window.__hold ? window.__hold.state : 'none',
		errors: window.__errors.slice(),
	};
};
const waitState = (page, label, ok) => step(label, pollUntil(page, observe, null, ok, { timeout: TIMEOUT, label }));

/**
 * Test-only route that makes a slow engine exact. The first `host-name-box` is held until `window.__hold.release()`:
 * 'request' keeps the message from the worker (the engine is busy, or an earlier selection sync is still on its way), so
 * anything sent after it could overtake it; 'reply' lets the worker answer at once and keeps the answer from the page (the
 * host has sent the go-to and has not yet heard that it landed). `__hold.state` is idle, held, then released.
 */
const holdNameBox = (page, mode) =>
	page.evaluate((how) => {
		const d = document.querySelector('nitro-xlsx').document;
		const hold = (window.__hold = { state: 'idle', release: () => {} });
		if (how === 'request') {
			d._worker.postMessage = function (m, ...rest) {
				if (m && m.op === 'host-name-box' && hold.state === 'idle') {
					hold.state = 'held';
					hold.release = () => {
						hold.state = 'released';
						Worker.prototype.postMessage.call(this, m, ...rest);
					};
					return;
				}
				return Worker.prototype.postMessage.call(this, m, ...rest);
			};
			return;
		}
		const orig = d._request.bind(d);
		d._request = (kind, post) => {
			let isGoto = false;
			const w = d._worker;
			const p = orig(kind, () => {
				w.postMessage = function (m, ...rest) {
					if (m && m.op === 'host-name-box') isGoto = true;
					return Worker.prototype.postMessage.call(this, m, ...rest);
				};
				try {
					post();
				} finally {
					delete w.postMessage;
				}
			});
			if (!isGoto || hold.state !== 'idle') return p;
			hold.state = 'sent';
			return p.then(
				(m) =>
					new Promise((res) => {
						hold.state = 'held';
						hold.release = () => {
							hold.state = 'released';
							res(m);
						};
					}),
			);
		};
	}, mode);

const nameBoxGoTo = async (page, ref) => {
	await page.locator('.xfb-name').click();
	await page.keyboard.type(ref);
	await page.keyboard.press('Enter');
};

const goToAndRead = async (page, ref, want) => {
	await nameBoxGoTo(page, ref);
	await waitState(page, `bar of ${ref}`, (s) => s.name === ref && s.bar === want && s.held !== 'held' && s.held !== 'sent');
};

/**
 * Type D5 in the Name Box, press Enter while `how` holds the go-to, click the formula bar and type `=A1`, then let the go-to
 * through. The edit must be D5's, made in the formula bar where the click put it, and A1 must keep its 1.
 */
const clickBarAfterGoTo = (how) => async (page) => {
	await holdNameBox(page, how);
	await nameBoxGoTo(page, 'D5');
	await waitState(page, `the go-to held (${how})`, (s) => s.held === 'held');
	await page.locator('.xfb-field').click();
	await page.keyboard.type('=A1');
	await page.evaluate(() => window.__hold.release());
	const s = await waitState(page, 'the typed text is in the formula bar of D5', (o) => o.held === 'released' && o.name === 'D5' && o.bar === '=A1');
	if (!s.barEditing || !s.focus.includes('xfb-field')) return `the edit left the formula bar after the go-to: ${JSON.stringify(s)}`;
	await page.keyboard.press('Enter');
	await waitState(page, 'the edit is committed', (o) => !o.editing);
	await goToAndRead(page, 'A1', '1');
	await goToAndRead(page, 'D5', '=A1');
	return null;
};

const CHECKS = [
	{
		id: 'xlsx.name-box-go-to-then-formula-bar-click-edits-the-target',
		// Catches: after a Name Box go-to (type D5, Enter), a click on the formula bar and typing made before the engine had taken the
		// go-to (a busy engine, or an earlier selection sync still in flight) editing the cell selected before (A1 read "1=A1", D5 stayed
		// empty), because the click and keys were sent to the engine ahead of the go-to.
		fn: clickBarAfterGoTo('request'),
	},
	{
		id: 'xlsx.name-box-go-to-reply-after-formula-bar-click-keeps-the-edit',
		// Catches: the late reply to a Name Box go-to ending or moving an edit begun after Enter: the go-to's repaint pulled focus from
		// the formula bar back to the sheet (the edit then continued in the cell editor, not where the person clicked).
		fn: clickBarAfterGoTo('reply'),
	},
];

export async function runXlsxInputRacesChecks(browserNames) {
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
					// RACES_THROTTLE=<rate> slows the page's CPU (Chromium only), to meet a slow runner's timing.
					if (process.env.RACES_THROTTLE) await (await context.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: Number(process.env.RACES_THROTTLE) });
					let msg;
					try {
						await open(page, server.url);
						msg = await c.fn(page);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n').slice(0, 8).join(' | ')}`;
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
	const summary = `xlsx input races: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxInputRacesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
