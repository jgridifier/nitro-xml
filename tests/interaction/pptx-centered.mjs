// SPDX-License-Identifier: MIT
/**
 * The pptx Normal view centres the slide on the desk like PowerPoint: equal gaps left/right and
 * top/bottom, at least 24px of margin at fit zoom, the sldSz aspect ratio (16:9 and 4:3), with the
 * slide rail on and off, in the full and embedded demos. Above fit the desk scrolls and every
 * slide edge is reachable. Pointer coordinates still land on the right shape after the move.
 *
 * Catches: the slide painted flush at the top-left of the viewport (white on white, no margin),
 * a hard-coded 16:9 fit, and hit-testing drifting by the centring offset.
 */
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const require = createRequire(join(ROOT, 'parity/visual/package.json'));
const { chromium } = require('playwright');

const MARGIN = 24;
const TOL = 2;
const failures = [];
const check = (ok, msg) => {
	console.log(`  ${ok ? 'PASS' : 'FAIL'}: ${msg}`);
	if (!ok) failures.push(msg);
};

const GEOM = () => {
	const el = document.querySelector('nitro-pptx');
	const sr = el.shadowRoot;
	const stage = sr.querySelector('.dom [aria-roledescription=slide]');
	const v = el._v.getBoundingClientRect();
	const s = stage.getBoundingClientRect();
	const dom = sr.querySelector('.dom');
	return {
		left: s.left - v.left, right: v.right - s.right, top: s.top - v.top, bottom: v.bottom - s.bottom,
		w: s.width, h: s.height, layoutW: parseFloat(stage.style.width), layoutH: parseFloat(stage.style.height),
		sw: dom.scrollWidth, cw: dom.clientWidth, sh: dom.scrollHeight, ch: dom.clientHeight,
	};
};

async function open(browser, base, mode, size, deck) {
	const page = await (await browser.newContext({ viewport: { width: size[0], height: size[1] } })).newPage();
	await page.goto(`${base}/pptx-${mode}.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	const painted = () => page.waitForFunction(() => {
		const s = document.querySelector('nitro-pptx')?.shadowRoot?.querySelector('.dom [aria-roledescription=slide]');
		return !!s && s.children.length > 0;
	}, null, { timeout: 60_000 });
	await painted();
	if (deck === '4x3') {
		// The demo's own file input comes first; the element's empty-state drop zone has a second one while it is mounted.
		await page.locator('input[type=file]').first().setInputFiles(join(ROOT, 'demo/samples/4x3.pptx'));
		await page.waitForFunction(() => {
			const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom [aria-roledescription=slide]');
			return parseFloat(s.style.width) === 960;
		}, null, { timeout: 30_000 });
	}
	await settle(page);
	return page;
}

/** Wait until the slide box stops moving (fit, rail and toolbar layout all land asynchronously). */
async function settle(page) {
	let prev = '';
	for (let i = 0; i < 40; i++) {
		await page.waitForTimeout(250);
		const g = JSON.stringify(await page.evaluate(GEOM));
		if (g === prev) return;
		prev = g;
	}
	throw new Error('pptx-centered: slide geometry never settled');
}

/** Poll until the slide is centred (the repaint after a resize or rail toggle is asynchronous), then return the box. */
async function centred(page) {
	let g;
	for (let i = 0; i < 60; i++) {
		g = await page.evaluate(GEOM);
		if (Math.abs(g.left - g.right) <= TOL && Math.abs(g.top - g.bottom) <= TOL) return g;
		await page.waitForTimeout(250);
	}
	return g;
}

async function toggleRail(page) {
	await page.locator('[data-testid="ribbon-tab-view"]').click();
	await page.locator('[data-testid="ribbon-command-slide-pane"]').click();
	await page.locator('[data-testid="ribbon-tab-home"]').click();
	await settle(page);
}

function assertCentred(tag, g, aspect) {
	check(Math.abs(g.left - g.right) <= TOL, `${tag}: left gap ${g.left.toFixed(1)} ~ right gap ${g.right.toFixed(1)}`);
	check(Math.abs(g.top - g.bottom) <= TOL, `${tag}: top gap ${g.top.toFixed(1)} ~ bottom gap ${g.bottom.toFixed(1)}`);
	check(Math.min(g.left, g.right, g.top, g.bottom) >= MARGIN - 0.5, `${tag}: margin >= ${MARGIN}px (min ${Math.min(g.left, g.right, g.top, g.bottom).toFixed(1)})`);
	check(Math.abs(g.w / g.h - aspect) < 0.01, `${tag}: aspect ${(g.w / g.h).toFixed(3)} ~ ${aspect.toFixed(3)}`);
}

const { url, close } = await startServer();
const browser = await chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.HOST_API_CHROME || undefined });
try {
	for (const size of [[1280, 800], [1440, 900]]) {
		for (const deck of ['16x9', '4x3']) {
			const aspect = deck === '16x9' ? 16 / 9 : 4 / 3;
			// The 4:3 sample has one slide, so the rail stays hidden for it by design.
			const rails = deck === '16x9' ? ['rail', 'norail'] : ['norail'];
			for (const mode of ['full', 'embedded']) {
				const page = await open(browser, url, mode, size, deck);
				try {
					const tag = `${deck} ${size.join('x')} ${mode}`;
					assertCentred(`${tag} rail`, await centred(page), aspect);
					if (mode === 'full' && rails.includes('norail') && deck === '16x9') {
						await toggleRail(page);
						assertCentred(`${tag} rail closed`, await centred(page), aspect);
						await toggleRail(page);
						assertCentred(`${tag} rail reopened`, await centred(page), aspect);
					}
					if (mode === 'full' && deck === '4x3') assertCentred(`${tag} (single slide, no rail)`, await centred(page), aspect);
					// Resize re-centres.
					await page.setViewportSize({ width: size[0] - 160, height: size[1] - 100 });
					assertCentred(`${tag} after resize`, await centred(page), aspect);
				} finally {
					await page.context().close();
				}
			}
		}
	}

	// Zoom 200%: the desk scrolls and every edge of the slide can be brought into view with its margin.
	const page = await open(browser, url, 'full', [1280, 800], '16x9');
	try {
		await page.evaluate(() => document.querySelector('nitro-pptx').shellAction('zoom-set', '200'));
		await settle(page);
		const z = await page.evaluate(GEOM);
		check(z.sw > z.cw + 100 && z.sh > z.ch + 100, `zoom 200%: desk scrolls (${z.sw}x${z.sh} in ${z.cw}x${z.ch})`);
		const edge = async (x, y) => {
			await page.evaluate(([x, y]) => {
				const d = document.querySelector('nitro-pptx').shadowRoot.querySelector('.dom');
				d.scrollLeft = x < 0 ? d.scrollWidth : 0;
				d.scrollTop = y < 0 ? d.scrollHeight : 0;
			}, [x, y]);
			await page.waitForTimeout(150);
			return page.evaluate(GEOM);
		};
		const tl = await edge(1, 1);
		check(tl.left >= MARGIN - 0.5 && tl.top >= MARGIN - 0.5, `zoom 200% top-left reachable with margin (${tl.left.toFixed(1)}, ${tl.top.toFixed(1)})`);
		const br = await edge(-1, -1);
		check(br.right >= MARGIN - 0.5 && br.bottom >= MARGIN - 0.5, `zoom 200% bottom-right reachable with margin (${br.right.toFixed(1)}, ${br.bottom.toFixed(1)})`);
		check(Math.abs(br.w - tl.w) < 1 && br.w > 1.9 * (1280 - 176 - 2 * MARGIN) * 0.9 / 2, 'zoom 200% slide is larger than the fit size');
		await page.evaluate(() => document.querySelector('nitro-pptx').shellAction('zoom-set', '100'));
		await settle(page);
		assertCentred('zoom back to 100%', await centred(page), 16 / 9);
	} finally {
		await page.context().close();
	}

	// Pointer coordinates are measured from the slide, not the viewport: clicking the title selects it.
	const hit = await open(browser, url, 'full', [1440, 900], '16x9');
	try {
		const pt = await hit.evaluate(() => {
			const t = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.dom [data-pptx-element]')]
				.find((n) => (n.textContent || '').includes('Nitro XML'));
			const r = t.getBoundingClientRect();
			return { id: t.getAttribute('data-element-id'), x: r.left + r.width / 2, y: r.top + r.height / 2 };
		});
		await hit.mouse.click(pt.x, pt.y);
		await hit.waitForTimeout(400);
		const sel = await hit.evaluate(() => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel')].length);
		check(sel > 0, `click on the centred title selects it (${sel} selection outline(s))`);
	} finally {
		await hit.context().close();
	}
} finally {
	await browser.close();
	close();
}

if (failures.length) {
	console.error(`pptx-centered: ${failures.length} check(s) failed`);
	process.exit(1);
}
console.log('pptx-centered: all checks passed');
