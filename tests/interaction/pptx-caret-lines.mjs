// SPDX-License-Identifier: MIT
/**
 * PowerPoint Home / End on a wrapped line and Shift+Enter at the end of a paragraph, on the built pptx-full demo (Chromium),
 * #1044 and #1113.
 * Run: node tests/interaction/pptx-caret-lines.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: End on a wrapped line stopping before the line's trailing space, or drawing the caret on the next line, so
 * typing lands in the wrong place; Home on the second line of a paragraph going to the end of the first; Shift+Home /
 * Shift+End not selecting to the same places; Shift+Enter starting a new paragraph (or, in a paragraph that ends in a
 * line break, drawing no empty line after it, so the caret and the typed text sat on the line above and the box did not grow).
 */
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-caret-lines-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
// A title paragraph that wraps onto at least three lines, then a short one that the Shift+Enter case ends.
const LONG = 'alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega alpha beta gamma delta epsilon zeta';
const SHORT = 'Four';

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
// The demo deck with its title rewritten to the two paragraphs above.
execFileSync('python3', ['-I', '-c', `
import sys, zipfile
src, dst, long_text, short_text = sys.argv[1:5]
zin = zipfile.ZipFile(src)
with zipfile.ZipFile(dst, 'w', zipfile.ZIP_DEFLATED) as zout:
    for item in zin.infolist():
        data = zin.read(item.filename)
        if item.filename == 'ppt/slides/slide1.xml':
            s = data.decode().replace('y="2103120"', 'y="228600"', 1)  # the title moves up: the taller text must not run under the subtitle
            a = s.index('<a:p>', s.index('<p:txBody>'))
            b = s.index('</p:txBody>', a)
            t = lambda x: '<a:r><a:rPr sz="2800"/><a:t>' + x + '</a:t></a:r>'
            body = '<a:p>' + t(long_text) + '</a:p><a:p>' + t(short_text) + '</a:p>'
            data = (s[:a] + body + s[b:]).encode()
        zout.writestr(item, data)
`, join(ROOT, 'demo/samples/deck.pptx'), join(SITE, 'samples/linesdeck.pptx'), LONG, SHORT]);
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

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span');
	}, null, { timeout: 60_000 });
	// The demo's own deck must finish opening before another is loaded over it (else its open is reported as failed).
	await page.waitForFunction(() => {
		for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
			if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith('Nitro')) {
				const r = document.createRange();
				r.selectNodeContents(s);
				return r.getBoundingClientRect().width > 0;
			}
		}
		return false;
	}, null, { timeout: 60_000 });
	await page.waitForFunction(() => {
		const veil = document.querySelector('.over');
		return !!veil && veil.hidden;
	}, null, { timeout: 60_000 });

	const caret = () => page.evaluate(async () => {
		const r = await document.querySelector('nitro-pptx').shellAction('pptx-caret', '');
		return r && r.k ? r.k[1] : -1;
	});
	const selected = () => page.evaluate(async () => (await document.querySelector('nitro-pptx').getSelection()).textRange?.text ?? '');
	const at = (want) => until(caret, (c) => c === want);
	/** The painted caret bar's client top (the caret as the user sees it). */
	const barTop = () => page.evaluate(() => {
		const b = document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc');
		return b && b.style.display !== 'none' ? b.getBoundingClientRect().top : null;
	});
	/** The title's paragraphs from the saved deck: an `a:br` is U+000B, as in the engine's flat text. */
	const paragraphs = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
		const body = /<p:txBody>([\s\S]*?)<\/p:txBody>/.exec(xml)[1];
		return [...body.matchAll(/<a:p(?: [^>]*)?>([\s\S]*?)<\/a:p>/g)].map((p) =>
			[...p[1].matchAll(/<a:t[^>]*>([^<]*)<\/a:t>|<a:br\b/g)].map((x) => x[1] ?? '\u000b').join(''),
		);
	};
	/** Where the first paragraph's characters are painted: line starts (code points) and each character's left / top / middle y. */
	const geometry = () => page.evaluate(() => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const para = [...sr.querySelectorAll('.pptxv-para')].find((p) => p.textContent.startsWith('alpha'));
		if (!para) return null;
		const chars = [];
		for (const sp of para.querySelectorAll('span')) {
			const tn = sp.firstChild;
			if (!tn || tn.nodeType !== 3) continue;
			for (let i = 0; i < tn.data.length; i++) {
				const r = document.createRange();
				r.setStart(tn, i);
				r.setEnd(tn, i + 1);
				const q = [...r.getClientRects()].find((x) => x.height > 0);
				chars.push(q ? { x: q.left, t: q.top, y: q.top + q.height / 2 } : null);
			}
		}
		const starts = [];
		let key = null;
		chars.forEach((c, i) => {
			if (!c) return;
			const k = Math.round(c.t / 4);
			if (k !== key) starts.push(i);
			key = k;
		});
		return { starts, chars };
	});
	/** The last paragraph's painted box. */
	const shortPara = () => page.evaluate(() => {
		const sr = document.querySelector('nitro-pptx').shadowRoot;
		const p = [...sr.querySelectorAll('.pptxv-para')].find((q) => q.textContent.startsWith('Four'));
		const r = p && p.getBoundingClientRect();
		return r ? { top: r.top, h: r.height } : null;
	});
	/** The first three letters of the first run starting with `prefix`, once the slide has stopped moving (title autofit settles after a load). */
	const wordPoint = (prefix) => page.evaluate((pre) => new Promise((done) => {
		const read = () => {
			for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
				if (s.firstChild && s.firstChild.data && s.firstChild.data.startsWith(pre)) {
					const rng = document.createRange();
					rng.setStart(s.firstChild, 0);
					rng.setEnd(s.firstChild, 3);
					const b = rng.getBoundingClientRect();
					return b.width > 0 ? { x: b.left + b.width / 2, y: b.top + b.height / 2 } : null;
				}
			}
			return null;
		};
		let last = '';
		let same = 0;
		let frames = 0;
		const tick = () => {
			const p = read();
			const now = JSON.stringify(p);
			same = p && now === last ? same + 1 : 0;
			last = now;
			if (same >= 20 || ++frames > 1200) done(p);
			else requestAnimationFrame(tick);
		};
		requestAnimationFrame(tick);
	}), prefix);
	/** Load the two-paragraph deck afresh and put the caret at the start of its first paragraph, in text edit. */
	const fresh = async () => {
		// Leave text edit (Esc: edit, select, none) so the viewer's edit state is not carried over into the new deck.
		await page.keyboard.press('Escape');
		await page.keyboard.press('Escape');
		await page.evaluate(async () => {
			const el = document.querySelector('nitro-pptx');
			const done = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
			await el.loadBuffer(await (await fetch('./samples/linesdeck.pptx')).arrayBuffer(), 'linesdeck.pptx');
			await done;
		});
		// The drop-zone veil sits over the slide until the load has finished, and takes the presses meanwhile.
		try {
			await page.waitForFunction(() => {
				const veil = document.querySelector('.over');
				return !!veil && veil.hidden;
			}, null, { timeout: 60_000 });
		} catch (e) {
			// Say what the veil was showing (an error text here names the failed open); the bare timeout hides it.
			const shown = await page.evaluate(() => {
				const veil = document.querySelector('.over');
				return veil ? { hidden: veil.hidden, text: veil.textContent.trim().slice(0, 300) } : null;
			});
			throw new Error(`the demo veil stayed up after the reload: ${JSON.stringify(shown)} (${String(e.message).split('\n')[0]})`);
		}
		const p = await wordPoint('alpha');
		if (!p) throw new Error('the first paragraph was not painted');
		await page.mouse.dblclick(p.x, p.y);
		await page.keyboard.press('Control+Home');
		const c = await at(0);
		if (c !== 0) throw new Error(`could not put the caret in the first paragraph (caret ${c})`);
		await until(barTop, (t) => t !== null);
	};
	/** Click in the middle of line `n` (0-based) of the first paragraph; returns the caret offset. */
	const clickInLine = async (g, n) => {
		const m = g.starts[n] + 5;
		await page.mouse.click(g.chars[m].x + 1, g.chars[m].y);
		await at(m);
		// The caret bar is drawn on that line once the press has landed in the view too (keys read the view's caret).
		const top = await until(barTop, (t) => t !== null && Math.abs(t - g.chars[m].t) < 3);
		check(top !== null && Math.abs(top - g.chars[m].t) < 3, `click in line ${n + 1} drew the caret at ${top}, line is at ${g.chars[m].t}`);
		return m;
	};

	await fresh();
	const g = await until(geometry, (x) => x && x.starts.length >= 3 && x.chars.length === LONG.length);
	check(g && g.starts.length >= 3, `the paragraph must wrap onto three lines or more: ${g && g.starts}`);
	if (!g || g.starts.length < 3) throw new Error('fixture does not wrap');
	const [s1, s2] = [g.starts[1], g.starts[2]]; // first offset of line 2 and line 3
	check(s1 > 0 && LONG[s1 - 1] === ' ', `a wrapped line ends in its space: ${JSON.stringify(LONG.slice(s1 - 3, s1 + 3))}`);
	const rest = SHORT;
	const expect = (text) => [text, rest];
	const settled = async (want, what) => {
		const got = await until(paragraphs, (p) => p[0] === want[0] && p[1] === want[1]);
		check(got[0] === want[0] && got[1] === want[1], `${what}: want ${JSON.stringify(want)}, got ${JSON.stringify(got)}`);
	};

	// End on line 2 goes after the line's trailing space (the start of line 3) and is drawn on line 2; typing appends to line 2.
	let m = await clickInLine(g, 1);
	await page.keyboard.press('End');
	check((await at(s2)) === s2, `End on line 2: want caret ${s2}`);
	const topEnd = await until(barTop, (t) => t !== null);
	check(Math.abs(topEnd - g.chars[s1 + 5].t) < 3, `End on line 2 draws the caret on line 2: bar ${topEnd}, line 2 ${g.chars[s1 + 5].t}, line 3 ${g.chars[s2 + 1].t}`);
	await page.keyboard.type('Y');
	await settled(expect(LONG.slice(0, s2) + 'Y' + LONG.slice(s2)), 'End then Y');

	// Home on line 2 goes to the start of line 2, not the end of line 1.
	await fresh();
	m = await clickInLine(g, 1);
	await page.keyboard.press('Home');
	check((await at(s1)) === s1, `Home on line 2: want caret ${s1}`);
	await page.keyboard.type('Y');
	await settled(expect(LONG.slice(0, s1) + 'Y' + LONG.slice(s1)), 'Home then Y');

	// End then Home stays on the line the caret is on (line 2), whichever line the offset also belongs to.
	await fresh();
	m = await clickInLine(g, 1);
	await page.keyboard.press('End');
	await at(s2);
	await page.keyboard.press('Home');
	check((await at(s1)) === s1, `End, Home on line 2: want caret ${s1}`);
	await page.keyboard.type('Y');
	await settled(expect(LONG.slice(0, s1) + 'Y' + LONG.slice(s1)), 'End, Home, Y');

	// Home puts the caret at the start of line 3 and keeps it there (a second Home does not go up to line 2).
	await fresh();
	await clickInLine(g, 2);
	await page.keyboard.press('Home');
	await page.keyboard.press('Home');
	check((await at(s2)) === s2, `Home, Home on line 3: want caret ${s2}`);
	const top3 = await until(barTop, (t) => t !== null && Math.abs(t - g.chars[s2 + 1].t) < 3);
	check(top3 !== null && Math.abs(top3 - g.chars[s2 + 1].t) < 3, `Home on line 3 draws the caret on line 3: bar ${top3}, line 3 ${g.chars[s2 + 1].t}`);

	// End on the last line goes to the paragraph's end (before the next paragraph), Home on line 1 to its start.
	await fresh();
	await clickInLine(g, g.starts.length - 1);
	await page.keyboard.press('End');
	check((await at(LONG.length)) === LONG.length, `End on the last line: want caret ${LONG.length}`);
	await page.keyboard.type('Y');
	await settled(expect(LONG + 'Y'), 'End on the last line, Y');
	await fresh();
	await clickInLine(g, 0);
	await page.keyboard.press('Home');
	check((await at(0)) === 0, 'Home on line 1: want caret 0');

	// Shift+End and Shift+Home select to the same places; typing replaces just that.
	await fresh();
	m = await clickInLine(g, 1);
	await page.keyboard.press('Shift+End');
	await at(s2);
	let sel = await until(selected, (t) => t.length === s2 - m);
	check(sel === LONG.slice(m, s2), `Shift+End selected ${JSON.stringify(sel)}, want ${JSON.stringify(LONG.slice(m, s2))}`);
	await page.keyboard.type('Y');
	await settled(expect(LONG.slice(0, m) + 'Y' + LONG.slice(s2)), 'Shift+End then Y');
	await fresh();
	m = await clickInLine(g, 1);
	await page.keyboard.press('Shift+Home');
	await at(s1);
	sel = await until(selected, (t) => t.length === m - s1);
	check(sel === LONG.slice(s1, m), `Shift+Home selected ${JSON.stringify(sel)}, want ${JSON.stringify(LONG.slice(s1, m))}`);
	await page.keyboard.type('Y');
	await settled(expect(LONG.slice(0, s1) + 'Y' + LONG.slice(m)), 'Shift+Home then Y');

	// Shift+Enter at the end of a paragraph: a line break, an empty line the caret sits on and the text goes to, a taller box.
	await fresh();
	const w = await wordPoint(SHORT);
	await page.mouse.dblclick(w.x, w.y);
	await until(barTop, (t) => t === null); // the word is selected: no caret bar yet
	await page.keyboard.press('End');
	await until(barTop, (t) => t !== null);
	const end = LONG.length + 1 + SHORT.length;
	check((await at(end)) === end, `End in the last paragraph: want caret ${end}`);
	const before = await until(shortPara, (p) => !!p && p.h > 0);
	await page.keyboard.press('Shift+Enter');
	check((await at(end + 1)) === end + 1, `Shift+Enter: want caret ${end + 1}`);
	const grown = await until(shortPara, (p) => p && p.h > before.h * 1.6);
	check(grown.h > before.h * 1.6 && grown.h < before.h * 2.4, `Shift+Enter grows the paragraph by one line: ${before.h} -> ${grown.h}`);
	const onNew = await until(barTop, (t) => t !== null && t > before.top + before.h * 0.6);
	check(onNew !== null && onNew > before.top + before.h * 0.6, `the caret is on the new empty line: bar ${onNew}, first line ${before.top} (+${before.h})`);
	await page.keyboard.type('Z');
	await settled([LONG, SHORT + '\u000bZ'], 'Shift+Enter then Z');
	const after = await until(shortPara, (p) => !!p);
	check(after.h < before.h * 2.4, `typing on the new line keeps it two lines: ${after.h} vs one line ${before.h}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx caret lines:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx caret lines: Home / End and Shift+Home / Shift+End on wrapped lines, Shift+Enter empty line');
