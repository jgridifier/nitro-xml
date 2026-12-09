// SPDX-License-Identifier: MIT
/**
 * pptx Group z-order (#1208) and multi-shape gestures as one undo step (#1209), on the demo deck's slide 2 (three circles,
 * each in front of its own card). Real mouse and keyboard in the built pptx-full demo (Chromium by default). Waits on state
 * only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/pptx-group-undo.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SLIDE = 'ppt/slides/slide2.xml';
const CIRCLES = [2, 6, 10];
const CARDS = ['Rounded Rectangle 2', 'Rounded Rectangle 6', 'Rounded Rectangle 10'];
const OVALS = ['Oval 3', 'Oval 7', 'Oval 11'];

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const open = async (page, base) => {
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(
		() => {
			const e = document.querySelector('nitro-pptx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);
	await page.locator('.pl > button').nth(1).click();
	await step('slide 2 painted', page.waitForFunction(
		() => document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-10"]'),
		null,
		{ timeout: TIMEOUT, polling: 'raf' },
	));
};

/** Centre of top-level shape `i` of slide 2 on the page. */
const centre = (page, i) =>
	page.evaluate((n) => {
		const el = document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`);
		const r = el.getBoundingClientRect();
		return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
	}, i);

const selected = (page) => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length);
const waitSelected = (page, n) =>
	step(`${n} selected`, page.waitForFunction(
		(k) => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === k,
		n,
		{ timeout: TIMEOUT, polling: 'raf' },
	).catch(async (e) => {
		throw new Error(`${e.message.split('\n')[0]} (selected ${await selected(page)})`);
	}));

/** Click the first point, Shift-click the rest, and wait until all of them are selected. */
const selectAll = async (page, points) => {
	await page.mouse.click(points[0].x, points[0].y);
	await waitSelected(page, 1);
	await page.keyboard.down('Shift');
	for (const p of points.slice(1)) await page.mouse.click(p.x, p.y);
	await page.keyboard.up('Shift');
	await waitSelected(page, points.length);
};

/** Id of the shape painted topmost at a page point (the selection chrome has no element id). */
const topId = (page, p) =>
	page.evaluate(
		(q) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			for (const n of sr.elementsFromPoint(q.x, q.y)) {
				const hit = n.closest('[data-element-id]');
				if (hit) return hit.dataset.elementId.replace('ppt/slides/', '');
			}
			return null;
		},
		p,
	);

const slideXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)[SLIDE]().toString('utf8');
};
/** Shape names in saved document order (a group's children follow its own name). */
const names = (xml) => [...xml.matchAll(/<p:cNvPr id="\d+" name="([^"]*)"/g)].map((m) => m[1]);
const offOf = (xml, name) => {
	const sp = xml.split(/<p:sp>/).find((s) => s.includes(`name="${name}"`)) || '';
	const m = sp.match(/<a:off x="(-?\d+)" y="(-?\d+)"\/>/);
	return m ? `${m[1]},${m[2]}` : null;
};
/** Poll the saved file until `pred(xml)` holds; each try waits a frame, not a fixed time. */
const waitSaved = async (page, label, pred) => {
	const end = Date.now() + TIMEOUT;
	let xml = '';
	for (;;) {
		xml = await slideXml(page);
		if (pred(xml)) return xml;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched; names ${names(xml).join(' | ')}`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};
const hasGroup = (xml) => xml.includes('<p:grpSp>');

/** Page rects of the circles' top-level elements, as `x,y` strings. */
const circleTops = (page, ids) =>
	page.evaluate((list) => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		return list.map((n) => {
			const el = sr.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`);
			const r = el.getBoundingClientRect();
			return `${Math.round(r.x)},${Math.round(r.y)}`;
		});
	}, ids);
const waitTops = (page, label, ids, pred) =>
	step(label, page.waitForFunction(
		([list, src]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const tops = list.map((n) => {
				const el = sr.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`);
				const r = el.getBoundingClientRect();
				return [Math.round(r.x), Math.round(r.y)];
			});
			return new Function('tops', `return (${src})(tops)`)(tops);
		},
		[ids, pred.toString()],
		{ timeout: TIMEOUT, polling: 'raf' },
	).catch(async (e) => {
		throw new Error(`${e.message.split('\n')[0]} (now ${(await circleTops(page, ids)).join(' ')})`);
	}));

/** Poll the circles' page rects until two consecutive frames agree (the repaint has landed); returns them. */
const settledTops = async (page, label, ids) => {
	const end = Date.now() + TIMEOUT;
	let prev = (await circleTops(page, ids)).join(' ');
	for (;;) {
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
		const now = (await circleTops(page, ids)).join(' ');
		if (now === prev) return now.split(' ');
		if (Date.now() > end) throw new Error(`${label}: still moving (${prev} then ${now})`);
		prev = now;
	}
};

const CHECKS = [
	{
		id: 'pptx.group-of-three-circles-keeps-each-on-top-of-its-card',
		// Catches: Group putting the new group at the back-most member's z slot, so the two circles that sat in front of
		// later cards paint behind those cards (and stay hidden after Ungroup); the group not being saved after the
		// front-most member; Ungroup scattering the members instead of putting them back at the group's slot in order.
		fn: async (page) => {
			const points = await Promise.all(CIRCLES.map((i) => centre(page, i)));
			for (const [k, p] of points.entries()) {
				const id = await topId(page, p);
				if (id !== `slide2.xml-shape-${CIRCLES[k]}`) return `before grouping circle ${k} is not on top: ${id}`;
			}
			await selectAll(page, points);
			await page.keyboard.press('Control+g');
			const xml = await waitSaved(page, 'Ctrl+G saves a group', hasGroup);
			const order = names(xml);
			const group = order.findIndex((n) => /^Group/.test(n));
			if (group < 0) return `no group name in ${order.join(' | ')}`;
			for (const c of CARDS) if (order.indexOf(c) > group) return `${c} is after the group in the saved order: ${order.join(' | ')}`;
			for (const o of OVALS) if (order.indexOf(o) < group) return `${o} is before the group in the saved order: ${order.join(' | ')}`;
			if (order.indexOf('TextBox 12') < group) return `the group was inserted after TextBox 12: ${order.join(' | ')}`;
			for (const [k, p] of points.entries()) {
				const id = await topId(page, p);
				if (!id || !id.startsWith('slide2.xml-group-0-')) return `after Ctrl+G circle ${k} paints under ${id}, not in the group`;
			}
			await page.keyboard.press('Control+Shift+g');
			const flat = await waitSaved(page, 'Ctrl+Shift+G removes the group', (x) => !hasGroup(x));
			const flatOrder = names(flat);
			const lastCard = flatOrder.indexOf('Rounded Rectangle 10');
			const ovals = OVALS.map((o) => flatOrder.indexOf(o));
			if (ovals[1] !== ovals[0] + 1 || ovals[2] !== ovals[0] + 2) return `ungrouped circles are not adjacent and in order: ${flatOrder.join(' | ')}`;
			if (ovals[0] !== lastCard + 1) return `ungroup did not put the circles at the group's slot: ${flatOrder.join(' | ')}`;
			for (const [k, p] of points.entries()) {
				const id = await topId(page, p);
				if (!id || id.includes('group')) return `after Ungroup circle ${k} still paints as ${id}`;
				const width = await page.evaluate(
					(n) => document.querySelector('nitro-pptx').shadowRoot.querySelector(`[data-element-id="ppt/slides/${n}"]`).getBoundingClientRect().width,
					id,
				);
				if (width > 100) return `after Ungroup circle ${k} is covered by a ${Math.round(width)}px shape (${id})`;
			}
			return null;
		},
	},
	{
		id: 'pptx.dragging-two-selected-shapes-is-one-undo-step',
		// Catches: a multi-shape drag committing one history step per shape, so one Ctrl+Z moves only one shape back and
		// leaves the pair out of step, and one Ctrl+Y then moves only one forward.
		fn: async (page) => {
			const ids = [2, 6];
			const home = await circleTops(page, ids);
			const savedHome = await slideXml(page);
			const points = await Promise.all(ids.map((i) => centre(page, i)));
			await selectAll(page, points);
			await page.mouse.move(points[1].x, points[1].y);
			await page.mouse.down();
			await page.mouse.move(points[1].x + 30, points[1].y + 80, { steps: 10 });
			await page.mouse.up();
			await waitTops(page, 'both circles moved', ids, (t) => t[0][1] > 440 && t[1][1] > 440);
			const xml = await waitSaved(page, 'the drag is saved', (x) => offOf(x, OVALS[0]) !== offOf(savedHome, OVALS[0]) && offOf(x, OVALS[1]) !== offOf(savedHome, OVALS[1]));
			// The mid-drag preview can still be on screen when the first frame past 440px is read (a late move frame);
			// the drag is committed once the saved file has it, so read the on-screen positions once the repaint stops.
			const moved = await settledTops(page, 'the committed drag is painted', ids);
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Ctrl+Z puts both circles back in the saved file', (x) => offOf(x, OVALS[0]) === offOf(savedHome, OVALS[0]) && offOf(x, OVALS[1]) === offOf(savedHome, OVALS[1]));
			await step('one Ctrl+Z puts both circles back on screen', page.waitForFunction(
				([list, want]) => {
					const sr = document.querySelector('nitro-pptx').shadowRoot;
					return list.every((n, k) => {
						const r = sr.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect();
						return `${Math.round(r.x)},${Math.round(r.y)}` === want[k];
					});
				},
				[ids, home],
				{ timeout: TIMEOUT, polling: 'raf' },
			).catch(async (e) => {
				throw new Error(`${e.message.split('\n')[0]} (now ${(await circleTops(page, ids)).join(' ')}, home ${home.join(' ')})`);
			}));
			await page.keyboard.press('Control+y');
			await waitSaved(page, 'one Ctrl+Y moves both circles again', (x) => offOf(x, OVALS[0]) === offOf(xml, OVALS[0]) && offOf(x, OVALS[1]) === offOf(xml, OVALS[1]));
			await step('one Ctrl+Y puts both circles back where the drag left them', page.waitForFunction(
				([list, want]) => {
					const sr = document.querySelector('nitro-pptx').shadowRoot;
					return list.every((n, k) => {
						const r = sr.querySelector(`[data-element-id$="slide2.xml-shape-${n}"]`).getBoundingClientRect();
						return `${Math.round(r.x)},${Math.round(r.y)}` === want[k];
					});
				},
				[ids, moved],
				{ timeout: TIMEOUT, polling: 'raf' },
			).catch(async (e) => {
				throw new Error(`${e.message.split('\n')[0]} (now ${(await circleTops(page, ids)).join(' ')}, want ${moved.join(' ')})`);
			}));
			return null;
		},
	},
	{
		id: 'pptx.arrow-nudging-two-selected-shapes-is-one-undo-step',
		// Catches: an arrow-key nudge over a multi-selection committing one history step per shape, so one Ctrl+Z puts
		// only one of the pair back.
		fn: async (page) => {
			const ids = [2, 6];
			const home = await circleTops(page, ids);
			const savedHome = await slideXml(page);
			const points = await Promise.all(ids.map((i) => centre(page, i)));
			await selectAll(page, points);
			await page.keyboard.press('ArrowDown');
			await waitSaved(page, 'the nudge is saved', (x) => offOf(x, OVALS[0]) !== offOf(savedHome, OVALS[0]) && offOf(x, OVALS[1]) !== offOf(savedHome, OVALS[1]));
			await page.keyboard.press('Control+z');
			await waitSaved(page, 'one Ctrl+Z puts both circles back in the saved file', (x) => offOf(x, OVALS[0]) === offOf(savedHome, OVALS[0]) && offOf(x, OVALS[1]) === offOf(savedHome, OVALS[1]));
			const back = await circleTops(page, ids);
			if (back.join(' ') !== home.join(' ')) return `after one Ctrl+Z the circles are at ${back.join(' ')}, want ${home.join(' ')}`;
			return null;
		},
	},
];

export async function runPptxGroupUndoChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg || '' });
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
	const summary = `pptx group undo: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runPptxGroupUndoChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
