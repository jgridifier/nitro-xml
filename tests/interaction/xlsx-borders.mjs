// SPDX-License-Identifier: MIT
/**
 * xlsx Borders split button (#911): Home > Font > Borders. Thick Outside Borders on B2:D4, then Line Color red and
 * All Borders over the same selection, check what the grid paints, Undo once, then Top and Bottom Border over a two-range
 * (Ctrl+drag) selection, save, reopen the saved file and check the borders came back. Real mouse and ribbon clicks against the xlsx demo (Chromium
 * by default). Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/xlsx-borders.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

/** Resolve once `fn` (sync, run in the page with the element and its shadow root) returns something truthy. */
const waitFor = async (page, fn, arg) => {
	const src = fn.toString();
	const handle = await page.waitForFunction(
		([source, a]) => {
			const el = document.querySelector('nitro-xlsx');
			if (!el || !el.shadowRoot) return false;
			// eslint-disable-next-line no-new-func
			return new Function('el', 'sr', 'a', `return (${source})(el, el.shadowRoot, a)`)(el, el.shadowRoot, a) || false;
		},
		[src, arg],
		{ timeout: TIMEOUT, polling: 'raf' },
	);
	return handle.jsonValue();
};

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitFor(page, (el, sr) => el.document && !el.document._eR && sr.querySelector('.xg-c') && sr.querySelectorAll('.xg-hdr-col .xg-hd').length > 6);
};

const cellPoint = (page, col, row) =>
	inEl(page, 'xlsx', (el, sr, [c, r]) => {
		const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
		const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
		if (!hc || !hr) return null;
		const a = hc.getBoundingClientRect();
		const b = hr.getBoundingClientRect();
		return { x: a.x + a.width / 2, y: b.y + b.height / 2 };
	}, [col, row]);

const waitSelection = (page, ref) =>
	pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` });

const selectRange = async (page, c0, r0, c1, r1, ref) => {
	const a = await cellPoint(page, c0, r0);
	const b = await cellPoint(page, c1, r1);
	await page.mouse.move(a.x, a.y);
	await page.mouse.down();
	await page.mouse.move((a.x + b.x) / 2, (a.y + b.y) / 2, { steps: 2 });
	await page.mouse.move(b.x, b.y, { steps: 2 });
	await page.mouse.up();
	await waitSelection(page, ref);
};

/** The sides the grid paints on a cell: the cell's `.xg-b` overlay, each side as "<width> <style> <colour>" or ''. */
const PAINTED = (el, sr, [c, r]) => {
	const hc = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((x) => +x.dataset.index === c);
	const hr = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((x) => +x.dataset.index === r);
	if (!hc || !hr) return null;
	const a = hc.getBoundingClientRect();
	const b = hr.getBoundingClientRect();
	const cell = sr.elementsFromPoint(a.x + a.width / 2, b.y + b.height / 2).find((n) => n.classList && n.classList.contains('xg-c'));
	if (!cell) return null;
	const o = cell.querySelector('.xg-b');
	const side = (k) => {
		if (!o) return '';
		const cs = getComputedStyle(o);
		return cs[`border${k}Style`] === 'none' || cs[`border${k}Width`] === '0px' ? '' : `${cs[`border${k}Width`]} ${cs[`border${k}Style`]} ${cs[`border${k}Color`]}`;
	};
	return { top: side('Top'), bottom: side('Bottom'), left: side('Left'), right: side('Right') };
};

/** Wait until the cell paints at least `want` (a subset of {top, bottom, left, right}); a timeout names what it painted. */
const waitPainted = async (page, col, row, want) => {
	const label = `cell ${String.fromCharCode(65 + col)}${row + 1} paints ${JSON.stringify(want)}`;
	try {
		await waitFor(page, (el, sr, a) => {
			// eslint-disable-next-line no-new-func
			const got = new Function('el', 'sr', 'a', `return (${a.src})(el, sr, a)`)(el, sr, [a.c, a.r]);
			return !!got && Object.entries(a.want).every(([k, v]) => got[k] === v);
		}, { c: col, r: row, want, src: PAINTED.toString() });
	} catch (e) {
		const got = await inEl(page, 'xlsx', (el, sr, a) => new Function('el', 'sr', 'a', `return (${a.src})(el, sr, a)`)(el, sr, [a.c, a.r]), { c: col, r: row, src: PAINTED.toString() });
		throw new Error(`${label}, but it paints ${JSON.stringify(got)}`);
	}
};

const RED = 'rgb(255, 0, 0)';
const THIN_RED = `1px solid ${RED}`;

const pickFromBorders = async (page, name) => {
	await page.getByTestId('ribbon-command-borders-menu').locator('visible=true').click();
	await page.getByRole('menuitem', { name, exact: true }).click();
};

const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));

/** The saved `<border>` record behind a cell (cell -> cellXfs xf -> borderId -> borders), '' when it has no style. */
const savedBorder = (bytes, ref) => {
	const z = zipEntries(bytes);
	const styles = z['xl/styles.xml']().toString('utf8');
	const sheet = z['xl/worksheets/sheet1.xml']().toString('utf8');
	const m = new RegExp(`<c r="${ref}"[^>]*?\\bs="(\\d+)"`).exec(sheet);
	if (!m) return '';
	const xfs = /<cellXfs[^>]*>([\s\S]*?)<\/cellXfs>/.exec(styles)[1].match(/<xf\b[^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g);
	const bid = /borderId="(\d+)"/.exec(xfs[Number(m[1])])?.[1];
	const borders = /<borders[^>]*>([\s\S]*?)<\/borders>/.exec(styles)[1].match(/<border\b[^>]*?(?:\/>|>[\s\S]*?<\/border>)/g);
	return bid === undefined ? '' : borders[Number(bid)];
};
const edgeStyle = (xml, side) => new RegExp(`<${side}\\b[^>]*style="([^"]*)"`).exec(xml)?.[1] ?? '';
const borderCount = (bytes) => /<borders\b[^>]*count="(\d+)"/.exec(zipEntries(bytes)['xl/styles.xml']().toString('utf8'))?.[1];

const CHECKS = [
	{
		id: 'xlsx.borders-thick-outside-then-all-with-colour-undo-save-reload',
		// Catches: Thick Outside drawn on inner edges or not painted, Line Color ignored by the next preset, All Borders only
		// touching the active cell, Undo needing more than one step or leaving the colour behind, Top and Bottom Border missing
		// or reaching only the first range of a Ctrl+drag selection, and borders that do not survive a save and reopen.
		fn: async (page) => {
			await selectRange(page, 1, 1, 3, 3, 'B2:D4');
			await pickFromBorders(page, 'Thick Outside Borders');
			await waitPainted(page, 1, 1, { top: '3px solid rgb(0, 0, 0)', left: '3px solid rgb(0, 0, 0)', bottom: '', right: '' });
			await waitPainted(page, 2, 2, { top: '', bottom: '', left: '', right: '' });
			await waitPainted(page, 3, 3, { bottom: '3px solid rgb(0, 0, 0)', right: '3px solid rgb(0, 0, 0)', top: '', left: '' });
			const thick = await saved(page);
			if (edgeStyle(savedBorder(thick, 'B2'), 'top') !== 'thick') return `saved B2 top is "${edgeStyle(savedBorder(thick, 'B2'), 'top')}", want thick`;
			if (savedBorder(thick, 'C3') && /style="/.test(savedBorder(thick, 'C3'))) return 'Thick Outside drew on the inner cell C3';

			await pickFromBorders(page, 'Line Color');
			await page.locator('[data-testid="color-menu"]:not([hidden])').getByRole('menuitem', { name: 'Red', exact: true }).click();
			await page.locator('[data-testid="color-menu"]:not([hidden])').waitFor({ state: 'hidden', timeout: 15_000 });
			await pickFromBorders(page, 'All Borders');
			await waitPainted(page, 2, 2, { top: THIN_RED, bottom: THIN_RED, left: THIN_RED, right: THIN_RED });
			await waitPainted(page, 1, 1, { top: THIN_RED, left: THIN_RED, bottom: THIN_RED, right: THIN_RED });
			await waitPainted(page, 3, 3, { top: THIN_RED, left: THIN_RED, bottom: THIN_RED, right: THIN_RED });

			await page.getByRole('button', { name: 'Undo', exact: true }).first().click();
			await waitPainted(page, 2, 2, { top: '', bottom: '', left: '', right: '' });
			await waitPainted(page, 1, 1, { top: '3px solid rgb(0, 0, 0)', left: '3px solid rgb(0, 0, 0)', bottom: '', right: '' });

			await selectRange(page, 6, 1, 7, 2, 'G2:H3');
			await page.keyboard.down('Control');
			try { await selectRange(page, 6, 5, 7, 6, 'G6:H7'); } finally { await page.keyboard.up('Control'); }
			await pickFromBorders(page, 'Top and Bottom Border');
			await waitPainted(page, 6, 1, { top: THIN_RED, bottom: '', left: '', right: '' });
			await waitPainted(page, 7, 2, { bottom: THIN_RED, top: '' });
			await waitPainted(page, 6, 5, { top: THIN_RED });
			await waitPainted(page, 7, 6, { bottom: THIN_RED });

			const bytes = await saved(page);
			if (edgeStyle(savedBorder(bytes, 'G6'), 'top') !== 'thin' || edgeStyle(savedBorder(bytes, 'H7'), 'bottom') !== 'thin') return 'the second range of the Ctrl+drag selection did not get Top and Bottom Border';
			if (edgeStyle(savedBorder(bytes, 'B2'), 'top') !== 'thick') return 'after one Undo the saved B2 top is not the Thick Outside edge';
			if (/FFFF0000/.test(savedBorder(bytes, 'B2')) || /FFFF0000/.test(savedBorder(bytes, 'C3'))) return 'one Undo left the red All Borders behind';
			const count = Number(borderCount(bytes));
			const distinct = new Set(['B2', 'C2', 'D2', 'B3', 'D3', 'B4', 'C4', 'D4', 'G2', 'H3', 'G6', 'H7'].map((r) => savedBorder(bytes, r))).size;
			if (count > distinct + 2) return `styles.xml has ${count} <border> records for ${distinct} distinct looks`;

			await inEl(page, 'xlsx', async (el, sr, a) => { await el.loadBuffer(new Uint8Array(a.bytes).buffer, 'saved.xlsx'); }, { bytes: [...bytes] });
			await waitPainted(page, 1, 1, { top: '3px solid rgb(0, 0, 0)', left: '3px solid rgb(0, 0, 0)' });
			await waitPainted(page, 3, 3, { bottom: '3px solid rgb(0, 0, 0)', right: '3px solid rgb(0, 0, 0)' });
			await waitPainted(page, 2, 2, { top: '', bottom: '', left: '', right: '' });
			const again = await saved(page);
			if (edgeStyle(savedBorder(again, 'D4'), 'bottom') !== 'thick') return 'the reopened file lost the Thick Outside edge on D4';
			return null;
		},
	},
];

export async function runXlsxBordersChecks(browserNames) {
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
	const summary = `xlsx borders: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxBordersChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
