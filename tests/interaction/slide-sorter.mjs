// SPDX-License-Identifier: MIT
/**
 * End-to-end Slide Sorter (#608) on the built pptx-full demo, Chromium and WebKit. Rides the
 * selection-parity job (scripts/ci/selection_parity.sh). No new workflow.
 *
 * Catches: View > Slide Sorter not showing every slide as a grid, or drag-reorder, Delete, Ctrl+D,
 * undo, double-click / Escape back to Normal, or save not keeping the sorter's new slide order.
 */
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const VIEWPORTS = [{ width: 1280, height: 800 }, { width: 1440, height: 900 }];

/** Slide texts in presentation order, from the saved package. */
function savedOrder(buf) {
	const z = zipEntries(buf);
	const text = (n) => z[n]().toString('utf8');
	const rels = Object.fromEntries([...text('ppt/_rels/presentation.xml.rels').matchAll(/<Relationship\b[^>]*>/g)].map((m) => [/Id="([^"]+)"/.exec(m[0])[1], /Target="([^"]+)"/.exec(m[0])[1]]));
	return [...text('ppt/presentation.xml').matchAll(/<p:sldId\b[^>]*r:id="([^"]+)"/g)].map((m) => {
		const xml = text('ppt/' + rels[m[1]].replace(/^\/?(ppt\/)?/, ''));
		return [...xml.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join(' ').trim();
	});
}
const saved = async (page) => savedOrder(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save()))));
const items = (page) => page.evaluate(() => [...document.querySelectorAll('.pl > button')].map((b) => ({ n: b.querySelector('.n').textContent, t: b.querySelector('.tt').textContent, cur: b.getAttribute('aria-current') === 'true', r: (({ x, y, width, height }) => ({ x, y, w: width, h: height }))(b.getBoundingClientRect()) })));
const view = (page) => page.evaluate(() => document.querySelector('.ox').dataset.view || 'normal');
const eq = (a, b) => JSON.stringify(a) === JSON.stringify(b);

async function until(page, fn, label) {
	const end = Date.now() + 12_000;
	let last;
	while (Date.now() < end) {
		last = await fn();
		if (last.ok) return last;
		await page.waitForTimeout(150);
	}
	throw new Error(`${label}: ${JSON.stringify(last)}`);
}
const orderIs = (page, want, label) => until(page, async () => { const s = await saved(page); return { ok: eq(s, want), s }; }, label);

async function run(page, base, shotDir, tag) {
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => document.querySelectorAll('.pl > button').length >= 3 && !!document.querySelector('nitro-pptx')?.document, null, { timeout: 60_000 });
	await page.waitForTimeout(500);
	const orig = await saved(page);
	const n = orig.length;

	// Open: View > Slide Sorter.
	await page.getByRole('tab', { name: 'View', exact: true }).click();
	await page.getByRole('button', { name: 'Slide Sorter', exact: true }).click();
	await until(page, async () => ({ ok: (await view(page)) === 'sorter' }), 'sorter did not open');
	let l = await items(page);
	if (l.length !== n) throw new Error(`grid shows ${l.length} of ${n} slides`);
	if (l.some((i) => !i.n || !i.t)) throw new Error('slide without number or title');
	if (l.filter((i) => i.cur).length !== 1) throw new Error('current slide not marked');
	const row = l.filter((i) => i.r.y === l[0].r.y).length;
	if (row < 2) throw new Error(`not a grid: ${row} per row`);
	if (l[0].r.w < 150) throw new Error(`thumbnails too small: ${l[0].r.w}px`);
	const body = await page.evaluate(() => document.querySelector('.pane').getBoundingClientRect().width / document.querySelector('.body').getBoundingClientRect().width);
	if (body < 0.95) throw new Error(`sorter does not fill the canvas (${body})`);
	await page.waitForFunction(() => document.querySelectorAll('.pl .th[data-live]').length >= 1, null, { timeout: 15_000 });
	await page.mouse.move(0, 0);
	await page.screenshot({ path: join(shotDir, `${tag}-sorter.png`) });

	// Reorder by drag: slide 1 after slide 3.
	const a = l[0].r, b = l[2].r;
	await page.evaluate(() => {
		window.__nxTraceOn = true;
		window.__nxTrace = [];
		const pl = document.querySelector('.pl');
		for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel', 'lostpointercapture', 'dragstart', 'click'])
			pl.addEventListener(type, (e) => { if (type !== 'pointermove' || window.__nxTrace.filter((x) => x.k === 'dom.pointermove').length < 3) window.__nxTrace.push({ k: 'dom.' + type, t: Math.round(performance.now()), tg: e.target && e.target.className, b: e.buttons }); }, true);
	});
	await page.mouse.move(a.x + a.w / 2, a.y + a.h / 2);
	await page.mouse.down();
	await page.mouse.move(b.x + b.w * 0.8, b.y + b.h / 2, { steps: 12 });
	await page.screenshot({ path: join(shotDir, `${tag}-sorter-drag.png`) });
	await page.mouse.up();
	const moved = [orig[1], orig[2], orig[0], ...orig.slice(3)];
	try {
		await orderIs(page, moved, 'drag did not reorder the package');
	} catch (e) {
		const tr = await page.evaluate(() => (window.__nxTrace || []).map((x) => { const { k, t, ...r } = x; return `${t} ${k} ${JSON.stringify(r)}`; }));
		throw new Error(`${e.message} trace=${tr.join(' | ')}`);
	}
	l = await items(page);
	if (!eq(l.map((i) => i.t).slice(0, 3), moved.slice(0, 3).map((_, k) => l[k].t)) || l[2].n !== '3' || !l[2].cur) throw new Error(`moved slide not followed: ${JSON.stringify(l.map((i) => i.cur))}`);

	// One undo step.
	await page.keyboard.press('Control+z');
	await orderIs(page, orig, 'undo did not restore the order');
	await page.keyboard.press('Control+y');
	await orderIs(page, moved, 'redo did not restore the reorder');

	// Duplicate (Ctrl+D) and undo.
	await page.locator('.pl > button').nth(1).click();
	await page.keyboard.press('Control+d');
	await until(page, async () => { const s = await saved(page); return { ok: s.length === n + 1 && s[1] === s[2], s }; }, 'Ctrl+D did not duplicate');
	await until(page, async () => ({ ok: (await items(page)).length === n + 1 }), 'grid did not show the duplicate');
	await page.keyboard.press('Control+z');
	await orderIs(page, moved, 'undo did not remove the duplicate');

	// Delete and undo.
	await page.locator('.pl > button').nth(0).click();
	await page.keyboard.press('Delete');
	await orderIs(page, moved.slice(1), 'Delete did not remove the slide');
	await until(page, async () => ({ ok: (await items(page)).length === n - 1 }), 'grid did not drop the slide');
	await page.keyboard.press('Control+z');
	await orderIs(page, moved, 'undo did not restore the deleted slide');
	await until(page, async () => ({ ok: (await items(page)).length === n }), 'grid did not restore the slide');

	// Arrow keys and Previous/Next move the selection.
	await page.locator('.pl > button').nth(0).click();
	await page.keyboard.press('ArrowRight');
	await until(page, async () => ({ ok: (await items(page))[1].cur }), 'ArrowRight did not move the selection');
	await page.getByRole('button', { name: 'Next slide', exact: true }).click();
	await until(page, async () => ({ ok: (await items(page))[2].cur }), 'Next did not move the selection');
	await page.getByRole('button', { name: 'Previous slide', exact: true }).click();
	await until(page, async () => ({ ok: (await items(page))[1].cur }), 'Previous did not move the selection');

	// Escape returns to Normal on the current slide.
	await page.keyboard.press('Escape');
	await until(page, async () => ({ ok: (await view(page)) === 'normal' }), 'Escape did not return to Normal');
	const pos = () => page.evaluate(() => document.querySelector('[data-pos]').textContent);
	await until(page, async () => ({ ok: /Slide 2 of/.test(await pos()), pos: await pos() }), 'Escape left Normal on the wrong slide');
	await page.waitForTimeout(400);
	const painted = await page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]'));
	if (!painted) throw new Error('Normal view has no slide after the sorter');

	// Double-click returns to Normal on that slide; the Normal button does too.
	await page.getByRole('button', { name: 'Slide Sorter', exact: true }).click();
	await until(page, async () => ({ ok: (await view(page)) === 'sorter' }), 'reopen sorter');
	await page.locator('.pl > button').nth(2).dblclick();
	await until(page, async () => ({ ok: (await view(page)) === 'normal' }), 'double-click did not return to Normal');
	await until(page, async () => ({ ok: /Slide 3 of/.test(await pos()), pos: await pos() }), 'double-click left Normal on the wrong slide');
	await page.getByRole('button', { name: 'Slide Sorter', exact: true }).click();
	await page.getByRole('button', { name: 'Normal', exact: true }).click();
	await until(page, async () => ({ ok: (await view(page)) === 'normal' }), 'Normal button did not return');

	// Save keeps the new order.
	const dl = page.waitForEvent('download', { timeout: 20_000 });
	await page.getByRole('button', { name: 'Save', exact: true }).first().click();
	const file = await (await dl).path();
	if (!eq(savedOrder(readFileSync(file)), moved)) throw new Error('download lost the sorter order');
}

export async function runSlideSorter(names, shotDir) {
	const site = join(HERE, 'out/pages-demo-sorter');
	assemble(site);
	const server = await startBuilt(site);
	const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
	const rows = [];
	try {
		for (const name of names) {
			const browser = await pw[name].launch();
			try {
				for (const vp of VIEWPORTS) {
					const tag = `${name}-${vp.width}x${vp.height}`;
					const ctx = await browser.newContext({ viewport: vp, acceptDownloads: true });
					const page = await ctx.newPage();
					let msg = null;
					try {
						mkdirSync(shotDir, { recursive: true });
						await run(page, server.url, shotDir, tag);
					} catch (e) {
						msg = String(e.message || e).split('\n').slice(0, process.env.SORTER_DEBUG ? 6 : 1).join(' | ');
						await page.screenshot({ path: join(shotDir, `${tag}-fail.png`) }).catch((se) => console.error('fail shot', se.message));
					}
					rows.push({ case: tag, ok: !msg, detail: msg || '' });
					console.log(`${msg ? 'FAIL' : 'ok'} slide-sorter ${tag}${msg ? ': ' + msg : ''}`);
					await ctx.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	return { ok: !bad.length, summary: `slide sorter: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('') };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const names = (process.env.SORTER_BROWSERS || 'chromium,webkit').split(',').map((s) => s.trim()).filter(Boolean);
	const res = await runSlideSorter(names, process.env.SORTER_SHOTS || join(HERE, 'out/slide-sorter'));
	mkdirSync(join(HERE, 'out'), { recursive: true });
	writeFileSync(join(HERE, 'out/slide-sorter-summary.txt'), res.summary + '\n');
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
