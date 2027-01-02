// SPDX-License-Identifier: MIT
/**
 * Typed text lands in key order in the docx editor, the pptx text box editor and the xlsx in-cell editor (Chromium).
 * Run: node tests/interaction/typing-order.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 * Env TYPING_ORDER_MATRIX=1 prints one row per (app, method) instead of failing, to record a reproduction matrix.
 *
 * Catches: text that reaches the editor through two routes (keydown -> editorKey for ASCII, beforeinput /
 * composition for everything else) overtaking itself, so a fast `keyboard.type("café, Привет don't!? ")` put the
 * Cyrillic after the ASCII text.
 */
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, rectOf, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const MATRIX = process.env.TYPING_ORDER_MATRIX === '1';
const WAIT_MS = 15_000;
const POLL_MS = 100;

// ASCII (keydown path) interleaved with Latin-1, Cyrillic, Greek, CJK, an emoji (surrogate pair) and punctuation.
const MIXED = "café, Привет Ωμέγα 日本語 😀 don't!? ";
const ASCII_RUN = 'The quick brown fox, 123 jumps!';
const IME_WORD = '日本語';

const midY = (r) => r.y + r.h / 2;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const show = (v) => (JSON.stringify(v) ?? String(v)).slice(0, 240);

/** Poll `read()` until `want(value)` holds; resolve to the last value (the caller compares exactly). */
async function until(read, want) {
	const t0 = Date.now();
	let v = await read();
	while (!want(v) && Date.now() - t0 < WAIT_MS) {
		await sleep(POLL_MS);
		v = await read();
	}
	return v;
}
const activeClass = (page, fmt) => inEl(page, fmt, (el, sr) => (sr.activeElement && sr.activeElement.className) || '');
const waitProxy = (page, fmt) => until(() => activeClass(page, fmt), (c) => c === 'nxp');

const savedZip = async (page, fmt) => zipEntries(Buffer.from(await inEl(page, fmt, async (el) => Array.from(await el.save()))));
const unxml = (s) => s.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&amp;/g, '&');
const runsOf = (xml, tag) => [...xml.matchAll(new RegExp(`<${tag}(?:\\s[^>]*)?>([^<]*)</${tag}>`, 'g'))].map((m) => unxml(m[1]));

const APPS = {
	docx: {
		open: async (page, select) => {
			const r = await rectOf(page, 'docx', '.dve-print-line', 3);
			// A double-click selects the word under the pointer: the burst must replace it, not replace it once per character.
			if (select) await page.mouse.dblclick(r.x + 100, midY(r));
			else await page.mouse.click(r.x + 100, midY(r));
			await waitProxy(page, 'docx');
			// The order of the keys, not what AutoCorrect (docx-autocorrect.mjs) makes of the apostrophe.
			await page.evaluate(() => document.querySelector('nitro-docx').setAttribute('autocorrect', 'off'));
		},
		// Whole saved body text; the click lands inside a paragraph, so the typed string is a contiguous substring.
		read: async (page) => runsOf((await savedZip(page, 'docx'))['word/document.xml']().toString('utf8'), 'w:t').join(''),
	},
	pptx: {
		open: async (page) => {
			const t = await rectOf(page, 'pptx', '.pptxv-text', 0);
			await page.mouse.dblclick(t.x + t.w / 2, midY(t));
			await waitProxy(page, 'pptx');
			// The order of the keys, not what AutoCorrect (pptx-autocorrect.mjs) makes of the apostrophe.
			await page.evaluate(() => document.querySelector('nitro-pptx').setAttribute('autocorrect', 'off'));
		},
		read: async (page) => runsOf((await savedZip(page, 'pptx'))['ppt/slides/slide1.xml']().toString('utf8'), 'a:t').join(''),
	},
	xlsx: {
		open: async (page) => {
			// A cell no sample content touches; the in-cell editor opens on the first key and Enter commits it.
			const c = await rectOf(page, 'xlsx', '.xg-c', 7);
			await page.mouse.click(c.x + c.w / 2, midY(c));
			await waitProxy(page, 'xlsx');
		},
		commit: (page) => page.keyboard.press('Enter'),
		read: async (page) => (await inEl(page, 'xlsx', (el, sr) => sr.querySelector('.dom').textContent)),
	},
};

const imeType = async (page, word) => {
	const cdp = await page.context().newCDPSession(page);
	const steps = [...word].map((_, i) => [...word].slice(0, i + 1).join(''));
	for (const text of steps) {
		await cdp.send('Input.imeSetComposition', { text, selectionStart: text.length, selectionEnd: text.length });
	}
	await cdp.send('Input.insertText', { text: word });
};

const METHODS = {
	'type-nodelay': { text: MIXED, run: (page, t) => page.keyboard.type(t) },
	'type-delay3': { text: MIXED, run: (page, t) => page.keyboard.type(t, { delay: 3 }) },
	'insert-text-all': { text: MIXED, run: (page, t) => page.keyboard.insertText(t) },
	// Word undoes a burst of typing in one step, whichever route (keydown or beforeinput) each character took.
	'over-selection': { text: 'Ωμέγα 日本', select: true, skip: 'xlsx', run: (page, t) => page.keyboard.insertText(t) },
	'undo-one-step': { text: MIXED, undo: true, run: (page, t) => page.keyboard.type(t) },
	'type-ascii': { text: ASCII_RUN, run: (page, t) => page.keyboard.type(t) },
	// insertText is one beforeinput for the whole string; interleave it with typed ASCII both ways.
	'ascii-insert-ascii': {
		text: 'ab Привет cd',
		run: async (page) => {
			await page.keyboard.type('ab ');
			await page.keyboard.insertText('Привет');
			await page.keyboard.type(' cd');
		},
	},
	'ime-between-ascii': {
		text: `ab ${IME_WORD} cd`,
		run: async (page) => {
			await page.keyboard.type('ab ');
			await imeType(page, IME_WORD);
			await page.keyboard.type(' cd');
		},
	},
};

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch();
const rows = [];
try {
	for (const [app, A] of Object.entries(APPS)) {
		for (const [name, M] of Object.entries(METHODS)) {
			if (M.skip === app) continue;
			const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
			const page = await context.newPage();
			let detail = '';
			try {
				await openDemo(page, server.url, app);
				await A.open(page, M.select);
				const before = await A.read(page);
				await M.run(page, M.text);
				if (A.commit) await A.commit(page);
				// What the burst added: the text between the common prefix and suffix of before / after.
				const added = (v) => {
					let p = 0;
					while (p < before.length && p < v.length && before[p] === v[p]) p++;
					let q = 0;
					while (q < before.length - p && q < v.length - p && before[before.length - 1 - q] === v[v.length - 1 - q]) q++;
					return v.slice(p, v.length - q);
				};
				const after = await until(async () => added(await A.read(page)), (v) => v.length >= M.text.length);
				if (after !== M.text) detail = `want ${show(M.text)}, got ${show(after)}`;
				else if (M.undo && app !== 'xlsx') {
					await page.keyboard.press('Control+z');
					// pptx opens its first character as a separate undo step (also for plain ASCII, unchanged by the queue).
					const keep = app === 'pptx' ? [...M.text][0] : '';
					const left = await until(async () => added(await A.read(page)), (v) => v === keep);
					if (left !== keep) detail = `one Ctrl+Z left ${show(left)} of the burst, want ${show(keep)}`;
				}
			} catch (e) {
				detail = `error: ${String(e.message || e).split('\n')[0]}`;
			}
			rows.push({ app, name, ok: !detail, detail });
			await context.close();
		}
	}
} finally {
	await browser.close();
	server.close();
}

if (MATRIX) {
	for (const r of rows) console.log(`${r.ok ? 'ok  ' : 'FAIL'} ${r.app.padEnd(5)} ${r.name.padEnd(20)} ${r.detail}`);
	process.exit(0);
}
const bad = rows.filter((r) => !r.ok);
for (const r of rows) console.log(`${r.ok ? 'PASS' : 'FAIL'} typing-order ${r.app} ${r.name}${r.detail ? ` :: ${r.detail}` : ''}`);
if (bad.length) {
	console.error(`typing-order: ${bad.length}/${rows.length} cases failed`);
	process.exit(1);
}
console.log(`typing-order: ${rows.length}/${rows.length} cases passed`);
