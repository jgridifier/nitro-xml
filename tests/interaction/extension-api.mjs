// SPDX-License-Identifier: MIT
/**
 * Extension API v1 (docs/extension-api.md) on the plain element, Chromium. Run:
 *   node tests/interaction/extension-api.mjs   (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg)
 *
 * Catches: a registered ribbon button that never reaches the page or whose click, shortcut or event detail is lost;
 * a context-menu row shown (or hidden) against its `when` predicate; a pane that does not render into its container
 * or leaves its space reserved after Close; `executeCommand('home.bold')` not changing what `queryCommandState` reports;
 * disabled built-ins still running; invalid registrations resolving instead of rejecting with a code.
 * Every wait is on state: a synchronous page predicate polled by `until` (never an async waitForFunction).
 */
import { pathToFileURL, fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => r())));
/** Poll `fn` (one frame apart) until it returns something truthy or `ms` pass. */
const until = async (page, fn, ms = 10_000) => {
	const end = Date.now() + ms;
	let v;
	do {
		v = await fn();
		if (v) return v;
		await frame(page);
	} while (Date.now() < end);
	return v;
};

async function open(browser, base, fmt) {
	const page = await (await browser.newContext({ viewport: { width: 1280, height: 800 } })).newPage();
	await page.goto(`${base}/host-api/extension-api.html?f=${fmt}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	// `window.ready` is the load promise the page set after registering; wait for it to exist, then for the shell state.
	await page.waitForFunction(() => !!window.ready, null, { timeout: 60_000 });
	await page.evaluate(() => window.ready);
	await page.waitForFunction(
		() => {
			const el = window.el;
			const sr = el.shadowRoot;
			return !!(el.document && el._ext && el._ext.off && el._ch && el._ch.querySelector('[data-ext]') && sr.querySelector('.xg-c, .dve-print-line, [aria-roledescription=slide]'));
		},
		null,
		{ timeout: 60_000 },
	);
	return page;
}

/** Centre of the cell at 0-based column `col`, row `row`, from the column and row headers. */
const cellPoint = (page, col, row) =>
	call(page, (el, a) => {
		const hs = (s, k) => [...el.shadowRoot.querySelectorAll(s)].find((h) => Number(h.dataset.index) === k).getBoundingClientRect();
		const c = hs('.xg-hdr-col .xg-hd', a.col);
		const r = hs('.xg-hdr-row .xg-hd', a.row);
		return { x: c.x + c.width / 2, y: r.y + r.height / 2 };
	}, { col, row });
const gridFocused = (page) => call(page, (el) => !!el.shadowRoot.activeElement && el.shadowRoot.activeElement.classList.contains('nxp'));
const sent = (page) => page.evaluate(() => window.sent.slice());
const events = (page, type) => page.evaluate((t) => window.events.filter((e) => e.type === t).map((e) => e.detail), type);
const call = (page, src, arg) => page.evaluate(([s, a]) => new Function('el', 'a', `return (${s})(el, a)`)(window.el, a), [src.toString(), arg]);
const reject = (page, src) =>
	page.evaluate(
		(s) => new Function('el', `return (${s})(el)`)(window.el).then(() => 'resolved', (e) => ({ code: e.code, message: e.message })),
		src.toString(),
	);

export async function run() {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const browser = await pw.chromium.launch();
	const failures = [];
	const check = (ok, msg) => ok || failures.push(msg);
	try {
		// ---------------------------------------------------------------- xlsx: ribbon, shortcut, menu, pane, events
		let page = await open(browser, server.url, 'xlsx');
		const btn = page.locator('nitro-xlsx').locator('[data-ext="acme.send-review"]');
		await until(page, () => btn.evaluate((b) => !!b.closest('.ribbon-group')));
		const info = await btn.evaluate((b) => ({ title: b.title, svg: !!b.querySelector('svg'), label: b.textContent, group: b.closest('.ribbon-group')?.dataset.label, disabled: b.disabled }));
		check(info.label === 'Send to review' && info.svg && info.title.includes('review queue') && info.title.includes('Mod+Alt+R') && info.group === 'Actions' && !info.disabled, `ribbon button: ${JSON.stringify(info)}`);
		await btn.click();
		check(await until(page, async () => (await sent(page)).length === 1), 'clicking the ribbon button did not run onClick once');
		const done = await events(page, 'nitro-commandexecuted');
		check(done.some((d) => d.id === 'acme.send-review' && d.custom === true && d.ok === true && d.format === 'xlsx'), `nitro-commandexecuted detail: ${JSON.stringify(done)}`);

		const a1 = await cellPoint(page, 0, 0);
		await page.mouse.click(a1.x, a1.y);
		check(await until(page, () => gridFocused(page)), 'the grid never took focus');
		await page.keyboard.press('Control+Alt+r');
		check(await until(page, async () => (await sent(page)).length === 2), 'Mod+Alt+R did not run the command');

		// selection events: one per settled change, with the range
		await page.keyboard.press('Shift+ArrowRight');
		await page.keyboard.press('Shift+ArrowDown');
		check(await until(page, async () => (await events(page, 'nitro-selectionchange')).some((d) => d.format === 'xlsx' && d.ranges.length === 1 && d.ranges[0].includes(':') && d.collapsed === false)), `no selectionchange for a two-by-two range: ${JSON.stringify(await events(page, 'nitro-selectionchange'))}`);

		// context item: absent on a single cell, present on a range
		const menuRows = () => call(page, (el) => [...el.shadowRoot.querySelectorAll('.nx-cx [role=menuitem]')].map((b) => b.dataset.id || b.textContent));
		const c4 = await cellPoint(page, 2, 3);
		await page.mouse.click(c4.x, c4.y);
		await page.mouse.click(c4.x, c4.y, { button: 'right' });
		let rows = await until(page, async () => { const r = await menuRows(); return r.length ? r : null; });
		check(rows && !rows.includes('acme.copy-as-quote'), `context item shown for a single cell: ${rows}`);
		await page.keyboard.press('Escape');
		await until(page, async () => !(await menuRows()).length);
		await page.mouse.click(c4.x, c4.y);
		check(await until(page, () => gridFocused(page)), 'focus did not return to the grid after the menu closed');
		await page.keyboard.press('Shift+ArrowRight');
		await page.keyboard.press('Shift+ArrowDown');
		const d5 = await cellPoint(page, 3, 4);
		await until(page, async () => (await events(page, 'nitro-selectionchange')).some((d) => d.range === 'C4:D5'));
		await page.mouse.click(d5.x, d5.y, { button: 'right' });
		rows = await until(page, async () => { const r = await menuRows(); return r.length ? r : null; });
		check(rows && rows.includes('acme.copy-as-quote'), `context item missing for a range: ${rows}`);
		await call(page, (el) => el.shadowRoot.querySelector('.nx-cx [data-id="acme.copy-as-quote"]')?.click());
		check(await until(page, async () => (await sent(page)).some((s) => /^quote:[A-Z]+\d+:[A-Z]+\d+$/.test(s))), `context item onClick ctx: ${JSON.stringify(await sent(page))}`);

		// pane: renders into its container, reserves space, closes
		await call(page, (el) => window.headings.open());
		const pane = await until(page, () => call(page, (el) => { const p = el.shadowRoot.querySelector('.xp[data-pane="acme.headings"]'); return p && p.querySelectorAll('li').length ? { title: p.querySelector('strong').textContent, items: p.querySelectorAll('li').length, clear: (el.shadowRoot.querySelector('[data-testid=scrollbar-vertical]') || el._v).getBoundingClientRect().right <= p.getBoundingClientRect().left + 1, label: p.getAttribute('aria-label') } : null; }));
		check(pane && pane.title === 'Headings' && pane.items >= 1 && pane.clear && pane.label === 'Headings', `pane: ${JSON.stringify(pane)}`);
		check((await events(page, 'nitro-pane')).some((d) => d.id === 'acme.headings' && d.open === true), 'no nitro-pane open event');
		await page.locator('nitro-xlsx').locator('.xp-x').click();
		check(await until(page, () => call(page, (el) => !el.shadowRoot.querySelector('.xp') && el._v.getBoundingClientRect().right > el.getBoundingClientRect().right - 20)), 'closing the pane left it or its reserved space behind');
		check((await events(page, 'nitro-pane')).some((d) => d.id === 'acme.headings' && d.open === false), 'no nitro-pane close event');

		// configureCommands: a disabled built-in is refused everywhere
		await call(page, (el) => el.configureCommands({ disable: ['home.bold'], hide: ['home.italic'] }));
		check(await until(page, () => call(page, (el) => el._ch.querySelector('[data-g="home.bold"]')?.disabled === true && !el._ch.querySelector('[data-g="home.italic"]'))), 'disable/hide did not reach the ribbon');
		check((await call(page, (el) => el.queryCommandState('home.bold'))).enabled === false, 'queryCommandState ignores configureCommands');
		check((await reject(page, (el) => el.executeCommand('home.bold'))).code === 'disabled', 'executeCommand ran a disabled command');

		// invalid registrations reject with a code and a message that names the problem
		const bads = {
			'bare id': [(el) => el.registerCommand({ id: 'bold', label: 'x', onClick() {} }), 'bad_extension', /namespaced/],
			'built-in prefix': [(el) => el.registerCommand({ id: 'home.mine', label: 'x', onClick() {} }), 'duplicate_id', /built-in namespace/],
			'duplicate id': [(el) => el.registerCommand({ id: 'acme.send-review', label: 'x', onClick() {} }), 'duplicate_id', /already registered/],
			'no handler': [(el) => el.registerCommand({ id: 'acme.nohandler', label: 'x' }), 'bad_extension', /onClick/],
			'shortcut clash': [(el) => el.registerCommand({ id: 'acme.clash', label: 'x', shortcut: 'Mod+B', onClick() {} }), 'shortcut_conflict', /home\.bold/],
			'bare key shortcut': [(el) => el.registerCommand({ id: 'acme.k', label: 'x', shortcut: 'K', onClick() {} }), 'bad_extension', /Mod/],
			'unknown tab': [(el) => el.registerCommand({ id: 'acme.t', label: 'x', tab: 'insert', onClick() {} }), 'bad_tab', /home/],
			'script icon': [(el) => el.registerCommand({ id: 'acme.i', label: 'x', icon: '<img src=x>', onClick() {} }), 'bad_icon', /SVG/],
			'unknown built-in': [(el) => el.executeCommand('home.bolt'), 'unknown_command', /home\.bold/],
			'built-in args': [(el) => el.executeCommand('home.italic', { a: 1 }), 'bad_argument', /no arguments/],
			'unknown pane': [(el) => el.openPane('acme.nope'), 'unknown_pane', /acme\.headings/],
			'bad area': [(el) => el.registerContextItem({ id: 'acme.a', label: 'x', area: 'table', onClick() {} }), 'bad_extension', /area/],
		};
		for (const [name, [fn, code, re]] of Object.entries(bads)) {
			const r = await reject(page, fn);
			check(r !== 'resolved' && r.code === code && re.test(r.message), `invalid registration "${name}": ${JSON.stringify(r)}`);
		}
		check((await call(page, (el) => el.extensionApiVersion)) === 1, 'extensionApiVersion is not 1');
		await page.context().close();

		// ---------------------------------------------------------------- docx: executeCommand + queryCommandState
		page = await open(browser, server.url, 'docx');
		await page.locator('nitro-docx').locator('.dom').first().dblclick({ position: { x: 150, y: 60 } });
		check(await until(page, () => call(page, (el) => !!el._nxSel)), 'could not select a word in the docx');
		const bold = () => call(page, (el) => el.queryCommandState('home.bold'));
		const before = await bold();
		check(before.available && before.enabled && before.pressed === false, `bold state before: ${JSON.stringify(before)}`);
		const res = await call(page, (el) => el.executeCommand('home.bold'));
		check(res.ok === true && res.id === 'home.bold', `executeCommand result: ${JSON.stringify(res)}`);
		check(await until(page, async () => (await bold()).pressed === true), 'queryCommandState did not report bold after executeCommand');
		await call(page, (el) => el.executeCommand('home.bold'));
		check(await until(page, async () => (await bold()).pressed === false), 'a second executeCommand did not toggle bold off');
		const done2 = await events(page, 'nitro-commandexecuted');
		check(done2.filter((d) => d.id === 'home.bold' && d.custom === false && d.format === 'docx').length >= 2, `commandexecuted for built-ins: ${JSON.stringify(done2)}`);
		check(await until(page, async () => (await events(page, 'nitro-edit')).some((d) => d.format === 'docx' && d.kind === 'paragraph-range' && d.cause === 'edit')), `executeCommand('home.bold') emitted no nitro-edit: ${JSON.stringify(await events(page, 'nitro-edit'))}`);
		check((await events(page, 'nitro-change')).some((d) => d.dirty === true), 'executeCommand did not flip dirty');

		// docx has no menu of its own: a host row appears only while its predicate holds
		const dom = page.locator('nitro-docx').locator('.dom').first();
		await dom.click({ button: 'right', position: { x: 150, y: 60 } });
		const rows2 = await until(page, () => call(page, (el) => { const m = [...el.shadowRoot.querySelectorAll('.nx-cx [role=menuitem]')].map((b) => b.dataset.id); return m.length ? m : null; }));
		check(rows2 && rows2.includes('acme.copy-as-quote'), `docx host menu with a selection: ${rows2}`);
		await page.keyboard.press('Escape');
		await page.context().close();
	} finally {
		await browser.close();
		server.close();
	}
	return failures;
}

const failures = await run();
if (failures.length) {
	console.error('extension-api: FAIL\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('extension-api: PASS');
