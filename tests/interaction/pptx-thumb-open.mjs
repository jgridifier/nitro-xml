// SPDX-License-Identifier: MIT
/**
 * Opening a small PowerPoint deck raises no page errors on the built pptx-full demo (Chromium), #890.
 * Run: node tests/interaction/pptx-thumb-open.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: "slide index N out of range" page errors when a deck with fewer than 5 slides is opened over the
 * five-slide sample: the sample rail's queued thumbnail renders ran against the new deck's renderer.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const DECK = join(ROOT, 'fixtures/real/pptx/python-pptx-cht-charts.pptx'); // one slide

const site = join(HERE, 'out/pptx-thumb-open-site');
assemble(site);
const server = await startBuilt(site);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];

try {
	// Open a one-slide deck over the five-slide sample while the sample's rail is still rendering thumbnails:
	// its queued renders must not run against the new deck (#890; the exact window is timing dependent).
	for (const delay of [100, 200, 300, 400, 500]) {
		const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 } })).newPage();
		const errors = [];
		page.on('pageerror', (e) => errors.push(String(e)));
		await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => document.querySelectorAll('.pl > button').length >= 5, null, { timeout: 60_000 });
		await page.waitForTimeout(delay);
		await page.setInputFiles('input[type=file]', DECK);
		await page.waitForFunction(() => document.querySelectorAll('.pl > button').length === 1, null, { timeout: 60_000 });
		await page.waitForTimeout(4000);
		if (errors.length) failures.push(`open 1-slide deck ${delay} ms after the sample: page errors ${JSON.stringify(errors)}`);
		await page.context().close();
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx thumbnail open:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx thumbnail open: a one-slide deck opened over the sample raises no page errors');
