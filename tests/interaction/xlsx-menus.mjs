// SPDX-License-Identifier: MIT
/**
 * Excel menu gaps (#1197): the cell right-click menu and the status bar's Customize Status Bar list.
 * Run: node tests/interaction/xlsx-menus.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * SELECTION_BROWSERS=chromium,webkit,firefox picks the browsers (Chromium by default). NITRO_SHOT_DIR saves screenshots.
 *
 * Catches: a cell menu without Format Cells… (or one that does not open the Ctrl+1 dialog), rows out of Excel's
 * order (Filter before Sort) or without their shortcut hints; a status bar that ignores a right-click, shows
 * aggregates the person unticked, forgets the choice on reload, or breaks when localStorage is blocked.
 * Every wait is on state (a page predicate polled by pollUntil), never a fixed delay.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const geom = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const m = (s, a, b) => [...sr.querySelectorAll(s)].map((e) => { const r = e.getBoundingClientRect(); return [r[a], r[b]]; });
		return { cols: m('.xg-hdr-col .xg-hd', 'x', 'width'), rows: m('.xg-hdr-row .xg-hd', 'y', 'height') };
	});
const at = (g, c, r) => ({ x: g.cols[c][0] + g.cols[c][1] / 2, y: g.rows[r][0] + g.rows[r][1] / 2 });

/** The open menu: its label and rows (label, checked, shortcut hint, disabled), or null. */
const menuRows = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const m = sr.querySelector('.nx-cx');
		if (!m) return null;
		return {
			label: m.getAttribute('aria-label'),
			items: [...m.children].map((c) =>
				c.getAttribute('role') === 'separator'
					? '-'
					: { label: c.textContent, checked: c.getAttribute('aria-checked'), key: c.dataset.k || null, disabled: c.getAttribute('aria-disabled') === 'true' },
			),
		};
	});
const waitMenu = (page, label) =>
	pollUntil(page, () => {
		const el = document.querySelector('nitro-xlsx');
		const m = el.shadowRoot.querySelector('.nx-cx');
		return m ? m.getAttribute('aria-label') : null;
	}, null, (v) => v === label, { timeout: TIMEOUT, label: `${label} menu open` });
const waitStats = (page, ok, label) => pollUntil(page, () => {
	const s = document.querySelector('[data-sel-stats]');
	return s && !s.hidden ? s.textContent : '';
}, null, ok, { timeout: TIMEOUT, label });

/** Drag B2:C4 (sample.xlsx: 4, 6, 6, 9, 8, 12) and wait for the status bar's numbers. */
async function selectNumbers(page) {
	const g = await geom(page);
	const a = at(g, 1, 1);
	const b = at(g, 2, 3);
	await page.mouse.move(a.x, a.y);
	await page.mouse.down();
	await page.mouse.move(b.x, b.y, { steps: 4 });
	await page.mouse.up();
	return waitStats(page, (t) => t.includes('Count: 6'), 'status bar after selecting B2:C4');
}

async function drag(page, c0, r0, c1, r1) {
	const g = await geom(page);
	const a = at(g, c0, r0);
	const b = at(g, c1, r1);
	await page.mouse.move(a.x, a.y);
	await page.mouse.down();
	await page.mouse.move(b.x, b.y, { steps: 4 });
	await page.mouse.up();
}
const waitSelection = (page, ref) =>
	pollUntil(page, () => document.querySelector('nitro-xlsx')._ch.querySelector('.xfb-name').dataset.sel || '', null, (v) => v === ref, { timeout: TIMEOUT, label: `selection ${ref}` });

async function shot(page, name) {
	if (process.env.NITRO_SHOT_DIR) await page.screenshot({ path: join(process.env.NITRO_SHOT_DIR, name) });
}

const CHECKS = [
	{
		id: 'xlsx.cell-menu-rows-order-and-format-cells',
		fn: async (page) => {
			const g = await geom(page);
			const p = at(g, 2, 3);
			await page.mouse.click(p.x, p.y, { button: 'right' });
			await waitMenu(page, 'Cell');
			const m = await menuRows(page);
			const labels = m.items.map((i) => (i === '-' ? '-' : i.label)).join('|');
			const want = 'Cut|Copy|Paste|Paste Special…|-|Insert…|Delete…|Clear Contents|-|Filter|Sort|Insert Chart|New Comment|Insert Note|-|Format Cells…|Pick From Drop-down List…|Define Name…|-|Link…';
			if (labels !== want) return `cell menu rows: ${labels}`;
			const keys = Object.fromEntries(m.items.filter((i) => i !== '-' && i.key).map((i) => [i.label, i.key]));
			if (JSON.stringify(keys) !== JSON.stringify({ Cut: 'Ctrl+X', Copy: 'Ctrl+C', Paste: 'Ctrl+V', 'Paste Special…': 'Ctrl+Alt+V', 'Format Cells…': 'Ctrl+1', 'Pick From Drop-down List…': 'Alt+Down', 'Link…': 'Ctrl+K' })) return `shortcut hints: ${JSON.stringify(keys)}`;
			if (m.items.some((i) => i !== '-' && i.label === 'Format Cells…' && i.disabled)) return 'Format Cells… is disabled on an editable cell';
			await shot(page, 'cell-menu.png');
			await page.getByRole('menuitem', { name: 'Format Cells…', exact: true }).click();
			await page.getByTestId('format-cells-dialog').waitFor({ state: 'visible', timeout: TIMEOUT });
			return null;
		},
	},
	{
		id: 'xlsx.status-bar-customize-and-persist',
		fn: async (page, base) => {
			const first = await selectNumbers(page);
			if (!first.includes('Average: 7.5') || !first.includes('Sum: 45') || first.includes('Min:')) return `defaults are Average, Count, Sum: "${first}"`;
			await page.locator('.sb').click({ button: 'right', position: { x: 500, y: 12 } });
			await waitMenu(page, 'Customize Status Bar');
			const m = await menuRows(page);
			const got = m.items.map((i) => `${i.label}=${i.checked}`).join(',');
			if (got !== 'Average=true,Count=true,Numerical Count=false,Minimum=false,Maximum=false,Sum=true') return `Customize Status Bar rows: ${got}`;
			await shot(page, 'status-bar-menu.png');
			await page.getByRole('menuitemcheckbox', { name: 'Sum', exact: true }).click();
			const after = await waitStats(page, (t) => t.includes('Average:') && !t.includes('Sum:'), 'Sum hidden after unticking');
			if (!after.includes('Count: 6')) return `unticking Sum hid more than Sum: "${after}"`;
			// The list stays open across ticks (Excel): the next tick needs no second right-click.
			if ((await menuRows(page))?.label !== 'Customize Status Bar') return 'the Customize Status Bar list closed after one tick';
			await page.getByRole('menuitemcheckbox', { name: 'Minimum', exact: true }).click();
			const withMin = await waitStats(page, (t) => t.includes('Min: 4'), 'Min shown after ticking Minimum');
			if (withMin.includes('Sum:')) return `Sum came back: "${withMin}"`;
			// The choice outlives the page.
			await openDemo(page, base, 'xlsx');
			const again = await selectNumbers(page);
			if (again.includes('Sum:') || !again.includes('Min: 4')) return `choice lost on reload: "${again}"`;
			return null;
		},
	},
	{
		id: 'xlsx.status-bar-needs-two-non-empty-cells',
		// Catches: a multi-cell selection holding one non-empty cell showing aggregates (Excel shows nothing until two are filled).
		fn: async (page) => {
			// Set up B2:C3 as 7 and three empty cells with awaited edits, so nothing here depends on when a keystroke commits.
			await inEl(page, 'xlsx', async (el) => {
				for (const [row, col, text] of [[1, 1, '7'], [1, 2, ''], [2, 1, ''], [2, 2, '']]) {
					await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row, col, text }));
				}
				el._tick();
			});
			await drag(page, 1, 1, 2, 2);
			await waitSelection(page, 'B2:C3');
			// Two frames: the status bar's debounce has run by then.
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => setTimeout(r, 200))));
			const one = await page.evaluate(() => {
				const s = document.querySelector('[data-sel-stats]');
				return s && !s.hidden ? s.textContent : '';
			});
			if (one) return `one non-empty cell in B2:C3 still shows "${one}"`;
			await drag(page, 1, 1, 2, 3); // B2:C4: B2 = 7 plus B4 = 8 and C4 = 12
			await waitStats(page, (t) => t.includes('Count: 3') && t.includes('Sum: 27'), 'status bar with three non-empty cells');
			return null;
		},
	},
	{
		id: 'xlsx.status-bar-follows-an-edit-inside-the-selection',
		// Catches: the status bar keyed on the selection's address alone, so typing into a selected cell (same address,
		// new numbers) leaves the old Sum on screen, and a slow read of an older selection overwriting a newer one.
		fn: async (page) => {
			const first = await selectNumbers(page); // B2:C4, active cell B2 = 4
			if (!first.includes('Sum: 45')) return `before the edit: "${first}"`;
			// An edit that does not move the selection (the way a paste, a host edit or a dialog changes cells).
			await inEl(page, 'xlsx', async (el) => {
				await el.document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: 1, col: 1, text: '100' }));
				el._tick();
			});
			await waitStats(page, (t) => t.includes('Sum: 141') && t.includes('Count: 6'), 'Sum after B2 became 100 inside the selected B2:C4');
			return null;
		},
	},
	{
		id: 'xlsx.status-bar-without-storage',
		// A blocked localStorage (private mode, a sandboxed frame) falls back to the defaults and the list still works.
		init: () => {
			const deny = () => { throw new DOMException('blocked', 'SecurityError'); };
			Storage.prototype.getItem = deny;
			Storage.prototype.setItem = deny;
		},
		fn: async (page) => {
			const first = await selectNumbers(page);
			if (!first.includes('Sum: 45')) return `defaults not used without storage: "${first}"`;
			await page.locator('.sb').click({ button: 'right', position: { x: 500, y: 12 } });
			await waitMenu(page, 'Customize Status Bar');
			await page.getByRole('menuitemcheckbox', { name: 'Sum', exact: true }).click();
			await waitStats(page, (t) => !t.includes('Sum:') && t.includes('Average:'), 'Sum hidden for this page even though it cannot be saved');
			return null;
		},
	},
];

export async function runXlsxMenusChecks(browserNames) {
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
					if (c.init) await page.addInitScript(c.init);
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
						msg = await c.fn(page, server.url);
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
	const summary = `xlsx menus: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxMenusChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
