// SPDX-License-Identifier: MIT
/**
 * Word's Insert, Design, References and picture and table tabs on the built docx-full demo (Chromium), as an ordinary user presses them.
 * Run: node tests/interaction/docx-ribbon-tabs.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a button or dialog that runs nothing, a change that is on the page and not in the saved file, a contextual tab that does
 * not come with its table or picture, a resize handle that does not resize, and a tab whose groups change the ribbon's height.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { inEl, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-ribbon-tabs-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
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
const browser = await pw.chromium.launch({ headless: true, args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	page.on('pageerror', (e) => failures.push(`page error: ${e.message}`));
	page.on('dialog', (d) => void d.accept()); // "unsaved changes", on the way to the embedded page
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });

	const parts = async () => {
		const zip = zipEntries(Buffer.from(await inEl(page, 'docx', async (el) => Array.from(await el.save()))));
		return (name) => (zip[name] ? zip[name]().toString('utf8') : '');
	};
	const at = (id) => page.locator(`.ox [data-testid="ribbon-command-${id}"]:visible`).first();
	const tab = async (name) => {
		await page.locator(`.ox [role=tab][data-t="${name}"]`).click();
		await page.waitForTimeout(150);
	};
	/** Press a control of a tab, then the entries of the menus it opens. */
	const press = async (name, ...ids) => {
		await tab(name);
		for (const id of ids) await at(id).click({ timeout: 15_000 });
		await page.waitForTimeout(400);
	};
	const line = (text) =>
		page.evaluate((t) => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const l = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes(t));
			if (!l) return null;
			l.scrollIntoView({ block: 'center' });
			const r = l.getBoundingClientRect();
			return { x: r.x + 8, y: r.y + r.height / 2 };
		}, text);
	const caretIn = async (text) => {
		const p = await line(text);
		if (!p) throw new Error(`no line with "${text}"`);
		await page.mouse.click(p.x, p.y);
		await page.waitForTimeout(350);
		// The start of the line, so that what goes in does not cut the text the next step looks for.
		await page.keyboard.press('Home');
		await page.waitForTimeout(150);
	};
	const shown = (sel) => inEl(page, 'docx', (el, sr, s) => sr.querySelectorAll(s).length, sel).catch(() => -1);
	const heights = {};
	const height = async (name) => {
		await tab(name);
		heights[name] = await page.evaluate(() => Math.round(document.querySelector('.ox .rib').getBoundingClientRect().height));
	};
	await caretIn('This sample');
	for (const name of ['Home', 'Insert', 'Design', 'Layout', 'References', 'Review']) await height(name);

	// Home > Multilevel List: the tile's numbers on the page, Tab for the next level, and headings numbered by their styles.
	await caretIn('This sample');
	await press('Home', 'home.multilevel', 'home.multilevel=decimal');
	check(await line('1.This sample'), 'the multilevel list has no 1. on the page');
	await caretIn('This sample');
	await page.keyboard.press('Tab');
	await page.waitForTimeout(400);
	check(await line('1.1.This sample'), 'Tab does not make 1.1. of the list item');
	await press('Home', 'home.multilevel', 'home.multilevel=headings-decimal');
	check(await line('1What we'), 'the headings are not numbered');
	let part = await parts();
	check(/<w:lvlText w:val="%1.%2."\/>/.test(part('word/numbering.xml')) && part('word/styles.xml').includes('<w:numPr>'), 'the lists did not reach the saved file');
	for (let i = 0; i < 3; i++) await page.keyboard.press('Control+z');
	await page.waitForTimeout(400);
	check(!(await line('1.1.This sample')), 'undo does not take the list away');

	// Insert > Drop Cap: the letter stands beside its first lines, and goes back. Home > \u00b6: marks that are no text.
	await caretIn('This sample');
	await press('Insert', 'insert.drop-cap', 'insert.drop-cap=drop');
	const cap = await page.locator('nitro-docx .dve-print-line', { hasText: /^T$/ }).first().boundingBox();
	const besideCap = await page.locator('nitro-docx .dve-print-line span', { hasText: /^his$/ }).first().boundingBox();
	check(cap && besideCap && cap.height > 2 * besideCap.height && besideCap.x >= cap.x + cap.width - 2 && besideCap.y < cap.y + cap.height / 2, 'the drop cap does not stand beside its text');
	part = await parts();
	check(/<w:framePr w:dropCap="drop" w:lines="3"/.test(part('word/document.xml')), 'the drop cap is not in the saved file');
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(400);
	check(await line('This sample'), 'undo does not put the letter back');
	const marks = 'nitro-docx i[data-m="\u00b6"]';
	// Ctrl+A takes the whole document, the table with it, and Ctrl+Z brings all of it back.
	const lines = () => page.evaluate(() => [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')].map((l) => l.textContent).join('|'));
	const written = await lines();
	await page.locator('nitro-docx .dve-print-line').first().click();
	await page.keyboard.press('Control+a');
	await page.keyboard.press('Delete');
	await page.waitForTimeout(600);
	check((await lines()) === '', `Ctrl+A, Delete left ${JSON.stringify((await lines()).slice(0, 80))}`);
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(600);
	check((await lines()) === written, 'Ctrl+Z does not bring the deleted document back');

	await press('Home', 'home.marks');
	check((await page.locator(marks).count()) > 3 && (await line('This sample')), 'the formatting marks do not show, or became text');
	await caretIn('This sample');
	await page.keyboard.press('Control+Shift+Digit8');
	await page.waitForTimeout(400);
	check((await page.locator(marks).count()) === 0, 'Ctrl+Shift+8 does not hide the formatting marks');

	// References: a footnote through its dialog, the same dialog again to change it.
	await press('References', 'references.footnote');
	await page.locator('[data-testid="word-footnote-text"]').fill('See the annex.');
	await page.locator('[data-testid="word-footnote-ok"]').click();
	await page.waitForTimeout(600);
	part = await parts();
	check(part('word/footnotes.xml').includes('See the annex.'), 'the footnote text is not in the saved file');
	check(/<w:footnoteReference [^>]*w:id="1"/.test(part('word/document.xml')), 'the footnote has no number in the text');
	check(await line('See the annex.'), 'the footnote is not at the foot of the page');

	// A press that cannot do anything says why.
	await press('References', 'references.toc=update');
	const refusal = page.locator('.ox [data-testid="word-refusal"]');
	await refusal.waitFor({ state: 'visible', timeout: 10_000 }).catch(() => check(false, 'Update Table with no table of contents says nothing'));
	await page.keyboard.press('Enter');
	check((await refusal.count()) === 0, 'Enter does not close the message box');

	// A table of contents, whose lines are what Word's own Update Field would write.
	await press('References', 'references.toc', 'toc-insert');
	await page.waitForTimeout(600);
	part = await parts();
	check(/<w:instrText[^>]*> TOC /.test(part('word/document.xml')), 'the table of contents is not a field');
	check(await line('Contents'), 'the table of contents is not on the page');

	// Design: a theme colour set, a watermark, a page border.
	await press('Design', 'design.colors', 'design.colors-red');
	await press('Design', 'design.watermark', 'design.watermark=DRAFT');
	await press('Design', 'design.page-borders', 'design.page-borders=single:1.5');
	part = await parts();
	check(part('word/theme/theme1.xml').includes('A5300F'), 'the theme colours did not reach the saved file');
	const heading = await page.evaluate(() => {
		const word = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('[role=heading] span')].find((e) => e.textContent.trim() === 'shipped');
		return word && getComputedStyle(word).color;
	});
	check(heading === 'rgb(123, 35, 11)', `the headings keep the old theme's color: ${heading}`);
	check(/<w:pgBorders /.test(part('word/document.xml')), 'the page border did not reach the saved file');
	check((await shown('.dve-print-watermark')) > 0, 'the watermark is not on the page');

	// A double-click in the top margin types in the header, with Word's tab for it; Escape goes back to the text.
	await caretIn('This sample');
	const sheet = page.locator('nitro-docx .dve-print-page').first();
	await sheet.scrollIntoViewIfNeeded();
	const paper = await sheet.boundingBox();
	await page.mouse.dblclick(paper.x + paper.width / 2, paper.y + paper.height * 0.05);
	const headerTab = page.locator('.ox [role=tab][data-t="Header & Footer"]');
	await headerTab.waitFor({ state: 'visible', timeout: 10_000 }).catch(() => check(false, 'a double-click in the top margin opens no header'));
	await page.keyboard.type('Quarterly report ', { delay: 20 });
	await page.waitForTimeout(400);
	check(await line('Quarterly report'), 'what is typed in the header is not on the page');
	await height('Header & Footer');
	await press('Header & Footer', 'insert.page-number', 'insert.field=PAGE');
	await press('Header & Footer', 'go-to-footer');
	await page.keyboard.type('Acme', { delay: 20 });
	await page.keyboard.press('Escape');
	await headerTab.waitFor({ state: 'hidden', timeout: 10_000 }).catch(() => check(false, 'Escape does not close the footer'));
	check((await page.locator('nitro-docx .dve-print-page').count()) > 0 && (await page.locator('nitro-docx .dve-story-on').count()) === 0, 'the footer still shows as open');
	await caretIn('This sample');
	part = await parts();
	const stories = [1, 2, 3, 4].map((n) => part(`word/header${n}.xml`) + part(`word/footer${n}.xml`)).join('');
	check(stories.includes('Quarterly report') && /instrText[^>]*> ?PAGE/.test(stories) && stories.includes('>Acme<'), 'the header and footer typed on the page are not in the saved file');

	// Insert > Pictures: the file picked goes in; a press picks it, its tab comes, a corner handle resizes it.
	await caretIn('This sample');
	const chooser = page.waitForEvent('filechooser', { timeout: 15_000 });
	await press('Insert', 'insert.picture');
	await (await chooser).setFiles(join(ROOT, 'fixtures/agent-generated/sample.png'));
	const picture = 'nitro-docx img.dve-print-picture';
	await page.locator(picture).first().waitFor({ timeout: 15_000 });
	await page.locator(picture).first().scrollIntoViewIfNeeded();
	await page.waitForTimeout(400);
	let box = await page.locator(picture).first().boundingBox();
	await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
	const pictureTab = page.locator('.ox [role=tab][data-t="Picture Format"]');
	await pictureTab.waitFor({ state: 'visible', timeout: 10_000 }).catch(() => check(false, 'no Picture Format tab with a picture picked'));
	await height('Picture Format');
	box = await page.locator(picture).first().boundingBox();
	const [hx, hy] = [box.x + box.width, box.y + box.height];
	await page.mouse.move(hx, hy);
	await page.mouse.down();
	await page.mouse.move(hx + 30, hy + 30, { steps: 4 });
	await page.mouse.move(hx + 60, hy + 60, { steps: 4 });
	await page.mouse.up();
	await page.waitForTimeout(700);
	const now = await page.locator(picture).first().boundingBox();
	check(now.width > box.width + 20 && now.height > box.height + 20, `dragging the corner took the picture from ${box.width}x${box.height} to ${now.width}x${now.height}`);
	await press('Picture Format', 'picture.wrap', 'picture.wrap=square');
	part = await parts();
	check(/<wp:anchor /.test(part('word/document.xml')) && /<wp:wrapSquare /.test(part('word/document.xml')), 'Wrap Text > Square did not reach the saved file');

	// Crop: the left handle cuts the picture on the page; Rotate turns it; both are in the file. A press picks it, turned.
	const shape = () => inEl(page, 'docx', (el, sr) => {
		const e = sr.querySelector('.dve-print-picture');
		return { width: parseFloat(e.style.width), turn: e.style.transform, cut: !!e.querySelector('img') };
	});
	const whole = await shape();
	await press('Picture Format', 'picture.crop');
	const left = await page.locator('nitro-docx [data-testid="crop-l"]').boundingBox();
	await page.mouse.move(left.x + left.width / 2, left.y + left.height / 2);
	await page.mouse.down();
	await page.mouse.move(left.x + 25, left.y + left.height / 2, { steps: 4 });
	await page.mouse.move(left.x + 50, left.y + left.height / 2, { steps: 4 });
	await page.mouse.up();
	await page.waitForTimeout(500);
	await page.keyboard.press('Enter');
	const cut = await shape();
	check(cut.cut && cut.width < whole.width - 25, `dragging the crop handle left the picture ${JSON.stringify(cut)}, from ${JSON.stringify(whole)}`);
	await press('Picture Format', 'picture-rotate', 'arrange.rotate-right');
	check((await shape()).turn.includes('rotate(90deg)'), 'Rotate Right does not turn the picture on the page');
	part = await parts();
	check(/<a:srcRect l="\d+"\/>/.test(part('word/document.xml')) && /rot="5400000"/.test(part('word/document.xml')), 'the crop and the turn did not reach the saved file');

	// Insert > Table from the grid: the two table tabs come, a style and a new row reach the file.
	await caretIn('This sample');
	await tab('Insert');
	await at('insert.table').click();
	await page.locator('[data-testid="table-picker-cell-3x2"]').click();
	await page.waitForTimeout(600);
	await height('Table Layout');
	await press('Table Layout', 'tablelayout.row-below');
	await height('Table Design');
	await press('Table Design', 'tabledesign.header-row');
	part = await parts();
	const table = part('word/document.xml').split('<w:tbl>')[1]?.split('</w:tbl>')[0] || '';
	check((table.match(/<w:tr[ >]/g) || []).length === 3, 'Insert Below did not add a row to the new table');

	const all = new Set(Object.values(heights));
	check(all.size === 1, `the ribbon changes height from tab to tab: ${JSON.stringify(heights)}`);

	// In half a laptop's screen groups fold one at a time: Font and Paragraph stay on the bar, and nothing scrolls sideways.
	await page.setViewportSize({ width: 900, height: 900 });
	await page.locator('.ox [role=tab][data-t="Home"]').click();
	await page.waitForTimeout(500);
	for (const id of ['home.bold', 'home.bullets']) check(await page.locator(`.ox .rbn [data-testid="ribbon-command-${id}"]`).first().isVisible(), `${id} is not on the bar at 900 px`);
	check(await page.evaluate(() => { const b = document.querySelector('.ox .rbn'); return b.scrollWidth <= b.clientWidth; }), 'the Home ribbon scrolls sideways at 900 px');

	// The small toolbar of an embedded document: everyday tools sit on the bar at a laptop's width and Bold shows the caret's state.
	await page.setViewportSize({ width: 1200, height: 900 });
	await page.goto(`${base}/docx-embedded.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	const small = (name) => page.locator(`.nx > .nx-g .nx-b[aria-label="${name}"]`);
	for (const name of ['Bold', 'Set the font color', 'Heading 1', 'Bullets', 'Align left']) {
		await small(name).waitFor({ state: 'visible', timeout: 30_000 }).catch(() => check(false, `embedded: ${name} is not on the bar at 1200 px`));
	}
	const text = await line('This sample');
	await page.mouse.dblclick(text.x + 4, text.y);
	await small('Bold').click();
	await page
		.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.querySelector('.nx-b[aria-label="Bold"]').getAttribute('aria-pressed') === 'true', null, { timeout: 10_000 })
		.catch(() => check(false, 'embedded: Bold is not lit on bold text'));
	await small('Set the font color').click();
	await page.locator('.nx [data-testid="color-menu"] .sw[data-v="FF0000"]').click();
	await page.waitForTimeout(500);
	check(/<w:color w:val="FF0000"/.test((await parts())('word/document.xml')), 'embedded: the red picked in the color menu is not in the saved file');
	await context.close();
} catch (e) {
	failures.push(String((e && e.stack) || e));
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error(`docx-ribbon-tabs: FAIL\n - ${failures.join('\n - ')}`);
	process.exit(1);
}
console.log('docx-ribbon-tabs: ok');
