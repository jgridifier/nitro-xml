// SPDX-License-Identifier: MIT
/**
 * Documented ribbon test ids on the built docx-full and xlsx-full demos (Chromium), #959 / #980.
 * Run: node tests/interaction/ribbon-testids.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg;
 * NITRO_CHROME=/path/to/chrome overrides the browser binary).
 *
 * Catches: the dynamic Styles gallery replacing the built-in Normal / Title / Heading 1-3 tiles with
 * `style-<styleId>` ids, so a host's `ribbon-command-home.style-heading-1` selector finds nothing once
 * the document's quick styles arrive; and an xlsx ribbon that renders commands without stable ids.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const STYLES = ['normal', 'title', 'heading-1', 'heading-2', 'heading-3'].map((n) => `ribbon-command-home.style-${n}`);
const XLSX = ['ribbon-command-home.bold', 'ribbon-command-home.italic', 'ribbon-command-home.paste', 'ribbon-command-home.align-left'];

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ headless: true, args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const missing = (page, ids) => page.evaluate((want) => want.filter((id) => !document.querySelector(`.ox .rbn [data-testid="${id}"]`)), ids);

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();

	// docx: paged.docx carries quick styles, so the gallery is the engine's list (Quote is only there once it replaced the built-in tiles).
	await page.goto(`${server.url}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForSelector('.ox input[type=file]', { state: 'attached', timeout: 60_000 });
	await page.setInputFiles('.ox input[type=file]', join(ROOT, 'demo/samples/paged.docx'));
	await page.waitForSelector('.ox [data-testid="ribbon-command-style-Quote"]', { timeout: 60_000 });
	const lost = await missing(page, STYLES);
	if (lost.length) failures.push(`docx Home Styles gallery lost documented ids: ${lost.join(', ')}`);

	// xlsx: every ribbon command carries a stable id and the documented Home ids exist.
	await page.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForSelector('.ox .rbn button[data-k]', { timeout: 30_000 });
	const unnamed = await page.$$eval('.ox .rbn button[data-k]', (bs) => bs.filter((b) => !b.dataset.testid).length);
	if (unnamed) failures.push(`xlsx ribbon has ${unnamed} command(s) without a data-testid`);
	const gone = await missing(page, XLSX);
	if (gone.length) failures.push(`xlsx Home missing documented ids: ${gone.join(', ')}`);
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'ribbon testids: ok');
process.exit(failures.length ? 1 : 0);
