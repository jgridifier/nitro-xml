// SPDX-License-Identifier: MIT
/**
 * Repair on open in Chromium (Office's "We found a problem with some content ... recover as much as we can").
 * The damaged workbook is built here in memory (a real fixture with its sheet cut off mid-row) and served by a
 * route. Checks: the yellow notice appears with its details, `nitro-repaired` fires once with the notes, the
 * notice is dismissible, Details works by click (also across a chrome rebuild) and by keyboard, and save then reopen is clean (no notice, no event, valid sheet).
 * Waits on state only (a node-side poll, one animation frame at a time): never an async waitForFunction, no sleeps.
 * Run: node tests/interaction/repair-on-open.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * REPAIR_SHOTS=<dir> also writes DPR 1 screenshots of the notice there.
 */
import { readFileSync, mkdirSync } from 'node:fs';
import { deflateRawSync, crc32 } from 'node:zlib';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE = join(HERE, '../../fixtures/generated/xlsx/cells_1k.xlsx');
const DOCX = join(HERE, '../../fixtures/generated/docx/review_kinds.docx');
const PPTX = join(HERE, '../../fixtures/generated/pptx/painter_placeholder.pptx');
const SHEET = 'xl/worksheets/sheet1.xml';

function zip(entries) {
	const out = [];
	const cd = [];
	let off = 0;
	for (const [name, data] of entries) {
		const raw = Buffer.from(name);
		const packed = deflateRawSync(data);
		const h = Buffer.alloc(30);
		h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt16LE(8, 8);
		h.writeUInt32LE(crc32(data), 14); h.writeUInt32LE(packed.length, 18); h.writeUInt32LE(data.length, 22); h.writeUInt16LE(raw.length, 26);
		out.push(h, raw, packed);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt16LE(8, 10);
		c.writeUInt32LE(crc32(data), 16); c.writeUInt32LE(packed.length, 20); c.writeUInt32LE(data.length, 24); c.writeUInt16LE(raw.length, 28); c.writeUInt32LE(off, 42);
		cd.push(c, raw);
		off += 30 + raw.length + packed.length;
	}
	const cdBuf = Buffer.concat(cd);
	const e = Buffer.alloc(22);
	e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(entries.length, 8); e.writeUInt16LE(entries.length, 10); e.writeUInt32LE(cdBuf.length, 12); e.writeUInt32LE(off, 16);
	return Buffer.concat([...out, cdBuf, e]);
}

// The fixture with its only sheet cut off two thirds of the way through.
const DAMAGED = (() => {
	const z = zipEntries(readFileSync(FIXTURE));
	const entries = Object.entries(z).map(([name, get]) => {
		const data = get();
		return [name, name === SHEET ? data.subarray(0, Math.floor((data.length * 2) / 3)) : data];
	});
	return zip(entries);
})();
const CLEAN = readFileSync(FIXTURE);
/** A fixture with one part cut off two thirds of the way through. */
const cutPart = (file, part) => {
	const z = zipEntries(readFileSync(file));
	return zip(Object.entries(z).map(([name, get]) => {
		const data = get();
		return [name, name === part ? data.subarray(0, Math.floor((data.length * 2) / 3)) : data];
	}));
};
const DAMAGED_DOCX = cutPart(DOCX, 'word/document.xml');
const DAMAGED_PPTX = cutPart(PPTX, 'ppt/slides/slide1.xml');

const PAGE = `<!doctype html><meta charset="utf-8"><body style="margin:0">
<nitro-xlsx readonly="false" style="height:480px"></nitro-xlsx>
<nitro-docx readonly="false" style="height:480px;display:none"></nitro-docx>
<nitro-pptx readonly="false" style="height:480px;display:none"></nitro-pptx>
<script type="module">
import { initCore, defineNitroXlsx, defineNitroDocx, defineNitroPptx } from './nitro-xml/loader/index.js';
await initCore({ fontSource: false });
defineNitroXlsx();
defineNitroDocx();
defineNitroPptx();
window.__repaired = [];
for (const tag of ['nitro-xlsx', 'nitro-docx', 'nitro-pptx']) {
  document.querySelector(tag).addEventListener('nitro-repaired', (e) => window.__repaired.push(e.detail));
}
window.__load = async (url, tag = 'nitro-xlsx') => {
  const el = document.querySelector(tag);
  el.style.display = '';
  const buf = await (await fetch(url)).arrayBuffer();
  return el.loadBuffer(buf, 'x.' + tag.slice(6)).then(() => 'ok', (e) => 'rejected:' + (e && e.code));
};
// Re-render the chrome the way the product does when the editor chrome or a frame replaces it.
window.__refreshChrome = async (tag) => {
  const { applyChromePatch } = await import('./nitro-xml/loader/lazy/chrome-patch.js');
  const ch = document.querySelector(tag)._ch;
  applyChromePatch(ch, { h: ch.innerHTML });
};
window.__ready = true;
</script>`;

const FILES = { '/demo/damaged.xlsx': DAMAGED, '/demo/clean.xlsx': CLEAN, '/demo/damaged.docx': DAMAGED_DOCX, '/demo/damaged.pptx': DAMAGED_PPTX };

const frame = (page) => page.evaluate(() => new Promise(requestAnimationFrame));
const NOTICE = '[part~="repair-notice"]';
/** Read the notice from the element's shadow tree: its text, whether it is shown, and the details state. */
const readNotice = (page, tag = 'nitro-xlsx') =>
	page.evaluate(([sel, tag]) => {
		const find = (root) => {
			const hit = root.querySelector(sel);
			if (hit) return hit;
			for (const e of root.querySelectorAll('*')) if (e.shadowRoot) { const h = find(e.shadowRoot); if (h) return h; }
			return null;
		};
		const bar = find(document.querySelector(tag).shadowRoot);
		if (!bar) return null;
		const details = bar.querySelector('[data-a="repair-details"]');
		const list = bar.querySelector('[part~="repair-details"]');
		return {
			text: bar.querySelector('.rm').textContent,
			role: bar.getAttribute('role'),
			shown: bar.getBoundingClientRect().height > 0,
			expanded: details.getAttribute('aria-expanded'),
			listShown: list.getBoundingClientRect().height > 0,
			list: list.textContent,
			yellow: getComputedStyle(bar).backgroundColor,
		};
	}, [NOTICE, tag]);

async function untilNotice(page, label, ok = (n) => !!n, tag = 'nitro-xlsx') {
	let v = await readNotice(page, tag);
	for (let i = 0; i < 1500 && !ok(v); i++) {
		await frame(page);
		v = await readNotice(page, tag);
	}
	if (!ok(v)) throw new Error(`${label}: last seen ${JSON.stringify(v)}`);
	return v;
}
/** Where keyboard focus is inside the element: the document surface (or its input proxy), the chrome, or nowhere. */
const whereIsFocus = (tag) => {
	const el = document.querySelector(tag);
	const a = el.shadowRoot.activeElement;
	if (!a) return 'nowhere';
	return el._ch && el._ch.contains(a) ? 'chrome' : 'document';
};
/** After Dismiss, focus goes back to the document (grid, body caret or slide), as in Office's message bar. */
const untilFocusInDocument = (page, tag) =>
	pollUntil(page, whereIsFocus, tag, (v) => v === 'document', { timeout: 15_000, label: `${tag}: focus returns to the document` });
const saveBytes = (page) => page.evaluate(async () => Array.from(await document.querySelector('nitro-xlsx').save()));
const shot = async (page, name) => {
	if (process.env.REPAIR_SHOTS) {
		mkdirSync(process.env.REPAIR_SHOTS, { recursive: true });
		await page.screenshot({ path: join(process.env.REPAIR_SHOTS, name), clip: { x: 0, y: 0, width: 1280, height: 280 } });
	}
};


/** How many times the unsaved-changes tracker has asked the worker about the document (a `save` or an `edit-pos` request). */
const POSTS = `window.__posts = [];
const post = Worker.prototype.postMessage;
Worker.prototype.postMessage = function (m, ...r) { if (m && m.type) window.__posts.push(m.type); return post.call(this, m, ...r); };`;
const trackerAsks = (page) => page.evaluate(() => window.__posts.filter((t) => t === 'save' || t === 'edit-pos').length);
const DAMAGED_URL = { 'nitro-xlsx': './damaged.xlsx', 'nitro-docx': './damaged.docx', 'nitro-pptx': './damaged.pptx' };
async function dirtyAfter(page, act, tag = 'nitro-xlsx') {
	if ((await page.evaluate(([u, t]) => window.__load(u, t), [DAMAGED_URL[tag], tag])) !== 'ok') throw new Error(`${tag}: the damaged file did not open`);
	await untilNotice(page, `${tag} repair notice`, (v) => !!v, tag);
	await pollUntil(page, (t) => document.querySelector(t).dirty === true, tag, (v) => v, { timeout: 15_000, label: `${tag}: repaired file starts dirty` });
	await page.evaluate(async (t) => { await document.querySelector(t).save(); }, tag);
	await pollUntil(page, (t) => document.querySelector(t).dirty === false, tag, (v) => v, { timeout: 15_000, label: `${tag}: clean after save` });
	// The editor chrome swaps in a round trip after open and would take a click that lands before it: let the DOM settle.
	let last = -1;
	for (let still = 0; still < 10; ) {
		await frame(page);
		const n = await page.evaluate((t) => document.querySelector(t).shadowRoot.innerHTML.length, tag);
		still = n === last ? still + 1 : 0;
		last = n;
	}
	await act();
	const asked = await trackerAsks(page);
	await page.evaluate((t) => document.querySelector(t).dispatchEvent(new Event('pointerup', { bubbles: true })), tag);
	await pollUntil(page, () => window.__posts.filter((t) => t === 'save' || t === 'edit-pos').length, null, (n) => n > asked, { timeout: 15_000, label: `${tag}: the tracker looks again` });
	return page.evaluate(async (t) => {
		const el = document.querySelector(t);
		await el.shellAction('ui');
		return el.dirty;
	}, tag);
}

const CHECKS = [
	{
		id: 'repair.notice-shows-and-lists-what-was-repaired',
		// Catches: a sheet cut off mid-row opening with no word to the user, or a notice that cannot say which part.
		fn: async (page) => {
			if ((await page.evaluate(() => window.__load('./damaged.xlsx'))) !== 'ok') return 'the damaged file did not open';
			const n = await untilNotice(page, 'repair notice');
			if (!n.shown) return 'notice is in the DOM but not visible';
			if (n.text !== "This file was repaired. Some content couldn't be read.") return `notice text: ${n.text}`;
			if (n.role !== 'status') return `notice role ${n.role}, want status`;
			if (n.expanded !== 'false' || n.listShown) return 'details should start collapsed';
			if (!/rgb\(255, 244, 206\)/.test(n.yellow)) return `notice is not the warning colour: ${n.yellow}`;
			await shot(page, 'repair-notice.png');
			// Keyboard: focus Details and press Enter.
			await page.locator(`${NOTICE} [data-a="repair-details"]`).focus();
			await page.keyboard.press('Enter');
			const open = await untilNotice(page, 'details expanded', (v) => v && v.expanded === 'true' && v.listShown);
			if (!/xl\/worksheets\/sheet1\.xml/.test(open.list) || !/truncated/.test(open.list)) return `details do not name the part: ${open.list}`;
			await shot(page, 'repair-notice-details.png');
			return null;
		},
	},
	{
		id: 'repair.event-fires-once-with-the-notes',
		// Catches: no nitro-repaired event, one event per chrome refresh, or notes without part and what.
		fn: async (page) => {
			await page.evaluate(() => window.__load('./damaged.xlsx'));
			await untilNotice(page, 'repair notice');
			// Let several chrome refreshes pass (details toggles re-render the notice): still one event.
			await page.locator(`${NOTICE} [data-a="repair-details"]`).click();
			await untilNotice(page, 'details expanded', (v) => v && v.expanded === 'true');
			for (let i = 0; i < 5; i++) await frame(page);
			const events = await page.evaluate(() => window.__repaired);
			if (events.length !== 1) return `${events.length} nitro-repaired events, want 1: ${JSON.stringify(events)}`;
			const hit = events[0].notes.find((x) => x.part === 'xl/worksheets/sheet1.xml' && x.what === 'truncated');
			if (!hit || !hit.detail) return `no truncated note for sheet1: ${JSON.stringify(events[0])}`;
			return null;
		},
	},
	{
		id: 'repair.details-click-survives-a-chrome-refresh',
		// Catches: a click on Details lost because the chrome was re-rendered between press and release (WebKit and Firefox send no click when the pressed node is gone; Chromium timing hid it).
		fn: async (page) => {
			await page.evaluate(() => window.__load('./damaged.xlsx'));
			await untilNotice(page, 'repair notice');
			const box = await page.locator(`${NOTICE} [data-a="repair-details"]`).boundingBox();
			await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
			await page.mouse.down();
			await page.evaluate(() => window.__refreshChrome('nitro-xlsx'));
			await page.mouse.up();
			await untilNotice(page, 'details expanded by a press across a refresh', (v) => v && v.expanded === 'true' && v.listShown);
			return null;
		},
	},
	{
		id: 'repair.notice-does-not-move-when-the-editor-chrome-loads',
		// Catches: the notice showing in the read-only chrome and then jumping down when the ribbon loads, so a click aimed at Details lands on another control or ends elsewhere.
		fn: async (page) => {
			await page.evaluate(() => window.__load('./damaged.xlsx'));
			await untilNotice(page, 'repair notice');
			const top = () => page.evaluate(() => {
				const find = (root) => {
					const hit = root.querySelector('[part~="repair-notice"]');
					if (hit) return hit;
					for (const e of root.querySelectorAll('*')) if (e.shadowRoot) { const h = find(e.shadowRoot); if (h) return h; }
					return null;
				};
				const bar = find(document.querySelector('nitro-xlsx').shadowRoot);
				return bar ? Math.round(bar.getBoundingClientRect().top) : null;
			});
			const first = await top();
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb'), null, (v) => v, { timeout: 15_000, label: 'editor chrome loaded' });
			const later = await top();
			if (first !== later) return `the notice moved from ${first}px to ${later}px when the editor chrome loaded`;
			return null;
		},
	},
	{
		id: 'repair.details-toggles-from-the-keyboard-and-keeps-focus',
		// Catches: Space not toggling Details, aria-expanded not following, or focus dropping to the page when the notice re-renders.
		fn: async (page) => {
			await page.evaluate(() => window.__load('./damaged.xlsx'));
			await untilNotice(page, 'repair notice');
			const btn = page.locator(`${NOTICE} [data-a="repair-details"]`);
			const focusedAction = () => {
				const a = document.querySelector('nitro-xlsx').shadowRoot.activeElement;
				return a && a.dataset ? a.dataset.a || '' : '';
			};
			await btn.focus();
			await page.keyboard.press('Space');
			await untilNotice(page, 'details expanded by Space', (v) => v && v.expanded === 'true' && v.listShown);
			await pollUntil(page, focusedAction, null, (v) => v === 'repair-details', { timeout: 15_000, label: 'focus stays on Details after it toggles' });
			await page.keyboard.press('Space');
			await untilNotice(page, 'details collapsed by Space', (v) => v && v.expanded === 'false' && !v.listShown);
			await pollUntil(page, focusedAction, null, (v) => v === 'repair-details', { timeout: 15_000, label: 'focus stays on Details after it collapses' });
			// A refresh that changes nothing in the notice leaves focus on the button too.
			await page.evaluate(() => window.__refreshChrome('nitro-xlsx'));
			if ((await page.evaluate(focusedAction)) !== 'repair-details') return 'a chrome refresh moved focus off Details';
			return null;
		},
	},
	{
		id: 'repair.notice-is-dismissible',
		// Catches: a notice that cannot be closed, one that comes back on the next refresh, or focus left on the removed button.
		fn: async (page) => {
			await page.evaluate(() => window.__load('./damaged.xlsx'));
			await untilNotice(page, 'repair notice');
			await page.locator(`${NOTICE} [data-a="repair-dismiss"]`).click();
			await untilNotice(page, 'notice dismissed', (v) => v === null);
			await untilFocusInDocument(page, 'nitro-xlsx');
			// A zoom click refreshes the chrome: the dismissed notice must stay away.
			await page.locator('[data-a="zoom-in"]').first().click();
			for (let i = 0; i < 5; i++) await frame(page);
			if (await readNotice(page)) return 'the dismissed notice came back';
			return null;
		},
	},
	{
		id: 'repair.details-toggle-and-dismiss-are-not-edits',
		// Catches: opening or closing Details, or dismissing the notice, counted as an edit, so a user who only looked gets a "save changes?" prompt.
		fn: async (page) => {
			for (const tag of ['nitro-xlsx', 'nitro-docx', 'nitro-pptx']) {
				const dirty = await dirtyAfter(page, async () => {
					await page.locator(`${tag} ${NOTICE} [data-a="repair-details"]`).click();
					await untilNotice(page, `${tag} details expanded`, (v) => v && v.expanded === 'true', tag);
					await page.locator(`${tag} ${NOTICE} [data-a="repair-details"]`).click();
					await untilNotice(page, `${tag} details collapsed`, (v) => v && v.expanded === 'false', tag);
					await page.locator(`${tag} ${NOTICE} [data-a="repair-dismiss"]`).click();
					await untilNotice(page, `${tag} notice dismissed`, (v) => v === null, tag);
				}, tag);
				if (dirty) return `${tag}: toggling Details and dismissing the notice marked the document changed`;
			}
			return null;
		},
	},
	{
		id: 'repair.save-then-reopen-is-clean',
		// Catches: save writing the damaged sheet back, the repaired file not counting as changed, or a second repair on reopen.
		fn: async (page) => {
			await page.evaluate(() => window.__load('./damaged.xlsx'));
			await untilNotice(page, 'repair notice');
			await pollUntil(page, () => document.querySelector('nitro-xlsx').dirty === true, null, (v) => v, { timeout: 15_000, label: 'repaired file is dirty' });
			const bytes = Buffer.from(await saveBytes(page));
			const sheet = zipEntries(bytes)[SHEET]?.().toString('utf8') ?? '';
			if (!sheet.trimEnd().endsWith('</worksheet>')) return `the saved sheet is still cut off: ...${sheet.slice(-60)}`;
			if (!/<c r="A1"/.test(sheet)) return 'the saved sheet lost its first cells';
			// Reopen what was saved.
			await page.evaluate(() => { window.__repaired.length = 0; });
			await page.route('**/saved.xlsx', (r) => r.fulfill({ contentType: 'application/octet-stream', body: bytes }));
			if ((await page.evaluate(() => window.__load('./saved.xlsx'))) !== 'ok') return 'the saved file did not reopen';
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, (v) => v, { timeout: 15_000, label: 'grid painted' });
			for (let i = 0; i < 5; i++) await frame(page);
			if (await readNotice(page)) return 'the reopened file still shows the repair notice';
			const again = await page.evaluate(() => window.__repaired.length);
			if (again !== 0) return `reopen fired ${again} nitro-repaired events`;
			if (await page.evaluate(() => document.querySelector('nitro-xlsx').dirty)) return 'the reopened file is dirty';
			return null;
		},
	},
	{
		id: 'repair.docx-and-pptx-open-with-a-notice-and-the-event',
		// Catches: a cut-off document body or slide refusing to open, or opening without a word to the user.
		fn: async (page) => {
			for (const [tag, url, part] of [
				['nitro-docx', './damaged.docx', 'word/document.xml'],
				['nitro-pptx', './damaged.pptx', 'ppt/slides/slide1.xml'],
			]) {
				await page.evaluate(() => { window.__repaired.length = 0; });
				const r = await page.evaluate(([u, t]) => window.__load(u, t), [url, tag]);
				if (r !== 'ok') return `${tag}: the damaged file did not open (${r})`;
				const n = await untilNotice(page, `${tag} repair notice`, (v) => !!v, tag);
				if (!n.shown || n.text !== "This file was repaired. Some content couldn't be read.") return `${tag}: notice ${JSON.stringify(n)}`;
				const events = await page.evaluate(() => window.__repaired);
				if (events.length !== 1 || !events[0].notes.some((x) => x.part === part && x.what === 'truncated')) return `${tag}: events ${JSON.stringify(events)}`;
				await page.locator(`${tag} ${NOTICE} [data-a="repair-dismiss"]`).click();
				await untilNotice(page, `${tag} notice dismissed`, (v) => v === null, tag);
				await untilFocusInDocument(page, tag);
			}
			return null;
		},
	},
	{
		id: 'repair.clean-file-shows-no-notice',
		// Catches: false positives (a healthy file reported as repaired, or marked dirty).
		fn: async (page) => {
			await page.evaluate(() => window.__load('./clean.xlsx'));
			await pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'), null, (v) => v, { timeout: 15_000, label: 'grid painted' });
			for (let i = 0; i < 5; i++) await frame(page);
			if (await readNotice(page)) return 'a healthy file shows the repair notice';
			if ((await page.evaluate(() => window.__repaired.length)) !== 0) return 'a healthy file fired nitro-repaired';
			if (await page.evaluate(() => document.querySelector('nitro-xlsx').dirty)) return 'a healthy file is dirty';
			return null;
		},
	},
];

export async function runRepairOnOpenChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 });
					const page = await context.newPage();
					await page.addInitScript(POSTS);
					await page.route('**/repair.html', (r) => r.fulfill({ contentType: 'text/html', body: PAGE }));
					for (const [path, body] of Object.entries(FILES)) await page.route(`**${path}`, (r) => r.fulfill({ contentType: 'application/octet-stream', body }));
					let msg;
					try {
						await page.goto(`${server.url}/repair.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
						await pollUntil(page, () => window.__ready === true, null, (v) => v, { timeout: 30_000, label: 'page ready' });
						msg = await c.fn(page);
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
	const summary = `repair on open: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runRepairOnOpenChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
