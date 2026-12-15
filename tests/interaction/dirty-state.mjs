// SPDX-License-Identifier: MIT
/**
 * Unsaved-changes state, each format, Chromium. The engine names the document state its undo history is at;
 * "dirty" is that name differing from the one taken at the last save, so it never serialises the document.
 * Per format: typing marks dirty, undo back to the saved state reads clean, redo dirty again, Save clean, undo
 * past the save dirty; a selection change stays clean (docx zoom too; a docx Track Changes toggle and an xlsx zoom change are saved or Word-dirty settings outside the undo stack, so they go dirty until saved); and no `save` request reaches the worker while
 * typing 20 keys (counted on `Worker.prototype.postMessage`). xlsx also drags a header border (a resize is an edit).
 * Run: node tests/interaction/dirty-state.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * DIRTY_THROTTLE=<rate> slows the page's CPU by that factor (Chromium), to meet a slow runner's timing on a fast machine.
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, pollUntil, TAGS } from './lib.mjs';
import { DAMAGED, DAMAGED_DOCX, DAMAGED_PPTX } from './repair-on-open.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TYPED = 'abcdefghijklmnopqrst'; // 20 keys

const postedCount = (page, type) => page.evaluate((t) => window.__posts.filter((x) => x === t).length, type);
const dirtyNow = (page, fmt) =>
	page.evaluate((tag) => ({ el: document.querySelector(tag).dirty === true, frame: !!document.querySelector('.ox')?.hasAttribute('data-dirty') }), TAGS[fmt]);

/** Wait until the element and the frame both read `want`. */
export const expectDirty = (page, fmt, want, label) =>
	pollUntil(page, (tag) => ({ el: document.querySelector(tag).dirty === true, frame: !!document.querySelector('.ox')?.hasAttribute('data-dirty') }), TAGS[fmt],
		(s) => s.el === want && s.frame === want, { label, timeout: 15_000 });

/**
 * Prove the state stays clean: make every tracker query now, wait for each query to have been posted, then round-trip
 * the worker once so every reply has been handled before the state is read.
 */
async function stillState(page, fmt, want, label) {
	const before = await postedCount(page, 'edit-pos');
	const trackers = await page.evaluate((tag) => {
		const el = document.querySelector(tag);
		for (const touch of el._dirtyTouch) touch();
		return el._dirtyTouch.size;
	}, TAGS[fmt]);
	await pollUntil(page, () => window.__posts.filter((x) => x === 'edit-pos').length, null, (n) => n >= before + trackers, { label: `${label}: tracker queries`, timeout: 15_000 });
	await page.evaluate(async (tag) => { await document.querySelector(tag).shellAction('ui'); }, TAGS[fmt]);
	const s = await dirtyNow(page, fmt);
	if (s.el !== want || s.frame !== want) throw new Error(`${label}: element ${s.el}, frame ${s.frame}, want ${want}`);
}

/** The engine drains typed keys asynchronously: undo only once every one has landed on the page. */
const typedLanded = (page, fmt) =>
	pollUntil(page, ([tag, text]) => (document.querySelector(tag).shadowRoot.textContent || '').includes(text), [TAGS[fmt], TYPED], Boolean, { label: 'the typed text to land', timeout: 30_000 });

export const save = (page, fmt) => page.evaluate(async (tag) => { await document.querySelector(tag).download('dirty-state'); }, TAGS[fmt]);

/** The shared script once the format's `edit(page)` has been typed into. */
async function script(page, fmt, { edit, view, click }) {
	await stillState(page, fmt, false, 'untouched document');
	// A real pointer click that edits nothing leaves the document clean (it once read dirty about 350 ms later).
	await click();
	await stillState(page, fmt, false, 'a plain click on an unedited document');
	const mark = await page.evaluate(() => window.__posts.length);
	await edit(page);
	await expectDirty(page, fmt, true, 'typing');
	const heavy = await page.evaluate((m) => window.__posts.slice(m).filter((x) => x === 'save' || x === 'original-bytes').length, mark);
	if (heavy) throw new Error(`${heavy} save request(s) reached the worker while typing`);
	await page.keyboard.press('Control+z');
	await expectDirty(page, fmt, false, 'undo back to the opened state');
	await page.keyboard.press('Control+y');
	await expectDirty(page, fmt, true, 'redo');
	await save(page, fmt);
	await expectDirty(page, fmt, false, 'save');
	await view(page);
	await stillState(page, fmt, false, 'view-only changes after save');
	await page.keyboard.press('Control+z');
	await expectDirty(page, fmt, true, 'undo past the saved state');
	await page.keyboard.press('Control+y');
	await expectDirty(page, fmt, false, 'redo back onto the saved state');
}

const xlsxCell = (page, c, r) =>
	inEl(page, 'xlsx', (el, sr, a) => {
		const hd = (kind, i) => [...sr.querySelectorAll(`.xg-hdr-${kind} .xg-hd`)].find((h) => +h.dataset.index === i)?.getBoundingClientRect();
		const col = hd('col', a.c), row = hd('row', a.r);
		return col && row ? { x: (col.left + col.right) / 2, y: (row.top + row.bottom) / 2 } : null;
	}, { c, r });

/** Column D's header box and the header band's, as drawn now. */
const columnD = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const hd = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === 3);
		const box = sr.querySelector('.xg-hbox-col');
		if (!hd || !box) return null;
		const r = hd.getBoundingClientRect(), b = box.getBoundingClientRect();
		return { left: r.left, right: r.right, width: r.width, top: b.top, bottom: b.bottom };
	});

const FORMATS = {
	xlsx: async (page) => {
		const at = async (c, r) => {
			const p = await xlsxCell(page, c, r);
			if (!p) throw new Error(`no cell ${c},${r}`);
			return p;
		};
		await pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-hdr-row .xg-hd').length, null, (n) => n > 5, { label: 'grid headers' });
		await script(page, 'xlsx', {
			click: async () => {
				const p = await at(3, 5);
				await page.mouse.click(p.x, p.y);
			},
			edit: async () => {
				const p = await at(1, 2);
				await page.mouse.click(p.x, p.y);
				await page.keyboard.type(TYPED);
				await page.keyboard.press('Enter');
				await typedLanded(page, 'xlsx');
			},
			view: async () => {
				const p = await at(2, 4);
				await page.mouse.click(p.x, p.y);
			},
		});
		// The sheet is saved with its zoomScale, a change outside the undo stack that a save writes: modified until saved.
		await page.evaluate(async () => {
			const el = document.querySelector('nitro-xlsx');
			await el.shellAction('zoom-set', '150');
			await el.shellAction('zoom-save');
		});
		await expectDirty(page, 'xlsx', true, 'a zoom change (saved as zoomScale)');
		await save(page, 'xlsx');
		await expectDirty(page, 'xlsx', false, 'save after the zoom change');
		// A header drag is an edit that no key or clipboard event announces. Aim it at the border as drawn once the layout
		// has settled: the default column is 64px, 96px at the 150% just saved, and the header band reads the same on two
		// polls in a row (the dirty flags above say nothing about whether the grid has been laid out at the new zoom).
		let last = '';
		const hdr = await pollUntil(page, () => {
			const sr = document.querySelector('nitro-xlsx').shadowRoot;
			const hd = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === 3);
			const box = sr.querySelector('.xg-hbox-col');
			if (!hd || !box) return null;
			const r = hd.getBoundingClientRect(), b = box.getBoundingClientRect();
			return { x: r.right - 2, y: (b.top + b.bottom) / 2, width: r.width, key: [r.left, r.right, b.top, b.bottom].join() };
		}, null, (g) => {
			const steady = !!g && g.width === 96 && g.key === last;
			last = g ? g.key : '';
			return steady;
		}, { label: 'column D laid out at 150% zoom', timeout: 15_000 });
		// Say what became of the drag if it never reads dirty: no edit issued (the press missed the border), an edit
		// issued and still waiting (dropped), refused, or applied (the column is wider) with the tracker missing it.
		await page.evaluate(() => {
			const d = document.querySelector('nitro-xlsx').document;
			const issue = Object.getPrototypeOf(d).applyEdit;
			window.__resize = { issued: 0, settled: [], pointer: [] };
			d.applyEdit = function (spec) {
				window.__resize.issued++;
				const p = issue.call(this, spec);
				p.then(() => window.__resize.settled.push('applied'), (e) => window.__resize.settled.push(`refused: ${e && e.message}`));
				return p;
			};
			for (const t of ['pointerdown', 'pointerup', 'pointercancel', 'lostpointercapture']) {
				window.addEventListener(t, (e) => {
					const hit = e.composedPath()[0];
					window.__resize.pointer.push(`${t}@${Math.round(e.clientX)},${Math.round(e.clientY)} on ${(hit && (hit.className || hit.localName)) || '?'}`);
				}, true);
			}
		});
		await page.mouse.move(hdr.x, hdr.y);
		// The product's own hit test must see the border under the pointer (it shows the resize cursor) before the press.
		await pollUntil(page, () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.v').style.cursor, null, (c) => c === 'col-resize', { label: `the resize cursor over the D|E border at ${Math.round(hdr.x)},${Math.round(hdr.y)}`, timeout: 15_000 });
		await page.mouse.down();
		await page.mouse.move(hdr.x + 60, hdr.y, { steps: 6 });
		await page.mouse.up();
		try {
			await expectDirty(page, 'xlsx', true, 'header-drag column resize');
		} catch (e) {
			const r = await page.evaluate(() => window.__resize);
			throw new Error(`${e.message}; column D ${hdr.width}px -> ${(await columnD(page))?.width}px, edits issued ${r.issued}, settled [${r.settled.join(', ')}], pointer [${r.pointer.join('; ')}]`);
		}
		await page.keyboard.press('Control+z');
		await expectDirty(page, 'xlsx', false, 'undo of the column resize');
	},
	docx: async (page) => {
		const line = () => page.evaluate(() => {
			const lines = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')];
			const l = lines.find((n) => (n.textContent || '').includes('This sample')) || lines[0];
			const r = l.getBoundingClientRect();
			return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
		});
		await script(page, 'docx', {
			click: async () => {
				const p = await line();
				await page.mouse.click(p.x + 200, p.y); // apart from the edit's click, so the two are not a double-click
			},
			edit: async () => {
				const p = await line();
				await page.mouse.click(p.x, p.y);
				await pollUntil(page, () => !!document.querySelector('nitro-docx').shadowRoot.activeElement, null, Boolean, { label: 'docx input focus' });
				await page.keyboard.type(TYPED);
				await typedLanded(page, 'docx');
			},
			view: async () => {
				await page.evaluate(async () => { await document.querySelector('nitro-docx').shellAction('zoom-set', '1.25'); });
				const p = await line();
				await page.mouse.click(p.x + 40, p.y);
			},
		});
		// Word marks the document modified when Track Changes is toggled; it is not an undo step.
		await page.evaluate(async () => { await document.querySelector('nitro-docx').shellAction('cmd', 'review.track-toggle'); });
		await expectDirty(page, 'docx', true, 'toggling Track Changes');
		await save(page, 'docx');
		await expectDirty(page, 'docx', false, 'save after toggling Track Changes');
	},
	pptx: async (page) => {
		const word = () => page.evaluate(() => {
			for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
				if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
					const rng = document.createRange();
					rng.setStart(s.firstChild, 0);
					rng.setEnd(s.firstChild, 3);
					const b = rng.getBoundingClientRect();
					return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
				}
			}
			return null;
		});
		// Catches: a "save request while typing" that is the deck's own open finishing late (slow WebKit): the demo shows the first paint, and
		// the test starts, before the open is over. The open then asks the edit worker for the journal's original bytes (`_ej`) and starts the rail's hidden
		// read-only renderer (`ui.opened`), which opens a second document and asks that worker for its original bytes. Wait for both before counting.
		await pollUntil(page, () => {
			const main = document.querySelector('nitro-pptx');
			const rail = document.querySelector('nitro-pptx[aria-hidden=true][readonly]');
			return !!(main && main._d && main._d._journal && rail && rail.document);
		}, null, Boolean, { label: 'the deck to finish opening (journal and the rail thumbnail renderer)', timeout: 30_000 });
		await script(page, 'pptx', {
			click: async () => {
				const p = await word();
				await page.mouse.click(p.x, p.y);
			},
			edit: async () => {
				const p = await word();
				await page.mouse.dblclick(p.x, p.y);
				await pollUntil(page, () => !!document.querySelector('nitro-pptx').shadowRoot.activeElement, null, Boolean, { label: 'pptx input focus' });
				await page.keyboard.press('End');
				await page.keyboard.type(TYPED);
				await typedLanded(page, 'pptx');
			},
			view: async () => {
				await page.evaluate(async () => { await document.querySelector('nitro-pptx').shellAction('zoom-set', '1.25'); });
				const p = await word();
				await page.mouse.click(p.x, p.y);
			},
		});
	},
};

/** Leave the open document edited (dirty), by typing as a user would. */
export const EDIT = {
	xlsx: async (page) => {
		const p = await xlsxCell(page, 1, 2);
		await page.mouse.click(p.x, p.y);
		await page.keyboard.type(TYPED);
		await page.keyboard.press('Enter');
		await typedLanded(page, 'xlsx');
	},
	docx: async (page) => {
		const p = await page.evaluate(() => {
			const l = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes('This sample'));
			const r = l.getBoundingClientRect();
			return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
		});
		await page.mouse.click(p.x, p.y);
		await pollUntil(page, () => !!document.querySelector('nitro-docx').shadowRoot.activeElement, null, Boolean, { label: 'docx input focus', timeout: 15_000 });
		await page.keyboard.type(TYPED);
		await typedLanded(page, 'docx');
	},
	pptx: async (page) => {
		const p = await page.evaluate(() => {
			for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
				if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
					const rng = document.createRange();
					rng.setStart(s.firstChild, 0);
					rng.setEnd(s.firstChild, 3);
					const b = rng.getBoundingClientRect();
					return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
				}
			}
			return null;
		});
		await page.mouse.dblclick(p.x, p.y);
		await pollUntil(page, () => !!document.querySelector('nitro-pptx').shadowRoot.activeElement, null, Boolean, { label: 'pptx input focus', timeout: 15_000 });
		await page.keyboard.press('End');
		await page.keyboard.type(TYPED);
		await typedLanded(page, 'pptx');
	},
};
const OTHER = { xlsx: 'fixtures/generated/xlsx/cells_100k.xlsx', docx: 'demo/samples/notes.docx', pptx: 'demo/samples/deck.pptx' };

/**
 * Catches: a document opened with loadBuffer into an element whose earlier document was edited reading "Unsaved changes" (the ribbon's tracker kept the old document's baseline), and the
 * tracker's in-flight edit-pos rejected "document disposed" as a nitro-error when the new workbook replaced the old (xlsx.find-replace.large-sheet-stays-responsive).
 * Edit, then replace the document by loadBuffer (the host API path, not the demo's Open button): the new document reads clean on the element and
 * the frame, and nothing reaches `nitro-error`. For xlsx the tracker's `edit-pos` query is held unanswered (the worker never sees it) while the old handle is disposed,
 * so the race is deterministic, not a timing window.
 */
const editThenReopen = (fmt) => async (page) => {
	const tag = TAGS[fmt];
	await page.evaluate((t) => {
		window.__errs = [];
		document.querySelector(t).addEventListener('nitro-error', (e) => window.__errs.push(`${e.detail.code}: ${e.detail.message}`));
	}, tag);
	await EDIT[fmt](page);
	await expectDirty(page, fmt, true, 'an edit before the reopen');
	await stillState(page, fmt, true, 'the edit, settled in every tracker'); // every tracker has seen the edit, so each holds the old document's position
	if (fmt === 'xlsx') {
		await page.evaluate(() => {
			const el = document.querySelector('nitro-xlsx');
			window.__held = 0;
			el._d._worker.postMessage = function (m, ...rest) {
				if (m && m.type === 'edit-pos' && !window.__held) return void window.__held++;
				return Worker.prototype.postMessage.call(this, m, ...rest);
			};
			for (const touch of el._dirtyTouch) touch();
		});
		await pollUntil(page, () => window.__held, null, (n) => n > 0, { label: 'a held edit-pos query', timeout: 15_000 });
	}
	const file = readFileSync(join(HERE, '../..', OTHER[fmt])).toString('base64');
	await page.evaluate(async ([t, b64, name]) => {
		const bin = atob(b64);
		const u8 = new Uint8Array(bin.length);
		for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
		await document.querySelector(t).loadBuffer(u8.buffer, name);
	}, [tag, file, `other.${fmt}`]);
	await pollUntil(page, (t) => !!document.querySelector(t).shadowRoot.querySelector('.xg-c, .dve-print-line, [aria-roledescription=slide]'), tag, Boolean, { label: 'the reopened document', timeout: 60_000 });
	await expectDirty(page, fmt, false, 'the reopened document');
	await stillState(page, fmt, false, 'reopened document');
	const errs = await page.evaluate(() => window.__errs);
	if (errs.length) throw new Error(`nitro-error after reopening: ${errs.join('; ')}`);
};

/**
 * Catches: an edit made while the first edit is still being flushed (the first one reads the journal's original bytes, a worker round trip) never
 * applied or resolved: it stayed in the queue behind a flush that had already taken its own, and so did every edit after it, so a column resize
 * (or any edit) made in that window was silently dropped and the workbook stayed clean.
 */
const editsInFlight = async (page) => {
	await page.evaluate(async () => {
		const d = document.querySelector('nitro-xlsx').document;
		const cmd = (col, width) => JSON.stringify({ command: 'setColumnWidth', sheet: 0, cols: [col], width });
		window.__both = { first: 'waiting', second: 'waiting' };
		const note = (k, p) => p.then(() => (window.__both[k] = 'applied'), (e) => (window.__both[k] = `refused: ${e && e.message}`));
		note('first', d.applyEdit(cmd(3, 20)));
		await Promise.resolve(); // the flush of the first edit starts in the microtask the first call queued
		if (!d._ef) throw new Error('the first edit is not being flushed yet: the test no longer overlaps two edits');
		note('second', d.applyEdit(cmd(4, 25)));
	});
	await pollUntil(page, () => window.__both, null, (s) => s.first !== 'waiting' && s.second !== 'waiting', { label: 'both edits to settle', timeout: 15_000 });
	const s = await page.evaluate(() => window.__both);
	if (s.first !== 'applied' || s.second !== 'applied') throw new Error(`two edits made back to back: first ${s.first}, second ${s.second}`);
	await expectDirty(page, 'xlsx', true, 'two edits made back to back');
};

const DAMAGED_FILES = { xlsx: DAMAGED, docx: DAMAGED_DOCX, pptx: DAMAGED_PPTX };
const SAMPLE = { xlsx: 'sample.xlsx', docx: 'notes.docx', pptx: 'deck.pptx' };
const reopenDamaged = (page, fmt) =>
	page.evaluate(async ([t, b64, name]) => {
		const bin = atob(b64);
		const u8 = new Uint8Array(bin.length);
		for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
		await document.querySelector(t).loadBuffer(u8.buffer, name);
	}, [TAGS[fmt], DAMAGED_FILES[fmt].toString('base64'), `damaged.${fmt}`]);

/**
 * Catches: a repaired file (Office: needs a save) reading "No changes" in the ribbon frame while the element reads dirty, on the first open (the frame's own
 * rebase after the load wiped the forced state) and on a loadBuffer reopen after edits (the reopen's rebase of the frame did), or either staying dirty after the save.
 * The sample is served damaged; element and frame must agree, and keep agreeing once every tracker has looked again.
 */
const repairedReadsDirty = (fmt) => async (page) => {
	await expectDirty(page, fmt, true, 'the repaired file on first open');
	await stillState(page, fmt, true, 'the repaired file, every tracker having looked again');
	await save(page, fmt);
	await expectDirty(page, fmt, false, 'save of the repaired file');
	await stillState(page, fmt, false, 'the saved repaired file');
	if (fmt !== 'xlsx') return;
	await EDIT.xlsx(page);
	await expectDirty(page, fmt, true, 'an edit after the repair was saved');
	await stillState(page, fmt, true, 'the edit, settled in every tracker');
	await reopenDamaged(page, fmt);
	await pollUntil(page, (t) => !!document.querySelector(t).shadowRoot.querySelector('.xg-c'), TAGS[fmt], Boolean, { label: 'the reopened damaged workbook', timeout: 60_000 });
	await expectDirty(page, fmt, true, 'a repaired file reopened after edits');
	await stillState(page, fmt, true, 'the reopened repaired file, every tracker having looked again');
	await save(page, fmt);
	await expectDirty(page, fmt, false, 'save of the reopened repaired file');
	await stillState(page, fmt, false, 'the saved reopened repaired file');
};

export async function runDirtyStateChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const [fmt, run] of Object.entries({ ...FORMATS, 'xlsx-inflight': editsInFlight, 'xlsx-reopen': editThenReopen('xlsx'), 'docx-reopen': editThenReopen('docx'), 'pptx-reopen': editThenReopen('pptx'), 'xlsx-repair': repairedReadsDirty('xlsx'), 'docx-repair': repairedReadsDirty('docx'), 'pptx-repair': repairedReadsDirty('pptx') })) {
					if (process.env.DIRTY_ONLY && process.env.DIRTY_ONLY !== fmt) continue;
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, acceptDownloads: true });
					await context.addInitScript(() => {
						window.__posts = [];
						const post = Worker.prototype.postMessage;
						Worker.prototype.postMessage = function (m, ...rest) {
							window.__posts.push(m && m.type);
							return post.call(this, m, ...rest);
						};
					});
					const page = await context.newPage();
					if (process.env.DIRTY_THROTTLE) await (await context.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate: Number(process.env.DIRTY_THROTTLE) });
					if (process.env.DIRTY_DEBUG) { page.on('console', (m) => console.log('console', m.type(), m.text().slice(0, 200))); page.on('pageerror', (e) => console.log('pageerror', String(e).slice(0, 300))); }
					let msg = '';
					try {
						if (fmt.endsWith('-repair')) {
							const f = fmt.split('-')[0];
							await page.route(`**/samples/${SAMPLE[f]}`, (r) => r.fulfill({ contentType: 'application/octet-stream', body: DAMAGED_FILES[f] }));
						}
						await openDemo(page, server.url, fmt.split('-')[0]);
						await run(page);
					} catch (e) {
						msg = String(e.message || e).split('\n')[0];
					}
					rows.push({ case: `${fmt}.dirty-state@${name}`, ok: !msg, detail: msg });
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
	const summary = `dirty state: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runDirtyStateChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
