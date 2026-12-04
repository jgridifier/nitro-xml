// SPDX-License-Identifier: MIT
/**
 * Empty / loading / error states for nitro-xlsx, nitro-docx and nitro-pptx (#769).
 * Corrupt file -> role=alert card with the NitroError code and a working Retry;
 * no src -> drop-zone; slow load -> format-shaped skeleton. Never a blank box.
 *
 *   bun tests/states/states.mjs [--shots <dir>]
 */
import { existsSync, readFileSync, mkdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startVisualServer } from '../../parity/visual/server.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const VISUAL = join(ROOT, 'parity/visual');
const shotsAt = process.argv.indexOf('--shots');
const SHOTS = shotsAt > 0 ? process.argv[shotsAt + 1] : '';

const FORMATS = [
	{ tag: 'nitro-xlsx', ext: 'xlsx', layout: 'grid', fixture: 'fixtures/real/xlsx/poi-45544.xlsx' },
	{ tag: 'nitro-docx', ext: 'docx', layout: 'page', fixture: 'fixtures/real/docx/poi-58067.docx' },
	{ tag: 'nitro-pptx', ext: 'pptx', layout: 'slide', fixture: 'fixtures/real/pptx/poi-45541_Footer.pptx' },
];

function assert(cond, msg) {
	if (!cond) throw new Error(`states FAIL: ${msg}`);
}

async function main() {
	const entry = join(VISUAL, 'node_modules/playwright/index.mjs');
	assert(existsSync(entry), 'playwright missing (bun install in parity/visual)');
	const { chromium } = await import(pathToFileURL(entry).href);
	const server = await startVisualServer({ root: VISUAL });
	const browser = await chromium.launch({ headless: true });
	try {
		for (const f of FORMATS) await checkFormat(browser, server.url, f);
	} finally {
		await browser.close();
		await server.close();
	}
	console.log('states: PASS');
}

const card = (page, tag) => page.locator(`${tag} >> [data-state]`);

async function checkFormat(browser, base, f) {
	const good = readFileSync(join(ROOT, f.fixture));
	// Truncating the zip drops the central directory: a genuinely corrupt package.
	const bad = good.subarray(0, Math.floor(good.length / 3));
	const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
	const url = (q = '') => `${base}/repo/tests/states/host.html?tag=${f.tag}${q}`;
	let mode = 'bad';
	let gate = null;
	await page.route('**/doc.' + f.ext, async (route) => {
		if (gate) await gate;
		await route.fulfill({ status: 200, body: mode === 'bad' ? bad : good, headers: { 'content-length': String((mode === 'bad' ? bad : good).length) } });
	});
	await page.route('**/missing.' + f.ext, (route) => route.fulfill({ status: 404, body: 'no' }));

	// 1. empty: drop-zone, not a blank box
	await page.goto(url(), { waitUntil: 'domcontentloaded' });
	await page.waitForSelector(`${f.tag} >> [data-state="empty"]`, { timeout: 30_000 });
	const empty = card(page, f.tag);
	assert(await empty.locator('[data-nx-browse]').count() === 1, `${f.tag} empty: no browse control`);
	assert((await empty.getAttribute('data-layout')) === f.layout, `${f.tag} empty: layout`);
	await shot(page, `${f.ext}-empty`);

	// 2. loading: skeleton in the target layout while the response is held back
	let release;
	gate = new Promise((r) => (release = r));
	await page.goto(url('&src=' + encodeURIComponent(`/repo/tests/states/doc.${f.ext}`)), { waitUntil: 'domcontentloaded' });
	await page.waitForSelector(`${f.tag} >> [data-state="loading"]`, { timeout: 30_000 });
	const loading = card(page, f.tag);
	assert((await loading.getAttribute('role')) === 'status', `${f.tag} loading: role=status`);
	assert((await loading.getAttribute('data-layout')) === f.layout, `${f.tag} loading: skeleton layout`);
	await shot(page, `${f.ext}-loading`);
	release();

	// 3. error: corrupt file -> role=alert + code + retry
	await page.waitForSelector(`${f.tag} >> [data-state="error"]`, { timeout: 60_000 });
	const err = card(page, f.tag);
	assert((await err.getAttribute('role')) === 'alert', `${f.tag} error: role=alert`);
	const code = (await err.locator('[data-nx-code]').textContent()).trim();
	assert(code.length > 0, `${f.tag} error: empty code`);
	const emitted = await page.evaluate(() => window.__errors);
	assert(emitted.includes(code), `${f.tag} error: card code ${code} not in emitted ${emitted}`);
	assert((await err.locator('[data-nx-retry]').count()) === 1, `${f.tag} error: no retry`);
	await shot(page, `${f.ext}-error`);

	// 4. retry reloads the same source and clears the card
	mode = 'good';
	gate = null;
	await err.locator('[data-nx-retry]').click();
	await page.waitForFunction(
		(tag) => {
			const r = document.querySelector(tag)?.shadowRoot;
			return r && !r.querySelector('[data-state]') && document.querySelector(tag).document;
		},
		f.tag,
		{ timeout: 60_000 },
	);

	// 5. fetch failure carries a code too
	mode = 'bad';
	await page.goto(url('&src=' + encodeURIComponent(`/repo/tests/states/missing.${f.ext}`)), { waitUntil: 'domcontentloaded' });
	await page.waitForSelector(`${f.tag} >> [data-state="error"]`, { timeout: 30_000 });
	const fc = (await card(page, f.tag).locator('[data-nx-code]').textContent()).trim();
	assert(fc === 'fetch_failed', `${f.tag} fetch error code was ${fc}`);

	// 6. themes: tokens only, card stays legible
	for (const theme of ['quiet', 'dark']) {
		await page.goto(url('&theme=' + theme), { waitUntil: 'domcontentloaded' });
		await page.waitForSelector(`${f.tag} >> [data-state="empty"]`, { timeout: 30_000 });
		await shot(page, `${f.ext}-empty-${theme}`);
	}
	await page.close();

	async function shot(p, name) {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		for (const [w, h] of [[1280, 800], [1440, 900]]) {
			await p.setViewportSize({ width: w, height: h });
			await p.screenshot({ path: join(SHOTS, `${name}-${w}x${h}.png`) });
		}
		await p.setViewportSize({ width: 1280, height: 800 });
	}
}

main().catch((e) => {
	console.error(e.message);
	process.exit(1);
});
