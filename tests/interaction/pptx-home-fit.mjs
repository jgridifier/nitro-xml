// SPDX-License-Identifier: MIT
/**
 * The Home tab fits a 1280 px laptop window (#1313, part of #1285), on the built pptx-full and xlsx-full demos (Chromium).
 * PowerPoint Home shows Clipboard, Slides, Font, Paragraph, Drawing and Editing unfolded at 1280, Excel Home shows every group
 * unfolded there too, every control has a box and none runs past the ribbon's right edge. Narrower windows step groups down in
 * Office's order (large buttons become small, labels go, then groups fold into chips from the right), never out of order. The
 * compact two-row Font group still runs: Bold on a selected shape and the font size box change the saved slide, and the arrow
 * keys walk its controls in the order they are drawn. Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/pptx-home-fit.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Paragraph, Drawing and Editing folded into chips at 1280 wide because the Font group is 542 px wide; a group that
 * folds while a group to its right still has labels or large buttons to give up; a control left without a box or pushed past
 * the right edge; a Font group whose icon-only buttons lose their name or test id; and arrow keys that no longer follow the
 * order the compact Font rows are drawn in.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const SUB = 'TextBox 2';
const PPTX_GROUPS = ['Clipboard', 'Slides', 'Font', 'Paragraph', 'Drawing', 'Editing'];
const ID = (cmd) => `ribbon-command-${cmd}`;
const FONT_ROWS = [
	['home.font-name', 'home.font-name-options', 'home.font-size', 'home.font-size-options', 'home.grow-font', 'home.shrink-font', 'home.clear-format'].map(ID),
	[
		'home.bold',
		'home.italic',
		'home.underline',
		'home.strikethrough',
		'home.subscript',
		'home.superscript',
		'char-spacing',
		'change-case',
		'home.highlight',
		'home.highlight-options',
		'home.font-color',
		'home.font-color-options',
		'effects',
	].map(ID),
];

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const waitUi = (page, label, fn, arg) =>
	page.waitForFunction(fn, arg, { timeout: TIMEOUT, polling: 'raf' }).catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});
const frame = (page) => page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

/** The Home ribbon as laid out now: its own overflow, every group, and every control that is not folded away. */
const homeLayout = (page) =>
	page.evaluate(() => {
		const body = document.querySelector('.ox .rbn');
		const b = body.getBoundingClientRect();
		const groups = [...document.querySelectorAll('.ox .rbn-in .rg:not([hidden])')].map((g) => {
			const r = g.getBoundingClientRect();
			return { name: g.getAttribute('aria-label'), level: Number(g.dataset.lvl || 0), left: r.left, right: r.right, width: r.width };
		});
		const controls = [...document.querySelectorAll('.ox .rbn-in .rg:not([hidden]):not([data-lvl="3"]) .rb')]
			.filter((c) => !c.hidden && !c.closest('[hidden]'))
			.map((c) => {
				const r = c.getBoundingClientRect();
				return { id: c.dataset.testid, group: c.closest('.rg').getAttribute('aria-label'), left: r.left, right: r.right, width: r.width, height: r.height };
			});
		return { scrollWidth: body.scrollWidth, clientWidth: body.clientWidth, left: b.left, right: b.right, groups, controls };
	});

/** The Home ribbon fits `tag`: nothing scrolls, no group is a chip, every control has a box inside the ribbon. */
function checkFits(tag, m, groupNames) {
	check(m.scrollWidth <= m.clientWidth, `${tag}: Home scrolls sideways (scrollWidth ${m.scrollWidth} > clientWidth ${m.clientWidth})`);
	if (groupNames) check(JSON.stringify(m.groups.map((g) => g.name)) === JSON.stringify(groupNames), `${tag}: Home groups are ${m.groups.map((g) => g.name).join(', ')}`);
	for (const g of m.groups) {
		check(g.level !== 3, `${tag}: group ${g.name} is folded into a chip at this width`);
		check(g.width > 0 && g.left >= m.left - 0.5 && g.right <= m.right + 0.5, `${tag}: group ${g.name} is outside the ribbon (${g.left} to ${g.right}, ribbon ${m.left} to ${m.right})`);
	}
	check(m.controls.length > 20, `${tag}: only ${m.controls.length} Home controls are laid out`);
	for (const c of m.controls) {
		check(c.width > 0 && c.height > 0, `${tag}: ${c.id} has no box`);
		check(c.left >= m.left - 0.5 && c.right <= m.right + 0.5, `${tag}: ${c.id} runs past the ribbon edge (${c.left} to ${c.right}, ribbon ${m.left} to ${m.right})`);
	}
}

/** Resize and wait until the ribbon body has the new width and the fit has settled (it overflows until the fit has run). */
async function resize(page, width) {
	await page.setViewportSize({ width, height: 900 });
	await waitUi(page, `ribbon at ${width}`, (w) => {
		const b = document.querySelector('.ox .rbn');
		return b.clientWidth === w && b.scrollWidth <= b.clientWidth;
	}, width);
}

async function openPptx(page) {
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitUi(page, 'viewer ready', () => {
		const e = document.querySelector('nitro-pptx');
		return !!(e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]'));
	});
	await waitUi(page, 'Home ribbon built', () => !!document.querySelector('.ox [data-testid="ribbon-command-home.bold"]') && document.querySelector('.ox [role=tab][data-t=Home]')?.getAttribute('aria-selected') === 'true');
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-pptx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message));
	});
}

const slideXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	return zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
};
const spOf = (xml, name) => xml.split('<p:sp>').find((sp) => sp.includes(`name="${name}"`)) || '';
const waitSaved = async (page, label, pred) => {
	for (const end = Date.now() + TIMEOUT; ; ) {
		const sp = spOf(await slideXml(page), SUB);
		if (pred(sp)) return sp;
		if (Date.now() > end) throw new Error(`${label}: the saved slide never matched; shape ${sp.slice(-500)}`);
		await frame(page);
	}
};

/** Select the subtitle shape (the first click of a session starts the edit session: click until it shows). */
async function selectSubtitle(page) {
	for (let attempt = 0; attempt < 6; attempt++) {
		const p = await page.evaluate(() => {
			const r = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-element]')][1].getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
		});
		await page.mouse.click(p.x, p.y);
		const ok = await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: 2500, polling: 'raf' }).then(() => true, () => false);
		if (ok) break;
	}
	if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) await page.keyboard.press('Escape');
	await waitUi(page, 'font commands enabled', () => !document.querySelector('.ox .rbn [data-testid="ribbon-command-home.bold"]').disabled);
}

/** The Font group as drawn: each row's controls left to right, and whether any shows text of its own. */
const fontRows = (page) =>
	page.evaluate(() => {
		const g = [...document.querySelectorAll('.ox .rbn-in .rg')].find((x) => x.getAttribute('aria-label') === 'Font');
		return [...g.querySelectorAll('.r1')].map((row) => {
			const items = [...row.querySelectorAll('.rb')].map((c) => ({
				id: c.dataset.testid,
				name: c.getAttribute('aria-label') || '',
				title: c.title || '',
				text: c.localName === 'input' ? '' : c.innerText.trim(),
				top: c.getBoundingClientRect().top,
				left: c.getBoundingClientRect().left,
			}));
			return { top: row.getBoundingClientRect().top, items };
		});
	});

try {
	// ---- PowerPoint Home at 1440, 1366, 1280: the fit, the compact Font group, then the commands it holds ----
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await openPptx(page);
	const levelsAt = {};
	const sweep = async (width) => {
		await resize(page, width);
		const m = await homeLayout(page);
		levelsAt[width] = m.groups.map((g) => g.level);
		return m;
	};

	const m1440 = await sweep(1440);
	check(m1440.groups.every((g) => g.level === 0), `1440: a group stepped down although the whole tab fits (levels ${levelsAt[1440]})`);
	checkFits('pptx 1440', m1440, PPTX_GROUPS);
	checkFits('pptx 1366', await sweep(1366), PPTX_GROUPS);

	const m1280 = await sweep(1280);
	checkFits('pptx 1280', m1280, PPTX_GROUPS);
	const lv = Object.fromEntries(m1280.groups.map((g) => [g.name, g.level]));
	for (const name of ['Paragraph', 'Drawing', 'Editing']) check(lv[name] < 3, `pptx 1280: ${name} is folded into a chip; PowerPoint keeps it open here`);
	check(lv.Editing >= 1 && lv.Editing >= lv.Drawing, `pptx 1280: the tab does not fit at full size, so Editing (right-most) steps down first and no less than Drawing (levels ${JSON.stringify(lv)})`);

	// The compact Font group: two rows, boxes and size buttons above, every formatting control an icon below with its name in the tooltip.
	const rows = await fontRows(page);
	check(rows.length === 2, `pptx 1280: Font has ${rows.length} rows, not 2`);
	rows.forEach((row, i) => {
		check(JSON.stringify(row.items.map((c) => c.id)) === JSON.stringify(FONT_ROWS[i]), `pptx 1280: Font row ${i + 1} is ${row.items.map((c) => c.id.replace(ID(''), '')).join(', ')}`);
		check(row.items.every((c, k) => k === 0 || c.left > row.items[k - 1].left), `pptx 1280: Font row ${i + 1} is not drawn left to right in test id order`);
		check(row.items.every((c) => c.name && c.title), `pptx 1280: Font row ${i + 1} has a control without a name or tooltip: ${row.items.filter((c) => !c.name || !c.title).map((c) => c.id)}`);
		check(row.items.every((c) => c.text === ''), `pptx 1280: Font row ${i + 1} shows text on an icon button: ${row.items.filter((c) => c.text).map((c) => `${c.id} "${c.text}"`)}`);
	});
	check(rows.length === 2 && rows[1].top > rows[0].top, 'pptx 1280: the Font formatting row is not below the boxes row');

	// Bold on a selected shape and the size box (the Font group's controls still run).
	await selectSubtitle(page);
	await page.locator(`.ox .rbn [data-testid="${ID('home.bold')}"]`).click();
	await waitSaved(page, 'Bold', (sp) => /<a:rPr[^>]*\bb="1"/.test(sp));
	const SIZE = `.ox .rbn [data-testid="${ID('home.font-size')}"]`;
	await page.locator(SIZE).click();
	await page.keyboard.type('24');
	await page.keyboard.press('Enter');
	await waitSaved(page, 'Size 24', (sp) => /sz="2400"/.test(sp));
	await waitUi(page, 'size box shows 24', (s) => document.querySelector(s)?.value === '24', SIZE);

	// The arrow keys walk the Font controls in drawn order: row by row, left to right (the boxes' inputs hold the caret, so start at Increase Font Size).
	const drawn = await page.evaluate(() => {
		const g = [...document.querySelectorAll('.ox .rbn-in .rg')].find((x) => x.getAttribute('aria-label') === 'Font');
		return [...g.querySelectorAll('.rb')]
			.filter((c) => c.localName !== 'input' && !c.disabled && c.offsetParent)
			.map((c) => ({ id: c.dataset.testid, row: Math.round(c.closest('.r1').getBoundingClientRect().top), left: c.getBoundingClientRect().left }))
			.sort((a, b) => a.row - b.row || a.left - b.left)
			.map((c) => c.id);
	});
	const from = drawn.indexOf(ID('home.grow-font'));
	check(from >= 0 && drawn.length > 10, `pptx 1280: Font controls available to the arrow keys: ${drawn.length}`);
	if (from >= 0) {
		await page.locator(`.ox .rbn [data-testid="${ID('home.grow-font')}"]`).focus();
		const walked = [ID('home.grow-font')];
		for (const want of drawn.slice(from + 1)) {
			await page.keyboard.press('ArrowRight');
			await waitUi(page, `ArrowRight reaches ${want}`, (id) => document.activeElement?.dataset?.testid === id, want);
			walked.push(want);
		}
		check(JSON.stringify(walked) === JSON.stringify(drawn.slice(from)), 'pptx 1280: the arrow keys do not follow the drawn order of the Font group');
	}
	check((await page.evaluate(() => window.__errors)).length === 0, `pptx 1280: page errors ${JSON.stringify(await page.evaluate(() => window.__errors))}`);

	// ---- narrower: the order groups give way in ----
	for (const width of [1200, 1100, 1000]) {
		const m = await sweep(width);
		const levels = m.groups.map((g) => g.level);
		const tag = `pptx ${width}`;
		check(m.groups.every((g) => g.width > 0 && g.right <= m.right + 0.5), `${tag}: a group is outside the ribbon (levels ${levels})`);
		check(levels.every((l, i) => i === 0 || l >= levels[i - 1]), `${tag}: groups step down out of order, left to right is not Clipboard first (levels ${levels.join(' ')})`);
		const folded = m.groups.filter((g) => g.level === 3);
		if (folded.length) {
			// A fold comes only after the groups to its right gave up large buttons and labels (level 2), and it takes the right-most first.
			check(m.groups.slice(-folded.length).every((g) => g.level === 3), `${tag}: folded groups are not the right-most ones (levels ${levels.join(' ')})`);
			check(m.groups.filter((g) => g.level !== 3 && ['Drawing', 'Editing'].includes(g.name)).every((g) => g.level === 2), `${tag}: a group folded while Drawing or Editing still had labels (levels ${levels.join(' ')})`);
			check(m.controls.every((c) => c.width > 0 && c.height > 0 && c.right <= m.right + 0.5), `${tag}: an unfolded control has no box or sits past the edge`);
		}
	}
	check(levelsAt[1000][5] === 3, `pptx 1000: Editing is not folded into a chip (levels ${levelsAt[1000]})`);
	await context.close();

	// ---- Excel Home at 1280 ----
	const xContext = await browser.newContext({ viewport: { width: 1280, height: 900 } });
	const xPage = await xContext.newPage();
	await xPage.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await waitUi(xPage, 'xlsx ready', () => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c') && document.querySelector('.ox [data-testid="ribbon-command-home.bold"]'));
	});
	await waitUi(xPage, 'xlsx Home selected', () => document.querySelector('.ox [role=tab][data-t=Home]')?.getAttribute('aria-selected') === 'true');
	const xm = await homeLayout(xPage);
	check(xm.groups.length >= 6, `xlsx 1280: only ${xm.groups.length} Home groups`);
	checkFits('xlsx 1280', xm);
	await xContext.close();
} catch (e) {
	failures.push(String(e.message || e));
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL pptx home fit:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok pptx home fit: PowerPoint and Excel Home fit at 1280 with every group open, groups fold right to left below that, the compact Font group still runs');
