// SPDX-License-Identifier: MIT
/**
 * Burst typing into a pptx title and a docx paragraph (#638).
 *
 * Catches: a measure-batch race where a stale reply (answering a superseded take) reaches wasm
 * and surfaces "expected N widths, got M" in place of the slide, wedging the editor.
 */
import { pathToFileURL, fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { startServer } from './server.mjs';
import { openDemo, TAGS } from './lib.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const TEXT = 'Nitro QA 1126 burst typing across many words and digits 0123456789';
const ERR = /expected \d+ widths, got \d+/;

async function target(page, fmt) {
	return page.evaluate((fmt) => {
		const sr = document.querySelector(fmt === 'pptx' ? 'nitro-pptx' : 'nitro-docx').shadowRoot;
		const nodes = [...sr.querySelectorAll(fmt === 'pptx' ? '.pptxv-text' : '.dve-print-line')];
		const n = fmt === 'pptx' ? nodes[0] : nodes.find((x) => (x.textContent || '').includes('This sample')) || nodes[3] || nodes[0];
		if (!n) return null;
		const r = n.getBoundingClientRect();
		return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
	}, fmt);
}

const shadowText = (page, fmt) =>
	page.evaluate((tag) => document.querySelector(tag).shadowRoot.textContent || '', TAGS[fmt]);

async function burst(page, base, fmt) {
	const errors = [];
	page.on('pageerror', (e) => errors.push(String(e.message || e)));
	page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
	await openDemo(page, base, fmt);
	const p = await target(page, fmt);
	if (!p) throw new Error(`${fmt}: no text target`);
	if (fmt === 'pptx') await page.mouse.dblclick(p.x, p.y);
	else await page.mouse.click(p.x, p.y);
	await page.waitForTimeout(350);
	await page.keyboard.type(TEXT); // no per-key delay
	// Observe across the settle window: the error text must never appear.
	const deadline = Date.now() + 2500;
	while (Date.now() < deadline) {
		const t = await shadowText(page, fmt);
		if (ERR.test(t)) throw new Error(`${fmt}: slide replaced by "${t.match(ERR)[0]}"`);
		await page.waitForTimeout(100);
	}
	const bad = errors.find((e) => ERR.test(e));
	if (bad) throw new Error(`${fmt}: ${bad}`);
	const t = await shadowText(page, fmt);
	// Wrapped lines are separate nodes, so compare with whitespace removed.
	if (!t.replace(/\s+/g, '').includes('bursttyping')) throw new Error(`${fmt}: typed text not on screen after burst`);
}

const server = await startServer();
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
let failed = 0;
try {
	for (const fmt of ['pptx', 'docx']) {
		const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
		const page = await ctx.newPage();
		try {
			await burst(page, server.url, fmt);
			console.log(`ok burst-typing ${fmt}`);
		} catch (e) {
			failed++;
			console.log(`FAIL burst-typing ${fmt}: ${String(e.message || e).split('\n')[0]}`);
		}
		await ctx.close();
	}
} finally {
	await browser.close();
	server.close();
}
process.exit(failed ? 1 : 0);
