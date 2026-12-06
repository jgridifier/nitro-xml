// SPDX-License-Identifier: MIT
/**
 * Base chrome motion on the built xlsx-full demo (Chromium): the dropdown entrance and its reduced-motion override.
 * Run: node tests/interaction/ribbon-motion.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a ribbon dropdown that keeps animating under `prefers-reduced-motion: reduce` (duration above 0.01 s),
 * an entrance animation that blocks input (an item hit-tested or clicked in the first frame not running), and the
 * entrance being lost so menus pop in with no easing. Waits are on state only.
 */
import { pathToFileURL, fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));

async function open(browser, url, reducedMotion) {
	const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion });
	const page = await ctx.newPage();
	await page.goto(`${url}/xlsx-full.html?theme=office`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	// Ready = the workbook is rendered (first cell in the element's shadow root) and the dropdown is enabled.
	await page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			const sr = el && el.shadowRoot;
			if (!sr || !el.document || !sr.querySelector('.xg-c')) return false;
			const dd = document.querySelector('.ox .rb.dd');
			return !!dd && !dd.disabled && !dd.hidden;
		},
		null,
		{ timeout: 60_000 },
	);
	return page;
}

/** Open the first ribbon dropdown and report its animation, in one task so no frame passes before the checks. */
const openAndProbe = (page) =>
	page.evaluate(() => {
		const dd = document.querySelector('.ox .rb.dd');
		dd.click();
		const dm = document.querySelector('.ox .dm');
		if (!dm) return { error: 'no .ox .dm popup after clicking the dropdown' };
		const cs = getComputedStyle(dm);
		const item = dm.querySelector('button:not(:disabled)');
		if (!item) return { error: `dropdown opened (hidden=${dm.hidden}) with no enabled item` };
		const r = item.getBoundingClientRect();
		const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
		const secs = (v) => (v.endsWith('ms') ? parseFloat(v) / 1000 : parseFloat(v));
		const out = {
			open: !dm.hidden,
			name: cs.animationName,
			secs: Math.max(...cs.animationDuration.split(',').map((x) => secs(x.trim()))),
			running: dm.getAnimations().length,
			hitIsItem: !!hit && !!hit.closest && hit.closest('.dm button') === item,
			pointerEvents: cs.pointerEvents,
		};
		item.click(); // an item clicked in the entrance's first frame still runs and closes the menu
		out.closedByClick = dm.hidden;
		return out;
	});

export async function runRibbonMotionChecks() {
	const server = await startServer();
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const browser = await pw.chromium.launch();
	const failures = [];
	const check = (ok, msg) => ok || failures.push(msg);
	try {
		const full = await open(browser, server.url, 'no-preference');
		const m = await openAndProbe(full);
		if (m.error) return [m.error];
		check(m.open, 'the dropdown did not open');
		check(m.name === 'nx-in' && m.running >= 1, `no entrance animation on the dropdown: ${JSON.stringify(m)}`);
		check(m.secs >= 0.1 && m.secs <= 0.25, `entrance duration ${m.secs}s is outside the medium range 0.1 to 0.25 s`);
		check(m.pointerEvents !== 'none' && m.hitIsItem, `the entrance blocks pointer input: ${JSON.stringify(m)}`);
		check(m.closedByClick, 'clicking an item during the entrance did not run it');

		const reduced = await open(browser, server.url, 'reduce');
		const r = await openAndProbe(reduced);
		if (r.error) return [`reduced motion: ${r.error}`];
		check(r.open, 'the dropdown did not open under reduced motion');
		check(r.secs <= 0.01, `reduced motion: dropdown animation lasts ${r.secs}s (must be at most 0.01 s)`);
		check(r.closedByClick, 'clicking an item under reduced motion did not run it');
	} finally {
		await browser.close();
		server.close();
	}
	return failures;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const failures = await runRibbonMotionChecks();
	console.log(failures.length ? `ribbon motion FAIL\n  ${failures.join('\n  ')}` : 'ribbon motion: ok');
	process.exit(failures.length ? 1 : 0);
}
