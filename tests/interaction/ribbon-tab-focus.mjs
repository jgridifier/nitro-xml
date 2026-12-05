// SPDX-License-Identifier: MIT
/**
 * Office ribbon keyboard focus on the built Word, Excel and PowerPoint demos (Chromium).
 * Run: node tests/interaction/ribbon-tab-focus.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Tab from a focused ribbon tab landing on the Collapse button (it sat between the tab row and
 * the panel in DOM order) instead of the first control in the panel; Shift+Tab from that control not
 * returning to the active tab; the Collapse button unreachable or inert by keyboard; arrow-key tab
 * navigation or Enter/Space activation of a tab broken by the focus fix.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { openDemo } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/ribbon-tab-focus-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json' };
const FORMATS = ['docx', 'xlsx', 'pptx'];

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
if (!statSync(join(ROOT, 'packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm'), { throwIfNoEntry: false })) throw new Error('ribbon-tab-focus: missing wasm pkg; run scripts/build-wasm.sh');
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

/** Tab-stop state of the focused element: which tab or panel control, or the Collapse button. */
const focusState = (page) =>
	page.evaluate(() => {
		const a = document.activeElement;
		return {
			tag: a.tagName,
			isTab: a.matches('[role=tab][data-t]'),
			selected: a.matches('[role=tab][data-t]') ? a.getAttribute('aria-selected') === 'true' : null,
			name: a.getAttribute('aria-label') || a.textContent.trim().slice(0, 30),
			inPanel: !!a.closest('#ox-p'),
			isCollapse: a.classList.contains('col'),
		};
	});
/** The first control in the ribbon panel that a Tab press from the tab row should reach. */
const firstPanelStop = (page) =>
	page.evaluate(() => {
		const el = [...document.querySelectorAll('#ox-p button, #ox-p a[href], #ox-p input, #ox-p select, #ox-p [tabindex]')].find(
			(e) => e.tabIndex >= 0 && !e.disabled && !e.closest('[hidden]') && e.offsetParent,
		);
		return el ? el.getAttribute('aria-label') || el.textContent.trim().slice(0, 30) : null;
	});
const selectedTabIndex = (page) => page.evaluate(() => [...document.querySelectorAll('.ox [role=tab][data-t]')].findIndex((t) => t.getAttribute('aria-selected') === 'true'));
const focusTab = (page, i) => page.evaluate((i) => { const t = document.querySelectorAll('.ox [role=tab][data-t]'); if (!t[i]) throw new Error('no tab ' + i + ' of ' + t.length + ' ' + document.querySelectorAll('[role=tab]').length); t[i].focus(); }, i);

try {
	for (const fmt of FORMATS) {
		const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		const page = await context.newPage();
		await openDemo(page, base, fmt, 'full');
		await page.waitForSelector('.ox [role=tab][data-t]', { timeout: 60_000 });
		const tabs = await page.evaluate(() => document.querySelectorAll('.ox [role=tab][data-t]').length);
		check(tabs >= 2, `${fmt}: expected at least two ribbon tabs, found ${tabs}`);

		// 1. Tab from the focused ribbon tab lands on the first control of the active panel.
		const sel = await selectedTabIndex(page);
		await focusTab(page, sel);
		await page.keyboard.press('Tab');
		const afterTab = await focusState(page);
		const want = await firstPanelStop(page);
		check(want !== null, `${fmt}: no focusable control found in the ribbon panel`);
		check(afterTab.inPanel && !afterTab.isCollapse && afterTab.name === want,
			`${fmt}: Tab from the active tab went to ${JSON.stringify(afterTab)}, expected panel control ${JSON.stringify(want)}`);

		// 2. Shift+Tab from that control returns focus to the active tab.
		await page.keyboard.press('Shift+Tab');
		const back = await focusState(page);
		check(back.isTab && back.selected === true, `${fmt}: Shift+Tab from the panel control went to ${JSON.stringify(back)}, expected the active tab`);

		// 3. The Collapse button is still reachable by Tab, after the panel, and toggles the panel.
		await page.keyboard.press('Tab');
		let stops = 0;
		let st = await focusState(page);
		while (!st.isCollapse && stops < 80) {
			await page.keyboard.press('Tab');
			stops++;
			st = await focusState(page);
		}
		check(st.isCollapse && st.inPanel === false, `${fmt}: Collapse button not reached by Tab after the panel (stopped at ${JSON.stringify(st)})`);
		const panelHidden = () => page.evaluate(() => document.querySelector('#ox-p').hidden);
		const hiddenBefore = await panelHidden();
		await page.keyboard.press('Enter');
		check((await panelHidden()) !== hiddenBefore, `${fmt}: Enter on the Collapse button did not toggle the panel`);
		await page.keyboard.press('Enter');
		check((await panelHidden()) === hiddenBefore, `${fmt}: second Enter on the Collapse button did not restore the panel`);

		// 4. Arrow keys move between tabs (and select them); Enter and Space activate a focused tab.
		await focusTab(page, 0);
		await page.keyboard.press('ArrowRight');
		check((await selectedTabIndex(page)) === 1 && (await focusState(page)).isTab, `${fmt}: ArrowRight did not move to and select the next tab`);
		await page.keyboard.press('ArrowLeft');
		check((await selectedTabIndex(page)) === 0, `${fmt}: ArrowLeft did not return to the first tab`);
		await focusTab(page, tabs - 1);
		await page.keyboard.press('Enter');
		check((await selectedTabIndex(page)) === tabs - 1, `${fmt}: Enter did not activate the focused tab`);
		await focusTab(page, 0);
		await page.keyboard.press('Space');
		check((await selectedTabIndex(page)) === 0, `${fmt}: Space did not activate the focused tab`);

		await context.close();
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL ribbon tab focus:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok ribbon tab focus: Tab from a tab lands in the panel, Shift+Tab returns, Collapse reachable, arrows and Enter/Space on tabs (docx, xlsx, pptx)');
