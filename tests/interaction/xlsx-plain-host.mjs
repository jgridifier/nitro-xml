// SPDX-License-Identifier: MIT
/**
 * A plain host page (README quick start: initCore + defineNitroXlsx + a sized <nitro-xlsx>, no GRID_CSS, no
 * host-side Resize event) must show the grid at the element's real size. The demo hides both bugs because
 * demo/app.js injects nothing of its own but pushes a Resize event after load, so these run on a bare page.
 * Run: node tests/interaction/xlsx-plain-host.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));

const PAGE = `<!doctype html><meta charset="utf-8"><body style="margin:0">
<nitro-xlsx style="height:640px"></nitro-xlsx>
<script type="module">
import { initCore, defineNitroXlsx } from './nitro-xml/loader/index.js';
await initCore({ fontSource: false });
defineNitroXlsx();
const el = document.querySelector('nitro-xlsx');
window.opened = el.loadBuffer(await (await fetch('./samples/sample.xlsx')).arrayBuffer(), 'sample.xlsx');
</script>`;

const CHECKS = [
	{
		id: 'xlsx.plain-host-grid-fills-element',
		// Catches: #636 grid sized before the element had a box (~767 px of a full-width element) until a window resize; the host never pushes a Resize event here.
		fn: async (page) => {
			const want = 1280 - 80; // row-header gutter and scrollbar take a few dozen px; 767 must not pass
			try {
				await page.waitForFunction(
					(w) => (document.querySelector('nitro-xlsx').shadowRoot?.querySelector('.xg-q-main')?.getBoundingClientRect().width ?? 0) >= w,
					want,
					{ timeout: 8000 },
				);
			} catch {
				const w = await page.evaluate(() => document.querySelector('nitro-xlsx').shadowRoot?.querySelector('.xg-q-main')?.getBoundingClientRect().width ?? 0);
				return `grid quadrant is ${w}px wide in a 1280px element without any resize`;
			}
			return null;
		},
	},
];

export async function runXlsxPlainHostChecks(browserNames) {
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
					await page.route('**/plain.html', (r) => r.fulfill({ contentType: 'text/html', body: PAGE }));
					let msg;
					try {
						await page.goto(`${server.url}/plain.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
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
	const summary = `xlsx plain host: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxPlainHostChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
