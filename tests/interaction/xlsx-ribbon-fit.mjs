// SPDX-License-Identifier: MIT
/**
 * Excel ribbon fit on the built xlsx demo (Chromium): the Home ribbon fits a laptop screen with no sideways scroll,
 * every Home group (or its collapsed dropdown) is on screen, a collapsed group's popup opens and its commands run, and
 * every tab has the same height so switching tabs never moves the grid.
 * Run: node tests/interaction/xlsx-ribbon-fit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * Set RIBBON_FIT_SHOTS=<dir> to also write a Home screenshot per size.
 *
 * Catches: the Home ribbon scrolling sideways with Clipboard and Editing off screen at 1440 and 1366 wide (#1189),
 * groups that fold in a fixed width table instead of from the measured layout, a folded group whose popup does not
 * open or whose command does nothing, and a tab whose ribbon is taller than Home so the grid jumps when it is picked.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/xlsx-ribbon-fit-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json' };
const TIMEOUT = 60_000;
const HOME_GROUPS = ['Clipboard', 'Font', 'Alignment', 'Number', 'Styles', 'Cells', 'Editing'];
const TABS = ['Home', 'Insert', 'Data', 'View'];
/** The laptop sizes the fit must hold at (no group folds), then a narrow window where some groups are dropdown chips. */
const SIZES = [
	{ width: 1440, height: 900, fits: true },
	{ width: 1366, height: 768, fits: true },
	// Catches: groups folding into dropdown chips at 1280 wide (Excel still shows every Home group there), which hid the
	// Cells and Editing buttons that the 1280x800 editing tests click. Labels drop to icons first (fit.js level 2).
	{ width: 1280, height: 800, fits: true },
	// Firefox and WebKit set text wider than Chromium; a narrower Chromium window stands in for that.
	{ width: 1200, height: 800, fits: true },
	{ width: 880, height: 800, fits: false },
];

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
if (!statSync(join(ROOT, 'packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm'), { throwIfNoEntry: false })) throw new Error('xlsx-ribbon-fit: missing wasm pkg; run scripts/build-wasm.sh');
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
const server = createServer((req, rsp) => {
	try {
		const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
		if (!f.startsWith(SITE) || !statSync(f).isFile()) throw new Error('404');
		rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
		createReadStream(f).pipe(rsp);
	} catch {
		rsp.writeHead(404).end();
	}
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch(process.env.HOST_API_CHROME ? { executablePath: process.env.HOST_API_CHROME } : {});
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

/** Top edge of the grid host in viewport pixels. */
const gridTop = (page) => page.evaluate(() => document.querySelector('nitro-xlsx').getBoundingClientRect().top);
/** What the Home ribbon body measures: its own overflow, and where each group sits. */
const ribbonMetrics = (page) =>
	page.evaluate(
		(names) => {
			const body = document.querySelector('.ox .rbn');
			const b = body.getBoundingClientRect();
			const groups = Object.fromEntries(
				names.map((n) => {
					const g = [...document.querySelectorAll('.ox .rbn .rg')].find((x) => x.getAttribute('aria-label') === n);
					if (!g || g.hidden) return [n, null];
					const r = g.getBoundingClientRect();
					return [n, { left: r.left, right: r.right, width: r.width, level: g.dataset.lvl || '0' }];
				}),
			);
			return { scrollWidth: body.scrollWidth, clientWidth: body.clientWidth, right: b.right, vw: document.documentElement.clientWidth, groups };
		},
		HOME_GROUPS,
	);
const pickTab = async (page, name) => {
	await page.click(`.ox [role=tab][data-t="${name}"]`);
	await page.waitForSelector(`.ox [role=tab][data-t="${name}"][aria-selected="true"]`, { timeout: TIMEOUT });
};
/** Opens a group's popup when it is folded into a chip (by the fit, or by the narrow-frame rule); a group laid out on the ribbon has nothing to open. */
const openGroup = async (page, name) => {
	const group = page.locator(`.ox .rbn .rg[aria-label="${name}"]`);
	if (!(await group.locator('.rgc').isVisible())) return false;
	await group.locator('.rgc').click();
	await page.waitForSelector(`.ox .rbn .rg[aria-label="${name}"][data-open]`, { timeout: TIMEOUT });
	return true;
};

try {
	for (const size of SIZES) {
		const tag = `${size.width}x${size.height}`;
		const context = await browser.newContext({ viewport: { width: size.width, height: size.height } });
		const page = await context.newPage();
		await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: TIMEOUT });
		await page.waitForFunction(() => {
			const el = document.querySelector('nitro-xlsx');
			return !!(el && el.document && el.shadowRoot && el.shadowRoot.querySelector('.xg-c') && document.querySelector('.ox [data-testid="ribbon-command-home.bold"]'));
		}, undefined, { timeout: TIMEOUT });
		await page.waitForFunction(() => document.querySelector('.ox [role=tab][data-t=Home]')?.getAttribute('aria-selected') === 'true', undefined, { timeout: TIMEOUT });

		// 1. Home fits: no sideways scroll, every group is on screen (as itself or as its dropdown chip).
		const m = await ribbonMetrics(page);
		check(m.scrollWidth <= m.clientWidth, `${tag}: Home ribbon scrolls sideways (scrollWidth ${m.scrollWidth} > clientWidth ${m.clientWidth})`);
		// Catches: a window under 900 wide folding every group, so Bold took two clicks while most of the bar stood empty.
		check(await page.locator('.ox .rbn .rg[aria-label="Font"] [data-testid="ribbon-command-home.bold"]').isVisible(), `${tag}: Bold is not on the bar`);
		for (const n of HOME_GROUPS) {
			const g = m.groups[n];
			if (!g) {
				check(false, `${tag}: Home group ${n} is missing`);
				continue;
			}
			check(g.width > 0 && g.left >= 0 && g.right <= Math.min(m.vw, m.right) + 0.5, `${tag}: Home group ${n} is outside the viewport (left ${g.left}, right ${g.right}, viewport ${m.vw})`);
		}
		if (size.fits) {
			for (const n of HOME_GROUPS) check(m.groups[n]?.level !== '3', `${tag}: Home group ${n} folded into a dropdown (it should stay on the ribbon at this width)`);
			// Icon-only buttons keep their name and tooltip.
			const bare = await page.evaluate(() => [...document.querySelectorAll('.ox .rbn .rg:not([data-lvl="3"]) .rb')].filter((b) => !b.getAttribute('aria-label') || !b.title).map((b) => b.dataset.testid));
			check(!bare.length, `${tag}: ribbon buttons without an accessible name or tooltip: ${bare.join(', ')}`);
		}

		if (process.env.RIBBON_FIT_SHOTS) {
			mkdirSync(process.env.RIBBON_FIT_SHOTS, { recursive: true });
			await page.screenshot({ path: join(process.env.RIBBON_FIT_SHOTS, `home-${size.width}.png`), clip: { x: 0, y: 0, width: size.width, height: await gridTop(page) } });
		}

		// 2. A folded group's popup opens and its commands work: Find (toggle), then Sort & Filter > Filter on A1.
		await page.evaluate(() => document.querySelector('nitro-xlsx').shellAction('select', 'A1'));
		const opened = await openGroup(page, 'Editing');
		if (!size.fits) check(opened, `${tag}: the Editing dropdown chip was not there to open`);
		await page.click('.ox [data-testid="ribbon-command-find-open"]');
		await page.waitForFunction(() => {
			const d = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=find-replace-dialog]');
			return !!d && !d.hidden;
		}, undefined, { timeout: TIMEOUT });
		await page.keyboard.press('Escape');
		await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid=find-replace-dialog]')?.hidden !== false, undefined, { timeout: TIMEOUT });
		await openGroup(page, 'Editing');
		await page.click('.ox [data-testid="ribbon-command-sort-filter"]');
		await page.waitForSelector('.ox .dm:not([hidden]) [data-testid="ribbon-command-data.filter"]', { timeout: TIMEOUT });
		await page.click('.ox .dm [data-testid="ribbon-command-data.filter"]');
		await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-root')?.dataset.af === '1', undefined, { timeout: TIMEOUT });

		// 3. Same ribbon height on every tab: the grid's top does not move when a tab is picked (a folded, wrapping narrow ribbon sizes to its rows).
		const home = await gridTop(page);
		for (const name of size.fits ? TABS : []) {
			await pickTab(page, name);
			const top = await gridTop(page);
			check(top === home, `${tag}: grid top is ${top} on ${name} but ${home} on Home (the ribbon changed height)`);
			await pickTab(page, 'Home');
			check((await gridTop(page)) === home, `${tag}: grid top did not return to ${home} after ${name}`);
		}
		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL xlsx ribbon fit:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok xlsx ribbon fit: Home fits at 1440 and 1366 without sideways scroll, all groups on screen, a folded group opens and runs its commands, every tab is the same height');
