// SPDX-License-Identifier: MIT
/**
 * PowerPoint word and paragraph caret navigation on the built pptx-full demo (Chromium).
 * Run: node tests/interaction/pptx-word-nav.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Ctrl+Arrow doing nothing (or a slide change / nudge) in a PowerPoint text body; Ctrl+Right stopping at the end of
 * a word instead of the start of the next; punctuation not a stop of its own; Ctrl+Up / Down missing paragraph starts or
 * leaving the body; Ctrl+Shift+Right not extending the selection; Ctrl+Backspace taking more than one undo step.
 * With an a:br and a field in the title: Ctrl+Down / Up skip the line break, Ctrl+Right crosses it like a space, a field is one
 * word, and a click then typing after the break lands at the right offset without turning the break into a paragraph.
 * A slide-number field whose cached text ("12") differs from the value the viewer paints on slide 1 ("1") is one code point in
 * both the engine and the caret DOM: Ctrl+Arrow stops before and after it, and a click after it then typing lands after it,
 * leaving the a:fld element, its attributes and its cached text untouched.
 * Not covered: table cells (the viewer places no caret in them) and the notes pane (a native <textarea>).
 */
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-word-nav-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
// The demo deck with its title rewritten to hold a soft line break (a:br) and slide-number fields (a:fld) whose cached text "12" differs from the "1" painted on slide 1.
execFileSync('python3', ['-I', '-c', `
import sys, zipfile
src, dst = sys.argv[1:3]
zin = zipfile.ZipFile(src)
with zipfile.ZipFile(dst, 'w', zipfile.ZIP_DEFLATED) as zout:
    for item in zin.infolist():
        data = zin.read(item.filename)
        if item.filename == 'ppt/slides/slide1.xml':
            s = data.decode()
            a = s.index('<a:p>', s.index('<p:txBody>'))
            b = s.index('</p:txBody>', a)
            rpr = '<a:rPr sz="2400"/>'
            body = ('<a:p><a:r>' + rpr + '<a:t>Alpha</a:t></a:r><a:br>' + rpr + '</a:br><a:r>' + rpr + '<a:t>beta gamma</a:t></a:r></a:p>'
                    + '<a:p><a:r>' + rpr + '<a:t>one </a:t></a:r><a:fld id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}" type="slidenum">' + rpr + '<a:t>12</a:t></a:fld><a:r>' + rpr + '<a:t> two</a:t></a:r></a:p>'
                    + '<a:p><a:r>' + rpr + '<a:t>go</a:t></a:r><a:fld id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2C}" type="slidenum">' + rpr + '<a:t>12</a:t></a:fld></a:p>')
            data = (s[:a] + body + s[b:]).encode()
        zout.writestr(item, data)
`, join(ROOT, 'demo/samples/deck.pptx'), join(SITE, 'samples/brdeck.pptx')]);
const server = createServer((req, rsp) => {
	const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
	try {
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
const BUDGET_MS = 10_000;
/** Poll (state only, no fixed sleeps) until `read()` satisfies `ok`; returns the last value. */
const until = async (read, ok, budgetMs = BUDGET_MS) => {
	const t0 = Date.now();
	let v = await read();
	while (!ok(v) && Date.now() - t0 < budgetMs) {
		await new Promise((r) => setTimeout(r, 25));
		v = await read();
	}
	return v;
};
const titleReady = () => {
	const sr = document.querySelector('nitro-pptx').shadowRoot;
	for (const s of sr.querySelectorAll('.pptxv-para span')) {
		if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
			const r = document.createRange();
			r.selectNodeContents(s);
			return r.getBoundingClientRect().width > 0;
		}
	}
	return false;
};

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span');
	}, null, { timeout: 60_000 });
	await page.waitForFunction(titleReady, null, { timeout: 60_000 });
	// This test is about where typed characters land: AutoCorrect (pptx-autocorrect.mjs) would capitalize them.
	await page.evaluate(() => document.querySelector('nitro-pptx').setAttribute('autocorrect', 'off'));

	/** The caret offset in the engine, or -1. */
	const caret = () => page.evaluate(async () => {
		const r = await document.querySelector('nitro-pptx').shellAction('pptx-caret', '');
		return r && r.k ? r.k[1] : -1;
	});
	const selected = () => page.evaluate(async () => (await document.querySelector('nitro-pptx').getSelection()).textRange?.text ?? '');
	/** The title shape's paragraphs from the saved model. */
	const paras = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
		const sp = /<p:txBody>([\s\S]*?)<\/p:txBody>/.exec(xml);
		return sp ? [...sp[1].matchAll(/<a:p>([\s\S]*?)<\/a:p>/g)].map((p) => [...p[1].matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((t) => t[1]).join('')) : [];
	};
	const titleXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
		return /<p:txBody>([\s\S]*?)<\/p:txBody>/.exec(xml)?.[1] ?? '';
	};
	const at = (want) => until(caret, (c) => c === want);
	const step = async (key, want, label) => {
		await page.keyboard.press(key);
		const got = await at(want);
		check(got === want, `${label}: ${key} want caret ${want}, got ${got}`);
	};

	// Build "Nitro XML alpha, beta" + "next para" in the title: word starts 0 6 10 15(,) 17 / 22 27, ends 21 / 31.
	const box = await page.evaluate(() => {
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
	if (!box) throw new Error('title span "Nitro" not found');
	await page.mouse.dblclick(box.x, box.y);
	await page.keyboard.press('Control+End');
	await page.keyboard.type(' alpha, beta');
	await page.keyboard.press('Enter');
	await page.keyboard.type('next para');
	await at(31);
	const built = await until(paras, (p) => p.length === 2 && p[1] === 'next para');
	check(built.join('|') === 'Nitro XML alpha, beta|next para', `setup: got ${JSON.stringify(built)}`);

	await step('Control+ArrowLeft', 27, 'left');
	await step('Control+ArrowLeft', 22, 'left');
	await step('Control+ArrowLeft', 17, 'left to the previous paragraph last word');
	await step('Control+ArrowLeft', 15, 'punctuation is its own stop');
	await step('Control+ArrowRight', 17, 'right');
	await step('Control+ArrowRight', 21, 'right to the paragraph end');
	await step('Control+ArrowRight', 22, 'right across the paragraph break');
	await step('Control+ArrowUp', 0, 'paragraph up');
	await step('Control+ArrowDown', 22, 'paragraph down');
	await step('Control+ArrowDown', 31, 'paragraph down at the last paragraph goes to the end');
	await step('Control+ArrowDown', 31, 'held at the end of the body');
	await step('Control+ArrowRight', 31, 'held at the end of the body');
	await step('Control+Home', 0, 'home');
	await step('Control+ArrowLeft', 0, 'held at the start of the body');
	await step('Control+ArrowRight', 6, 'right skips the trailing space');

	// Shift extends from the anchor by the same stops.
	await page.keyboard.press('Control+Home');
	await at(0);
	await page.keyboard.press('Control+Shift+ArrowRight');
	await page.keyboard.press('Control+Shift+ArrowRight');
	await at(10);
	const sel = await until(selected, (s) => s === 'Nitro XML ');
	check(sel === 'Nitro XML ', `Ctrl+Shift+Right x2 selected ${JSON.stringify(sel)}`);
	await page.keyboard.press('Control+Shift+ArrowLeft');
	const shrunk = await until(selected, (s) => s === 'Nitro ');
	check(shrunk === 'Nitro ', `Ctrl+Shift+Left selected ${JSON.stringify(shrunk)}`);

	// Ctrl+Backspace removes the word before the caret as one undo step; Ctrl+Delete the word after it.
	await page.keyboard.press('Control+End');
	await at(31);
	await page.keyboard.press('Control+Backspace');
	const cut = await until(paras, (p) => p[1] === 'next ');
	check(cut.join('|') === 'Nitro XML alpha, beta|next ', `Ctrl+Backspace: got ${JSON.stringify(cut)}`);
	check((await at(27)) === 27, 'caret after Ctrl+Backspace should sit at 27');
	await page.keyboard.press('Control+z');
	const undone = await until(paras, (p) => p[1] !== 'next ');
	check(undone.join('|') === 'Nitro XML alpha, beta|next para', `one Ctrl+Z after Ctrl+Backspace: got ${JSON.stringify(undone)}`);
	await page.keyboard.press('Control+Home');
	await at(0);
	await page.keyboard.press('Control+Delete');
	const fwd = await until(paras, (p) => p[0] !== 'Nitro XML alpha, beta');
	check(fwd.join('|') === 'XML alpha, beta|next para', `Ctrl+Delete: got ${JSON.stringify(fwd)}`);
	// Word moves stay ordered with typed characters: "ab", Ctrl+Left, "X" with no wait in between gives "Xab".
	await page.keyboard.press('Control+End');
	await page.keyboard.press('Enter');
	await page.keyboard.type('ab');
	await page.keyboard.press('Control+ArrowLeft');
	await page.keyboard.type('X');
	const ordered = await until(paras, (p) => p.length === 3 && p[2].length >= 3);
	check(ordered[2] === 'Xab', `type "ab", Ctrl+Left, type "X": want "Xab", got ${JSON.stringify(ordered[2])}`);

	// A deck whose title holds a soft line break and a field. Flat text: "Alpha\vbeta gamma\none 1 two" (the break is
	// one code point, U+000B; a field is one code point, U+FFFC, whatever it shows): word starts 0 6 11 / 17 21 (the field,
	// one word) 23 / 27 29 (the field right after "go"); the paragraph starts are 0, 17 and 27.
	await page.evaluate(async () => {
		const el = document.querySelector('nitro-pptx');
		const done = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
		await el.loadBuffer(await (await fetch('./samples/brdeck.pptx')).arrayBuffer(), 'brdeck.pptx');
		await done;
	});
	await page.waitForFunction(() => {
		for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
			if (s.firstChild?.data === 'Alpha') {
				const r = document.createRange();
				r.selectNodeContents(s);
				return r.getBoundingClientRect().width > 0;
			}
		}
		return false;
	}, null, { timeout: 60_000 });
	const spanPoint = (text, k) => page.evaluate(([text, k]) => {
		for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
			if (s.firstChild?.data === text) {
				const rng = document.createRange();
				rng.setStart(s.firstChild, k);
				rng.setEnd(s.firstChild, k + 1);
				const b = rng.getBoundingClientRect();
				return { x: b.left + 1, y: b.top + b.height / 2 };
			}
		}
		return null;
	}, [text, k]);
	const alpha = await spanPoint('Alpha', 1);
	await page.mouse.dblclick(alpha.x, alpha.y);
	await page.keyboard.press('Control+Home');
	await at(0);
	await step('Control+ArrowRight', 6, 'br: right crosses the line break as a word gap');
	await step('Control+ArrowRight', 11, 'br: right');
	await step('Control+ArrowRight', 16, 'br: right to the paragraph end');
	await step('Control+ArrowRight', 17, 'br: right into the next paragraph');
	await step('Control+ArrowRight', 21, 'fld: a field is one word, the run before it is no stop');
	await step('Control+ArrowRight', 23, 'fld: right past the field');
	await step('Control+ArrowLeft', 21, 'fld: left onto the field');
	await step('Control+Home', 0, 'br: home');
	await step('Control+ArrowDown', 17, 'br: paragraph down skips the line break');
	await step('Control+ArrowUp', 0, 'br: paragraph up skips the line break');
	await page.keyboard.press('Control+ArrowRight');
	await at(6);
	await step('Control+ArrowUp', 0, 'br: paragraph up from the second line goes to the paragraph start');

	// A field right after a word is a stop of its own (the painted "1" must not join "go" into "go1").
	await page.keyboard.press('Control+End');
	await at(30);
	await step('Control+ArrowLeft', 29, 'fld: left onto a field right after a word');
	await step('Control+ArrowLeft', 27, 'fld: left past the field to the word before it');
	await step('Control+ArrowRight', 29, 'fld: right stops at the field, not the end of "go" plus the field');
	await step('Control+ArrowRight', 30, 'fld: right past the field');

	// Catches: a click after a field whose cached text ("12") differs from its painted value ("1") landing inside the cached
	// text, so the typed character went between "1" and "2" (or the field was rewritten) instead of right after the field.
	const fld = await page.evaluate(() => {
		const s = document.querySelector('nitro-pptx').shadowRoot.querySelector('span[data-pptx-field="1"]');
		const b = s.getBoundingClientRect();
		return { text: s.textContent, x: b.right - 1, y: b.top + b.height / 2 };
	});
	check(fld.text === '1', `the field paints the live slide number, got ${JSON.stringify(fld.text)}`);
	await page.mouse.click(fld.x, fld.y);
	check((await at(22)) === 22, 'a click after the field should put the caret at 22');
	await page.keyboard.type('Q');
	const afterFld = await until(titleXml, (x) => x.includes('Q'));
	check(
		/<a:t>one <\/a:t><\/a:r><a:fld id="\{B6F15528-21DE-4FAA-801E-634DDDAF4B2B\}" type="slidenum">(?:(?!<\/a:fld>)[\s\S])*<a:t>12<\/a:t><\/a:fld><a:r>(?:(?!<\/a:r>)[\s\S])*<a:t>Q two<\/a:t>/.test(afterFld),
		`Q must land right after the field, the field keeping its id, type and cached text: ${afterFld}`,
	);
	check((afterFld.match(/<a:fld /g) ?? []).length === 2, `both fields must survive the edit: ${afterFld}`);

	// A click on the second line lands on the same offset the engine counts, so typing there goes to the right spot.
	const g = await spanPoint('gamma', 0);
	await page.mouse.click(g.x, g.y);
	check((await at(11)) === 11, 'a click on "gamma" after a line break should put the caret at 11');
	await page.keyboard.type('Z');
	const typed = await until(titleXml, (x) => x.includes('Z'));
	check(typed.includes('<a:br') && typed.split('<a:p>').length === 4, `typing after a line break must keep it a line break: ${typed}`);
	check(/<a:br[\s\S]*<a:t>beta Zgamma<\/a:t>/.test(typed), `Z must land inside the second line: ${typed}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx word nav:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx word nav: Ctrl+Arrow word and paragraph stops, Shift extension, Ctrl+Backspace / Delete in one undo step');
