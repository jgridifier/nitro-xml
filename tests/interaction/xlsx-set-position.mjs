// SPDX-License-Identifier: MIT
/**
 * setPosition({scrollTop}) must scroll the xlsx grid identically in read-only and editable mode, and a
 * getPosition -> reload -> setPosition round trip must land on the same first visible row in both.
 * Run: node tests/interaction/xlsx-set-position.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { readFileSync } from 'node:fs';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE = join(HERE, '../../fixtures/generated/xlsx/cells_100k.xlsx');

const PAGE = (readonly) => `<!doctype html><meta charset="utf-8"><body style="margin:0">
<nitro-xlsx readonly="${readonly}" style="height:640px"></nitro-xlsx>
<script type="module">
import { initCore, defineNitroXlsx } from './nitro-xml/loader/index.js';
await initCore({ fontSource: false });
defineNitroXlsx();
window.el = document.querySelector('nitro-xlsx');
// First row whose header sits fully inside the scrolling quadrant; null until painted.
window.firstRow = () => {
  const sr = el.shadowRoot, q = sr?.querySelector('.xg-q-main')?.getBoundingClientRect();
  if (!q) return null;
  let best = null, top = Infinity;
  for (const h of sr.querySelectorAll('.xg-hdr-row .xg-hd')) {
    const b = h.getBoundingClientRect();
    if (/^\\d+$/.test(h.textContent) && b.top >= q.top - 1 && b.top < top) { top = b.top; best = +h.textContent; }
  }
  return best;
};
window.opened = el.loadBuffer(await (await fetch('./fixture.xlsx')).arrayBuffer(), 'fixture.xlsx');
</script>`;

const TOP = 4000;

/** Returns {err} or {row}: the first visible row after setPosition, for the cross-mode comparison. */
async function run(pw, server, readonly) {
	const browser = await pw.chromium.launch();
	try {
		const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 } })).newPage();
		const bytes = readFileSync(FIXTURE);
		await page.route('**/plain.html', (r) => r.fulfill({ contentType: 'text/html', body: PAGE(readonly) }));
		await page.route('**/fixture.xlsx', (r) => r.fulfill({ contentType: 'application/octet-stream', body: bytes }));
		await page.goto(`${server.url}/plain.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => window.opened, null, { timeout: 15_000 });
		await page.evaluate(() => window.opened);
		await page.waitForFunction(() => window.firstRow() === 1, null, { timeout: 15_000 });
		const mode = readonly ? 'readonly' : 'editable';
		await page.evaluate(async (t) => { await el.setPosition({ scrollTop: t }); }, TOP);
		await page.waitForFunction(() => (window.firstRow() ?? 0) > 1, null, { timeout: 15_000 }).catch(() => {});
		const row = await page.evaluate(() => window.firstRow());		const pos = await page.evaluate(() => el.getPosition());
		if (!(row > 1) || pos.scrollTop !== TOP) return { err: `${mode}: setPosition({scrollTop:${TOP}}) left first row ${row}, getPosition ${JSON.stringify(pos)}` };
		// Round trip: reload the same bytes, restore from the saved position, same first row.
		await page.evaluate(async () => {
			window.saved = el.getPosition();
			await el.reload(new Uint8Array(await (await fetch('./fixture.xlsx')).arrayBuffer()), { keepPosition: false });
		});
		await page.waitForFunction(() => window.firstRow() === 1, null, { timeout: 15_000 });
		await page.evaluate(async () => { await el.setPosition(window.saved); });
		await page.waitForFunction((r) => window.firstRow() === r, row, { timeout: 15_000 }).catch(() => {});
		const back = await page.evaluate(() => window.firstRow());		if (back !== row) return { err: `${mode}: round trip first row ${back}, expected ${row}` };
		// Invalid input is refused, not clamped or dropped.
		const refused = await page.evaluate(async () => {
			try { await el.setPosition({ scrollTop: Number.NaN }); return false; } catch (e) { return e instanceof TypeError; }
		});
		if (!refused) return { err: `${mode}: non-finite scrollTop was not refused with TypeError` };
		return { row };
	} finally {
		await browser.close();
	}
}

export async function runXlsxSetPositionChecks() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		let want;
		for (const readonly of [true, false]) {
			let msg;
			try {
				const r = await run(pw, server, readonly);
				msg = r.err;
				if (!msg && want === undefined) want = r.row;
				else if (!msg && r.row !== want) msg = `editable first row ${r.row} differs from readonly ${want}`;
			} catch (e) { msg = `error: ${String(e.message || e).split('\n')[0]}`; }
			rows.push({ case: `xlsx.set-position-${readonly ? 'readonly' : 'editable'}`, ok: !msg, detail: msg || '' });
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `xlsx setPosition: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxSetPositionChecks();
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
