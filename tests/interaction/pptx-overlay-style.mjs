// SPDX-License-Identifier: MIT
/**
 * The PowerPoint canvas overlay's look on the built pptx-full demo (Chromium), lane 8 of #557.
 * Real mouse and keyboard. Waits on state only: nothing here sleeps, and every waitForFunction predicate is sync.
 * Run: node tests/interaction/pptx-overlay-style.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: square or 9 px handles with a blue border instead of round 8 px grey-bordered dots; a grab area as
 * small as the dot; side handles still drawn (and grabbable) on a 5 px bar; the selection outline staying solid
 * in text edit or ignoring the dark theme's `--nx-canvas-select`; the caret not inverting; smart guides that
 * stack several lines per axis or run the full slide; a heavy near-black focus frame; the lifted slide-rail
 * thumbnail clipped by the rail's overflow; overlay colours below 3:1 against the slide or the desk.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const WAIT = { timeout: 15_000, polling: 'raf' };
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

// In-page helpers (installed before the page loads).
const HELPERS = () => {
	const sr = () => document.querySelector('nitro-pptx').shadowRoot;
	const tops = () => [...sr().querySelectorAll('[data-element-id]')].filter((e) => !e.parentElement.closest('[data-element-id]'));
	window.__o = {
		rect: (i) => tops()[i].getBoundingClientRect().toJSON(),
		sel: () => sr().querySelectorAll('.pptx-sel').length,
		handles: () => [...sr().querySelectorAll('.pptx-handle')].map((h) => h.dataset.handle).sort(),
		handle: (n) => {
			const h = sr().querySelector(`.pptx-handle[data-handle=${n}]`);
			if (!h) return null;
			const b = h.getBoundingClientRect();
			const cs = getComputedStyle(h);
			return { x: b.x + b.width / 2, y: b.y + b.height / 2, w: b.width, h: b.height, radius: cs.borderRadius, border: cs.borderTopColor, bg: cs.backgroundColor, shadow: cs.boxShadow };
		},
		/** The colour a CSS value resolves to in the overlay's tree (var() included). */
		resolve: (v) => {
			const p = document.createElement('i');
			p.style.color = v;
			sr().appendChild(p);
			const c = getComputedStyle(p).color;
			p.remove();
			return c;
		},
		hitIsHandle: (n, dx, dy) => {
			const h = window.__o.handle(n);
			const hit = sr().elementFromPoint(h.x + dx, h.y + dy);
			return !!hit && hit.dataset.handle === n;
		},
		guides: () => [...sr().querySelectorAll('.pptx-guide, .pptx-gap')].map((g) => ({ gap: g.className === 'pptx-gap', r: g.getBoundingClientRect().toJSON() })),
		editing: () => !!sr().querySelector('.pptx-sel[data-mode=edit]'),
	};
};

const rgb = (s) => s.match(/[\d.]+/g).slice(0, 3).map(Number);
const lum = ([r, g, b]) => {
	const f = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
	return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
};
const ratio = (a, b) => {
	const [x, y] = [lum(rgb(a)), lum(rgb(b))].sort((p, q) => q - p);
	return (x + 0.05) / (y + 0.05);
};

const open = async (browser, base, theme) => {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.on('pageerror', (e) => failures.push(`page error: ${String(e).slice(0, 160)}`));
	await page.addInitScript(HELPERS);
	await page.goto(`${base}/pptx-full.html${theme ? `?theme=${theme}` : ''}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step(
		'deck loaded',
		page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelectorAll('[data-element-id]').length >= 3 && document.querySelectorAll('.pl > button').length >= 3;
		}, null, { timeout: 60_000, polling: 'raf' }),
	);
	return page;
};
/** Click the slide's empty top-left corner: nothing is hit, so the selection clears. */
const clear = async (page) => {
	const sl = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect().toJSON());
	await page.mouse.click(sl.x + 6, sl.y + 6);
	await step('cleared', page.waitForFunction(() => window.__o.sel() === 0, null, WAIT));
};
/** Click the empty right part of top-level shape `i` (no glyph there) and wait for its handles. */
const select = async (page, i, atBar) => {
	const r = await page.evaluate((k) => window.__o.rect(k), i);
	await page.mouse.click(atBar ? r.x + r.width / 2 : r.x + r.width - 14, r.y + r.height / 2);
	await step('selected', page.waitForFunction(() => window.__o.sel() === 1 && window.__o.handles().length >= 5, null, WAIT));
	return r;
};

const server = await startServer();
const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch(process.env.HOST_API_CHROME ? { executablePath: process.env.HOST_API_CHROME } : {});

try {
	for (const theme of ['', 'dark']) {
		const label = theme || 'light';
		const page = await open(browser, server.url, theme);
		const r = await select(page, 0);

		// Handles: round, 8 px, white fill, grey 1 px border; the grab area is at least 12 px wide.
		const e = await page.evaluate(() => window.__o.handle('e'));
		check(e.radius === '50%' || e.radius.startsWith('50'), `${label}: handle border-radius ${e.radius}`);
		check(Math.abs(e.w - 8) < 0.6 && Math.abs(e.h - 8) < 0.6, `${label}: handle is ${e.w}x${e.h}, not 8 px`);
		const white = await page.evaluate(() => window.__o.resolve('#fff'));
		const hb = await page.evaluate(() => window.__o.resolve('var(--nx-canvas-handle-border,#8a8a8a)'));
		check(e.bg === white, `${label}: handle fill ${e.bg} is not white`);
		check(e.border === hb && e.shadow !== 'none', `${label}: handle border ${e.border} / shadow ${e.shadow}`);
		check(await page.evaluate(() => window.__o.hitIsHandle('e', 6, 0) && window.__o.hitIsHandle('e', 0, -6)), `${label}: the handle's grab area is under 12 px`);
		const rot = await page.evaluate(() => window.__o.handle('rot'));
		check(rot && rot.w >= 15.5 && rot.y < r.y - 8, `${label}: rotate grip missing or not above the shape (${JSON.stringify(rot)})`);

		// Outline: 1 px, solid in select mode, in the select token, no white halo; the dark theme resolves its own colour.
		const o = await page.evaluate(() => {
			const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel');
			const cs = getComputedStyle(s);
			return { mode: s.dataset.mode, style: cs.borderTopStyle, color: cs.borderTopColor, shadow: cs.boxShadow, token: window.__o.resolve('var(--nx-canvas-select,#0f6cbd)') };
		});
		check(o.style === (o.mode === 'edit' ? 'dashed' : 'solid') && o.shadow === 'none', `${label}: outline is ${o.style} in data-mode=${o.mode}, shadow ${o.shadow}`);
		check(o.color === o.token, `${label}: outline ${o.color} is not the resolved --nx-canvas-select ${o.token}`);
		if (theme === 'dark') check(o.token !== 'rgb(15, 108, 189)', 'dark: --nx-canvas-select did not change with the theme');

		// Contrast: outline, handle border and guide against the white slide and the desk behind it (3:1).
		const desk = await page.evaluate(() => getComputedStyle(document.querySelector('nitro-pptx').shadowRoot.querySelector('.v')).backgroundColor);
		const ring = await page.evaluate(() => window.__o.resolve('var(--nx-canvas-select,#0f6cbd)'));
		const guide = await page.evaluate(() => window.__o.resolve('var(--nx-canvas-guide,#d13438)'));
		const canvas = await page.evaluate(() => window.__o.resolve('var(--nx-canvas,#e6e6e6)'));
		for (const [name, c] of [['outline', o.color], ['focus ring', ring], ['guide', guide], ['handle border', hb]]) {
			for (const [bg, bgName] of [[white, 'slide'], [canvas, 'desk']]) {
				check(ratio(c, bg) >= 3, `${label}: ${name} ${c} is ${ratio(c, bg).toFixed(2)}:1 on the ${bgName} ${bg}`);
			}
		}
		void desk;

		// Catches: an accent-coloured outline that vanishes on a slide filled with that accent (the demo deck's orange title
		// slide). The office look draws a neutral line with a white halo outside it, so it reads on white and on a saturated dark fill.
		if (!theme) {
			const halo = await page.evaluate(() => {
				const cs = getComputedStyle(document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel'));
				return { color: cs.outlineColor, style: cs.outlineStyle, width: parseFloat(cs.outlineWidth) };
			});
			const orange = 'rgb(196, 62, 28)';
			check(halo.style === 'solid' && halo.width > 0, `${label}: outline has no halo (${halo.style} ${halo.width}px)`);
			check(ratio(o.color, halo.color) >= 3, `${label}: outline ${o.color} is ${ratio(o.color, halo.color).toFixed(2)}:1 against its halo ${halo.color}`);
			check(ratio(halo.color, orange) >= 3, `${label}: halo ${halo.color} is ${ratio(halo.color, orange).toFixed(2)}:1 on the orange slide ${orange}`);
			check(ratio(o.color, white) >= 3, `${label}: outline ${o.color} is under 3:1 on white`);
		}

		// Hover state: the handle picks up the select colour.
		await page.mouse.move(e.x, e.y);
		await step('hover state', page.waitForFunction((c) => window.__o.handle('e').border === c, o.token, WAIT));

		// Text edit: dashed outline, caret inverts; leaving edit restores the solid outline.
		await page.mouse.dblclick(r.x + 30, r.y + r.height / 2);
		await step('edit mode', page.waitForFunction(() => window.__o.editing(), null, WAIT));
		const ed = await page.evaluate(() => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			return { style: getComputedStyle(sr.querySelector('.pptx-sel')).borderTopStyle, blend: getComputedStyle(sr.querySelector('.nxpc')).mixBlendMode, hl: getComputedStyle(sr.querySelector('.nxph-r') || sr.querySelector('.nxph')).backgroundColor };
		});
		check(ed.style === 'dashed', `${label}: edit-mode outline is ${ed.style}`);
		check(ed.blend === 'difference', `${label}: caret blend mode is ${ed.blend}`);
		await page.keyboard.press('Escape');
		await step('edit left', page.waitForFunction(() => !window.__o.editing(), null, WAIT));
		check((await page.evaluate(() => getComputedStyle(document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-sel')).borderTopStyle)) === 'solid', `${label}: outline stayed dashed after leaving edit`);
		const hlc = await page.evaluate(() => window.__o.resolve('var(--nx-canvas-text-sel,rgba(15,108,189,.3))'));
		check(!!hlc, `${label}: text selection token does not resolve`);

		if (theme === '') {
			// A 5 px bar keeps its corner handles and the rotate grip only, none of them grabbable on the sides.
			await clear(page);
			await select(page, 2, true);
			const hs = await page.evaluate(() => window.__o.handles());
			check(hs.join() === 'ne,nw,rot,se,sw', `a 5 px bar shows handles ${hs.join()}`);

			// Smart guides: drag the bar to line its top up with the subtitle; at most one alignment line per axis, each spanning only the aligned shapes.
			const bar = await page.evaluate(() => window.__o.rect(2));
			const sub = await page.evaluate(() => window.__o.rect(1));
			const cx = bar.x + bar.width / 2;
			const cy = bar.y + bar.height / 2;
			await page.mouse.move(cx, cy);
			await page.mouse.down();
			await page.mouse.move(cx, cy + (sub.y - bar.y), { steps: 6 });
			await step('guides shown', page.waitForFunction(() => window.__o.guides().length >= 1, null, WAIT));
			const gs = await page.evaluate(() => window.__o.guides());
			const align = gs.filter((g) => !g.gap);
			check(gs.length < 3, `${gs.length} guides at once: ${JSON.stringify(gs.map((g) => g.r))}`);
			const slide = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[aria-roledescription=slide]').getBoundingClientRect().toJSON());
			const live = await page.evaluate(() => [window.__o.rect(0), window.__o.rect(1), window.__o.rect(2)]);
			for (const g of align) {
				const horizontal = g.r.width >= g.r.height;
				const lo = horizontal ? g.r.left : g.r.top;
				const hi = horizontal ? g.r.right : g.r.bottom;
				const slideSpan = horizontal ? slide.width : slide.height;
				// The line may not exceed the union of the shapes it aligns (every shape that has an edge or centre on it).
				const at = horizontal ? g.r.top : g.r.left;
				const on = live.filter((s) => {
					const [a, b] = horizontal ? [s.top, s.bottom] : [s.left, s.right];
					return [a, (a + b) / 2, b].some((v) => Math.abs(v - at) < 2.5);
				});
				const ulo = Math.min(...on.map((s) => (horizontal ? s.left : s.top)));
				const uhi = Math.max(...on.map((s) => (horizontal ? s.right : s.bottom)));
				check(on.length >= 2 && lo >= ulo - 2 && hi <= uhi + 2, `guide ${JSON.stringify(g.r)} spans beyond the ${on.length} aligned shapes (${ulo}..${uhi})`);
				check(hi - lo < slideSpan - 2, `guide spans the whole slide (${hi - lo} of ${slideSpan})`);
			}
			await page.mouse.up();
			await step('drag settled', page.waitForFunction(() => window.__o.guides().length === 0, null, WAIT));

			// Focus frame: a 2 px ring, inset, in the focus (or select) colour, no heavy double stroke.
			await clear(page);
			await page.evaluate(() => document.querySelector('.prs')?.focus());
			await page.keyboard.press('Tab');
			await step('canvas focused', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.v[data-nxkb]'), null, WAIT));
			const f = await page.evaluate(() => {
				const cs = getComputedStyle(document.querySelector('nitro-pptx').shadowRoot.querySelector('.v'), '::after');
				return { w: cs.borderTopWidth, style: cs.borderTopStyle, color: cs.borderTopColor, shadow: cs.boxShadow, top: cs.top, want: window.__o.resolve('var(--nx-canvas-select,#0f6cbd)') };
			});
			check(f.w === '2px' && f.style === 'solid' && f.shadow === 'none' && f.top === '3px', `focus frame is ${JSON.stringify(f)}`);
			check(f.color === f.want, `focus ring ${f.color} is not the selection colour ${f.want} (the accent, red in PowerPoint, reads as an error)`);

			// Slide-rail drag ghost: lifted into a layer the rail does not clip, so it stays whole over the stage and at the rail's left edge.
			const b0 = await page.evaluate(() => document.querySelector('.pl > button').getBoundingClientRect().toJSON());
			await page.mouse.move(b0.x + 10, b0.y + b0.height / 2);
			await page.mouse.down();
			await page.mouse.move(b0.x + 14, b0.y + b0.height / 2 + 24, { steps: 4 });
			await step('ghost lifted', page.waitForFunction(() => !!document.querySelector('.nx-ghost button'), null, WAIT));
			await page.mouse.move(300, b0.y + 60, { steps: 6 });
			await step(
				'ghost over the stage',
				page.waitForFunction(() => document.querySelector('.nx-ghost button').getBoundingClientRect().right > 250, null, WAIT),
			);
			const gh = await page.evaluate(() => {
				const g = document.querySelector('.nx-ghost button');
				const r = g.getBoundingClientRect();
				const pane = document.querySelector('.pane').getBoundingClientRect();
				return { r: r.toJSON(), pane: pane.toJSON(), nested: !!g.closest('.pane:not(.nx-ghost .pane)'), vw: innerWidth, vh: innerHeight };
			});
			check(!gh.nested, 'the ghost sits inside the rail, so its overflow clips it');
			check(gh.r.left >= 0 && gh.r.top >= 0 && gh.r.right <= gh.vw && gh.r.bottom <= gh.vh, `ghost is not fully inside the viewport ${JSON.stringify(gh.r)}`);
			check(gh.r.right > gh.pane.right + 20, `ghost stops at the rail's edge (${gh.r.right} vs ${gh.pane.right})`);
			await page.mouse.move(b0.x + 14, b0.y + b0.height / 2 + 40, { steps: 6 });
			await step('ghost back at the rail', page.waitForFunction(() => document.querySelector('.nx-ghost button').getBoundingClientRect().left < 40, null, WAIT));
			const gl = await page.evaluate(() => document.querySelector('.nx-ghost button').getBoundingClientRect().toJSON());
			check(gl.left >= -1.5, `ghost cut off at the left edge (${gl.left})`);
			await page.keyboard.press('Escape');
			await page.mouse.up();
			await step('ghost gone', page.waitForFunction(() => !document.querySelector('.nx-ghost') && !document.querySelector('.pl[data-lift]'), null, WAIT));
		}
		await page.close();
	}
} finally {
	await browser.close();
	server.close();
}

if (failures.length) {
	console.error(`pptx-overlay-style: ${failures.length} check(s) failed\n  ${failures.join('\n  ')}`);
	process.exit(1);
}
console.log('pptx-overlay-style: all checks passed');
