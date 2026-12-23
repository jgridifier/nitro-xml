// SPDX-License-Identifier: MIT
// Catches: a grid quadrant that is `overflow:hidden` (a scroll container) being scrolled natively when a click on a
// half-clipped cell makes the browser scroll it into view (Firefox shifts it by whole rows), so the painted cell and the
// transform-based hit test disagree and the click lands two rows up. Waits on state only; no fixed waits.
// Run: node tests/interaction/xlsx-grid-clip.mjs  (SELECTION_BROWSERS=chromium,firefox,webkit; needs the wasm build).
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const failures = [];
try {
	for (const name of (process.env.SELECTION_BROWSERS || 'chromium').split(',')) {
		const browser = await pw[name].launch();
		try {
			// 1280 x 800 and the grid's scrollbars: Q25 shows half of its row at the bottom edge.
			const page = await (await browser.newContext({ viewport: { width: 1294, height: 814 } })).newPage();
			await page.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
			await page.waitForFunction(() => {
				const el = document.querySelector('nitro-xlsx');
				return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
			}, null, { timeout: 60_000, polling: 'raf' });
			await page.evaluate(() => document.querySelector('nitro-xlsx').document.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: 24, col: 16, text: 'keep me' })));
			await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-Q25"]')?.textContent.trim() === 'keep me', null, { timeout: 15_000, polling: 'raf' });
			await page.getByTestId('cell-Q25').click();
			let sel = '';
			const end = Date.now() + 15_000;
			while (sel !== 'Q25' && Date.now() < end) {
				sel = await page.evaluate(async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? '');
				if (sel !== 'Q25') await page.evaluate(() => new Promise((r) => requestAnimationFrame(r)));
			}
			const scrolled = await page.evaluate(() =>
				[...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-q, .xg-hbox')].filter((e) => e.scrollTop || e.scrollLeft).map((e) => `${e.className}:${e.scrollTop}`),
			);
			if (sel !== 'Q25') failures.push(`${name}: clicking cell-Q25 selected "${sel}"`);
			if (scrolled.length) failures.push(`${name}: a clipped grid quadrant was scrolled natively (${scrolled.join(', ')})`);
		} finally {
			await browser.close();
		}
	}
} finally {
	server.close();
}
if (failures.length) {
	console.error(failures.join('\n'));
	process.exit(1);
}
console.log('xlsx grid clip: ok');
