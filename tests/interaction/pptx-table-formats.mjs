// SPDX-License-Identifier: MIT
/**
 * PowerPoint table-cell text formats on the built pptx-full demo (Chromium), #1269: inside a table cell Bold, Italic,
 * Underline, size and the paragraph commands act as they do in slide text (#1251): with a caret on the word under it, at a
 * word edge held for the next typed text, with a selection on the selected characters, and with a cell's text selected by
 * Tab on all of it. Alignment acts on the caret's paragraph only. Each format is one undo step. Run and cell properties
 * (`a:rPr`, `a:tcPr`) are in the saved file and the reopened table paints them.
 * Run: node tests/interaction/pptx-table-formats.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-table-formats-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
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
// Wait for the state the next assertion reads (never a fixed sleep); on timeout the assertion reports the actual state.
const until = async (fn, ms = 10_000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) {
		if (await fn()) return true;
		await new Promise((r) => setTimeout(r, 25));
	}
	return false;
};

// The fixture deck: a 2 x 2 table (Name, Value / Alpha, 42) whose runs carry sz=1200 and whose cells carry margins.
const DECK = readFileSync(join(ROOT, 'fixtures/agent-generated/pptxgenjs.pptx'));
const SIZE = '.ox .rbn [data-testid="ribbon-command-home.font-size"]';

/** The paragraphs of cell (r, c) of the saved slide: their `a:pPr` attributes and runs (text and `a:rPr` attributes). */
const cellParas = (xml, r, c) => {
	const tc = xml.split('<a:tr ')[r + 1].split(/<a:tc[ >]/)[c + 1];
	return tc.split('<a:p>').slice(1).map((p) => ({
		ppr: (/<a:pPr([^>]*)>/.exec(p) || [, ''])[1],
		runs: [...p.matchAll(/<a:r><a:rPr([^>]*)>(?:.*?)<a:t>([^<]*)<\/a:t><\/a:r>/g)].map((m) => ({ rpr: m[1], text: m[2] })),
	}));
};
const runsOf = (xml, r, c) => cellParas(xml, r, c).flatMap((p) => p.runs);
/** `{ text: rPr attributes }` for the runs of a cell, a compact view for a failure message. */
const view = (xml, r, c) => JSON.stringify(cellParas(xml, r, c));
const runNamed = (xml, r, c, text) => runsOf(xml, r, c).find((run) => run.text === text);
const has = (run, attr) => !!run && run.rpr.includes(` ${attr}`);

try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	page.setDefaultTimeout(15_000);
	const pageErrors = [];
	page.on('pageerror', (e) => pageErrors.push(String(e)));
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return e && e.readonly === false && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]');
	}, null, { timeout: 60_000 });
	// The demo is still opening its sample: wait for the open to finish before replacing its deck.
	const veilGone = () => {
		const veil = document.querySelector('.over');
		const name = document.querySelector('[data-doc]');
		return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0) && !!name && name.textContent === 'deck.pptx';
	};
	await page.waitForFunction(veilGone, null, { timeout: 60_000 });
	const errors = [];
	await page.exposeFunction('__nxErr', (m) => errors.push(m));
	await page.evaluate(() => document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__nxErr(String((e.detail && e.detail.code) || (e.detail && e.detail.message) || e.detail))));

	const open = async (bytes, name) => {
		await page.evaluate(async ([b64, n]) => {
			const bin = atob(b64);
			const u8 = new Uint8Array(bin.length);
			for (let i = 0; i < bin.length; i++) u8[i] = bin.charCodeAt(i);
			await document.querySelector('nitro-pptx').loadBuffer(u8.buffer, n);
		}, [bytes.toString('base64'), name]);
		await until(() => page.evaluate(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('td[data-row-index="1"][data-cell-index="0"]')));
		await page.waitForFunction(() => {
			const veil = document.querySelector('.over');
			return !!veil && veil.hidden && [...document.querySelectorAll('div.drop')].every((d) => d.getClientRects().length === 0);
		}, null, { timeout: 60_000 });
	};
	const td = (r, c) => `td[data-row-index="${r}"][data-cell-index="${c}"]`;
	const rect = (sel) =>
		page.evaluate((s) => {
			const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
			if (!n) return null;
			const r = n.getBoundingClientRect();
			return { x: r.x, y: r.y, w: r.width, h: r.height };
		}, sel);
	const barrier = () => page.evaluate(() => document.querySelector('nitro-pptx').getContent());
	const savedBytes = async () => Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const slideXml = async () => {
		await barrier();
		return zipEntries(await savedBytes())['ppt/slides/slide1.xml']().toString('utf8');
	};
	/** Wait until the saved slide satisfies `pred`; the last XML is returned either way, for the message. */
	const savedWhere = async (pred) => {
		let xml = '';
		const ok = await until(async () => pred((xml = await slideXml())));
		return { ok, xml };
	};
	const caretIn = (r, c) =>
		page.evaluate(([row, col]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const bar = sr.querySelector('[part="pptx-caret"]');
			const cell = sr.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			if (!bar || !cell || bar.style.display === 'none') return false;
			const b = bar.getBoundingClientRect();
			const t = cell.getBoundingClientRect();
			return b.left >= t.left - 1 && b.right <= t.right + 1 && b.top >= t.top - 1 && b.bottom <= t.bottom + 1;
		}, [r, c]);
	/** The selection highlight rectangles drawn inside cell (r, c): some of its text is selected. */
	const highlightIn = (r, c) =>
		page.evaluate(([row, col]) => {
			const sr = document.querySelector('nitro-pptx').shadowRoot;
			const cell = sr.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			const t = cell.getBoundingClientRect();
			return [...sr.querySelectorAll('.nxph-r')].some((n) => {
				const b = n.getBoundingClientRect();
				return b.width > 0 && b.left >= t.left - 1 && b.right <= t.right + 1 && b.top >= t.top - 1 && b.bottom <= t.bottom + 1;
			});
		}, [r, c]);
	const inCell = async (r, c) => (await caretIn(r, c)) || (await highlightIn(r, c));
	const centre = async (sel) => {
		// The slide is fitted to its desk and repainted after a load: read the box until it holds still.
		let last = '';
		let r = null;
		await until(async () => {
			await page.evaluate((s) => {
				const n = document.querySelector('nitro-pptx').shadowRoot.querySelector(s);
				if (n) n.scrollIntoView({ block: 'center', inline: 'center' });
			}, sel);
			r = await rect(sel);
			const now = JSON.stringify(r);
			const still = !!r && now === last;
			last = now;
			return still;
		});
		return { x: r.x + r.w / 2, y: r.y + r.h / 2 };
	};
	/** The box of the first run of cell (r, c). */
	const textBox = async (r, c) => {
		await centre(`${td(r, c)} span`);
		return rect(`${td(r, c)} span`);
	};
	/** The x of the boundary before character `k` of the first run of cell (r, c). */
	const boundaryX = (r, c, k) =>
		page.evaluate(([row, col, at]) => {
			const sp = document.querySelector('nitro-pptx').shadowRoot.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"] span`);
			const rng = document.createRange();
			rng.setStart(sp.firstChild, at);
			rng.setEnd(sp.firstChild, at);
			return rng.getBoundingClientRect().left;
		}, [r, c, k]);
	/** The cell's own text, as the painted runs read. */
	const cellText = (r, c) =>
		page.evaluate(([row, col]) => {
			const cell = document.querySelector('nitro-pptx').shadowRoot.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			return [...cell.querySelectorAll('.pptxv-table-run')].map((n) => n.textContent).join('');
		}, [r, c]);

	await open(DECK, 'table.pptx');
	const original = await slideXml();
	check(view(original, 1, 0).includes('Alpha') && view(original, 1, 1).includes('42'), `the fixture table is not what the test expects: ${view(original, 1, 0)}`);

	// ---- the caret on a word formats that word ----
	let box = await textBox(1, 0);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'a click past the end of "Alpha" did not put the caret in the cell');
	await page.keyboard.type(' beta');
	check(await until(async () => (await cellText(1, 0)) === 'Alpha beta'), `typing " beta": ${await cellText(1, 0)}`);
	let at = { x: await boundaryX(1, 0, 8), y: box.y + box.h / 2 };
	await page.mouse.click(at.x, at.y);
	await page.keyboard.press('Control+b');
	let saved = await savedWhere((xml) => has(runNamed(xml, 1, 0, 'beta'), 'b="1"'));
	// Catches: Bold with only a caret in a table cell doing nothing, or bolding the whole cell instead of the word under the caret.
	check(saved.ok, `Bold with the caret in "beta" did not bold the word: ${view(saved.xml, 1, 0)}`);
	check(!has(runNamed(saved.xml, 1, 0, 'Alpha '), 'b="1"'), `Bold on a word bolded the text before it: ${view(saved.xml, 1, 0)}`);
	check(has(runNamed(saved.xml, 1, 0, 'beta'), 'sz="1200"') && has(runNamed(saved.xml, 1, 0, 'beta'), 'lang="en-US"'), `the bold run lost its other run properties: ${view(saved.xml, 1, 0)}`);
	check(saved.xml.split('marT="45720"').length - 1 === 4, 'a cell format changed the cell properties (a:tcPr) of the table');
	await page.keyboard.press('Control+z');
	// Catches: a cell format taking more than one undo step (or an undo that also removes the typed text).
	saved = await savedWhere((xml) => !view(xml, 1, 0).includes('b="1"'));
	check(saved.ok && (await cellText(1, 0)) === 'Alpha beta', `one Ctrl+Z did not undo exactly the Bold: ${view(saved.xml, 1, 0)} / ${await cellText(1, 0)}`);

	// ---- at a word edge the format is held for the next typed text ----
	box = await textBox(1, 1);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(1, 1)), 'a click past the end of "42" did not put the caret in the cell');
	const beforeHold = await slideXml();
	await page.keyboard.press('Control+i');
	// The held format shows on the ribbon (Italic lights up) once the engine has it; typing waits for that, as a user does.
	check(await until(() => page.evaluate(() => [...document.querySelectorAll('[data-testid="ribbon-command-home.italic"]')].some((n) => n.getAttribute('aria-pressed') === 'true'))), 'Italic at a word edge did not show as held on the ribbon');
	await page.keyboard.type('78');
	check(await until(async () => (await cellText(1, 1)) === '4278'), `typing after Italic: ${await cellText(1, 1)}`);
	saved = await savedWhere((xml) => has(runNamed(xml, 1, 1, '78'), 'i="1"'));
	// Catches: Italic at a word edge being dropped (the typed text plain), or italicising the whole cell, or only the first typed character.
	check(saved.ok, `Italic at the end of "42" did not reach the typed text: ${view(saved.xml, 1, 1)}`);
	check(!has(runNamed(saved.xml, 1, 1, '42'), 'i="1"'), `the held Italic reached the text that was already there: ${view(saved.xml, 1, 1)}`);
	check(view(beforeHold, 1, 1).includes('42') && !view(beforeHold, 1, 1).includes('i="1"'), 'Italic at a word edge changed the file before any text was typed');
	await page.keyboard.press('Control+z');
	saved = await savedWhere((xml) => !view(xml, 1, 1).includes('i="1"') && runsOf(xml, 1, 1).map((r) => r.text).join('') === '42');
	// Catches: the typed text and its held format being two undo steps, so Ctrl+Z leaves unformatted text behind.
	check((await cellText(1, 1)) === '42', `one Ctrl+Z did not take back the typing with its Italic: ${await cellText(1, 1)} ${view(saved.xml, 1, 1)}`);
	check(!view(saved.xml, 1, 1).includes('i="1"'), `Italic stayed in the file after Undo: ${view(saved.xml, 1, 1)}`);

	// ---- a selection formats the selected characters ----
	box = await textBox(0, 0);
	await page.mouse.click(box.x + 1, box.y + box.h / 2);
	check(await until(() => caretIn(0, 0)), 'a click at the start of "Name" did not put the caret in the cell');
	await page.keyboard.press('Shift+ArrowRight');
	await page.keyboard.press('Shift+ArrowRight');
	check(await until(() => highlightIn(0, 0)), 'Shift+Arrow did not select text in the cell');
	await page.keyboard.press('Control+u');
	saved = await savedWhere((xml) => has(runNamed(xml, 0, 0, 'Na'), 'u="sng"'));
	// Catches: Underline on a selection in a cell underlining the whole cell, or only the word, instead of the selected characters.
	check(saved.ok, `Underline on a selection did not underline "Na": ${view(saved.xml, 0, 0)}`);
	check(!has(runNamed(saved.xml, 0, 0, 'me'), 'u="sng"'), `Underline on "Na" reached the rest of the cell: ${view(saved.xml, 0, 0)}`);
	check(await highlightIn(0, 0), 'a format dropped the selection (PowerPoint keeps it)');
	await page.keyboard.press('Control+z');
	saved = await savedWhere((xml) => !view(xml, 0, 0).includes('u="sng"'));
	check(saved.ok, `one Ctrl+Z did not undo the Underline: ${view(saved.xml, 0, 0)}`);

	// ---- Tab selects a cell's text, and a format applies to all of it ----
	await page.keyboard.press('Tab');
	check(await until(() => inCell(0, 1)), 'Tab did not go to the next cell');
	check(await until(() => highlightIn(0, 1)), 'Tab did not select the next cell\'s text');
	await page.keyboard.press('Control+b');
	saved = await savedWhere((xml) => has(runNamed(xml, 0, 1, 'Value'), 'b="1"'));
	// Catches: a format on a cell selected with Tab bolding only the first character or word, or none of it.
	check(saved.ok, `Bold on a Tab-selected cell did not bold all of "Value": ${view(saved.xml, 0, 1)}`);
	check(runsOf(saved.xml, 0, 1).length === 1, `Bold on the whole cell split its run: ${view(saved.xml, 0, 1)}`);
	check(!view(saved.xml, 0, 0).includes('b="1"') && !view(saved.xml, 1, 0).includes('b="1"'), 'Bold on a cell reached another cell');
	// The size box acts on the same selection: a second format, a second undo step.
	await page.locator(SIZE).click();
	await page.keyboard.type('20');
	await page.keyboard.press('Enter');
	saved = await savedWhere((xml) => has(runNamed(xml, 0, 1, 'Value'), 'sz="2000"'));
	check(saved.ok, `the size box did not size the Tab-selected cell: ${view(saved.xml, 0, 1)}`);
	check(has(runNamed(saved.xml, 0, 1, 'Value'), 'b="1"'), 'the size lost the Bold');
	await page.keyboard.press('Control+z');
	saved = await savedWhere((xml) => has(runNamed(xml, 0, 1, 'Value'), 'sz="1200"'));
	// Catches: Ctrl+Z after two formats undoing both (or neither): each format is one step.
	check(saved.ok && has(runNamed(saved.xml, 0, 1, 'Value'), 'b="1"'), `one Ctrl+Z did not undo exactly the size: ${view(saved.xml, 0, 1)}`);
	await page.keyboard.press('Control+z');
	saved = await savedWhere((xml) => !view(xml, 0, 1).includes('b="1"'));
	check(saved.ok, `the second Ctrl+Z did not undo the Bold: ${view(saved.xml, 0, 1)}`);

	// ---- alignment acts on the caret's paragraph only ----
	box = await textBox(1, 0);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'a click past the end of the cell did not put the caret in it');
	await page.keyboard.press('Enter');
	await page.keyboard.type('second');
	check(await until(async () => (await cellText(1, 0)).endsWith('second')), `typing a second paragraph: ${await cellText(1, 0)}`);
	await page.keyboard.press('Control+e');
	saved = await savedWhere((xml) => (cellParas(xml, 1, 0)[1] || { ppr: '' }).ppr.includes('algn="ctr"'));
	// Catches: Center in a cell centring every paragraph of the cell (or another cell), or the wrong paragraph.
	check(saved.ok, `Center did not centre the caret's paragraph: ${view(saved.xml, 1, 0)}`);
	check(!cellParas(saved.xml, 1, 0)[0].ppr.includes('algn='), `Center on the second paragraph reached the first: ${view(saved.xml, 1, 0)}`);
	check(!view(saved.xml, 0, 0).includes('algn=') && !view(saved.xml, 1, 1).includes('algn='), 'Center in a cell reached another cell');
	await page.keyboard.press('Control+Home');
	await page.keyboard.press('Control+r');
	saved = await savedWhere((xml) => cellParas(xml, 1, 0)[0].ppr.includes('algn="r"'));
	check(saved.ok && cellParas(saved.xml, 1, 0)[1].ppr.includes('algn="ctr"'), `Align Right in the first paragraph did not leave the second centred: ${view(saved.xml, 1, 0)}`);
	await page.keyboard.press('Control+z');
	saved = await savedWhere((xml) => !cellParas(xml, 1, 0)[0].ppr.includes('algn='));
	check(saved.ok && cellParas(saved.xml, 1, 0)[1].ppr.includes('algn="ctr"'), `one Ctrl+Z did not undo exactly the Align Right: ${view(saved.xml, 1, 0)}`);

	// ---- save, reopen, and check the file and the painted table ----
	box = await textBox(1, 0);
	const secondRun = await centre(`${td(1, 0)} .pptxv-table-para:nth-of-type(2) span`);
	await page.mouse.click(secondRun.x, secondRun.y);
	await page.keyboard.press('Control+b');
	saved = await savedWhere((xml) => has(runNamed(xml, 1, 0, 'second'), 'b="1"'));
	check(saved.ok, `Bold on the word "second" in the second paragraph: ${view(saved.xml, 1, 0)}`);
	const file = await savedBytes();
	const xml = zipEntries(file)['ppt/slides/slide1.xml']().toString('utf8');
	// Catches: the cell's run and cell properties (a:rPr sz and lang, a:tcPr margins) being rewritten away when a format is saved.
	check(xml.split('marT="45720"').length - 1 === 4, 'saving a formatted table changed its cell properties (a:tcPr)');
	check(xml.split('sz="1200"').length - 1 >= 6, `saving a formatted table lost run sizes: ${view(xml, 1, 0)}`);
	check(has(runNamed(xml, 1, 0, 'second'), 'b="1"') && cellParas(xml, 1, 0)[1].ppr.includes('algn="ctr"'), `the saved cell lacks its formats: ${view(xml, 1, 0)}`);
	await open(file, 'formatted.pptx');
	const painted = await page.evaluate(() => {
		const cell = document.querySelector('nitro-pptx').shadowRoot.querySelector('td[data-row-index="1"][data-cell-index="0"]');
		const paras = [...cell.querySelectorAll('.pptxv-table-para')];
		const weight = (n) => (n ? Number(getComputedStyle(n).fontWeight) : 0);
		const run = (p, t) => [...p.querySelectorAll('span')].find((s) => s.textContent === t);
		return { count: paras.length, second: paras[1] && getComputedStyle(paras[1]).textAlign, bold: weight(run(paras[1], 'second')), plain: weight(run(paras[0], 'Alpha beta')) };
	});
	check(painted.count === 2 && painted.second === 'center' && painted.bold >= 700 && painted.plain < 700, `the reopened table does not paint the formats: ${JSON.stringify(painted)}`);

	// ---- Format Painter from a cell onto a cell, and onto the cells dragged over ----
	const brush = page.locator('.ox .rbn [data-testid="ribbon-command-home.format-painter"]');
	const armed = (on) => until(async () => (await brush.getAttribute('aria-pressed')) === String(on));
	const copyFromSecond = async () => {
		const from = await centre(`${td(1, 0)} .pptxv-table-para:nth-of-type(2) span`);
		// "second" was clicked just before the deck was saved and opened again: within half a second this press is the second
		// one of a double-click, which selects the word and shows no caret.
		await page.waitForTimeout(600);
		await page.mouse.click(from.x, from.y);
		check(await until(() => caretIn(1, 0)), `a click in "second" did not put the caret in the cell (its text is selected: ${await highlightIn(1, 0)})`);
		await brush.click();
		check(await armed(true), 'Format Painter did not arm with the caret in a cell');
	};
	await copyFromSecond();
	const target = await centre(`${td(0, 1)} span`);
	await page.mouse.click(target.x, target.y);
	saved = await savedWhere((x) => has(runNamed(x, 0, 1, 'Value'), 'b="1"'));
	// Catches: a click in a cell with the brush refused because "it is a table", or painting every cell of it.
	check(saved.ok, `the brush did not paint the clicked cell: ${view(saved.xml, 0, 1)} ${errors}`);
	check(!view(saved.xml, 0, 0).includes('b="1"') && !view(saved.xml, 1, 1).includes('b="1"'), 'the brush painted a cell that was not clicked');
	check(await armed(false), 'the brush stayed armed after painting a cell');
	await page.keyboard.press('Control+z');
	saved = await savedWhere((x) => !view(x, 0, 1).includes('b="1"'));
	check(saved.ok, `one Ctrl+Z did not undo the painted cell: ${view(saved.xml, 0, 1)}`);
	await copyFromSecond();
	const first = await centre(`${td(0, 0)} span`);
	const last = await rect(`${td(0, 1)} span`);
	await page.mouse.move(first.x, first.y);
	await page.mouse.down();
	await page.mouse.move(last.x + last.w / 2, last.y + last.h / 2, { steps: 6 });
	await page.mouse.up();
	saved = await savedWhere((x) => has(runNamed(x, 0, 0, 'Name'), 'b="1"') && has(runNamed(x, 0, 1, 'Value'), 'b="1"'));
	// Catches: the brush dragged over two cells painting only the first one, or part of its text.
	check(saved.ok, `the brush dragged over two cells: ${view(saved.xml, 0, 0)} ${view(saved.xml, 0, 1)} ${errors}`);
	check(!view(saved.xml, 1, 1).includes('b="1"'), 'the brush painted a cell outside the drag');
	await page.keyboard.press('Control+z');
	saved = await savedWhere((x) => !view(x, 0, 0).includes('b="1"') && !view(x, 0, 1).includes('b="1"'));
	check(saved.ok, `one Ctrl+Z did not undo the two painted cells: ${view(saved.xml, 0, 0)} ${view(saved.xml, 0, 1)}`);

	check(errors.length === 0, `error events: ${errors}`);
	check(pageErrors.length === 0, `uncaught page errors: ${pageErrors}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx table formats:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx table formats: caret-word Bold, held Italic for typed text, selection Underline, a Tab-selected cell, the size box, alignment on the caret paragraph only, one undo step per format, Format Painter onto a cell and over a drag, and the saved and reopened file');
