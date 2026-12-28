// SPDX-License-Identifier: MIT
/**
 * PowerPoint Up/Down move the caret by visual line inside a text body on the built pptx-full demo (Chromium), #1101.
 * Run: node tests/interaction/pptx-caret-updown.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: ArrowUp/ArrowDown in text-edit mode falling through to the shape nudge (the shape moved 8 px while its text was
 * edited and the caret stayed put); the caret not keeping its x (sticky goal) across presses; Up on the first line and Down on
 * the last not going to the start and end; Shift+Down not extending the selection; and Esc then Down no longer nudging. Also
 * a click on an empty paragraph or on the empty line after a trailing line break putting the caret in the nearest line with
 * text, and the caret of an empty paragraph drawn on the line below it (#1113).
 */
import { execFileSync } from 'node:child_process';
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-caret-updown-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };
const EMU = 9525; // one slide px; a nudge moves 8 px and lands on a whole px

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
// The demo deck with its title rewritten to: "Line one", an empty paragraph, "Line three", "Four" + a trailing a:br, "Five". At
// 16 pt all six lines stay inside the title's box: a click below it belongs to the subtitle.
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
            rpr = '<a:rPr sz="1600"/>'
            t = lambda x: '<a:r>' + rpr + '<a:t>' + x + '</a:t></a:r>'
            body = ('<a:p>' + t('Line one') + '</a:p><a:p><a:endParaRPr sz="1600"/></a:p><a:p>' + t('Line three') + '</a:p>'
                    + '<a:p>' + t('Four') + '<a:br>' + rpr + '</a:br></a:p><a:p>' + t('Five') + '</a:p>')
            data = (s[:a] + body + s[b:]).encode()
        zout.writestr(item, data)
`, join(ROOT, 'demo/samples/deck.pptx'), join(SITE, 'samples/uddeck.pptx')]);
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
const LONG = ' alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon';

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.pptxv-para span');
	}, null, { timeout: 60_000 });
	await page.waitForFunction(titleReady, null, { timeout: 60_000 });

	const caret = () => page.evaluate(async () => {
		const r = await document.querySelector('nitro-pptx').shellAction('pptx-caret', '');
		return r && r.k ? r.k[1] : -1;
	});
	const selected = () => page.evaluate(async () => (await document.querySelector('nitro-pptx').getSelection()).textRange?.text ?? '');
	const at = (want) => until(caret, (c) => c === want);
	/** The painted caret bar's client x and top (the caret as the user sees it). */
	const bar = () => page.evaluate(() => {
		const b = document.querySelector('nitro-pptx').shadowRoot.querySelector('.nxpc');
		const r = b && b.getBoundingClientRect();
		return b && b.style.display !== 'none' ? { x: r.left, top: r.top } : null;
	});
	const barAfter = (pred) => until(bar, (b) => b && pred(b));
	const titleOff = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
		const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
		const m = /<a:off x="(-?\d+)" y="(-?\d+)"/.exec(xml);
		return m ? [Number(m[1]), Number(m[2])] : null;
	};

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
	await page.keyboard.type(LONG);
	const END = 'Nitro XML'.length + LONG.length;
	await at(END);
	const off0 = await titleOff();
	check(!!off0, 'no a:off on the title in the saved deck');

	// The last line: where the caret sits at the end; wrapped text has at least three lines.
	const last = await barAfter(() => true);
	await page.keyboard.press('ArrowUp');
	const up1 = await barAfter((b) => b.top < last.top - 2);
	const c1 = await caret();
	check(c1 > 0 && c1 < END, `Up from the end: caret ${c1} should be inside the text`);
	check(Math.abs(up1.x - last.x) < 40, `Up kept x within a glyph: ${last.x} -> ${up1.x}`);
	await page.keyboard.press('ArrowUp');
	const up2 = await barAfter((b) => b.top < up1.top - 2);
	const c2 = await caret();
	check(c2 < c1, `second Up moved the caret back: ${c1} -> ${c2}`);
	// Down twice returns to the same offset at the end line's x (sticky goal).
	await page.keyboard.press('ArrowDown');
	await barAfter((b) => Math.abs(b.top - up1.top) < 2);
	await page.keyboard.press('ArrowDown');
	const back = await barAfter((b) => Math.abs(b.top - last.top) < 2);
	check(Math.abs(back.x - last.x) < 40, `Down, Down returns to the original x: ${last.x} vs ${back.x}`);
	const cb = await until(caret, (c) => c > c1);
	check(cb === END, `Down on the last line goes to the end, got ${cb} want ${END}`);
	// Up then Up then Down then Down at a non-end start: Up from a mid-line offset, Down returns to it (sticky x).
	await page.keyboard.press('ArrowUp');
	await at(c1);
	await page.keyboard.press('ArrowUp');
	await at(c2);
	await page.keyboard.press('ArrowDown');
	check((await at(c1)) === c1, `Down after Up, Up returned to ${c1}`);
	// The shape did not move.
	const off1 = await titleOff();
	check(off1 && off0 && off1[0] === off0[0] && off1[1] === off0[1], `Up/Down in edit mode moved the shape: ${off0} -> ${off1}`);

	// Up past the first line goes to the start; Down past the last to the end.
	await page.keyboard.press('Control+Home');
	await at(0);
	await page.keyboard.press('ArrowDown');
	const d1 = await until(caret, (c) => c > 0);
	check(d1 > 0, 'Down from the start moved to the next line');
	await page.keyboard.press('ArrowUp');
	await at(0);
	await page.keyboard.press('ArrowUp');
	check((await at(0)) === 0, 'Up on the first line stays at the start');

	// Shift+Down extends the selection by a line.
	await page.keyboard.press('Shift+ArrowDown');
	const c3 = await until(caret, (c) => c > 0);
	check(c3 === d1, `Shift+Down moved the caret to ${c3}, want ${d1}`);
	const sel = await until(selected, (s) => s.length === d1);
	check(sel === ('Nitro XML' + LONG).slice(0, d1), `Shift+Down selected ${JSON.stringify(sel)}`);
	check((await titleOff()).join() === off0.join(), 'Shift+Down moved the shape');

	// Esc leaves edit mode; then Down nudges the shape by one step.
	await page.keyboard.press('Escape');
	await page.keyboard.press('ArrowDown');
	const nudged = await until(titleOff, (o) => o && o[1] !== off0[1]);
	const wantY = Math.round(off0[1] / EMU + 8) * EMU;
	check(nudged && nudged[0] === off0[0] && nudged[1] === wantY, `Esc, Down: want y ${wantY}, got ${nudged}`);

	// Empty paragraphs and an empty line after a trailing a:br hold the caret: Down and Up stop on each.
	// Flat text "Line one\n\nLine three\nFour\v\nFive": starts 0, 9 (empty), 10, 21, 26 (the empty line after the trailing break), 27.
	await page.evaluate(async () => {
		const el = document.querySelector('nitro-pptx');
		const done = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
		await el.loadBuffer(await (await fetch('./samples/uddeck.pptx')).arrayBuffer(), 'uddeck.pptx');
		await done;
	});
	const lineOne = () => page.evaluate(() => {
		for (const s of document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-para span')) {
			if (s.firstChild?.data === 'Line') {
				const rng = document.createRange();
				rng.setStart(s.firstChild, 0);
				rng.setEnd(s.firstChild, 3);
				const b = rng.getBoundingClientRect();
				return b.width > 0 ? { x: b.left + b.width / 2, y: b.top + b.height / 2 } : null;
			}
		}
		return null;
	});
	const p1 = await until(lineOne, (p) => !!p);
	await page.mouse.dblclick(p1.x, p1.y);
	await page.keyboard.press('Control+Home');
	await at(0);
	for (const want of [9, 10, 21, 26, 27]) {
		await page.keyboard.press('ArrowDown');
		const got = await at(want);
		check(got === want, `Down: want caret ${want}, got ${got}`);
	}
	for (const want of [26, 21, 10, 9, 0]) {
		await page.keyboard.press('ArrowUp');
		const got = await at(want);
		check(got === want, `Up: want caret ${want}, got ${got}`);
	}
	// A click on each line without text puts the caret there, and draws it there.
	for (const [what, want] of [['the line after the trailing break', 26], ['the empty paragraph', 9]]) {
		const line = await page.evaluate((eol) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const br = sr.querySelector('br[data-pptx-eol]');
			const paras = [...br.closest('.pptxv-para').parentNode.querySelectorAll('.pptxv-para')];
			const r = (eol ? br : paras[1]).getBoundingClientRect();
			const p = paras[1].getBoundingClientRect();
			return { x: p.left + p.width / 2, y: r.top + r.height / 2, top: r.top, bottom: r.bottom };
		}, want === 26);
		await page.mouse.click(line.x, line.y);
		const got = await at(want);
		check(got === want, `click on ${what}: want caret ${want}, got ${got}`);
		const drawn = await barAfter((b) => b.top >= line.top - 2 && b.top < line.bottom);
		check(drawn && drawn.top >= line.top - 2 && drawn.top < line.bottom, `click on ${what}: the caret is drawn at ${drawn?.top}, not in ${line.top}..${line.bottom}`);
	}
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx caret up/down:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx caret up/down: by line with sticky x, first/last line ends, Shift extends, Esc then Down nudges');
