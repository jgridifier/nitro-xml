// SPDX-License-Identifier: MIT
/**
 * xlsx Home colour pickers (#1193): Fill Color and Font Color are split buttons. The caret opens the shared colour menu
 * (the workbook's theme grid with Excel's five tint rows, Standard Colors, No Fill / Automatic, More Colors); the face
 * re-applies the last-used colour (Fill starts yellow, Font red). Each choice is checked in the saved file: a theme pick is
 * `<fgColor theme="N" tint="..."/>` / `<color theme="N" tint="..."/>`, a standard or custom colour is `rgb="FFRRGGBB"`,
 * No Fill is `patternType="none"`, Automatic leaves the font without a `<color>` (what Excel writes: no cell font in the real
 * corpus carries `<color auto="1"/>`), and a bad hex in More Colors is refused with the file unchanged. The painted cell
 * is checked against the swatch that was clicked, and the menu works from the keyboard.
 * Real mouse and keyboard against the xlsx demo (Chromium). Waits on state only.
 * Run: node tests/interaction/xlsx-color-pickers.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
// Cells the demo's conditional formats do not colour (the Format Cells test uses them too).
const A = 'M14';
const B = 'M15';
const C = 'M16';
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const ARROW = (cmd) => BTN(`${cmd}-options`);
const FILL = 'home.fill-color';
const FONT = 'home.font-color';
// Excel's tint for "Lighter 40%" on an accent, and "Darker 25%".
const LIGHTER_40 = '0.3999755851924192';
const DARKER_25 = '-0.249977111117893';

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const part = (z, name) => z[name]().toString('utf8');
/** The `<xf>` of a cell in the saved file, with the font and fill records it points at. */
const cellRecords = async (page, ref) => {
	const z = await saved(page);
	const styles = part(z, 'xl/styles.xml');
	const s = new RegExp(`<c r="${ref}"(?: [^>]*?)? s="(\\d+)"`).exec(part(z, 'xl/worksheets/sheet1.xml'));
	if (!s) return { xf: null, font: null, fill: null, styles };
	const list = (tag) => (new RegExp(`<${tag}s count="\\d+">([\\s\\S]*?)</${tag}s>`).exec(styles)?.[1].match(new RegExp(`<${tag}>[\\s\\S]*?</${tag}>|<${tag}/>`, 'g')) ?? []);
	const xfs = /<cellXfs count="\d+">([\s\S]*?)<\/cellXfs>/.exec(styles)[1].match(/<xf [^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g);
	const xf = xfs[Number(s[1])];
	return { xf, font: list('font')[Number(/fontId="(\d+)"/.exec(xf)[1])], fill: list('fill')[Number(/fillId="(\d+)"/.exec(xf)[1])], styles };
};
const waitRecord = (page, ref, label, want) =>
	step(label, (async () => {
		const end = Date.now() + TIMEOUT;
		for (;;) {
			const r = await cellRecords(page, ref);
			if (want(r)) return r;
			if (Date.now() > end) throw new Error(`the saved ${ref} never matched; font ${r.font} fill ${r.fill}`);
			await page.evaluate(() => new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res))));
		}
	})());

/** The painted look of a cell: its background and the colour of its text. */
const looks = (page, ref) =>
	inEl(page, 'xlsx', (el, sr, r) => {
		const c = sr.querySelector(`[data-testid="cell-${r}"]`);
		const t = c && c.querySelector('.xg-t');
		return c ? { bg: c.style.backgroundColor, ink: t ? t.style.color || getComputedStyle(t).color : '' } : null;
	}, ref);
const waitLooks = (page, ref, label, want) =>
	step(label, pollUntil(page, (a) => {
		const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${a}"]`);
		const t = c && c.querySelector('.xg-t');
		return c ? { bg: c.style.backgroundColor, ink: t ? t.style.color || getComputedStyle(t).color : '' } : null;
	}, ref, (v) => !!v && want(v), { timeout: TIMEOUT, label }));
const rgb = (hex) => `rgb(${[1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)).join(', ')})`;

const expanded = (page, sel, want, label) =>
	step(label, pollUntil(page, (s) => document.querySelector(s)?.getAttribute('aria-expanded'), sel, (v) => v === String(want), { timeout: TIMEOUT, label: `${label}: aria-expanded` }));
const visible = (page, sel) => page.locator(sel).locator('visible=true').first();
const openMenu = async (page, cmd) => {
	await visible(page, ARROW(cmd)).click();
	await expanded(page, ARROW(cmd), true, `${cmd} menu opens`);
};
/** Click a menu entry and return the colour its swatch showed (`#RRGGBB`), if it is one. */
const pick = async (page, cmd, name) => {
	await openMenu(page, cmd);
	const item = page.getByRole('menuitem', { name, exact: typeof name === 'string' });
	const swatch = await item.evaluate((n) => n.style.getPropertyValue('--c').trim());
	await item.click();
	await expanded(page, ARROW(cmd), false, `${cmd} closes after ${name}`);
	return swatch;
};
const selectCell = async (page, ref) => {
	await page.getByTestId(`cell-${ref}`).click();
	await step(`selection ${ref}`, pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};
const errorCount = (page) => page.evaluate(() => window.__errors.length);

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
	const page = await context.newPage();
	await page.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
	}, null, { timeout: 60_000, polling: 'raf' });
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.message));
	});
	// Both buttons are split: the caret opens a menu, the face applies a colour.
	for (const cmd of [FILL, FONT]) {
		check((await visible(page, ARROW(cmd)).getAttribute('aria-haspopup')) === 'menu', `${cmd} has no menu caret`);
	}

	// Catches: the face button applying a colour other than Excel's defaults (Fill yellow, Font red) before any pick.
	await selectCell(page, A);
	await visible(page, BTN(FILL)).click();
	await waitLooks(page, A, 'default fill paints yellow', (v) => v.bg === 'rgb(255, 255, 0)');
	await waitRecord(page, A, 'default fill is saved as rgb FFFFFF00', (r) => /<fgColor rgb="FFFFFF00"\/>/.test(r.fill ?? ''));

	// Catches: a theme swatch flattened to its RGB (it would stop following the theme), the tint dropped, or the painted
	// cell not matching the swatch that was clicked (the grid resolving theme+tint differently from the menu).
	const shown = await pick(page, FILL, /, Accent 1, Lighter 40%$/);
	check(/^#[0-9A-Fa-f]{6}$/.test(shown), `the theme swatch showed "${shown}"`);
	await waitLooks(page, A, 'theme tint paints like its swatch', (v) => v.bg === rgb(shown));
	const themed = await waitRecord(page, A, 'theme tint is saved as theme + tint', (r) => (r.fill ?? '').includes(`<fgColor theme="4" tint="${LIGHTER_40}"/>`));
	check(!/rgb=/.test(themed.fill), 'the theme pick was flattened to rgb');

	// Catches: the face re-applying the built-in default instead of the last-used colour, and the colour bar not showing it.
	await selectCell(page, B);
	check((await visible(page, BTN(FILL)).evaluate((n) => getComputedStyle(n.querySelector('.cpsw')).backgroundColor)) === rgb(shown), 'the Fill Color bar does not show the last-used colour');
	await visible(page, BTN(FILL)).click();
	await waitLooks(page, B, 'the face re-applies the last-used theme tint', (v) => v.bg === rgb(shown));
	const twice = await waitRecord(page, B, 'the second cell saves the same fill', (r) => (r.fill ?? '').includes(`<fgColor theme="4" tint="${LIGHTER_40}"/>`));
	check((twice.styles.match(new RegExp(`<fgColor theme="4" tint="${LIGHTER_40}"/>`, 'g')) || []).length === 1, 'the same theme pick was saved as two fills (style dedupe)');

	// Catches: Excel's darker tint rows saved with the wrong sign or theme column, and a standard colour saved as a theme.
	await pick(page, FILL, /, Accent 2, Darker 25%$/);
	await waitRecord(page, B, 'Darker 25% is saved', (r) => (r.fill ?? '').includes(`<fgColor theme="5" tint="${DARKER_25}"/>`));
	await pick(page, FILL, 'Light Green');
	await waitLooks(page, B, 'a standard colour paints', (v) => v.bg === 'rgb(146, 208, 80)');
	await waitRecord(page, B, 'a standard colour is saved as rgb', (r) => (r.fill ?? '').includes('<fgColor rgb="FF92D050"/>') && !/theme=/.test(r.fill));

	// Catches: No Fill leaving the old colour, or writing a white solid fill.
	await pick(page, FILL, 'No Fill');
	await waitLooks(page, B, 'No Fill clears the paint', (v) => v.bg === '');
	// A cell with nothing left to say goes back to Excel's default style 0 (no `s`, fill 0 = patternType none).
	await waitRecord(page, B, 'No Fill leaves no fill colour', (r) => r.xf === null || (/patternType="none"/.test(r.fill ?? '') && !/fgColor/.test(r.fill)));
	// The face still remembers the colour from before No Fill.
	await visible(page, BTN(FILL)).click();
	await waitLooks(page, B, 'the face puts the last colour back after No Fill', (v) => v.bg === 'rgb(146, 208, 80)');

	// Catches: Font Color writing the fill, the face not starting at red, or a theme font colour flattened to rgb.
	// Font Color: the face applies red, a theme tint is saved as theme + tint, Automatic takes the colour away.
	await selectCell(page, A);
	await visible(page, BTN(FONT)).click();
	await waitLooks(page, A, 'default font colour paints red', (v) => v.ink === 'rgb(255, 0, 0)');
	await waitRecord(page, A, 'default font colour is saved as rgb FFFF0000', (r) => /<color rgb="FFFF0000"\/>/.test(r.font ?? ''));
	const ink = await pick(page, FONT, /, Accent 1, Lighter 40%$/);
	await waitLooks(page, A, 'a theme font colour paints like its swatch', (v) => v.ink === rgb(ink));
	await waitRecord(page, A, 'a theme font colour is saved as theme + tint', (r) => (r.font ?? '').includes(`<color theme="4" tint="${LIGHTER_40}"/>`));
	// Catches: Automatic leaving the previous colour on the cell, or saving a colour Excel would not.
	await pick(page, FONT, 'Automatic');
	await waitRecord(page, A, 'Automatic leaves the font without a colour', (r) => !!r.font && !/<color/.test(r.font));
	await waitLooks(page, A, 'Automatic paints like an unformatted cell', (v) => v.ink !== 'rgb(255, 0, 0)' && v.ink !== rgb(ink));
	check((await looks(page, A)).ink === (await looks(page, C)).ink, 'Automatic does not paint like a plain cell');
	// Automatic is not "remembered": the face still applies the last colour picked.
	await visible(page, BTN(FONT)).click();
	await waitLooks(page, A, 'the face re-applies the last font colour after Automatic', (v) => v.ink === rgb(ink));

	// Catches: More Colors skipping the engine (a bad hex applied or defaulted), or closing on a refusal.
	await openMenu(page, FILL);
	await page.getByRole('menuitem', { name: 'More Colors…', exact: true }).click();
	await page.locator('[data-testid="color-more-hex"]').fill('#1a2b3c');
	await page.locator('[data-testid="color-more-ok"]').click();
	await waitLooks(page, A, 'a custom colour paints', (v) => v.bg === 'rgb(26, 43, 60)');
	await waitRecord(page, A, 'a custom colour is saved as rgb', (r) => (r.fill ?? '').includes('<fgColor rgb="FF1A2B3C"/>'));
	const kept = (await cellRecords(page, A)).styles;
	const errorsBefore = await errorCount(page);
	await openMenu(page, FILL);
	await page.getByRole('menuitem', { name: 'More Colors…', exact: true }).click();
	await page.locator('[data-testid="color-more-hex"]').fill('12345G');
	await page.locator('[data-testid="color-more-ok"]').click();
	await step('a bad hex raises an error', pollUntil(page, () => window.__errors.length, null, (n) => n > errorsBefore, { timeout: TIMEOUT, label: 'error event' }));
	await step('the dialog says why', pollUntil(page, () => document.querySelector('[data-testid="color-more-error"]')?.textContent.length ?? 0, null, (n) => n > 0, { timeout: TIMEOUT, label: 'refusal text' }));
	check((await page.locator('[data-testid="color-more-dialog"]').count()) === 1, 'a refused hex closed the dialog');
	check((await cellRecords(page, A)).styles === kept, 'a refused hex changed the saved styles');
	await page.locator('[data-testid="color-more-cancel"]').click();
	await step('the dialog closes', pollUntil(page, () => !document.querySelector('[data-testid="color-more-dialog"]'), null, (v) => v, { timeout: TIMEOUT, label: 'dialog gone' }));

	// Catches: the menu not reachable or not operable from the keyboard, or its swatches showing no focus ring.
	// Keyboard: ArrowDown on the caret opens the grid, the arrows move across and down it, Escape closes it and returns to the sheet.
	const caret = visible(page, ARROW(FILL));
	await caret.focus();
	await page.keyboard.press('ArrowDown');
	await expanded(page, ARROW(FILL), true, 'keyboard open');
	const at = () => page.evaluate(() => document.activeElement && document.activeElement.getAttribute('aria-label'));
	const first = await at();
	await page.keyboard.press('ArrowRight');
	const right = await at();
	await page.keyboard.press('ArrowDown');
	const down = await at();
	check(/Background 1$/.test(first || '') && /Text 1$/.test(right || '') && /Text 1, (Lighter|Darker)/.test(down || ''), `the arrow keys do not walk the grid (${first} / ${right} / ${down})`);
	// The focused swatch has a visible focus ring.
	check((await page.evaluate(() => getComputedStyle(document.activeElement).outlineStyle)) !== 'none', 'the focused swatch has no focus ring');
	await page.keyboard.press('Enter');
	await expanded(page, ARROW(FILL), false, 'Enter picks and closes');
	await waitRecord(page, A, 'Enter on a swatch applies it (Text 1, tint row 1)', (r) => /<fgColor theme="1" tint="0\.4999/.test(r.fill ?? ''));
	await caret.focus();
	await page.keyboard.press('ArrowDown');
	await expanded(page, ARROW(FILL), true, 'keyboard reopen');
	await page.keyboard.press('Escape');
	await expanded(page, ARROW(FILL), false, 'Escape');
	// Excel gives the keyboard back to the sheet, not to the ribbon button.
	check(await page.evaluate(() => !!document.activeElement?.closest('nitro-xlsx')), 'Escape did not give the keyboard back to the sheet');
	check((await errorCount(page)) === errorsBefore + 1, 'a colour edit raised an unexpected error');
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'xlsx color pickers: ok');
process.exit(failures.length ? 1 : 0);
