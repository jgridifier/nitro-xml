// SPDX-License-Identifier: MIT
/**
 * Docx spelling squiggles e2e (#685): typed text, suggestion replace + undo, Ignore All,
 * host checker hook, spellcheck=false, lazy dictionary. Needs scripts/build-wasm.sh first.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const require = createRequire(join(ROOT, 'parity/visual/package.json'));
const { chromium } = require('playwright');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.txt': 'text/plain' };

function assemble(dir) {
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(dir, { recursive: true });
	cpSync(join(ROOT, 'demo'), dir, { recursive: true });
	rmSync(join(dir, 'nitro-xml'), { recursive: true, force: true });
	cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(dir, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
	if (!statSync(join(ROOT, 'packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm'), { throwIfNoEntry: false })) throw new Error('missing wasm pkg; run scripts/build-wasm.sh');
	cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(dir, 'nitro-xml/pkg'), { recursive: true });
}

function serve(dir) {
	return new Promise((resolve) => {
		const s = createServer((req, rsp) => {
			const p = decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '');
			const f = normalize(join(dir, p));
			try {
				if (!f.startsWith(dir) || !statSync(f).isFile()) throw new Error('404');
				rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
				createReadStream(f).pipe(rsp);
			} catch { rsp.writeHead(404).end(); }
		});
		s.listen(0, '127.0.0.1', () => resolve({ server: s, base: `http://127.0.0.1:${s.address().port}/demo` }));
	});
}

let fail = 0;
async function test(label, fn) {
	try { await fn(); console.log(`  ok ${label}`); } catch (e) { fail++; console.error(`  FAIL ${label}: ${e.message || e}`); }
}
const want = (c, m) => { if (!c) throw new Error(m); };

async function open(ctx, base, pre) {
	const page = await ctx.newPage();
	const dictReqs = [];
	page.on('request', (r) => { if (r.url().endsWith('en-US.txt')) dictReqs.push(r.url()); });
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => !!document.querySelector('nitro-docx')?.shadowRoot?.querySelector('.dve-print-line'), null, { timeout: 60_000 });
	await page.waitForTimeout(500);
	if (pre) await page.evaluate(pre);
	return { page, dictReqs };
}
const sq = (page) => page.evaluate(() => document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.nxs-r').length);
const words = (page) => page.evaluate(() => (document.querySelector('nitro-docx')._nxSpell || []).map((m) => m.word));
const pageText = (page) => page.evaluate(() => document.querySelector('nitro-docx').shadowRoot.querySelector('.dom').textContent);

async function typeAtEnd(page, text) {
	const pt = await page.evaluate(() => {
		const lines = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')];
		const line = lines.find((n) => (n.textContent || '').includes('This sample')) || lines[3] || lines[0];
		const r = line.getBoundingClientRect();
		return { x: r.x + Math.min(120, r.width / 2), y: r.y + r.height / 2 };
	});
	// The slips are typed for the spelling check: AutoCorrect (docx-autocorrect.mjs) would mend them first.
	await page.evaluate(() => document.querySelector('nitro-docx').setAttribute('autocorrect', 'off'));
	await page.mouse.click(pt.x, pt.y);
	await page.waitForTimeout(350);
	await page.keyboard.type(text, { delay: 30 });
	const tail = text.trim().split(/\s+/).pop().slice(-4);
	await page.waitForFunction((t) => document.querySelector('nitro-docx').shadowRoot.querySelector('.dom').textContent.includes(t), tail, { timeout: 30_000 });
}

const TYPO = ' Teh quartrely reprot was recieved on tmie NASA abc123 https://exampel.com/pgae';
const browser = await chromium.launch({ headless: true, args: ['--no-sandbox'], executablePath: process.env.HOST_API_CHROME || undefined });
const dir = join(ROOT, '.tmp-docx-spell-test');
assemble(dir);
const { server, base } = await serve(dir);
const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
try {
	console.log('docx spelling squiggles (#685)');
	await test('dictionary is not fetched before interaction; typed typos get squiggles; skip rules hold', async () => {
		const { page, dictReqs } = await open(ctx, base);
		await page.waitForTimeout(800);
		want(dictReqs.length === 0, 'dictionary fetched before any interaction');
		await typeAtEnd(page, TYPO);
		const t0 = Date.now();
		await page.waitForFunction(() => (document.querySelector('nitro-docx')._nxSpell || []).length >= 4, null, { timeout: 20_000 });
		const ws = await words(page);
		for (const w of ['Teh', 'quartrely', 'reprot', 'recieved', 'tmie']) want(ws.includes(w), `missing ${w} in ${ws}`);
		for (const w of ['NASA', 'abc123', 'https', 'exampel', 'pgae', 'was', 'on']) want(!ws.includes(w), `false positive ${w}`);
		want((await sq(page)) >= 5, 'no squiggle elements drawn');
		console.log(`    squiggles ${Date.now() - t0}ms after waiting began, ${ws.length} flagged`);
		await page.close();
	});
	await test('squiggles do not change saved bytes', async () => {
		const { page } = await open(ctx, base);
		await typeAtEnd(page, ' reprot');
		const save = () => page.evaluate(async () => (await document.querySelector('nitro-docx').save()).length);
		await page.waitForTimeout(600);
		const a = await save();
		await page.waitForFunction(() => (document.querySelector('nitro-docx')._nxSpell || []).length >= 1, null, { timeout: 20_000 });
		await page.waitForTimeout(600);
		want((await save()) === a, 'save() size changed after squiggles appeared');
		await page.close();
	});
	await test('right-click suggestion replaces the word in one undo step; Ignore All clears', async () => {
		const { page } = await open(ctx, base);
		await typeAtEnd(page, ' reprot zzqx');
		await page.waitForFunction(() => (document.querySelector('nitro-docx')._nxSpell || []).some((m) => m.word.startsWith('zzqx')), null, { timeout: 20_000 });
		const pos = await (await page.waitForFunction(() => {
			const el = document.querySelector('nitro-docx');
			const m = (el._nxSpell || []).find((x) => x.word === 'reprot');
			const rect = m && el.shadowRoot.querySelectorAll('.nxs-r')[m.r0];
			if (!rect) return null;
			const r = rect.getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y - 4 };
		}, null, { timeout: 20_000 })).jsonValue();
		await page.mouse.click(pos.x, pos.y, { button: 'right' });
		await page.waitForSelector('nitro-docx .nxs-m button', { timeout: 20_000 });
		const items = await page.$$eval('nitro-docx .nxs-m button', (b) => b.map((x) => x.textContent));
		want(items.includes('Ignore All') && items.includes('Add to Dictionary'), `menu items ${items}`);
		want(items.length - 2 <= 5 && items.length > 2, `suggestion count ${items}`);
		const before = await pageText(page);
		await page.click('nitro-docx .nxs-m button');
		await page.waitForFunction((b) => document.querySelector('nitro-docx').shadowRoot.querySelector('.dom').textContent !== b, before, { timeout: 20_000 });
		want(!(await pageText(page)).includes('reprot'), 'reprot not replaced');
		await page.click('button[aria-label="Undo"]');
		await page.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.querySelector('.dom').textContent.includes('reprot'), null, { timeout: 20_000 });
		// Ignore All on the remaining flagged word
		await page.waitForFunction(() => (document.querySelector('nitro-docx')._nxSpell || []).some((m) => m.word.startsWith('zzqx')), null, { timeout: 20_000 });
		const p2 = await (await page.waitForFunction(() => {
			const el = document.querySelector('nitro-docx');
			const m = (el._nxSpell || []).find((x) => x.word.startsWith('zzqx'));
			const rect = m && el.shadowRoot.querySelectorAll('.nxs-r')[m.r0];
			if (!rect) return null;
			const r = rect.getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y - 4 };
		}, null, { timeout: 20_000 })).jsonValue();
		await page.mouse.click(p2.x, p2.y, { button: 'right' });
		await page.click('nitro-docx .nxs-m button:has-text("Ignore All")');
		await page.waitForFunction(() => !(document.querySelector('nitro-docx')._nxSpell || []).some((m) => m.word.startsWith('zzqx')), null, { timeout: 20_000 });
		await page.close();
	});
	await test('host spellchecker hook replaces the dictionary (no dictionary fetch)', async () => {
		const { page, dictReqs } = await open(ctx, base, () => {
			window.__asked = [];
			document.querySelector('nitro-docx').spellchecker = { check: (w, lang) => { window.__asked.push([w, lang]); return w.filter((x) => x === 'blorptastic'); } };
		});
		await typeAtEnd(page, ' blorptastic reprot');
		await page.waitForFunction(() => (document.querySelector('nitro-docx')._nxSpell || []).length >= 1, null, { timeout: 20_000 });
		const ws = await words(page);
		want(ws.length === 1 && ws[0] === 'blorptastic', `host flagged ${ws}`);
		want(dictReqs.length === 0, 'dictionary fetched despite host checker');
		want((await page.evaluate(() => window.__asked.length)) > 0, 'host check never called');
		await page.close();
	});
	await test('proofing language: host check gets the document language; a non-English language never loads the English dictionary', async () => {
		const a = await open(ctx, base, () => {
			window.__langs = [];
			document.querySelector('nitro-docx').spellchecker = { check: (w, lang) => { window.__langs.push(lang); return []; } };
		});
		await typeAtEnd(a.page, ' reprot');
		await a.page.waitForFunction(() => window.__langs.length > 0, null, { timeout: 20_000 });
		const l1 = await a.page.evaluate(() => [...new Set(window.__langs)]);
		want(l1.length === 1 && /^[a-z]{2,3}-[A-Z]{2}$/.test(l1[0]), `document lang ${l1}`);
		await a.page.evaluate(() => { const el = document.querySelector('nitro-docx'); el.spellLang = 'de-DE'; window.__langs = []; el._spellRefresh(); });
		await a.page.waitForFunction(() => window.__langs.length > 0, null, { timeout: 20_000 });
		want((await a.page.evaluate(() => window.__langs[0])) === 'de-DE', 'spellLang override not passed to the host checker');
		await a.page.close();
		const b = await open(ctx, base, () => { document.querySelector('nitro-docx').spellLang = 'de-DE'; });
		await typeAtEnd(b.page, ' reprot');
		await b.page.waitForTimeout(2500);
		want(b.dictReqs.length === 0 && (await sq(b.page)) === 0, `de-DE loaded the English dictionary or flagged (${b.dictReqs.length}, ${await sq(b.page)})`);
		await b.page.close();
	});
	await test('status bar shows language and issue count; F7 jumps to the next issue and opens suggestions', async () => {
		const { page } = await open(ctx, base);
		await typeAtEnd(page, ' reprot');
		await page.waitForFunction(() => (document.querySelector('nitro-docx')._nxSpell || []).length >= 1, null, { timeout: 20_000 });
		const txt = await page.evaluate(() => document.querySelector('nitro-docx').closest('.ox')?.querySelector('[data-spell-status]')?.textContent || document.querySelector('[data-spell-status]')?.textContent);
		want(/English/.test(txt || '') && /\d+ spelling issue/.test(txt || ''), `status text ${txt}`);
		await page.keyboard.press('F7');
		await page.waitForSelector('nitro-docx .nxs-m button', { timeout: 20_000 });
		await page.keyboard.press('Escape');
		await page.waitForFunction(() => !document.querySelector('nitro-docx').shadowRoot.querySelector('.nxs-m'), null, { timeout: 5000 });
		await page.close();
	});
	await test('pptx text boxes: typed typos get squiggles, suggestion replaces the word, spellcheck=false clears', async () => {
		const page = await ctx.newPage();
		await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
		await page.waitForFunction(() => !!document.querySelector('nitro-pptx')?.shadowRoot?.querySelector('.pptxv-text'), null, { timeout: 60_000 });
		await page.waitForTimeout(800);
		const pt = await page.evaluate(() => {
			const nodes = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-text')];
			const n = nodes.find((x) => (x.textContent || '').includes('Open Office')) || nodes[1] || nodes[0];
			const r = n.getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
		});
		for (let i = 0; i < 3; i++) {
			await page.mouse.dblclick(pt.x, pt.y);
			const ok = await page.waitForFunction(() => { const sr = document.querySelector('nitro-pptx').shadowRoot; return sr.querySelectorAll('.nxph-r').length > 0 && sr.activeElement?.tagName === 'TEXTAREA'; }, null, { timeout: 4000 }).then(() => true, () => false);
			if (ok) break;
		}
		await page.keyboard.type('xqzt reprot', { delay: 40 });
		await page.waitForFunction(() => (document.querySelector('nitro-pptx')._nxSpell || []).some((m) => m.word === 'reprot'), null, { timeout: 30_000 });
		const ws = await page.evaluate(() => document.querySelector('nitro-pptx')._nxSpell.map((m) => m.word));
		want(ws.includes('reprot') && ws.includes('xqzt'), `flagged ${ws}`);
		const pos = await page.evaluate(() => {
			const el = document.querySelector('nitro-pptx');
			const m = el._nxSpell.find((x) => x.word === 'reprot');
			const r = el.shadowRoot.querySelectorAll('.nxs-r')[m.r0].getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y - 4 };
		});
		await page.mouse.click(pos.x, pos.y, { button: 'right' });
		await page.waitForSelector('nitro-pptx .nxs-m button', { timeout: 20_000 });
		const first = await page.$eval('nitro-pptx .nxs-m button', (b) => b.textContent);
		await page.click('nitro-pptx .nxs-m button');
		await page.waitForFunction((w) => document.querySelector('nitro-pptx').shadowRoot.textContent.includes(w), first, { timeout: 20_000 });
		want(!(await page.evaluate(() => document.querySelector('nitro-pptx').shadowRoot.textContent.includes('reprot'))), 'reprot still present after replace');
		await page.evaluate(() => document.querySelector('nitro-pptx').setAttribute('spellcheck', 'false'));
		await page.evaluate(() => document.querySelector('nitro-pptx')._spellRefresh());
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.nxs-r').length === 0, null, { timeout: 10_000 });
		await page.close();
	});
	await test('an underline moves with its word while the text before it is typed', async () => {
		// Catches: the red underline staying where the word was until the typing pauses.
		const { page } = await open(ctx, base);
		// The click lands inside a word, so the typed one needs a space on both sides.
		await typeAtEnd(page, ' reprot ');
		const gap = () => page.evaluate(() => {
			const el = document.querySelector('nitro-docx');
			const m = (el._nxSpell || []).find((x) => x.word === 'reprot');
			if (!m) return 'no underline';
			const line = el.shadowRoot.querySelectorAll('.nxs-r')[m.r0].getBoundingClientRect();
			for (const span of el.shadowRoot.querySelectorAll('.dve-print-line span')) {
				const at = span.firstChild?.nodeType === 3 ? span.firstChild.data.indexOf('reprot') : -1;
				if (at < 0) continue;
				const r = document.createRange();
				r.setStart(span.firstChild, at);
				r.setEnd(span.firstChild, at + 6);
				const word = r.getBoundingClientRect();
				return { x: Math.round(line.left - word.left), y: Math.round(line.bottom - word.bottom), at: Math.round(word.left) };
			}
			return 'no such word on the page';
		});
		await page.waitForFunction(() => (document.querySelector('nitro-docx')._nxSpell || []).some((m) => m.word === 'reprot'), null, { timeout: 20_000 });
		const before = await gap();
		for (let i = 0; i < 8; i++) await page.keyboard.press('ArrowLeft');
		// Faster than the 300 ms pause a new check waits for, so only the moved underline can be right.
		for (const ch of 'wwwwww') {
			await page.keyboard.type(ch);
			await page.waitForTimeout(60);
		}
		const now = await gap();
		want(now.at > 0 && now.at !== before.at, `the word did not move with its underline: ${JSON.stringify([before, now])}`);
		want(Math.abs(now.x) <= 2 && Math.abs(now.y) <= 3, `the underline is ${now.x}, ${now.y}px from its word`);
		await page.close();
	});
	await test('spellcheck=false draws nothing and never fetches the dictionary', async () => {
		const { page, dictReqs } = await open(ctx, base, () => document.querySelector('nitro-docx').setAttribute('spellcheck', 'false'));
		await typeAtEnd(page, ' reprot teh');
		await page.waitForTimeout(1500);
		want((await sq(page)) === 0 && dictReqs.length === 0, `squiggles ${await sq(page)} dictReqs ${dictReqs.length}`);
		await page.close();
	});
} finally {
	await browser.close();
	server.close();
	rmSync(dir, { recursive: true, force: true });
}
if (fail) { console.error(`docx-spell: ${fail} failed`); process.exit(1); }
console.log('docx-spell: all passed');
