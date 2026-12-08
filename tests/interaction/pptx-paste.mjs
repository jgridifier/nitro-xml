// SPDX-License-Identifier: MIT
/**
 * Plain-text paste into PowerPoint text and into an Excel cell being edited, as ONE engine operation (Chromium).
 * Run: node tests/interaction/pptx-paste.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: the loader pasting one editor key per character (a worker round trip, re-layout and repaint each, so a
 * 5,000 character paste took minutes and was as many undo steps as characters); a paste landing out of order with the
 * keys typed before and after it; a pasted paragraph losing the formatting of the paragraph and run at the caret; a
 * paste into an Excel cell in edit mode keeping only its first line.
 *
 * Nothing here waits a fixed time: every wait is on state (the painted text, the editor, a saved package).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-paste-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
// About 3x the slowest time measured under the 4x CPU throttle below (2.0 to 2.8 s on a busy 4-core box; see the PR);
// one editor key per character takes minutes, so this still separates "one command" from "a loop" by a wide margin.
const BUDGET_MS = Number(process.env.PPTX_PASTE_BUDGET_MS || 8000);
// The size of the big paste, in characters (5,000 in CI; a smaller number only to time the old per-key loop).
const CHARS = Number(process.env.PPTX_PASTE_CHARS || 5000);
const THROTTLE = Number(process.env.PPTX_PASTE_THROTTLE || 4);

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
// A deck whose slide 1 holds an empty content placeholder (no run, no text) to paste into, served in place of the demo deck.
const PLACEHOLDER = join(ROOT, 'fixtures/real/pptx/python-pptx-test_slides.pptx');
const server = createServer((req, rsp) => {
	try {
		const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
		if (!f.startsWith(SITE) || !statSync(f).isFile()) throw new Error('404');
		rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
		createReadStream(f).pipe(rsp);
	} catch {
		rsp.writeHead(404).end();
	}
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);
const unxml = (s) => s.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&amp;/g, '&');

/** Paragraph texts of the first shape of a slide part (a:br is a vertical tab), with each paragraph's raw XML. */
const paragraphsOf = (xml, shapeIndex = 0) => {
	const sp = xml.split('<p:sp>')[shapeIndex + 1] || '';
	const body = sp.slice(0, sp.indexOf('</p:sp>'));
	return [...body.matchAll(/<a:p(?:\s[^>]*)?(?:\/>|>([\s\S]*?)<\/a:p>)/g)].map((m) => {
		const raw = m[0];
		const inner = m[1] || '';
		const text = [...inner.matchAll(/<a:t>([^<]*)<\/a:t>|<a:br\b/g)].map((t) => (t[1] === undefined ? '\v' : unxml(t[1]))).join('');
		return { text, raw };
	});
};

/** Raw clipboard text of exactly `total` characters (5,000): CRLF, CR and LF breaks, a tab, a vertical tab, three BELs. */
function clipText(total) {
	const head = ['L0 ', 'L1 \u0007a\u0007b\u0007', 'L2 \tTAB ', 'L3 ', ' L3b ', 'L4 '];
	const filler = total - head.join('').length - ('\r\n' + '\r' + '\n' + '\u000b' + '\r\n').length;
	const pad = (n, c) => c.repeat(Math.max(0, n));
	const parts = [head[0] + pad(Math.floor(filler / 5), 'a'), head[1] + pad(Math.floor(filler / 5), 'b'), head[2] + pad(Math.floor(filler / 5), 'c'), head[3] + pad(Math.floor(filler / 10), 'd'), head[4] + pad(Math.floor(filler / 10), 'e'), head[5]];
	parts[5] += pad(filler - parts.slice(0, 5).reduce((n, p, i) => n + p.length - head[i].length, 0), 'f');
	const raw = parts[0] + '\r\n' + parts[1] + '\r' + parts[2] + '\n' + parts[3] + '\u000b' + parts[4] + '\r\n' + parts[5];
	const lines = [parts[0], parts[1].replace(/\u0007/g, ''), parts[2], parts[3] + '\v' + parts[4], parts[5]];
	return { raw, lines };
}

try {
	const context = await browser.newContext({ permissions: ['clipboard-read', 'clipboard-write'], viewport: { width: 1440, height: 900 } });
	const errors = [];
	const open = async (path, deck = null) => {
		const page = await context.newPage();
		if (deck) await page.route('**/samples/deck.pptx', (route) => route.fulfill({ path: deck }));
		page.on('pageerror', (e) => errors.push(String(e)));
		page.on('console', (m) => m.type() === 'error' && errors.push(m.text()));
		// A refused paste or any failure the element reports is an `error` event on it: collect them all.
		await page.exposeFunction('__nxReport', (s) => errors.push(s));
		await page.addInitScript(() => {
			document.addEventListener(
				'error',
				(e) => {
					const t = e.target;
					if (t && t.localName && t.localName.startsWith('nitro-')) window.__nxReport(`${t.localName} error: ${JSON.stringify(e.detail && (e.detail.code || e.detail.message || String(e.detail)))}`);
				},
				true,
			);
		});
		// A timed-out wait names the state it was waiting for, and what the page held at that moment.
		const wait = page.waitForFunction.bind(page);
		page.waitForFunction = (fn, arg, opts) =>
			wait(fn, arg, opts).catch(async (cause) => {
				const state = await page
					.evaluate(() => {
						const el = document.querySelector('nitro-pptx') || document.querySelector('nitro-xlsx');
						const sr = el && el.shadowRoot;
						return {
							text: sr ? [...sr.querySelectorAll('.pptxv-para')].map((p) => p.textContent) : null,
							sel: !!(el && el._nxPptxSel),
							selK: !!(el && el._nxPptxSel && el._nxPptxSel.anchorK),
							editing: !!(el && el._nxPptxEditing && el._nxPptxEditing()),
							active: sr && sr.activeElement ? sr.activeElement.localName : null,
						};
					})
					.catch((e) => ({ unreadable: String(e) }));
				throw new Error(`timed out waiting for: ${String(fn).replace(/\s+/g, ' ').slice(0, 200)}; page ${JSON.stringify(state)}; errors ${JSON.stringify(errors)}`, { cause });
			});
		await page.goto(`${base}/${path}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		return page;
	};
	/** Count what the loader sends the engine: editor keys and shell ops. Installed after the first click, which wraps editorKey. */
	const instrument = (page, tag) =>
		page.evaluate((t) => {
			const el = document.querySelector(t);
			const d = el.document;
			window.__nx = { keys: 0, ops: [], warnings: [] };
			const key = d.editorKey.bind(d);
			// Only keys that edit text count: Ctrl, V and Z presses reach editorKey too and are ignored by it.
			d.editorKey = (ev, ...a) => (!ev.ctrlKey && !ev.metaKey && !ev.altKey && (ev.key.length === 1 || ev.key === 'Enter') && window.__nx.keys++, key(ev, ...a));
			const shell = el.shellAction.bind(el);
			el.shellAction = (op, arg) => (window.__nx.ops.push(op), shell(op, arg));
			el.addEventListener('warning', (e) => window.__nx.warnings.push(e.detail));
		}, tag);
	const counts = (page) => page.evaluate(() => window.__nx);
	const saved = async (page, tag, part) => {
		const bytes = Buffer.from(await page.evaluate(async (t) => Array.from(await document.querySelector(t).save()), tag));
		return zipEntries(bytes)[part]().toString('utf8');
	};
	const slideXml = (page) => saved(page, 'nitro-pptx', 'ppt/slides/slide1.xml');
	const slideReady = (page) =>
		page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return !!(e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]'));
		}, null, { timeout: 60_000 });
	const painted = (page) => page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.textContent);
	const textEditing = (page) => page.waitForFunction(() => document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: 30_000 });
	const throttle = async (page, rate) => (await page.context().newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate });

	// ---- 1. 5,000 characters into an empty placeholder: one command, right text, one undo step ----
	{
		const page = await open('pptx-full.html', PLACEHOLDER);
		await slideReady(page);
		const original = await slideXml(page);
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-ph-prompt').length >= 2, null, { timeout: 30_000 });
		// The content placeholder is the second shape of the slide; its prompt is "Click to add text".
		const box = await page.evaluate(() => {
			const p = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-ph-prompt')].find((e) => /add text/i.test(e.textContent));
			const r = p.getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + Math.min(r.height / 2, 60) };
		});
		await page.mouse.click(box.x, box.y);
		await textEditing(page);
		await instrument(page, 'nitro-pptx');
		await throttle(page, THROTTLE); // CI-like CPU: the budget below holds on a slow runner
		const { raw, lines } = clipText(CHARS);
		check(raw.length === CHARS, `test text is ${raw.length} characters, want ${CHARS}`);
		await page.evaluate((t) => navigator.clipboard.writeText(t), raw);
		const t0 = await page.evaluate(() => performance.now());
		await page.keyboard.press('Control+v');
		await page.waitForFunction((tail) => document.querySelector('nitro-pptx').shadowRoot.textContent.includes(tail), 'f'.repeat(8), { timeout: 120_000 });
		const ms = Math.round((await page.evaluate(() => performance.now())) - t0);
		console.log(`pptx paste of ${raw.length} chars, ${THROTTLE}x CPU throttle: key press -> painted ${ms} ms`);
		check(ms < BUDGET_MS, `a ${raw.length} character paste took ${ms} ms under ${THROTTLE}x CPU throttle (budget ${BUDGET_MS} ms): is it one key per character again?`);
		const c = await counts(page);
		check(c.keys === 0, `the paste sent ${c.keys} editor key(s); it must send none`);
		check(c.ops.filter((o) => o === 'pptx-paste').length === 1, `want exactly one pptx-paste op, got ${JSON.stringify(c.ops)}`);
		check(c.warnings.length === 1 && c.warnings[0].removedControlChars === 3, `want one warning for the 3 removed BELs, got ${JSON.stringify(c.warnings)}`);
		await throttle(page, 1);
		const xml = await slideXml(page);
		const paras = paragraphsOf(xml, 1);
		check(paras.length === 5, `want 5 paragraphs in the content placeholder, got ${paras.length}`);
		check(lines.every((l, i) => paras[i] && paras[i].text === l), `paragraph texts differ from the pasted lines: ${JSON.stringify(paras.map((p) => p.text.length))} want ${JSON.stringify(lines.map((l) => l.length))}`);
		check((xml.match(/<a:br\b/g) || []).length === 1, 'the vertical tab did not become exactly one a:br');
		check(!/[\u0000-\u0008\u000b-\u001f]/.test(xml), 'a control character reached the slide XML');
		check(paras[2].text.includes('\tTAB'), 'the tab was not kept');
		// One undo step: a single Ctrl+Z gives back the exact original slide part.
		await page.keyboard.press('Control+z');
		await page.waitForFunction(() => !document.querySelector('nitro-pptx').shadowRoot.textContent.includes('f'.repeat(8)), null, { timeout: 30_000 });
		check((await slideXml(page)) === original, 'one Ctrl+Z did not restore the original slide part byte for byte');
		await page.close();
	}

	// ---- 2. type, paste, type land in order; the paste inherits the run and paragraph; replacing a selection ----
	{
		const page = await open('pptx-full.html');
		await slideReady(page);
		const original = await slideXml(page);
		const word = await page.evaluate(() => {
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
		if (!word) throw new Error('title span "Nitro" not found');
		await page.mouse.dblclick(word.x, word.y);
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e._nxPptxEditing() && !!e._nxPptxSel;
		}, null, { timeout: 30_000 });
		await instrument(page, 'nitro-pptx');
		await page.keyboard.press('End');
		await page.waitForFunction(() => !document.querySelector('nitro-pptx')._nxPptxSel, null, { timeout: 30_000 });
		await page.evaluate(() => navigator.clipboard.writeText('xy\nzw'));
		await page.keyboard.type('AB', { delay: 0 });
		await page.keyboard.press('Control+v');
		await page.keyboard.type('CD', { delay: 0 });
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('zwCD'), null, { timeout: 30_000 });
		let xml = await slideXml(page);
		let paras = paragraphsOf(xml);
		check(paras.length === 2 && paras[0].text === 'Nitro XMLABxy' && paras[1].text === 'zwCD', `type, paste, type did not land in order: ${JSON.stringify(paras.map((p) => p.text))}`);
		const rpr = (p) => (/<a:rPr[\s\S]*?<\/a:rPr>/.exec(p.raw) || [''])[0];
		check(paras.length === 2 && rpr(paras[0]) !== '' && rpr(paras[1]) === rpr(paras[0]), `the pasted paragraph did not take the run properties at the caret: ${paras[1] && rpr(paras[1])}`);
		check((await counts(page)).ops.filter((o) => o === 'pptx-paste').length === 1, 'want exactly one pptx-paste op');
		// The title is an a:spAutoFit box: two lines grow it, as typing would (and undo, below, gives the height back).
		const cy = (x) => Number(/<a:ext cx="\d+" cy="(\d+)"/.exec(x.split('<p:sp>')[1])[1]);
		check(cy(xml) > cy(original), `the autofit title did not grow after a two line paste (cy ${cy(original)} -> ${cy(xml)})`);

		// A selection is replaced: select "Nitro" again and paste over it. The press goes on the last letters, more than a
		// few px from the earlier double click: presses that are close in space and under 500 ms apart count as one
		// multi-click, and on a fast machine these would be the third and fourth (select the whole text).
		const late = await page.evaluate(() => {
			for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
				if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
					const rng = document.createRange();
					rng.setStart(s.firstChild, 3);
					rng.setEnd(s.firstChild, 5);
					const b = rng.getBoundingClientRect();
					return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
				}
			}
			return null;
		});
		if (!late) throw new Error('title span "Nitro" not found after the paste');
		await page.mouse.dblclick(late.x, late.y);
		await page.waitForFunction(() => {
			const sel = document.querySelector('nitro-pptx')._nxPptxSel;
			return !!sel && sel.text === 'Nitro';
		}, null, { timeout: 30_000 });
		await page.evaluate(() => navigator.clipboard.writeText('Q\nR'));
		await page.keyboard.press('Control+v');
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('R XML'), null, { timeout: 30_000 });
		paras = paragraphsOf(await slideXml(page));
		check(paras.length === 3 && paras[0].text === 'Q' && paras[1].text === 'R XMLABxy' && paras[2].text === 'zwCD', `a pasted selection was not replaced: ${JSON.stringify(paras.map((p) => p.text))}`);
		// Typing, paste, typing and the replacing paste are four undo steps, undone in order.
		const gone = (needle) => page.waitForFunction((n) => !document.querySelector('nitro-pptx').shadowRoot.textContent.includes(n), needle, { timeout: 30_000 });
		for (const needle of ['R XML', 'zwCD', 'xy', 'AB']) {
			await page.keyboard.press('Control+z');
			await gone(needle);
		}
		xml = await slideXml(page);
		check(xml === original, 'undoing the typing and both pastes did not restore the original slide part');
		await page.close();
	}

	// ---- 2b. a paste straight after a double click: the engine has not yet answered for the selected word ----
	// Held on purpose (a fast machine does this by itself): the paste waits for the caret syncs, lands on the word, and the
	// late replies must not move the caret off the end of the pasted text, so the next typed character follows it.
	{
		const page = await open('pptx-full.html');
		await slideReady(page);
		const word = await page.evaluate(() => {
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
		if (!word) throw new Error('title span "Nitro" not found');
		await page.evaluate(() => {
			const el = document.querySelector('nitro-pptx');
			const send = el.shellAction.bind(el);
			const gate = new Promise((r) => (window.__release = r));
			window.__held = 0;
			el.shellAction = (op, arg) => (op === 'pptx-caret' ? (window.__held++, gate.then(() => send(op, arg))) : send(op, arg));
			window.__pastes = 0;
			document.addEventListener('paste', () => window.__pastes++, true);
		});
		await page.mouse.dblclick(word.x, word.y);
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-pptx');
			return e._nxPptxEditing() && !!e._nxPptxSel && !e._nxPptxSel.anchorK && window.__held >= 2;
		}, null, { timeout: 30_000 });
		await page.evaluate(() => navigator.clipboard.writeText('Q\nR'));
		await page.keyboard.press('Control+v');
		await page.waitForFunction(() => window.__pastes === 1, null, { timeout: 30_000 });
		await page.evaluate(() => window.__release());
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('R XML'), null, { timeout: 30_000 });
		await page.keyboard.type('!', { delay: 0 });
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('R! XML'), null, { timeout: 30_000 });
		const after = paragraphsOf(await slideXml(page)).map((p) => p.text);
		check(JSON.stringify(after) === JSON.stringify(['Q', 'R! XML']), `paste after a held double click: ${JSON.stringify(after)}`);
		await page.close();
	}

	// ---- 3. Excel: paste into a cell in edit mode is one operation and keeps its line breaks, as Excel does ----
	{
		const page = await open('xlsx-full.html');
		await page.waitForFunction(() => {
			const e = document.querySelector('nitro-xlsx');
			return !!(e && e.document && e.shadowRoot && e.shadowRoot.querySelectorAll('.xg-hdr-col .xg-hd').length > 12);
		}, null, { timeout: 60_000 });
		const cell = await page.evaluate(() => {
			const sr = document.querySelector('nitro-xlsx').shadowRoot;
			const col = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')][9].getBoundingClientRect();
			const row = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')][9].getBoundingClientRect();
			return { x: col.x + col.width / 2, y: row.y + row.height / 2 };
		});
		await page.mouse.click(cell.x, cell.y);
		await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name')?.textContent?.trim() === 'J10', null, { timeout: 30_000 });
		await instrument(page, 'nitro-xlsx');
		await page.keyboard.type('ab', { delay: 0 });
		// The editor is open and holds what was typed: only then is a paste "in edit mode".
		await page.waitForFunction(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit')].some((e) => e.textContent === 'ab') && !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-editing'), null, { timeout: 30_000 });
		await page.evaluate(() => navigator.clipboard.writeText('X\r\nY\tZ\u0007\rW'));
		const before = (await counts(page)).keys;
		await page.keyboard.press('Control+v');
		await page.waitForFunction(() => [...document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit')].some((e) => e.textContent === 'abX\nY\tZ\nW'), null, { timeout: 30_000 });
		const c = await counts(page);
		check(c.keys === before, `the cell paste sent ${c.keys - before} editor key(s); it must send none`);
		check(c.ops.filter((o) => o === 'xlsx-edit-paste').length === 1, `want one xlsx-edit-paste op, got ${JSON.stringify(c.ops)}`);
		check(c.warnings.length === 1 && c.warnings[0].removedControlChars === 1, `want one warning for the removed BEL, got ${JSON.stringify(c.warnings)}`);
		await page.keyboard.press('Enter');
		await page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelectorAll('.xg-edit').length === 0, null, { timeout: 30_000 });
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-xlsx').save())));
		const parts = Object.entries(zipEntries(bytes)).filter(([n]) => /^xl\/(sharedStrings|worksheets\/[^/]+)\.xml$/.test(n));
		const all = parts.map(([, get]) => get().toString('utf8').replace(/&#(?:10|xA|xa);/g, '\n').replace(/&#(?:9|x9);/g, '\t')).join('\n');
		check(all.includes('abX\nY\tZ\nW'), 'the committed cell does not hold the whole pasted text with its line breaks');
		await page.close();
	}
	check(errors.length === 0, `page errors: ${errors.slice(0, 3).join(' | ')}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx/xlsx paste:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx/xlsx paste: one command, in order, one undo step');
