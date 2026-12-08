// SPDX-License-Identifier: MIT
/**
 * Docx Navigation pane e2e (#607): open/close, click-to-jump, keyboard nav,
 * live updates, empty state, Ctrl+F focus.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const require = createRequire(join(dirname(fileURLToPath(import.meta.url)), '../../parity/visual/package.json'));
const { chromium } = require('playwright');

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const MIME = {
	'.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript',
	'.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json',
	'.svg': 'image/svg+xml', '.png': 'image/png',
	'.docx': 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
};
const SHOTS = process.env.DOCX_NAV_SHOTS || join(HERE, 'out/docx-nav-shots');
const VIEWPORTS = [{ width: 1280, height: 800 }, { width: 1440, height: 900 }];

function assemble(dir) {
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(dir, { recursive: true });
	cpSync(join(ROOT, 'demo'), dir, { recursive: true });
	rmSync(join(dir, 'nitro-xml'), { recursive: true, force: true });
	mkdirSync(join(dir, 'fixtures'), { recursive: true });
	for (const f of ['poi-form_footnotes.docx', 'python-docx-sct-first-page-hdrftr.docx']) {
		cpSync(join(ROOT, 'fixtures/real/docx', f), join(dir, 'fixtures', f));
	}
	const loader = join(dir, 'nitro-xml/loader');
	cpSync(join(ROOT, 'packages/nitro-xml/loader'), loader, {
		recursive: true,
		filter: (src) => !src.split(/[/\\]/).includes('test'),
	});
	const pkg = join(ROOT, 'packages/nitro-xml/pkg');
	if (!statSync(join(pkg, 'nitro_xml_wasm_bg.wasm'), { throwIfNoEntry: false })) {
		throw new Error('docx-nav: missing wasm pkg; run scripts/build-wasm.sh');
	}
	cpSync(pkg, join(dir, 'nitro-xml/pkg'), { recursive: true });
}

function startBuilt(demoDir) {
	return new Promise((resolve) => {
		const s = createServer((req, rsp) => {
			const pathname = decodeURIComponent(new URL(req.url, 'http://x').pathname);
			const rel = pathname.replace(/^\/demo\/?/, '');
			const f = normalize(join(demoDir, rel));
			if (!f.startsWith(demoDir)) { rsp.writeHead(404).end(); return; }
			try {
				if (!statSync(f).isFile()) throw new Error('404');
				rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
				createReadStream(f).pipe(rsp);
			} catch { rsp.writeHead(404).end(); }
		});
		s.listen(0, '127.0.0.1', () => resolve({ server: s, base: `http://127.0.0.1:${s.address().port}/demo` }));
	});
}

async function openDocxFull(page, base) {
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const el = document.querySelector('nitro-docx');
		const sr = el && el.shadowRoot;
		return !!(sr && sr.querySelector('.dve-print-line'));
	}, { timeout: 60_000 });
	await page.waitForTimeout(500);
}

/** Replace the open document with a repo fixture (served from the assembled demo dir). */
async function loadFixture(page, name) {
	await page.evaluate(async (n) => {
		const el = document.querySelector('nitro-docx');
		const buf = await (await fetch(`./fixtures/${n}`)).arrayBuffer();
		await el.loadBuffer(buf, n);
	}, name);
	await page.waitForFunction(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		return !!sr.querySelector('.dve-print-line');
	}, null, { timeout: 30_000 });
	await page.waitForTimeout(500);
}

/** Click the View tab, then the Navigation button. */
async function clickNavButton(page) {
	await page.click('button[role=tab][data-t=View]');
	await page.waitForTimeout(100);
	await page.click('button.rb[aria-label="Show or hide the Navigation pane"]');
}

async function clickButton(page, label) {
	await page.click(`button[aria-label="${label}"]`);
}

let pass = 0, fail = 0;
function ok(label) { pass++; console.log(`  ✔ ${label}`); }
function ko(label, err) { fail++; console.error(`  ✘ ${label}:`, err?.message || err); }

async function test(label, fn) {
	try { await fn(); ok(label); }
	catch (e) { ko(label, e); }
}

async function run() {
	mkdirSync(SHOTS, { recursive: true });

	const tmpDir = join(ROOT, '.tmp-docx-nav-test');
	assemble(tmpDir);
	const { server, base } = await startBuilt(tmpDir);

	const browser = await chromium.launch({ headless: true, args: ['--no-sandbox'] });
	const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });

	try {
		console.log('▶ docx Navigation pane (#607)');

		// ---- open / close via View > Navigation ----
		await test('opens nav pane via View > Navigation button', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			if (!navBtn) throw new Error('Navigation button not found in View ribbon');
			await navBtn.click();
			await page.waitForTimeout(300);
			const navPaneVisible = await page.evaluate(() => {
				const pane = document.querySelector('.nav-pane');
				return pane && !pane.hidden;
			});
			if (!navPaneVisible) throw new Error('nav-pane should be visible after click');
			await page.close();
		});

		await test('closes nav pane on second click', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			// First open
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			await page.click('button.rb[aria-label="Show or hide the Navigation pane"]');
			await page.waitForTimeout(300);
			// Second click — re-query after tab re-render
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			await page.click('button.rb[aria-label="Show or hide the Navigation pane"]');
			await page.waitForTimeout(200);
			const navPaneVisible = await page.evaluate(() => {
				const pane = document.querySelector('.nav-pane');
				return pane && !pane.hidden;
			});
			if (navPaneVisible) throw new Error('nav-pane should be hidden after second click');
			await page.close();
		});

		await test('Navigation button has aria-pressed=true when pane is open', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			await navBtn.click();
			await page.waitForTimeout(400);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const pressed = await page.$eval('button.rb[aria-label="Show or hide the Navigation pane"]', (b) => b.getAttribute('aria-pressed'));
			if (pressed !== 'true') throw new Error(`Expected aria-pressed=true, got ${pressed}`);
			await page.close();
		});

		// ---- Headings tab: list of headings ----
		await test('Headings tab lists headings from the sample docx', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			await navBtn.click();
			// Wait for heading items or empty state to render (async import + WASM call)
			await page.waitForSelector('.nav-h-item, .nav-empty', { timeout: 8000 });
			const headingCount = await page.evaluate(() => document.querySelectorAll('.nav-h-item').length);
			if (headingCount < 1) throw new Error(`Expected at least 1 heading, got ${headingCount}`);
			await page.close();
		});

		await test('clicking a heading scrolls the document', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			await navBtn.click();
			await page.waitForSelector('.nav-h-item, .nav-empty', { timeout: 8000 });
			const items = await page.$$('.nav-h-item');
			if (items.length < 2) throw new Error('Need >= 2 headings');
			const bid = await items[items.length - 1].getAttribute('data-bid');
			await items[items.length - 1].click();
			// The target block's top lands near the top of the document view.
			await page.waitForFunction((id) => {
				const el = document.querySelector('nitro-docx');
				const b = el._r.querySelector(`[data-bid="${id}"]`);
				if (!b) return false;
				return Math.abs(b.getBoundingClientRect().top - el._r.getBoundingClientRect().top - 24) < 40
					|| el._r.scrollTop + el._r.clientHeight >= el._r.scrollHeight - 1;
			}, bid, { timeout: 3000 });
			// Heading item should get aria-current
			const hasCurrentHeading = await page.evaluate(() =>
				!!document.querySelector('.nav-h-item[aria-current="true"]'),
			);
			if (!hasCurrentHeading) throw new Error('Expected a heading to get aria-current=true after click');
			await page.close();
		});

		await test('Enter key on heading item triggers scroll', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			await navBtn.click();
			await page.waitForSelector('.nav-h-item, .nav-empty', { timeout: 8000 });
			const firstItem = await page.$('.nav-h-item');
			if (!firstItem) throw new Error('No heading items');
			await firstItem.focus();
			await page.keyboard.press('Enter');
			await page.waitForTimeout(200);
			const hasCurrentHeading = await page.evaluate(() =>
				!!document.querySelector('.nav-h-item[aria-current="true"]'),
			);
			if (!hasCurrentHeading) throw new Error('Expected aria-current after Enter');
			await page.close();
		});

		// ---- Pages tab ----
		await test('Pages tab shows page list', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			await navBtn.click();
			await page.waitForTimeout(500);
			// Switch to Pages tab
			const pagesTabs = await page.$$('[role=tab].nav-tab');
			if (pagesTabs.length < 2) throw new Error('Not enough nav tabs');
			await pagesTabs[1].click();
			await page.waitForTimeout(300);
			const pageCount = await page.evaluate(() => document.querySelectorAll('.nav-pg-item').length);
			if (pageCount < 1) throw new Error(`Expected at least 1 page item, got ${pageCount}`);
			await page.close();
		});

		await test('clicking a page item navigates to that page', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await loadFixture(page, 'python-docx-sct-first-page-hdrftr.docx');
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			await navBtn.click();
			await page.waitForTimeout(500);
			const pagesTabs = await page.$$('[role=tab].nav-tab');
			await pagesTabs[1].click();
			await page.waitForTimeout(300);
			// Layout settles after load; the list follows the page tabs as they appear.
			await page.waitForFunction(() => document.querySelectorAll('.nav-pg-item').length >= 2, null, { timeout: 10_000 });
			const pgItems = await page.$$('.nav-pg-item');
			await pgItems[pgItems.length - 1].click();
			await page.waitForFunction((n) => {
				const items = document.querySelectorAll('.nav-pg-item');
				return items[n - 1] && items[n - 1].getAttribute('aria-current') === 'true';
			}, pgItems.length, { timeout: 5000 });
			await page.close();
		});

		// ---- Results tab / Ctrl+F ----
		await test('Ctrl+F opens nav pane on Results tab with focused input', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.keyboard.press('Control+f');
			await page.waitForTimeout(500);
			const navVisible = await page.evaluate(() => {
				const pane = document.querySelector('.nav-pane');
				return pane && !pane.hidden;
			});
			if (!navVisible) throw new Error('nav-pane should open on Ctrl+F');
			// Results panel should be visible
			const resultsVisible = await page.evaluate(() => {
				const panels = document.querySelectorAll('.nav-panel');
				return panels.length >= 3 && !panels[2].hidden;
			});
			if (!resultsVisible) throw new Error('Results panel should be visible after Ctrl+F');
			await page.waitForFunction(() => document.activeElement === document.querySelector('.nav-srch input'), null, { timeout: 2000 });
			await page.close();
		});

		await test('Results tab search input is present and accepts text', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.keyboard.press('Control+f');
			await page.waitForTimeout(500);
			const input = await page.$('.nav-srch input');
			if (!input) throw new Error('Search input not found in Results panel');
			await input.fill('Nitro');
			await page.waitForFunction(() => {
				const st = document.querySelector('.nav-srch-st');
				return st && st.textContent.trim() !== '';
			}, null, { timeout: 5000 });
			await page.waitForSelector('.nav-res-item mark', { timeout: 5000 });
			const hits = await page.$$eval('.nav-res-item', (els) => els.map((e) => e.textContent));
			if (!hits.length || !hits.every((t) => /nitro/i.test(t))) throw new Error(`results list should show Nitro hits: ${JSON.stringify(hits)}`);
			await page.close();
		});

		await test('arrow keys navigate between nav tabs', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await page.click('button[role=tab][data-t=View]');
			await page.waitForTimeout(100);
			const navBtn = await page.$('button.rb[aria-label="Show or hide the Navigation pane"]');
			await navBtn.click();
			await page.waitForTimeout(500);
			// Focus first nav tab and press ArrowRight
			const firstNavTab = await page.$('[role=tab].nav-tab');
			if (!firstNavTab) throw new Error('No nav tabs found');
			await firstNavTab.focus();
			await page.keyboard.press('ArrowRight');
			await page.waitForTimeout(100);
			const selectedTab = await page.evaluate(() => {
				const tabs = document.querySelectorAll('[role=tab].nav-tab');
				for (const t of tabs) if (t.getAttribute('aria-selected') === 'true') return t.textContent;
				return null;
			});
			if (selectedTab !== 'Pages') throw new Error(`Expected Pages tab selected, got ${selectedTab}`);
			await page.close();
		});

		// ---- list follows edits and undo ----
		await test('Headings list updates after typing and undo', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await clickNavButton(page);
			await page.waitForSelector('.nav-h-item', { timeout: 8000 });
			const first = async () => page.$eval('.nav-h-item', (b) => b.textContent);
			const before = await first();
			// Click into the first heading in the document, go to line start, type.
			const bid = await page.$eval('.nav-h-item', (b) => b.dataset.bid);
			// Locators re-resolve after the document repaints; element handles would go stale.
			await page.locator(`[data-bid="${bid}"] .dve-print-line`).first().click();
			await page.keyboard.press('Home');
			await page.keyboard.type('ZZ');
			// Keys are applied one at a time by the engine: wait for both, not for the first change.
			await page.waitForFunction((t) => document.querySelector('.nav-h-item').textContent.includes('ZZ'), before, { timeout: 10_000 });
			if (!(await first()).includes('ZZ')) throw new Error(`Heading text should include typed ZZ, got ${await first()}`);
			await page.keyboard.press('Control+z');
			await page.waitForFunction((t) => document.querySelector('.nav-h-item').textContent === t, before, { timeout: 5000 });
			await page.close();
		});

		// ---- empty state: a real document with no heading styles ----
		await test('empty state shows message when document has no headings', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			await loadFixture(page, 'python-docx-sct-first-page-hdrftr.docx');
			await clickNavButton(page);
			await page.waitForSelector('.nav-h-item, .nav-empty', { timeout: 8000 });
			if (await page.$('.nav-h-item')) throw new Error('Fixture should have no headings');
			if (!(await page.$('.nav-empty'))) throw new Error('Expected .nav-empty element when no headings');
			await page.close();
		});

		// ---- Font and Paragraph stay at two rows (Home tab) ----
		await test('Font and Paragraph groups stay <= 2 rows', async () => {
			const page = await ctx.newPage();
			await openDocxFull(page, base);
			const rows = await page.evaluate(() => {
				const sr = document.querySelector('nitro-docx').shadowRoot;
				const root = document.querySelector('.nav-pane')?.getRootNode() || document;
				const out = {};
				for (const name of ['Font', 'Paragraph']) {
					const g = document.querySelector(`.rg[aria-label="${name}"]`) || sr.querySelector(`.rg[aria-label="${name}"]`);
					if (g) out[name] = g.querySelectorAll('.col2 .r1').length;
				}
				return out;
			});
			if (!rows.Font || !rows.Paragraph) throw new Error(`Font/Paragraph groups not found: ${JSON.stringify(rows)}`);
			for (const [g, n] of Object.entries(rows)) if (n > 2) throw new Error(`${g} group has ${n} rows`);
			await page.close();
		});

		// ---- screenshots for the PR at both required viewports ----
		for (const vp of VIEWPORTS) {
			const c = await browser.newContext({ viewport: vp });
			const page = await c.newPage();
			await openDocxFull(page, base);
			await page.screenshot({ path: join(SHOTS, `before-${vp.width}x${vp.height}.png`) });
			await clickNavButton(page);
			await page.waitForSelector('.nav-h-item', { timeout: 8000 });
			await page.screenshot({ path: join(SHOTS, `headings-${vp.width}x${vp.height}.png`) });
			await page.click('[role=tab].nav-tab:nth-child(2)');
			await page.waitForSelector('.nav-pg-item');
			await page.screenshot({ path: join(SHOTS, `pages-${vp.width}x${vp.height}.png`) });
			await page.keyboard.press('Control+f');
			await page.waitForFunction(() => document.activeElement === document.querySelector('.nav-srch input'));
			await page.fill('.nav-srch input', 'Nitro');
			await page.waitForSelector('.nav-res-item', { timeout: 8000 });
			await page.screenshot({ path: join(SHOTS, `results-${vp.width}x${vp.height}.png`) });
			await c.close();
			ok(`screenshots ${vp.width}x${vp.height}`);
		}

	} finally {
		await browser.close();
		server.close();
		rmSync(tmpDir, { recursive: true, force: true });
	}

	console.log(`\n  ${pass} passed, ${fail} failed`);
	if (fail > 0) process.exit(1);
}

run().catch((e) => { console.error(e); process.exit(1); });
