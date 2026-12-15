// SPDX-License-Identifier: MIT
/**
 * PowerPoint bullets, numbering and list levels inside a table cell on the built pptx-full demo (Chromium), #1269: in a
 * cell Bullets and Numbering toggle on the paragraphs the caret, a selection or a Tab-selected cell touches, and Increase /
 * Decrease List Level (and Tab / Shift+Tab at the start of a bulleted paragraph) change the level. The cell paints the marker
 * (read back from the painted block: marker text, its position against the text, the list kind and level it carries), the
 * ribbon's Bullets / Numbering buttons follow the caret paragraph, each action is one undo step, a:pPr attributes the edit
 * does not touch survive save, and the saved deck reopens with the list painted.
 * Run: node tests/interaction/pptx-table-bullets.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-table-bullets-site');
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

// The fixture deck: a 2 x 2 table (Name, Value / Alpha, 42) whose cells carry margins.
const DECK = readFileSync(join(ROOT, 'fixtures/agent-generated/pptxgenjs.pptx'));
const button = (id) => `.ox .rbn [data-testid="ribbon-command-${id}"]`;

/** The paragraphs of cell (r, c) of the saved slide: each one's whole `a:pPr` and the text of its runs. */
const cellParas = (xml, r, c) => {
	const tc = xml.split('<a:tr ')[r + 1].split(/<a:tc[ >]/)[c + 1];
	return tc.split('<a:p>').slice(1).map((p) => ({
		ppr: (/<a:pPr[^>]*?(?:\/>|>[\s\S]*?<\/a:pPr>)/.exec(p) || [''])[0],
		text: [...p.matchAll(/<a:t>([^<]*)<\/a:t>/g)].map((m) => m[1]).join(''),
	}));
};
const view = (xml, r, c) => JSON.stringify(cellParas(xml, r, c));
/** The `a:tbl` of the slide: the deck has bulleted text outside it. */
const tableOf = (xml) => xml.slice(xml.indexOf('<a:tbl>'), xml.indexOf('</a:tbl>'));
const attrOf = (ppr, name) => (new RegExp(`<a:pPr[^>]*? ${name}="([^"]*)"`).exec(ppr) || [])[1];
const listIn = (ppr) => (/<a:buChar char="([^"]*)"/.test(ppr) ? 'bullet' : /<a:buAutoNum /.test(ppr) ? 'numbered' : /<a:buNone\/>/.test(ppr) ? 'none' : '');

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
	/** The cell's own text, as the painted runs read. */
	const cellText = (r, c) =>
		page.evaluate(([row, col]) => {
			const cell = document.querySelector('nitro-pptx').shadowRoot.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			return [...cell.querySelectorAll('.pptxv-table-run')].map((n) => n.textContent).join('');
		}, [r, c]);
	/**
	 * What the cell paints for each of its paragraphs: the list marker (its text and where it sits against the paragraph's
	 * first run) and the list kind and level the painted block carries.
	 */
	const painted = (r, c) =>
		page.evaluate(([row, col]) => {
			const cell = document.querySelector('nitro-pptx').shadowRoot.querySelector(`td[data-row-index="${row}"][data-cell-index="${col}"]`);
			const cellBox = cell.getBoundingClientRect();
			return [...cell.querySelectorAll('.pptxv-table-para')].map((p) => {
				const m = p.querySelector('[data-pptx-bullet-marker]');
				const run = p.querySelector('.pptxv-table-run');
				const mb = m && m.getBoundingClientRect();
				const rb = run && run.getBoundingClientRect();
				return {
					marker: m ? m.textContent.trim() : null,
					kind: p.getAttribute('data-pptx-list-kind'),
					level: p.getAttribute('data-pptx-list-level'),
					markerLeft: mb ? mb.left - cellBox.left : null,
					markerRight: mb ? mb.right - cellBox.left : null,
					textLeft: rb ? rb.left - cellBox.left : null,
				};
			});
		}, [r, c]);
	const markers = async (r, c) => (await painted(r, c)).map((p) => p.marker);
	const pressed = (id) => page.evaluate((sel) => [...document.querySelectorAll(sel)].some((n) => n.getAttribute('aria-pressed') === 'true'), `[data-testid="ribbon-command-${id}"]`);
	const click = (id) => page.locator(button(id)).click();
	const undo = () => page.keyboard.press('Control+z');

	await open(DECK, 'table.pptx');
	const original = await slideXml();
	check(view(original, 1, 0).includes('Alpha') && view(original, 1, 1).includes('42'), `the fixture table is not what the test expects: ${view(original, 1, 0)}`);
	check(!/<a:buChar|<a:buAutoNum|lvl=/.test(tableOf(original)), 'the fixture table already has a list');

	// ---- a cell with two paragraphs, the second one centred (an a:pPr attribute the list edits must keep) ----
	let box = await textBox(1, 0);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'a click past the end of "Alpha" did not put the caret in the cell');
	await page.keyboard.press('Enter');
	await page.keyboard.type('beta');
	check(await until(async () => (await cellText(1, 0)).endsWith('beta')), `typing a second paragraph: ${await cellText(1, 0)}`);
	await page.keyboard.press('Control+e');
	let saved = await savedWhere((xml) => (cellParas(xml, 1, 0)[1] || { ppr: '' }).ppr.includes('algn="ctr"'));
	check(saved.ok, `Center did not centre the second paragraph: ${view(saved.xml, 1, 0)}`);

	// ---- Bullets with the caret in the second paragraph: that paragraph only ----
	check(!(await pressed('home.bullets')), 'Bullets reads pressed before any list');
	await click('home.bullets');
	saved = await savedWhere((xml) => listIn((cellParas(xml, 1, 0)[1] || { ppr: '' }).ppr) === 'bullet');
	// Catches: Bullets in a cell refused, bulleting every paragraph of the cell, or writing no hanging indent so the text runs under the marker.
	check(saved.ok, `Bullets with the caret in "beta" did not bullet it: ${view(saved.xml, 1, 0)}`);
	const [first, second] = cellParas(saved.xml, 1, 0);
	check(listIn(first.ppr) !== 'bullet', `Bullets in the second paragraph bulleted the first: ${view(saved.xml, 1, 0)}`);
	check(attrOf(second.ppr, 'marL') === '285750' && attrOf(second.ppr, 'indent') === '-285750', `the bullet has no hanging indent: ${second.ppr}`);
	// Catches: the edit rewriting the a:pPr and losing the alignment the user did not touch.
	check(second.ppr.includes('algn="ctr"'), `Bullets dropped the paragraph's alignment: ${second.ppr}`);
	check(await until(async () => (await markers(1, 0)).join('|') === '|•'), `the cell does not paint the bullet: ${JSON.stringify(await painted(1, 0))}`);
	let paras = await painted(1, 0);
	// Catches: the marker painted over its text, or on the first paragraph; the hang is what keeps the text clear of the marker.
	check(paras.length === 2 && paras[0].marker === null && paras[1].marker === '•', `painted markers: ${JSON.stringify(paras)}`);
	check(paras[1].kind === 'bullet' && paras[1].level === '0', `the painted block does not carry its list: ${JSON.stringify(paras[1])}`);
	check(paras[1].markerRight <= paras[1].textLeft + 0.5 && paras[1].markerLeft < paras[1].textLeft, `the marker is not before the text: ${JSON.stringify(paras[1])}`);
	check(await until(() => pressed('home.bullets')), 'Bullets does not read pressed with the caret in a bulleted paragraph');
	check(!(await pressed('home.numbering')), 'Numbering reads pressed in a bulleted paragraph');
	check(await caretIn(1, 0), 'the Bullets button took the caret out of the cell');

	// One Ctrl+Z takes the whole bullet back.
	await undo();
	saved = await savedWhere((xml) => listIn(cellParas(xml, 1, 0)[1].ppr) !== 'bullet');
	// Catches: a list change taking more than one undo step, or an undo that leaves the marker painted.
	check(saved.ok && (await cellText(1, 0)).endsWith('beta'), `one Ctrl+Z did not undo exactly the Bullets: ${view(saved.xml, 1, 0)}`);
	check(await until(async () => (await markers(1, 0)).every((m) => m === null)), `Undo left a marker painted: ${JSON.stringify(await painted(1, 0))}`);
	check(await until(async () => !(await pressed('home.bullets'))), 'Bullets still reads pressed after Undo');

	// ---- Numbering, then Numbering again turns it off ----
	await click('home.numbering');
	saved = await savedWhere((xml) => listIn(cellParas(xml, 1, 0)[1].ppr) === 'numbered');
	check(saved.ok, `Numbering did not number the caret paragraph: ${view(saved.xml, 1, 0)}`);
	check(attrOf(cellParas(saved.xml, 1, 0)[1].ppr, 'marL') === '342900', `the numbered paragraph has no hanging indent: ${view(saved.xml, 1, 0)}`);
	check(await until(async () => (await markers(1, 0))[1] === '1.'), `the cell does not paint the number: ${JSON.stringify(await painted(1, 0))}`);
	check(await until(() => pressed('home.numbering')) && !(await pressed('home.bullets')), 'only Numbering should read pressed in a numbered paragraph');
	await click('home.numbering');
	saved = await savedWhere((xml) => listIn(cellParas(xml, 1, 0)[1].ppr) === 'none');
	check(saved.ok && !cellParas(saved.xml, 1, 0)[1].ppr.includes('buAutoNum'), `Numbering on a numbered paragraph did not turn the list off: ${view(saved.xml, 1, 0)}`);
	check(await until(async () => (await markers(1, 0)).every((m) => m === null)), `the number is still painted after Numbering was turned off: ${JSON.stringify(await painted(1, 0))}`);
	check(await until(async () => !(await pressed('home.numbering'))), 'Numbering still reads pressed after it was turned off');
	await undo();
	await undo();
	// The fixture's paragraphs carry `a:buNone` with no margin: that is the state two undos must come back to.
	saved = await savedWhere((xml) => !/<a:buChar|<a:buAutoNum/.test(tableOf(xml)) && attrOf(cellParas(xml, 1, 0)[1].ppr, 'marL') === '0');
	check(saved.ok && cellParas(saved.xml, 1, 0)[1].ppr.includes('<a:buNone/>'), `two Ctrl+Z (one per list action) did not bring back the unlisted paragraph: ${view(saved.xml, 1, 0)}`);

	// ---- List level: Increase moves the marker over, Decrease at the first level changes nothing and is no undo step ----
	await click('home.bullets');
	check(await until(async () => (await markers(1, 0))[1] === '•'), 'the bullet is not painted before the level test');
	const level0 = (await painted(1, 0))[1];
	await click('home.indent');
	saved = await savedWhere((xml) => attrOf(cellParas(xml, 1, 0)[1].ppr, 'lvl') === '1');
	// Catches: Increase List Level in a cell refused, or writing a level without moving the margin so nothing shows.
	check(saved.ok && attrOf(cellParas(saved.xml, 1, 0)[1].ppr, 'marL') === '742950', `Increase List Level did not set lvl and move the margin one level: ${view(saved.xml, 1, 0)}`);
	check(cellParas(saved.xml, 1, 0)[1].ppr.includes('algn="ctr"') && listIn(cellParas(saved.xml, 1, 0)[1].ppr) === 'bullet', `Increase List Level lost the alignment or the bullet: ${view(saved.xml, 1, 0)}`);
	check(await until(async () => (await painted(1, 0))[1].level === '1'), `the painted block is not at level 1: ${JSON.stringify(await painted(1, 0))}`);
	const level1 = (await painted(1, 0))[1];
	check(level1.markerLeft > level0.markerLeft + 20 && level1.textLeft > level0.textLeft + 20, `the marker and text did not move over one level: ${JSON.stringify([level0, level1])}`);
	await click('home.outdent');
	saved = await savedWhere((xml) => attrOf(cellParas(xml, 1, 0)[1].ppr, 'lvl') === undefined);
	check(saved.ok && attrOf(cellParas(saved.xml, 1, 0)[1].ppr, 'marL') === '285750', `Decrease List Level did not go back to the first level: ${view(saved.xml, 1, 0)}`);
	const before = saved.xml;
	await click('home.outdent');
	// Decrease at the first level is nothing to do: the file is as it was and no undo step was spent (the next Ctrl+Z undoes the Decrease before it).
	check((await slideXml()) === before, 'Decrease List Level at the first level changed the file');
	await undo();
	saved = await savedWhere((xml) => attrOf(cellParas(xml, 1, 0)[1].ppr, 'lvl') === '1');
	check(saved.ok, `Decrease at the first level spent an undo step: ${view(saved.xml, 1, 0)}`);
	await click('home.outdent');
	await savedWhere((xml) => attrOf(cellParas(xml, 1, 0)[1].ppr, 'lvl') === undefined);

	// ---- Tab at the start of a bulleted paragraph changes the level; elsewhere it moves between cells ----
	await page.keyboard.press('Home');
	await page.keyboard.press('Tab');
	saved = await savedWhere((xml) => attrOf(cellParas(xml, 1, 0)[1].ppr, 'lvl') === '1');
	// Catches: Tab at the start of a bulleted paragraph in a cell moving to the next cell instead of demoting the paragraph.
	check(saved.ok && (await caretIn(1, 0)), `Tab at the start of a bulleted paragraph did not change its level in place: ${view(saved.xml, 1, 0)}`);
	await page.keyboard.press('Shift+Tab');
	saved = await savedWhere((xml) => attrOf(cellParas(xml, 1, 0)[1].ppr, 'lvl') === undefined);
	check(saved.ok && (await caretIn(1, 0)), `Shift+Tab did not take the paragraph back a level in place: ${view(saved.xml, 1, 0)}`);
	await page.keyboard.press('Shift+Tab');
	check(await until(() => inCell(0, 1)), 'Shift+Tab at the first level did not go to the previous cell');
	check(!/lvl=/.test(tableOf(await slideXml())), 'Shift+Tab at the first level changed a list level');
	// Back to the bulleted paragraph, the caret mid-paragraph: Tab goes to the next cell, the level stays.
	box = await textBox(1, 0);
	const para2 = await centre(`${td(1, 0)} .pptxv-table-para:nth-of-type(2) .pptxv-table-run`);
	await page.mouse.click(para2.x, para2.y);
	check(await until(() => caretIn(1, 0)), 'a click in the bulleted paragraph did not put the caret in the cell');
	await page.keyboard.press('Tab');
	check(await until(() => inCell(1, 1)), 'Tab with the caret inside a bulleted paragraph did not move to the next cell');
	check(!/lvl=/.test(tableOf(await slideXml())), 'Tab in the middle of a paragraph changed a list level');

	// ---- a Tab-selected cell: Bullets reaches all its text ----
	check(await until(() => highlightIn(1, 1)), 'Tab did not select the text of the next cell');
	await click('home.bullets');
	saved = await savedWhere((xml) => listIn(cellParas(xml, 1, 1)[0].ppr) === 'bullet');
	check(saved.ok, `Bullets on a Tab-selected cell did not bullet it: ${view(saved.xml, 1, 1)}`);
	check(await until(async () => (await markers(1, 1))[0] === '•'), `the Tab-selected cell does not paint its bullet: ${JSON.stringify(await painted(1, 1))}`);
	check(!view(saved.xml, 0, 0).includes('buChar') && !view(saved.xml, 0, 1).includes('buChar'), 'Bullets in a cell reached another cell');
	await undo();
	await savedWhere((xml) => listIn(cellParas(xml, 1, 1)[0].ppr) !== 'bullet');

	// ---- a selection over both paragraphs of a cell numbers both ----
	box = await textBox(1, 0);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(1, 0)), 'a click past the end of the first paragraph did not put the caret in the cell');
	await page.keyboard.press('Control+a');
	check(await until(() => highlightIn(1, 0)), 'Ctrl+A did not select the cell text');
	await click('home.numbering');
	saved = await savedWhere((xml) => cellParas(xml, 1, 0).every((p) => listIn(p.ppr) === 'numbered'));
	// Catches: a list command on a selection that spans paragraphs reaching only the caret paragraph.
	check(saved.ok, `Numbering over a selection of both paragraphs did not number both: ${view(saved.xml, 1, 0)}`);
	check(await until(async () => (await markers(1, 0)).join('|') === '1.|2.'), `the cell does not paint 1. and 2.: ${JSON.stringify(await painted(1, 0))}`);

	// ---- save, reopen, and the list paints from the file ----
	const file = await savedBytes();
	const xml = zipEntries(file)['ppt/slides/slide1.xml']().toString('utf8');
	// Catches: the cell's run and cell properties being rewritten away when a list is saved.
	check(xml.split('marT="45720"').length - 1 === 4, 'saving a table with a list changed its cell properties (a:tcPr)');
	check(cellParas(xml, 1, 0)[1].ppr.includes('algn="ctr"'), `the saved list lost the paragraph's alignment: ${view(xml, 1, 0)}`);
	check((tableOf(xml).match(/<a:buAutoNum /g) || []).length === 2 && !/<a:buChar/.test(tableOf(xml)), `the saved table does not have exactly the two numbered paragraphs: ${view(xml, 1, 0)}`);
	await open(file, 'listed.pptx');
	check(await until(async () => (await markers(1, 0)).join('|') === '1.|2.'), `the reopened table does not paint its numbers: ${JSON.stringify(await painted(1, 0))}`);
	paras = await painted(1, 0);
	check(paras.every((p) => p.kind === 'numbered' && p.level === '0' && p.markerRight <= p.textLeft + 0.5), `the reopened list is not painted as a numbered list at level 0 with its marker before the text: ${JSON.stringify(paras)}`);

	// ---- a bulleted cell with no text shows its marker while it is edited, and Tab changes its level (#1284) ----
	// The reopened deck starts with no text edit under way: a click on the empty slide ends the one the loader still holds.
	const empty = await rect('[aria-roledescription=slide]');
	await page.mouse.click(empty.x + empty.w - 8, empty.y + empty.h - 8);
	box = await textBox(0, 1);
	await page.mouse.click(box.x + box.w + 3, box.y + box.h / 2);
	check(await until(() => caretIn(0, 1)), 'a click past the end of "Value" did not put the caret in the cell');
	await page.keyboard.press('Control+a');
	await page.keyboard.press('Delete');
	check(await until(async () => (await cellText(0, 1)) === ''), `Delete did not empty the cell: ${await cellText(0, 1)}`);
	await click('home.bullets');
	saved = await savedWhere((xml) => listIn(cellParas(xml, 0, 1)[0].ppr) === 'bullet');
	check(saved.ok, `Bullets in a cell with no text did not bullet it: ${view(saved.xml, 0, 1)}`);
	// Catches: an empty bulleted paragraph painting no marker while its cell is edited (as PowerPoint does right after Enter in a list).
	check(
		await until(async () => (await markers(0, 1))[0] === '•'),
		`the empty bulleted cell paints no marker while it is edited: ${JSON.stringify(await painted(0, 1))} ${await page.evaluate(async () => {
			const el = document.querySelector('nitro-pptx');
			const r = await el.shellAction('pptx-caret', '');
			return `${el.shadowRoot.querySelector('td[data-row-index="0"][data-cell-index="1"]').innerHTML.slice(0, 300)} caret ${JSON.stringify(r && r.k)} outline ${el.shadowRoot.querySelector('.pptx-sel')?.dataset.mode}`;
		})}`,
	);
	check(await until(() => caretIn(0, 1)), 'the caret left the empty bulleted cell');
	await page.keyboard.press('Tab');
	saved = await savedWhere((xml) => attrOf(cellParas(xml, 0, 1)[0].ppr, 'lvl') === '1');
	// Catches: Tab in a cell with no text but a bullet moving to the next cell, as the caret code found no list on its block.
	check(saved.ok && (await caretIn(0, 1)), `Tab in the empty bulleted cell did not change its level in place: ${view(saved.xml, 0, 1)}`);
	// Clicking away ends the edit: the empty paragraph paints no marker at rest.
	const away = await rect('[aria-roledescription=slide]');
	await page.mouse.click(away.x + away.w - 8, away.y + away.h - 8);
	check(await until(async () => (await markers(0, 1)).every((m) => m === null)), `an empty bulleted cell paints a marker at rest: ${JSON.stringify(await painted(0, 1))}`);

	check(errors.length === 0, `error events: ${errors}`);
	check(pageErrors.length === 0, `uncaught page errors: ${pageErrors}`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx table bullets:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx table bullets: Bullets and Numbering toggle on the caret paragraph, a Tab-selected cell and a selection, the marker paints and the ribbon follows the caret paragraph, List Level and Tab change the level in place, one undo step each, a:pPr attributes survive, and the saved file reopens with its list');
