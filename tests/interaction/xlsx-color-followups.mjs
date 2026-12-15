// SPDX-License-Identifier: MIT
/**
 * xlsx colour follow-ups (#1193): Home > Borders > Line Color and Line Style, the Recent Colors row, and the Format Cells
 * dialog's colours. Each choice is checked in the saved file:
 *  - Line Color opens the same theme/standard palette as Fill and Font Color (plus Automatic); the colour applies to the
 *    borders drawn AFTER it, never to the ones already drawn, and a theme pick is saved as `theme` + `tint`.
 *  - Line Style sets the line later presets draw with.
 *  - Recent Colors lists the custom colours picked in More Colors (shared by Fill, Font and Line Color) and not theme or
 *    standard picks.
 *  - A bad hex in More Colors for Line Color is refused with the reason shown and the pen unchanged.
 *  - Format Cells (Ctrl+1): a theme swatch in the Font tab and the Fill tab is saved as theme + tint, like the ribbon.
 * Real mouse and keyboard against the xlsx demo (Chromium). Waits on state only. Set NITRO_SHOTS to a directory to also
 * save a screenshot of each menu and dialog there.
 * Run: node tests/interaction/xlsx-color-followups.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
// Cells the demo's conditional formats do not colour.
const CELLS = ['M14', 'M15', 'M16', 'M17', 'M18', 'M19'];
const BTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const BORDERS_FACE = 'home.borders';
const BORDERS_ARROW = 'borders-menu';
const FILL = 'home.fill-color';
const FONT = 'home.font-color';
const LIGHTER_40 = '0.3999755851924192';
const DARKER_25 = '-0.249977111117893';
const SHOTS = process.env.NITRO_SHOTS || '';

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
const browser = await pw.chromium.launch({ args: ['--no-sandbox'], executablePath: process.env.NITRO_CHROME || undefined });
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});
const shot = async (page, name) => {
	if (SHOTS) await page.screenshot({ path: join(SHOTS, `${name}.png`) });
};

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save()))));
const part = (z, name) => z[name]().toString('utf8');
/** What a cell's saved style points at: its font, fill and border records, and the whole styles part. */
const cellRecords = async (page, ref) => {
	const z = await saved(page);
	const styles = part(z, 'xl/styles.xml');
	const s = new RegExp(`<c r="${ref}"(?: [^>]*?)? s="(\\d+)"`).exec(part(z, 'xl/worksheets/sheet1.xml'));
	if (!s) return { font: '', fill: '', border: '', styles };
	const list = (tag) => (new RegExp(`<${tag}s count="\\d+">([\\s\\S]*?)</${tag}s>`).exec(styles)?.[1].match(new RegExp(`<${tag}(?: [^>]*)?>[\\s\\S]*?</${tag}>|<${tag}/>`, 'g')) ?? []);
	const xfs = /<cellXfs count="\d+">([\s\S]*?)<\/cellXfs>/.exec(styles)[1].match(/<xf [^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g);
	const xf = xfs[Number(s[1])];
	const at = (tag) => list(tag)[Number(new RegExp(`${tag}Id="(\\d+)"`).exec(xf)[1])] ?? '';
	return { font: at('font'), fill: at('fill'), border: at('border'), styles };
};
const waitRecord = (page, ref, label, want) =>
	step(label, (async () => {
		const end = Date.now() + TIMEOUT;
		for (;;) {
			const r = await cellRecords(page, ref);
			if (want(r)) return r;
			if (Date.now() > end) throw new Error(`the saved ${ref} never matched; font ${r.font} fill ${r.fill} border ${r.border}`);
			await page.evaluate(() => new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res))));
		}
	})());

const visible = (page, sel) => page.locator(sel).locator('visible=true').first();
const expanded = (page, sel, want, label) =>
	step(label, pollUntil(page, (s) => document.querySelector(s)?.getAttribute('aria-expanded'), sel, (v) => v === String(want), { timeout: TIMEOUT, label: `${label}: aria-expanded` }));
const colorMenu = (page) => page.locator('[data-testid="color-menu"]:not([hidden])');
const selectCell = async (page, ref) => {
	await page.getByTestId(`cell-${ref}`).click();
	await step(`selection ${ref}`, pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};
/** Borders caret > an entry of its list (Line Color / Line Style), which opens the shared menu under the Borders button. */
const openBordersEntry = async (page, entry) => {
	await visible(page, BTN(BORDERS_ARROW)).click();
	await page.getByRole('menuitem', { name: entry, exact: true }).click();
	await step(`${entry} menu opens`, colorMenu(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
};
const closed = (page, label) => step(label, colorMenu(page).waitFor({ state: 'hidden', timeout: TIMEOUT }));
const pickInMenu = async (page, name) => {
	await colorMenu(page).getByRole('menuitem', { name, exact: typeof name === 'string' }).click();
	await closed(page, `menu closes after ${String(name)}`);
};
const drawBottom = async (page, ref) => {
	await selectCell(page, ref);
	await visible(page, BTN(BORDERS_FACE)).click();
};
const openSplitMenu = async (page, cmd) => {
	await visible(page, BTN(`${cmd}-options`)).click();
	await step(`${cmd} menu opens`, colorMenu(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
};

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
	const [A, B, C, D, E, F] = CELLS;

	// Catches: Line Color recolouring borders that are already drawn (it only sets the pen for the next ones).
	await drawBottom(page, A);
	await waitRecord(page, A, 'the first border is thin and automatic', (r) => /<bottom style="thin"/.test(r.border) && !/theme=/.test(r.border));
	await openBordersEntry(page, 'Line Color');
	check((await colorMenu(page).getAttribute('aria-label')) === 'Line Color', 'the menu is not named Line Color');
	check((await colorMenu(page).locator('.cpm-g[aria-label="Theme Colors"] .sw').count()) === 60, 'Line Color does not show the 60-swatch theme grid');
	check((await colorMenu(page).locator('.cpm-g[aria-label="Standard Colors"] .sw').count()) === 10, 'Line Color does not show the 10 standard colours');
	check((await colorMenu(page).getByRole('menuitem', { name: 'Automatic', exact: true }).count()) === 1, 'Line Color has no Automatic');
	check((await colorMenu(page).locator('[aria-label="Recent Colors"]').count()) === 0, 'Recent Colors shows before any custom colour was picked');
	await shot(page, 'line-color-menu');
	await pickInMenu(page, /, Accent 2, Lighter 40%$/);
	await waitRecord(page, A, 'the border already drawn keeps its colour', (r) => /<bottom style="thin"/.test(r.border) && !/theme=/.test(r.border));

	// Catches: a theme Line Color saved as the RGB it looks like (it would stop following the theme), or its tint dropped.
	await drawBottom(page, B);
	await waitRecord(page, B, 'the next border is theme + tint', (r) => r.border.includes(`<bottom style="thin"><color theme="5" tint="${LIGHTER_40}"/></bottom>`));
	check(!/rgb=/.test((await cellRecords(page, B)).border), 'the theme Line Color was flattened to rgb');

	// Catches: Line Style not reaching the borders drawn next, or Line Color forgotten when the style changes.
	await openBordersEntry(page, 'Line Style');
	check((await colorMenu(page).getAttribute('aria-label')) === 'Line Style', 'the menu is not named Line Style');
	check((await colorMenu(page).getByRole('menuitem').count()) === 13, 'Line Style does not list the 13 line styles');
	await shot(page, 'line-style-menu');
	await colorMenu(page).getByTestId('line-style-dashed').click();
	await closed(page, 'Line Style closes after Dashed');
	await drawBottom(page, C);
	await waitRecord(page, C, 'a dashed border in the chosen colour', (r) => r.border.includes(`<bottom style="dashed"><color theme="5" tint="${LIGHTER_40}"/></bottom>`));
	await waitRecord(page, B, 'the border drawn before the style change stays thin', (r) => /<bottom style="thin"/.test(r.border));

	// Catches: Automatic leaving the earlier colour on later borders.
	await openBordersEntry(page, 'Line Color');
	await pickInMenu(page, 'Automatic');
	await drawBottom(page, D);
	await waitRecord(page, D, 'Automatic draws an automatic dashed border', (r) => /<bottom style="dashed"/.test(r.border) && !/theme=|rgb=/.test(r.border));

	// Catches: a bad More Colors hex for Line Color being accepted or closing the dialog, or changing the pen.
	const errorsBefore = await page.evaluate(() => window.__errors.length);
	await openBordersEntry(page, 'Line Color');
	await colorMenu(page).getByRole('menuitem', { name: 'More Colors…', exact: true }).click();
	await page.locator('[data-testid="color-more-hex"]').fill('12345G');
	await page.locator('[data-testid="color-more-ok"]').click();
	await step('the refusal says why', pollUntil(page, () => document.querySelector('[data-testid="color-more-error"]')?.textContent.length ?? 0, null, (n) => n > 0, { timeout: TIMEOUT, label: 'refusal text' }));
	check((await page.locator('[data-testid="color-more-dialog"]').count()) === 1, 'a refused Line Color hex closed the dialog');
	check((await page.evaluate(() => window.__errors.length)) === errorsBefore + 1, 'a refused Line Color hex did not raise exactly one error');
	await page.locator('[data-testid="color-more-cancel"]').click();
	await step('the dialog closes', pollUntil(page, () => !document.querySelector('[data-testid="color-more-dialog"]'), null, (v) => v, { timeout: TIMEOUT, label: 'dialog gone' }));
	await drawBottom(page, E);
	await waitRecord(page, E, 'the pen is still automatic after a refusal', (r) => /<bottom style="dashed"/.test(r.border) && !/theme=|rgb=/.test(r.border));

	// Catches: Recent Colors listing theme or standard picks, not listing a custom colour, or not sharing it between pickers.
	await selectCell(page, F);
	await openSplitMenu(page, FILL);
	await colorMenu(page).getByRole('menuitem', { name: 'Light Green', exact: true }).click();
	await closed(page, 'a standard Fill pick closes');
	await openSplitMenu(page, FONT);
	check((await colorMenu(page).locator('[aria-label="Recent Colors"]').count()) === 0, 'a standard pick was added to Recent Colors');
	await colorMenu(page).getByRole('menuitem', { name: 'More Colors…', exact: true }).click();
	await page.locator('[data-testid="color-more-hex"]').fill('#1a2b3c');
	await page.locator('[data-testid="color-more-ok"]').click();
	await waitRecord(page, F, 'the custom Font colour is saved as rgb', (r) => r.font.includes('<color rgb="FF1A2B3C"/>'));
	await openSplitMenu(page, FILL);
	check((await colorMenu(page).locator('[aria-label="Recent Colors"] .sw').count()) === 1, 'Recent Colors does not hold the custom Font colour in the Fill menu');
	await shot(page, 'fill-menu-recent-colors');
	await page.keyboard.press('Escape');
	await closed(page, 'Escape closes the Fill menu');
	await openBordersEntry(page, 'Line Color');
	check((await colorMenu(page).locator('[aria-label="Recent Colors"] .sw').count()) === 1, 'Recent Colors is not shared with Line Color');
	await colorMenu(page).getByTestId('color-recent-1A2B3C').click();
	await closed(page, 'a recent colour closes the menu');
	await drawBottom(page, A);
	await waitRecord(page, A, 'a recent Line Color draws in that rgb', (r) => r.border.includes('<color rgb="FF1A2B3C"/>'));
	check((await colorMenu(page).count()) === 0, 'a colour menu stayed open');

	// Catches: the Format Cells Font and Fill colours being a different palette that saves the RGB of a theme swatch.
	await selectCell(page, E);
	await page.keyboard.press('Control+1');
	await step('Format Cells opens', page.getByTestId('format-cells-dialog').waitFor({ state: 'visible', timeout: TIMEOUT }));
	await page.getByTestId('fmt-tab-font').click();
	check((await page.getByTestId('fmt-font-color').locator('button[aria-label$="Accent 2, Lighter 40%"]').count()) === 1, 'the Font tab has no theme grid');
	await shot(page, 'format-cells-font-tab');
	await page.getByTestId(`fmt-font-color-theme-5-${LIGHTER_40}`).click();
	await page.getByTestId('fmt-tab-fill').click();
	await shot(page, 'format-cells-fill-tab');
	await page.getByTestId(`fmt-fill-bg-theme-4-${DARKER_25}`).click();
	await page.getByTestId('cells-shift-ok').click();
	await step('Format Cells closes', page.getByTestId('format-cells-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
	const dlg = await waitRecord(page, E, 'the dialog saves the font colour as theme + tint', (r) => r.font.includes(`<color theme="5" tint="${LIGHTER_40}"/>`));
	check(dlg.fill.includes(`<fgColor theme="4" tint="${DARKER_25}"/>`), `the dialog fill was not saved as theme + tint: ${dlg.fill}`);
	check(!/rgb=/.test(dlg.font) && !/rgb=/.test(dlg.fill), 'a Format Cells theme pick was flattened to rgb');
	// Its standard colours still save as rgb, as before.
	await page.keyboard.press('Control+1');
	await step('Format Cells reopens', page.getByTestId('format-cells-dialog').waitFor({ state: 'visible', timeout: TIMEOUT }));
	await page.getByTestId('fmt-tab-font').click();
	await page.getByTestId('fmt-font-color-C00000').click();
	await page.getByTestId('cells-shift-ok').click();
	await step('Format Cells closes again', page.getByTestId('format-cells-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
	await waitRecord(page, E, 'a standard colour in the dialog is saved as rgb', (r) => r.font.includes('<color rgb="FFC00000"/>') && !/theme=/.test(r.font));

	check((await page.evaluate(() => window.__errors.length)) === errorsBefore + 1, 'a colour edit raised an unexpected error');
	await context.close();
} finally {
	await browser.close();
	server.close();
}
console.log(failures.length ? failures.map((f) => `FAIL ${f}`).join('\n') : 'xlsx color follow-ups: ok');
process.exit(failures.length ? 1 : 0);
