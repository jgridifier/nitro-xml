// SPDX-License-Identifier: MIT
/**
 * PowerPoint direct manipulation on the built pptx-full demo (Chromium by default), lane 1 of #557.
 * Real mouse and keyboard. Waits on state only: nothing here sleeps for a fixed time, and every
 * waitForFunction predicate is synchronous (an async predicate resolves at once).
 * Run: node tests/interaction/pptx-live-drag.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a move, resize or rotate that shows only a wireframe and jumps the shape on release; a flash of
 * the old position or a doubled offset in the frame the commit lands; Escape committing the gesture; a drag
 * on empty slide making a browser text selection instead of a marquee; the marquee selecting shapes only
 * partly inside it; handles of a shape that overhangs the slide edge clipped away or losing the hit to the
 * slide; the wrong cursor on handles and shape bodies.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const WAIT = { timeout: TIMEOUT, polling: 'raf' };

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

// In-page helpers: top-level shapes are the `[data-element-id]` nodes not nested in another one.
const HELPERS = () => {
	const sr = () => document.querySelector('nitro-pptx').shadowRoot;
	const tops = () => [...sr().querySelectorAll('[data-element-id]')].filter((e) => !e.parentElement.closest('[data-element-id]'));
	const box = (r) => ({ x: r.x, y: r.y, w: r.width, h: r.height });
	window.__t = {
		ids: () => tops().map((e) => e.getAttribute('data-element-id')),
		textId: (t) => tops().find((e) => e.textContent.includes(t))?.getAttribute('data-element-id') ?? null,
		kindId: (k) => tops().find((e) => e.getAttribute('data-pptx-kind') === k)?.getAttribute('data-element-id') ?? null,
		rect: (id) => {
			const e = tops().find((n) => n.getAttribute('data-element-id') === id);
			return e ? box(e.getBoundingClientRect()) : null;
		},
		sel: () => [...sr().querySelectorAll('.pptx-sel')].map((e) => box(e.getBoundingClientRect())),
		live: () => !!sr().querySelector('[data-pptx-live]'),
		liveAngle: () => {
			const w = sr().querySelector('[data-pptx-live]');
			if (!w) return null;
			const m = new DOMMatrix(getComputedStyle(w).transform);
			return (Math.atan2(m.b, m.a) * 180) / Math.PI;
		},
		handle: (n) => {
			const h = sr().querySelector(`.pptx-handle[data-handle=${n}]`);
			if (!h) return null;
			const b = h.getBoundingClientRect();
			return { x: b.x + b.width / 2, y: b.y + b.height / 2, cursor: getComputedStyle(h).cursor };
		},
		slide: () => box(sr().querySelector('[aria-roledescription=slide]').getBoundingClientRect()),
		selection: () => [document.getSelection().toString(), (sr().getSelection ? sr().getSelection() : document.getSelection()).toString()],
	};
};

const open = async (page, base) => {
	await page.addInitScript(HELPERS);
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(
		() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]') && window.__t.ids().length >= 3;
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);
};

const near = (a, b, tol = 1) => Math.abs(a - b) <= tol;
const T = (page, fn, arg) => page.evaluate(fn, arg);
const rectOf = (page, id) => T(page, (i) => window.__t.rect(i), id);
const selCount = (page) => T(page, () => window.__t.sel().length);
const slideBytes = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
};
/** Select the shape `id` by pressing a point of its box that carries no glyph, and return its rect. */
async function select(page, id) {
	const r = await rectOf(page, id);
	await page.mouse.click(r.x + r.w - 14, r.y + r.h / 2);
	await step('select', page.waitForFunction(() => window.__t.sel().length === 1 && !!window.__t.handle('se'), null, WAIT));
	return rectOf(page, id);
}
/** Wait until the preview has stopped moving: four frames in a row at the same place. */
async function stable(page, id) {
	await page.evaluate(() => {
		window.__pk = '';
		window.__pn = 0;
	});
	await step(
		'preview settled',
		page.waitForFunction((k) => {
			const r = window.__t.rect(k);
			if (!r || !window.__t.live()) return false;
			const key = `${r.x},${r.y}`;
			window.__pn = window.__pk === key ? window.__pn + 1 : 0;
			window.__pk = key;
			return window.__pn >= 4;
		}, id, WAIT),
	);
}
/** Sample the shape's rect on every frame while `run` executes; returns the samples. */
async function sampled(page, id, run) {
	await page.evaluate((i) => {
		window.__samples = [];
		window.__sampling = true;
		const tick = () => {
			const r = window.__t.rect(i);
			window.__samples.push({ r, live: window.__t.live() });
			if (window.__sampling) requestAnimationFrame(tick);
		};
		requestAnimationFrame(tick);
	}, id);
	await run();
	return page.evaluate(() => {
		window.__sampling = false;
		return window.__samples;
	});
}
/**
 * After release: the preview is gone and the shape is where the last preview put it, with no frame in between that
 * differs. Height is not compared: a spAutoFit title settles to its measured height on the first edit of the deck,
 * with or without a drag (the same on main), and that is not the drag's doing.
 */
async function settles(page, id, last, label, angle) {
	const same = (r) => near(r.x, last.x) && near(r.y, last.y) && near(r.w, last.w, 1.5);
	const samples = await sampled(page, id, async () => {
		await page.mouse.up();
		await step(`${label}: transform cleared`, page.waitForFunction(() => !window.__t.live() && window.__t.sel().length >= 1, null, WAIT));
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	});
	if (angle === undefined) {
		const bad = samples.filter((s) => s.r && !same(s.r));
		if (bad.length) throw new Error(`${label}: shape jumped on release, e.g. ${JSON.stringify(bad[0].r)} vs ${JSON.stringify(last)}`);
		const end = await rectOf(page, id);
		if (!same(end)) throw new Error(`${label}: committed rect ${JSON.stringify(end)} differs from the preview ${JSON.stringify(last)}`);
		return;
	}
	const end = await page.evaluate((i) => {
		const e = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-element-id]')].find((n) => n.getAttribute('data-element-id') === i);
		const m = new DOMMatrix(getComputedStyle(e).transform);
		return (Math.atan2(m.b, m.a) * 180) / Math.PI;
	}, id);
	const d = (((end - angle) % 360) + 540) % 360 - 180;
	if (Math.abs(d) > 0.3) throw new Error(`${label}: committed angle ${end} differs from the preview ${angle}`);
}

/**
 * Turn a plain shape by its rotate handle and require the engine's live angle to follow the pointer about the shape's
 * on-screen centre. Pointer positions are whole pixels: Playwright's Firefox floors every mouse coordinate and WebKit
 * delivers whole pixels too, so a fractional position would make the expected angle differ from what the engine is
 * sent (about 1 degree at a 20px radius), in those engines only. The engine's centre and scale are not under test here
 * but are what the angle is measured against, so any drift in them at a fractional scale fails this.
 */
async function rotateFollowsPointer(page) {
	// A plain shape: a text box's rotation is not drawn after the commit on main (outline turns, text stays).
	const id = await page.evaluate(() => window.__t.kindId('shape'));
	await select(page, id);
	const h0 = await page.evaluate(() => window.__t.handle('rot'));
	const h = { x: Math.round(h0.x), y: Math.round(h0.y) };
	// The engine turns the shape about the centre of its model box, which the outline shows.
	const sel = (await page.evaluate(() => window.__t.sel()))[0];
	const c = { x: sel.x + sel.w / 2, y: sel.y + sel.h / 2 };
	const deg = (x, y) => (Math.atan2(y - c.y, x - c.x) * 180) / Math.PI;
	const a0 = deg(h.x, h.y);
	await page.mouse.move(h.x, h.y);
	await page.mouse.down();
	let angle = 0;
	for (let i = 1; i <= 10; i++) {
		const px = h.x + i * 14;
		const py = h.y + i * 3;
		await page.mouse.move(px, py);
		const want = deg(px, py) - a0;
		await step(
			`rotate step ${i}`,
			page.waitForFunction(([w]) => {
				const a = window.__t.liveAngle();
				return a !== null && Math.abs((((a - w) % 360) + 540) % 360 - 180) <= 0.6;
			}, [want], WAIT).catch(async (e) => {
				throw new Error(`${e.message} (angle ${await page.evaluate(() => window.__t.liveAngle())}, want ${want})`);
			}),
		);
		angle = await page.evaluate(() => window.__t.liveAngle());
	}
	await settles(page, id, null, 'rotate', angle);
}

const cases = [
	{
		id: 'live-move',
		fn: async (page) => {
			const id = await page.evaluate(() => window.__t.textId('Nitro XML'));
			const r0 = await select(page, id);
			const p = { x: r0.x + r0.w - 14, y: r0.y + r0.h / 2 };
			await page.keyboard.down('Alt'); // Alt turns snapping off, so the shape follows the pointer exactly
			await page.mouse.move(p.x, p.y);
			await page.mouse.down();
			let last = r0;
			for (let i = 1; i <= 10; i++) {
				const dx = i * 7;
				const dy = i * 4;
				await page.mouse.move(p.x + dx, p.y + dy);
				await step(
					`move step ${i}`,
					page.waitForFunction(([k, x, y, ddx, ddy]) => {
						const r = window.__t.rect(k);
						return !!r && window.__t.live() && Math.abs(r.x - x - ddx) <= 1 && Math.abs(r.y - y - ddy) <= 1;
					}, [id, r0.x, r0.y, dx, dy], WAIT).catch(async (e) => {
						throw new Error(`${e.message} (shape ${JSON.stringify(await rectOf(page, id))})`);
					}),
				);
				last = await rectOf(page, id);
			}
			if (!(await page.evaluate(() => window.__t.live()))) throw new Error('no preview transform mid-drag');
			// The outline travels with the shape (it is a different element: compared, not waited on).
			const sel = (await page.evaluate(() => window.__t.sel()))[0];
			if (!(near(sel.x, last.x, 2) && near(sel.y, last.y, 2))) throw new Error(`outline ${JSON.stringify(sel)} is not on the shape ${JSON.stringify(last)}`);
			await settles(page, id, last, 'move');
			await page.keyboard.up('Alt');
			// The probe the Escape case relies on does see a committed edit.
			await step('dirty after a committed move', page.waitForFunction(() => /Unsaved changes/.test(document.body.innerText), null, WAIT));
		},
	},
	{
		id: 'live-move-follows-snap',
		fn: async (page) => {
			// Without Alt the engine snaps; the shape must sit where the outline sits on every step, snapped or not.
			const id = await page.evaluate(() => window.__t.textId('Nitro XML'));
			const r0 = await select(page, id);
			const p = { x: r0.x + r0.w - 14, y: r0.y + r0.h / 2 };
			await page.mouse.move(p.x, p.y);
			await page.mouse.down();
			let last = r0;
			for (let i = 1; i <= 10; i++) {
				await page.evaluate(() => {
					window.__pk = '';
					window.__pn = 0;
				});
				await page.mouse.move(p.x - i * 9, p.y + i * 11);
				// Where the shape lands depends on the snap, so wait for it to stop moving, then compare it with the outline.
				await step(
					`snap step ${i}`,
					page.waitForFunction((k) => {
						const r = window.__t.rect(k);
						const s = window.__t.sel()[0];
						if (!r || !s || !window.__t.live()) return false;
						const key = `${r.x},${r.y}`;
						window.__pn = window.__pk === key ? window.__pn + 1 : 0;
						window.__pk = key;
						return window.__pn >= 4 && Math.abs(r.x - s.x) <= 2 && Math.abs(r.y - s.y) <= 2;
					}, id, WAIT),
				);
				last = await rectOf(page, id);
			}
			await settles(page, id, last, 'snap move');
		},
	},
	{
		id: 'live-move-multi',
		fn: async (page) => {
			// A multi-selection moves as one: every selected shape is previewed, by the same offset, and lands without a jump.
			const t = await page.evaluate(() => window.__t.textId('Nitro XML'));
			const u = await page.evaluate(() => window.__t.textId('Open Office'));
			const rt = await select(page, t);
			const ru0 = await rectOf(page, u);
			await page.keyboard.down('Shift');
			await page.mouse.click(ru0.x + ru0.w - 14, ru0.y + ru0.h / 2);
			await page.keyboard.up('Shift');
			await step('two selected', page.waitForFunction(() => window.__t.sel().length === 2, null, WAIT));
			const p = { x: rt.x + rt.w - 14, y: rt.y + rt.h / 2 };
			await page.mouse.move(p.x, p.y);
			await page.mouse.down();
			for (let i = 1; i <= 8; i++) await page.mouse.move(p.x + i * 6, p.y + i * 5);
			await step(
				'both shapes follow',
				page.waitForFunction(([a, b, ax, bx]) => {
					const ra = window.__t.rect(a);
					const rb = window.__t.rect(b);
					return document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-live]').length === 2 && ra.x - ax > 30 && Math.abs(ra.x - ax - (rb.x - bx)) <= 1;
				}, [t, u, rt.x, ru0.x], WAIT),
			);
			await stable(page, t);
			const last = await rectOf(page, t);
			const lastU = await rectOf(page, u);
			await settles(page, t, last, 'multi move');
			const ru = await rectOf(page, u);
			if (!near(ru.x, lastU.x) || !near(ru.y, lastU.y)) throw new Error(`second shape jumped on release: ${JSON.stringify(ru)} vs ${JSON.stringify(lastU)}`);
		},
	},
	{
		id: 'guides-while-dragging',
		fn: async (page) => {
			// Smart guides keep drawing, in the overlay, and the previewed shape sits where the outline (the snapped position) is.
			const u = await page.evaluate(() => window.__t.textId('Open Office'));
			const r0 = await select(page, u);
			const p = { x: r0.x + r0.w - 14, y: r0.y + r0.h / 2 };
			await page.mouse.move(p.x, p.y);
			await page.mouse.down();
			// A nudge sideways while moving down: the move snaps to an alignment and a guide shows.
			for (let i = 1; i <= 6; i++) await page.mouse.move(p.x + (i % 2 ? 3 : 2), p.y + i * 12);
			await step(
				'guide drawn',
				page.waitForFunction((k) => {
					const ov = document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-overlay');
					const r = window.__t.rect(k);
					const s = window.__t.sel()[0];
					return !!ov && !!ov.querySelector('.pptx-guide') && window.__t.live() && !!s && Math.abs(r.x - s.x) <= 2 && Math.abs(r.y - s.y) <= 2 && r.y > 600;
				}, u, WAIT),
			);
			await page.mouse.up();
			await step('guides gone', page.waitForFunction(() => !window.__t.live() && !document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-guide'), null, WAIT));
		},
	},
	{
		id: 'live-resize',
		fn: async (page) => {
			const id = await page.evaluate(() => window.__t.textId('Nitro XML'));
			const r0 = await select(page, id);
			const h = await page.evaluate(() => window.__t.handle('e'));
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			let last = r0;
			for (let i = 1; i <= 10; i++) {
				const dx = -i * 10;
				await page.mouse.move(h.x + dx, h.y);
				await step(
					`resize step ${i}`,
					page.waitForFunction(([k, x, w, dw]) => {
						const r = window.__t.rect(k);
						return !!r && window.__t.live() && Math.abs(r.w - w - dw) <= 1.5 && Math.abs(r.x - x) <= 1;
					}, [id, r0.x, r0.w, dx], WAIT),
				);
				last = await rectOf(page, id);
			}
			await settles(page, id, last, 'resize');
		},
	},
	// Rotation follows the pointer at every fit scale, not only at the default viewport's. The stage heights give slide
	// scales of about 0.91 (default), 0.886 and 0.77, none of them a whole number.
	{ id: 'live-rotate', fn: (page) => rotateFollowsPointer(page) },
	{ id: 'live-rotate-fit-886', height: 883, fn: (page) => rotateFollowsPointer(page) },
	{ id: 'live-rotate-fit-771', height: 800, fn: (page) => rotateFollowsPointer(page) },
	{
		id: 'marquee',
		fn: async (page) => {
			const [t, u, k] = await page.evaluate(() => [window.__t.textId('Nitro XML'), window.__t.textId('Open Office'), window.__t.kindId('shape')]);
			const [rt, ru, rk] = await Promise.all([t, u, k].map((i) => rectOf(page, i)));
			const rects = await Promise.all((await page.evaluate(() => window.__t.ids())).map((i) => rectOf(page, i)));
			const slide = await page.evaluate(() => window.__t.slide());
			// The title and the rule under it lie inside the band; the subtitle sticks out of its bottom. The title's model box
			// can be taller than it first paints (autofit), so the band keeps 40px clear of the painted bottom on both sides.
			const x0 = Math.min(rt.x, rk.x) - 4;
			const y0 = Math.min(rt.y, rk.y) - 4;
			const x1 = Math.max(rt.x + rt.w, rk.x + rk.w) + 4;
			const y1 = ru.y + ru.h - 12;
			const want = 2;
			if (y1 < rt.y + rt.h + 40) throw new Error('the deck layout changed: the marquee band no longer clears the title');
			if (rects.some((r) => x0 >= r.x && x0 <= r.x + r.w && y0 >= r.y && y0 <= r.y + r.h)) throw new Error('the marquee start lies on a shape');
			if (x0 < slide.x || y0 < slide.y) throw new Error('the marquee start is off the slide');
			await page.mouse.move(x0, y0);
			await page.mouse.down();
			for (let i = 1; i <= 8; i++) await page.mouse.move(x0 + ((x1 - x0) * i) / 8, y0 + ((y1 - y0) * i) / 8);
			await step('marquee element', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-marquee'), null, WAIT));
			const mid = await page.evaluate(() => window.__t.selection());
			if (mid.some((s) => s !== '')) throw new Error(`native selection mid-drag: ${JSON.stringify(mid)}`);
			// The caret layer's own highlight is a text selection too: a drag that starts on no shape selects no text.
			const marks = await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.nxph-r').length);
			if (marks) throw new Error(`${marks} text highlight rectangles drawn during the marquee`);
			await page.mouse.up();
			await step('selection count', page.waitForFunction((n) => window.__t.sel().length === n && !document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-marquee'), want, WAIT));
			const after = await page.evaluate(() => window.__t.selection());
			if (after.some((s) => s !== '')) throw new Error(`native selection after the marquee: ${JSON.stringify(after)}`);
		},
	},
	{
		id: 'marquee-from-desk',
		fn: async (page) => {
			// A press on the desk around the slide also draws a marquee, and Ctrl adds to the selection.
			const ids = await page.evaluate(() => window.__t.ids());
			const slide = await page.evaluate(() => window.__t.slide());
			const first = await select(page, await page.evaluate(() => window.__t.textId('Nitro XML')));
			const x0 = slide.x - 6;
			const y0 = slide.y - 6;
			await page.keyboard.down('Control');
			await page.mouse.move(x0, y0);
			await page.mouse.down();
			for (let i = 1; i <= 8; i++) await page.mouse.move(x0 + ((slide.w + 12) * i) / 8, y0 + ((slide.h + 12) * i) / 8);
			await step('desk marquee element', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('.pptx-marquee'), null, WAIT));
			await page.mouse.up();
			await page.keyboard.up('Control');
			await step('every shape selected', page.waitForFunction((n) => window.__t.sel().length === n, ids.length, WAIT));
			if (!first) throw new Error('no first rect');
			const s = await page.evaluate(() => window.__t.selection());
			if (s.some((t) => t !== '')) throw new Error(`native selection: ${JSON.stringify(s)}`);
		},
	},
	{
		id: 'overhang-handles',
		fn: async (page) => {
			const id = await page.evaluate(() => window.__t.textId('Nitro XML'));
			const r0 = await select(page, id);
			const slide = await page.evaluate(() => window.__t.slide());
			const dx = slide.x - r0.x - 24; // the left edge ends 24px outside the slide
			const p = { x: r0.x + r0.w - 14, y: r0.y + r0.h / 2 };
			await page.keyboard.down('Alt');
			await page.mouse.move(p.x, p.y);
			await page.mouse.down();
			for (let i = 1; i <= 10; i++) await page.mouse.move(p.x + (dx * i) / 10, p.y);
			await step('overhang preview', page.waitForFunction(([k, x]) => window.__t.live() && Math.abs(window.__t.rect(k).x - x) <= 1, [id, r0.x + dx], WAIT));
			await page.mouse.up();
			await page.keyboard.up('Alt');
			await step('overhang committed', page.waitForFunction(() => !window.__t.live() && !!window.__t.handle('w'), null, WAIT));
			const hit = await page.evaluate(() => {
				const sr = document.querySelector('nitro-pptx').shadowRoot;
				const h = window.__t.handle('w');
				const slideBox = window.__t.slide();
				const e = sr.elementFromPoint(h.x, h.y);
				return { outside: h.x < slideBox.x, cls: e && e.className, handle: e && e.getAttribute('data-handle'), cursor: h.cursor };
			});
			if (!hit.outside) throw new Error('the w handle is not outside the slide');
			if (hit.handle !== 'w') throw new Error(`elementFromPoint at the overhanging handle returned ${hit.cls}`);
			if (hit.cursor !== 'ew-resize') throw new Error(`w handle cursor ${hit.cursor}`);
			// The press lands on the handle, not on the slide: dragging it resizes (the shape's width changes).
			const h = await page.evaluate(() => window.__t.handle('w'));
			const before = await rectOf(page, id);
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(h.x + 40, h.y);
			await step('overhang handle drag', page.waitForFunction(([k, w]) => window.__t.rect(k).w < w - 20, [id, before.w], WAIT));
			await page.mouse.up();
		},
	},
	{
		id: 'cursors',
		fn: async (page) => {
			const id = await page.evaluate(() => window.__t.textId('Nitro XML'));
			const r0 = await select(page, id);
			const want = { nw: 'nwse-resize', n: 'ns-resize', ne: 'nesw-resize', e: 'ew-resize', se: 'nwse-resize', s: 'ns-resize', sw: 'nesw-resize', w: 'ew-resize', rot: 'grab' };
			for (const [n, c] of Object.entries(want)) {
				const h = await page.evaluate((k) => window.__t.handle(k), n);
				if (!h || h.cursor !== c) throw new Error(`handle ${n} cursor ${h && h.cursor}, want ${c}`);
			}
			// A shape body away from any glyph shows the move cursor.
			const cur = await page.evaluate(([x, y]) => {
				const e = document.querySelector('nitro-pptx').shadowRoot.elementFromPoint(x, y);
				return e && getComputedStyle(e).cursor;
			}, [r0.x + r0.w - 14, r0.y + r0.h / 2]);
			if (cur !== 'move') throw new Error(`shape body cursor ${cur}`);
			// While a resize drag runs the cursor stays the handle's, though the pointer has left it.
			const h = await page.evaluate(() => window.__t.handle('e'));
			await page.mouse.move(h.x, h.y);
			await page.mouse.down();
			await page.mouse.move(h.x - 60, h.y);
			const held = await page.evaluate(() => getComputedStyle(document.querySelector('nitro-pptx').shadowRoot.querySelector('.v')).cursor);
			await page.mouse.up();
			if (held !== 'ew-resize') throw new Error(`cursor during the resize drag ${held}`);
		},
	},
	{
		id: 'escape-cancels',
		fn: async (page) => {
			const id = await page.evaluate(() => window.__t.textId('Nitro XML'));
			const r0 = await select(page, id);
			const xml0 = await slideBytes(page);
			const p = { x: r0.x + r0.w - 14, y: r0.y + r0.h / 2 };
			await page.mouse.move(p.x, p.y);
			await page.mouse.down();
			for (let i = 1; i <= 6; i++) await page.mouse.move(p.x + i * 12, p.y + i * 8);
			await step('moved before Escape', page.waitForFunction(([k, x]) => window.__t.live() && window.__t.rect(k).x > x + 30, [id, r0.x], WAIT));
			await page.keyboard.press('Escape');
			await step('snapped back', page.waitForFunction(([k, x, y]) => {
				const r = window.__t.rect(k);
				return !window.__t.live() && Math.abs(r.x - x) <= 1 && Math.abs(r.y - y) <= 1;
			}, [id, r0.x, r0.y], WAIT));
			// The button is still down: moving on must not bring the preview back.
			for (let i = 1; i <= 4; i++) await page.mouse.move(p.x + 100 + i * 5, p.y + 60);
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => requestAnimationFrame(r)))));
			const still = await page.evaluate(([k]) => ({ live: window.__t.live(), r: window.__t.rect(k) }), [id]);
			if (still.live || !near(still.r.x, r0.x) || !near(still.r.y, r0.y)) throw new Error(`the preview resumed after Escape: ${JSON.stringify(still)}`);
			await page.mouse.up();
			await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
			const xml1 = await slideBytes(page);
			if (xml1 !== xml0) throw new Error('Escape committed the drag: the saved slide changed');
			const dirty = await page.evaluate(() => /Unsaved changes/.test(document.body.innerText));
			if (dirty) throw new Error('the document is dirty after an escaped drag');
		},
	},
];

export async function runPptxLiveDragChecks(browsers) {
	const server = await startServer();
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const rows = [];
	try {
		for (const name of browsers) {
			const browser = await pw[name].launch();
			try {
				for (const c of cases) {
					const context = await browser.newContext({ viewport: { width: 1440, height: c.height || 900 } });
					const page = await context.newPage();
					const errors = [];
					page.on('pageerror', (e) => errors.push(String(e)));
					let msg = '';
					try {
						await open(page, server.url);
						await c.fn(page);
						if (errors.length) msg = `page errors: ${errors.join(' | ').slice(0, 200)}`;
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg });
					await context.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `pptx live drag: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxLiveDragChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
