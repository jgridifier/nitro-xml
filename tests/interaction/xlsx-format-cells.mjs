// SPDX-License-Identifier: MIT
/**
 * xlsx Format Cells (#1059), Number, Alignment, Font, Border, Fill and Protection tabs: Ctrl+1 opens the dialog on the active cell, a category with its options shows a
 * live sample from the engine, OK sets the number format as ONE undo step and the painted text follows, the saved file
 * carries the format code (and reopens showing it, with the dialog on the same category and decimals), a code Excel
 * refuses is shown in the dialog and changes nothing, and Increase / Decrease Decimal step the format.
 * Each other tab changes something (wrap, rotation, alignment; bold, strikethrough; fill pattern and colours), OK is ONE
 * Undo and the cell paints it, the saved file carries it, a mixed selection shows indeterminate fields and only the
 * fields the person changed are applied, and an engine refusal (font size 500) keeps the dialog and what was entered.
 * Border: Outline + thick + red on a 3x3 block is in the saved styles, one Undo removes it, Inside is disabled for one cell,
 * a diagonal toggles and saves, and a block opens showing an edge set only when every cell has it. Protection: unchecking
 * Locked saves `locked="0"`, a mixed selection shows an indeterminate box that OK leaves alone.
 * Special › Phone Number paints and saves its code and reopens on Special with the type selected (#1059).
 * Merging cells that hold values asks first (#1131): Merge & Center and the dialog's Merge cells checkbox show Excel's
 * OK / Cancel warning, Cancel changes nothing (the dialog stays open with its fields), OK merges as ONE undo.
 * Real keyboard and mouse against the xlsx demo (Chromium by default). Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-format-cells.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const CELL = 'O5';
// The Alignment, Font and Fill checks use a cell the demo's conditional formats do not colour.
const FC = 'M14';
const FC2 = 'M15';
// Special Phone Number: column L, widened by the test.
const WIDE_COL = 11;
const WIDE = 'L5';
const SAMPLE_TEXT = '0.1234';

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

const ready = (page) =>
	page.waitForFunction(
		() => {
			const el = document.querySelector('nitro-xlsx');
			return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
		},
		null,
		{ timeout: 60_000, polling: 'raf' },
	);

const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		document.querySelector('nitro-xlsx').addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
};

const edit = (page, spec) => inEl(page, 'xlsx', (el, sr, s) => el.document.applyEdit(JSON.stringify(s)), spec);

/** A number in the test cell, so the dialog's sample and the painted text have something to format. */
const seed = async (page) => {
	await edit(page, { command: 'setCellInput', sheet: 0, row: 4, col: 14, text: SAMPLE_TEXT });
	await waitPainted(page, SAMPLE_TEXT);
};

/** Resolve once the cell paints `want` (sync predicate: Playwright does not await an async one). */
/** Text in the Format Cells cell, so wrap, rotation and the rest have something to act on. */
const seedF = async (page) => {
	await edit(page, { command: 'setCellInput', sheet: 0, row: 13, col: 12, text: 'hello world long text' });
	await waitPainted(page, 'hello world long text', FC);
};

const waitPainted = (page, want, ref = CELL) =>
	step(`cell ${ref} paints ${want}`, page.waitForFunction(
		([r, w]) => {
			const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
			return !!c && c.textContent.trim() === w;
		},
		[ref, want],
		{ timeout: TIMEOUT, polling: 'raf' },
	));

const painted = (page, ref = CELL) =>
	inEl(page, 'xlsx', (el, sr, r) => sr.querySelector(`[data-testid="cell-${r}"]`)?.textContent.trim() ?? null, ref);

const selectCell = async (page, ref = CELL) => {
	await page.getByTestId(`cell-${ref}`).click();
	await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` });
	await page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const a = document.activeElement;
		return !!a && (a === el || el.contains(a) || (el._v && el._v.contains(a)));
	}, null, { timeout: TIMEOUT, polling: 'raf' });
};

const dialog = (page) => page.getByTestId('format-cells-dialog');
const openDialog = async (page) => {
	await page.keyboard.press('Control+1');
	await step('Format Cells opens', dialog(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
};
const pickPercentage = async (page, decimals) => {
	await page.getByTestId('fmt-category').selectOption({ label: 'Percentage' });
	await page.getByTestId('fmt-decimals').fill(String(decimals));
};
const waitSample = (page, text) =>
	step(`dialog sample ${text}`, page.getByTestId('fmt-sample').filter({ hasText: text }).waitFor({ timeout: TIMEOUT }));
const press = async (page, name) => {
	await page.getByTestId(`cells-shift-${name}`).click();
};
const waitClosed = (page) => step('dialog closes', dialog(page).waitFor({ state: 'detached', timeout: TIMEOUT }));

const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const stylesOf = async (page) => zipEntries(await saved(page))['xl/styles.xml']().toString('utf8');
const errors = (page) => page.evaluate(() => window.__errors.slice());


/** Resolve once `test(cellElement)` holds (sync predicate: Playwright does not await an async one). */
const waitCell = (page, label, test, ref = FC) =>
	step(`cell ${ref}: ${label}`, page.waitForFunction(
		([r, src, prelude]) => {
			const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
			return !!c && new Function('c', `${prelude};return (${src})(c)`)(c);
		},
		[ref, test.toString(), PRELUDE()],
		{ timeout: TIMEOUT, polling: 'raf' },
	));
const WRAPS = (c) => !!c.querySelector('.xg-wrap');
const ROTATED = (c) => c.querySelector('.xg-tx')?.style.transform === 'rotate(-45deg)';
const STRUCK = (c) => /line-through/.test(c.querySelector('.xg-t')?.style.textDecoration || '');
const BOLD = (c) => /bold/.test(c.querySelector('.xg-t')?.style.font || '');
const YELLOW = (c) => c.style.backgroundColor === 'rgb(255, 255, 0)';
const GREEN = (c) => c.style.backgroundColor === 'rgb(0, 176, 80)';
const PLAIN = (c) => !WRAPS(c) && !ROTATED(c) && !STRUCK(c) && !BOLD(c) && !c.style.backgroundColor;
const PRELUDE = () => [WRAPS, ROTATED, STRUCK, BOLD, YELLOW, GREEN, PLAIN].map((f) => `const ${f.name}=${f}`).join(';');
const tab = (page, name) => page.getByTestId(`fmt-tab-${name}`).click();
/** The same change on three tabs: wrap + 45 degrees + centre, bold + strikethrough, a thin crosshatch in blue on yellow. */
const changeThreeTabs = async (page) => {
	await tab(page, 'alignment');
	await page.getByTestId('fmt-wrap').check();
	await page.getByTestId('fmt-rotation').fill('45');
	await page.getByTestId('fmt-halign').selectOption({ label: 'Center' });
	await tab(page, 'font');
	await page.getByTestId('fmt-font-style').selectOption({ label: 'Bold' });
	await page.getByTestId('fmt-strike').check();
	await tab(page, 'fill');
	await page.getByTestId('fmt-pattern').selectOption({ label: 'Thin Horizontal Crosshatch' });
	await page.getByTestId('fmt-fill-bg-FFFF00').click();
	await page.getByTestId('fmt-pattern-color-0070C0').click();
};

const CHECKS = [
	{
		id: 'xlsx.format-cells-fixed-format-too-wide-paints-hashes',
		// Catches: a fixed-format number too wide for its column painting scientific notation (Phone Number code with
		// 2125551234 in narrow column O showing 2.13E+09) instead of `#` filling the cell as Excel does (#1170), or
		// General losing its shrink-to-fit when the same number is typed back.
		fn: async (page) => {
			await selectCell(page);
			await openDialog(page);
			await page.getByTestId('fmt-category').selectOption({ label: 'Custom' });
			await page.getByTestId('fmt-custom').fill('[<=9999999]###-####;(###) ###-####');
			await press(page, 'ok');
			await waitClosed(page);
			await edit(page, { command: 'setCellInput', sheet: 0, row: 4, col: 14, text: '2125551234' });
			await step(`cell ${CELL} paints only #`, page.waitForFunction(
				(r) => {
					const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
					return !!c && /^#+$/.test(c.textContent.trim());
				},
				CELL,
				{ timeout: TIMEOUT, polling: 'raf' },
			));
			await edit(page, { command: 'formatCells', sheet: 0, range: CELL, patch: { numFmt: 'General' } });
			await step(`cell ${CELL} shrinks as General`, page.waitForFunction(
				(r) => {
					const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
					const t = c ? c.textContent.trim() : '';
					return t !== '' && !t.includes('#');
				},
				CELL,
				{ timeout: TIMEOUT, polling: 'raf' },
			));
			return '';
		},
	},
	{
		id: 'xlsx.format-cells-percentage-one-decimal-undo-and-reopen',
		// Catches: Ctrl+1 doing nothing, a dialog whose sample is not the engine's, OK not changing the painted text,
		// an apply that needs more than one Undo, a code that is not in the saved file, or a reopened file whose dialog
		// does not come back on the same category and decimals.
		fn: async (page, server) => {
			await seed(page);
			await selectCell(page);
			await openDialog(page);
			await waitSample(page, SAMPLE_TEXT);
			await pickPercentage(page, 1);
			await waitSample(page, '12.3%');
			await press(page, 'ok');
			await waitClosed(page);
			await waitPainted(page, '12.3%');
			if (!(await stylesOf(page)).includes('formatCode="0.0%"')) return 'the saved styles.xml has no 0.0% format';
			await page.keyboard.press('Control+z');
			await waitPainted(page, SAMPLE_TEXT);
			await page.keyboard.press('Control+y');
			await waitPainted(page, '12.3%');
			const bytes = await saved(page);
			const again = await page.context().newPage();
			await again.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
			await ready(again);
			await again.locator('input[type=file]').setInputFiles({ name: 'formatted.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
			await waitPainted(again, '12.3%');
			await selectCell(again);
			await openDialog(again);
			const category = await again.getByTestId('fmt-category').evaluate((s) => s.options[s.selectedIndex].textContent);
			const decimals = await again.getByTestId('fmt-decimals').inputValue();
			if (category !== 'Percentage' || decimals !== '1') return `reopened dialog shows ${category} with ${decimals} decimals`;
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-special-phone-number',
		// Catches: the Special category missing from the dialog, Phone Number painting a 10-digit value with the
		// 7-digit section (or the reverse), the saved file lacking the code, or the dialog reopening on Custom.
		fn: async (page) => {
			// A column wide enough for the 10-digit form in any font, so the paint does not depend on font metrics.
			await edit(page, { command: 'setColumnWidth', sheet: 0, cols: [WIDE_COL], width: 24 });
			await edit(page, { command: 'setCellInput', sheet: 0, row: 4, col: WIDE_COL, text: '2125551234' });
			await step(`cell ${WIDE} is wide`, page.waitForFunction(
				(r) => (document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.getBoundingClientRect().width ?? 0) >= 140,
				WIDE,
				{ timeout: TIMEOUT, polling: 'raf' },
			));
			await selectCell(page, WIDE);
			await openDialog(page);
			const names = await page.getByTestId('fmt-category').evaluate((s) => [...s.options].map((o) => o.textContent));
			if (names.join() !== 'General,Number,Currency,Accounting,Date,Time,Percentage,Fraction,Scientific,Text,Special,Custom') return `categories are ${names.join()}`;
			await page.getByTestId('fmt-category').selectOption({ label: 'Special' });
			await step('Phone Number type listed', page.getByTestId('fmt-types').locator('option', { hasText: '(212) 555-1234' }).waitFor({ state: 'attached', timeout: TIMEOUT }));
			await page.getByTestId('fmt-types').selectOption({ index: 2 });
			await waitSample(page, '(212) 555-1234');
			await press(page, 'ok');
			await waitClosed(page);
			await waitPainted(page, '(212) 555-1234', WIDE);
			if (!(await stylesOf(page)).replace(/&lt;/g, '<').includes('formatCode="[<=9999999]###-####;(###) ###-####"')) return 'the saved styles.xml has no Phone Number format';
			await openDialog(page);
			const shown = await page.getByTestId('fmt-category').evaluate((s) => s.options[s.selectedIndex].textContent);
			const type = await page.getByTestId('fmt-types').evaluate((s) => s.selectedIndex);
			if (shown !== 'Special' || type !== 2) return `reopened dialog shows ${shown} type ${type}`;
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-cancel-is-the-negative-control',
		// Catches: the key check above passing because the cell paints the percentage anyway (a vacuous wait), or Cancel
		// still applying the format. Same steps as the key check up to the button, then Cancel: nothing may change.
		fn: async (page) => {
			await seed(page);
			await selectCell(page);
			await openDialog(page);
			await pickPercentage(page, 1);
			await waitSample(page, '12.3%');
			await press(page, 'cancel');
			await waitClosed(page);
			const stays = await page.waitForFunction(
				(r) => document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`)?.textContent.trim() === '0.1234',
				CELL,
				{ timeout: TIMEOUT, polling: 'raf' },
			).then(() => true);
			if (!stays || (await painted(page)) === '12.3%') return 'Cancel changed the cell';
			if ((await stylesOf(page)).includes('formatCode="0.0%"')) return 'Cancel put the format in the saved file';
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-refused-code-shows-excels-message-and-changes-nothing',
		// Catches: an invalid custom code stored (Excel then reports the file damaged), refused silently, or refused
		// with the dialog gone so the person cannot correct it.
		fn: async (page) => {
			await seed(page);
			await selectCell(page);
			await openDialog(page);
			await page.getByTestId('fmt-category').selectOption({ label: 'Custom' });
			await page.getByTestId('fmt-custom').fill('0 "K');
			await step('live error', page.getByTestId('fmt-error').filter({ hasText: 'quote is not closed' }).waitFor({ timeout: TIMEOUT }));
			await press(page, 'ok');
			// The dialog is back, with the message and the typed code.
			await step('dialog stays', page.getByTestId('fmt-error').filter({ hasText: 'quote is not closed' }).waitFor({ timeout: TIMEOUT }));
			if ((await page.getByTestId('fmt-custom').inputValue()) !== '0 "K') return 'the typed code was lost';
			await page.getByTestId('fmt-custom').fill('0.0,"K"');
			await waitSample(page, '0.0K');
			await press(page, 'ok');
			await waitClosed(page);
			await waitPainted(page, '0.0K');
			const errs = await errors(page);
			return errs.length ? `the viewer reported ${JSON.stringify(errs)}` : null;
		},
	},
	{
		id: 'xlsx.format-cells-typed-letter-is-escaped-not-refused',
		// Catches: a code Excel accepts (`0 K` in the Custom box becomes `0 \K`) refused, or applied unescaped so the
		// saved file holds a code Excel reads differently.
		fn: async (page) => {
			await seed(page);
			await selectCell(page);
			await openDialog(page);
			await page.getByTestId('fmt-category').selectOption({ label: 'Custom' });
			await page.getByTestId('fmt-custom').fill('0 K');
			await waitSample(page, '0 K');
			await press(page, 'ok');
			await waitClosed(page);
			await waitPainted(page, '0 K');
			if (!(await stylesOf(page)).includes('formatCode="0 \\K"')) return 'the saved code is not the escaped form';
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-tabs-apply-as-one-undo-and-paint',
		// Catches: an Alignment, Font or Fill choice that the dialog shows but the cell never paints, an OK that is
		// more than one Undo (a second Ctrl+Z needed), or a property (rotation, pattern, strikethrough, wrap) missing
		// from the saved styles.xml.
		fn: async (page) => {
			await seedF(page);
			await selectCell(page, FC);
			await openDialog(page);
			await changeThreeTabs(page);
			await press(page, 'ok');
			await waitClosed(page);
			await waitCell(page, 'wraps', WRAPS);
			await waitCell(page, 'rotated 45 degrees', ROTATED);
			await waitCell(page, 'struck through', STRUCK);
			await waitCell(page, 'bold', BOLD);
			await waitCell(page, 'filled', YELLOW);
			const styles = await stylesOf(page);
			for (const want of ['patternType="lightGrid"', '<strike/>', 'textRotation="45"', 'wrapText="1"', 'horizontal="center"', '<b/>']) {
				if (!styles.includes(want)) return `the saved styles.xml has no ${want}`;
			}
			await page.keyboard.press('Control+z');
			await waitCell(page, 'back to plain after ONE undo', PLAIN);
			await page.keyboard.press('Control+y');
			await waitCell(page, 'redo paints it again', STRUCK);
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-tabs-cancel-is-the-negative-control',
		// Catches: the key check above passing because the cell is painted that way anyway, or Cancel applying a tab.
		fn: async (page) => {
			await seedF(page);
			await selectCell(page, FC);
			await openDialog(page);
			await changeThreeTabs(page);
			await press(page, 'cancel');
			await waitClosed(page);
			await waitCell(page, 'unchanged', PLAIN);
			if ((await stylesOf(page)).includes('lightGrid')) return 'Cancel put the pattern in the saved file';
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-mixed-selection-shows-indeterminate-and-applies-only-changes',
		// Catches: a mixed selection showing the active cell's values (OK then overwrites the other cells), or a field
		// the person never touched being applied (M14 losing its green fill, M15 gaining bold).
		fn: async (page) => {
			await seedF(page);
			await edit(page, { command: 'setCellInput', sheet: 0, row: 14, col: 12, text: 'second' });
			await edit(page, { command: 'applyStyle', sheet: 0, range: FC, patch: { font: { bold: true }, fill: { type: 'pattern', pattern: 'solid', fgColor: { rgb: 'FF00B050' } } } });
			await waitCell(page, 'M14 green', GREEN);
			await page.getByTestId(`cell-${FC}`).click();
			await page.keyboard.press('Shift+ArrowDown');
			await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (s) => s === `${FC}:${FC2}`, { timeout: TIMEOUT, label: 'selection M14:M15' });
			await openDialog(page);
			await tab(page, 'font');
			if ((await page.getByTestId('fmt-font-style').evaluate((s) => s.selectedIndex)) !== -1) return 'Font style does not show mixed bold as no selection';
			await tab(page, 'fill');
			if ((await page.getByTestId('fmt-pattern').inputValue()) !== '-1') return 'Pattern Style does not show a mixed fill as blank';
			await tab(page, 'alignment');
			if (await page.getByTestId('fmt-wrap').evaluate((c) => c.indeterminate || c.checked)) return 'Wrap text is not plainly off for two unwrapped cells';
			await tab(page, 'font');
			await page.getByTestId('fmt-font-size').fill('20');
			await press(page, 'ok');
			await waitClosed(page);
			await waitCell(page, 'M15 at 20 pt', (c) => /26\.67px/.test(c.querySelector('.xg-t')?.style.font || ''), FC2);
			await waitCell(page, 'M14 keeps its fill', GREEN);
			await waitCell(page, 'M14 keeps bold', BOLD);
			await waitCell(page, 'M15 is not bold', (c) => !BOLD(c) && !c.style.backgroundColor, FC2);
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-refusal-keeps-dialog-and-entries',
		// Catches: a value Excel cannot store (font size 500) accepted, or refused with the dialog gone so the choices
		// made on the other tabs are lost.
		fn: async (page) => {
			await seedF(page);
			await selectCell(page, FC);
			await openDialog(page);
			await tab(page, 'alignment');
			await page.getByTestId('fmt-wrap').check();
			await tab(page, 'font');
			await page.getByTestId('fmt-font-size').fill('500');
			await press(page, 'ok');
			await step('refusal shown', page.getByTestId('fmt-error').filter({ hasText: 'font.size must be from 1 to 409' }).waitFor({ timeout: TIMEOUT }));
			await tab(page, 'alignment');
			if (!(await page.getByTestId('fmt-wrap').isChecked())) return 'the Wrap text choice was lost';
			await tab(page, 'font');
			await page.getByTestId('fmt-font-size').fill('12');
			await press(page, 'ok');
			await waitClosed(page);
			await waitCell(page, 'wraps', WRAPS);
			return null;
		},
	},
	{
		id: 'xlsx.increase-decrease-decimal-step-the-format',
		// Catches: the buttons doing nothing, stepping the wrong way, or changing the value instead of its display.
		fn: async (page) => {
			await seed(page);
			await selectCell(page);
			await page.getByTestId('ribbon-command-home.decimal-increase').locator('visible=true').click();
			await waitPainted(page, '0.12340');
			await page.getByTestId('ribbon-command-home.decimal-decrease').locator('visible=true').click();
			await waitPainted(page, '0.1234');
			await page.getByTestId('ribbon-command-home.decimal-decrease').locator('visible=true').click();
			await waitPainted(page, '0.123');
			return null;
		},
	},
];

// ---- Merge warning (#1131): two cells with values at Q25:R26 (the demo has data there) ----
const M1 = 'Q25';
const M2 = 'R25';
const MERGE_RANGE = 'Q25:R26';
const warning = (page) => page.getByTestId('cells-shift-dialog');
const sheetXml = async (page) => {
	const z = zipEntries(await saved(page));
	return z['xl/worksheets/sheet1.xml']().toString('utf8');
};
/** Two values in the first row of the merge range, then that range selected from the keyboard. */
const seedMerge = async (page) => {
	await edit(page, { command: 'setCellInput', sheet: 0, row: 24, col: 16, text: 'keep me' });
	await edit(page, { command: 'setCellInput', sheet: 0, row: 24, col: 17, text: 'lose me' });
	await waitPainted(page, 'lose me', M2);
	await selectCell(page, M1);
	await page.keyboard.press('Shift+ArrowRight');
	await page.keyboard.press('Shift+ArrowDown');
	await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (sel) => sel === MERGE_RANGE, { timeout: TIMEOUT, label: `selection ${MERGE_RANGE}` });
};
const waitWarning = (page) =>
	step('merge warning shows', warning(page).filter({ hasText: 'only keeps the upper-left value' }).waitFor({ state: 'visible', timeout: TIMEOUT }));
const mergedInSaved = async (page) => (await sheetXml(page)).includes(`<mergeCell ref="${MERGE_RANGE}"`);
/** `want` true: wait (on the saved file) until the merge is there; false: it must not be, checked once the warning is settled. */
const waitMerged = async (page, want) => {
	if (!want) return (await mergedInSaved(page)) ? `the saved sheet still has a merge of ${MERGE_RANGE}` : null;
	for (const deadline = Date.now() + TIMEOUT; Date.now() < deadline; ) {
		if (await mergedInSaved(page)) return null;
		await new Promise((r) => setTimeout(r, 50)); // poll interval, as pollUntil
	}
	return `the saved sheet has no merge of ${MERGE_RANGE}`;
};
const focusOnGrid = (page) =>
	step('focus returns to the grid', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const a = el.shadowRoot.activeElement || document.activeElement;
		return !!a && !a.closest('.nx-cs-trap') && (a === el || el.contains(a) || el.shadowRoot.contains(a));
	}, null, { timeout: TIMEOUT, polling: 'raf' }));

const MERGE_CHECKS = [
	{
		id: 'xlsx.merge-center-over-values-warns-and-cancel-changes-nothing',
		// Catches: Merge & Center silently discarding every value but the upper-left one, a Cancel that still merges
		// or clears cells, and focus not coming back to the grid after the warning.
		fn: async (page) => {
			await seedMerge(page);
			await page.getByTestId('ribbon-command-home.merge-center').locator('visible=true').click();
			await waitWarning(page);
			await page.keyboard.press('Escape');
			await step('warning closes', warning(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			await focusOnGrid(page);
			if ((await painted(page, M2)) !== 'lose me') return 'Cancel changed the second value';
			const bad = await waitMerged(page, false);
			if (bad) return bad;
			// Cancel with the button too, then OK with Enter (the default button).
			await page.getByTestId('ribbon-command-home.merge-center').locator('visible=true').click();
			await waitWarning(page);
			await press(page, 'cancel');
			await step('warning closes again', warning(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			return await waitMerged(page, false);
		},
	},
	{
		id: 'xlsx.merge-center-over-values-ok-merges-as-one-undo',
		// Catches: OK on the warning not merging, a merge that needs more than one Undo, or values not coming back.
		fn: async (page) => {
			await seedMerge(page);
			await page.getByTestId('ribbon-command-home.merge-center').locator('visible=true').click();
			await waitWarning(page);
			await page.keyboard.press('Enter');
			await step('warning closes', warning(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
			await focusOnGrid(page);
			const bad = await waitMerged(page, true);
			if (bad) return bad;
			if ((await painted(page, M1)) !== 'keep me') return 'the upper-left value was lost';
			await page.keyboard.press('Control+z');
			await waitPainted(page, 'lose me', M2);
			return await waitMerged(page, false);
		},
	},
	{
		id: 'xlsx.merge-center-over-empty-cells-needs-no-warning',
		// Catches: the warning shown when nothing would be discarded (an empty range, or only the upper-left cell filled).
		fn: async (page) => {
			// Only the upper-left cell keeps a value: the other three cells of the demo's range are emptied.
			for (const [row, col] of [[24, 17], [25, 16], [25, 17]]) await edit(page, { command: 'setCellInput', sheet: 0, row, col, text: '' });
			await edit(page, { command: 'setCellInput', sheet: 0, row: 24, col: 16, text: 'only me' });
			await waitPainted(page, 'only me', M1);
			await selectCell(page, M1);
			await page.keyboard.press('Shift+ArrowRight');
			await page.keyboard.press('Shift+ArrowDown');
			await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (sel) => sel === MERGE_RANGE, { timeout: TIMEOUT, label: `selection ${MERGE_RANGE}` });
			await page.getByTestId('ribbon-command-home.merge-center').locator('visible=true').click();
			// A warning would stop the merge: the merge arriving in the saved file shows none was needed.
			const bad = await waitMerged(page, true);
			if (bad) return `${bad}; errors ${JSON.stringify(await errors(page))}; dialogs ${await warning(page).count()}`;
			if (await warning(page).count()) return 'a warning showed although nothing would be discarded';
			return await waitMerged(page, true);
		},
	},
	{
		id: 'xlsx.format-cells-merge-checkbox-over-values-warns-cancel-keeps-dialog',
		// Catches: the Merge cells checkbox discarding values without a warning, a Cancel that still merges or
		// formats, a dialog that closes and loses its fields on Cancel, and OK not merging after the warning.
		fn: async (page) => {
			await seedMerge(page);
			await openDialog(page);
			await tab(page, 'alignment');
			await page.getByTestId('fmt-wrap').check();
			await page.getByTestId('fmt-merge').check();
			await press(page, 'ok');
			await waitWarning(page);
			await press(page, 'cancel');
			// Excel's Cancel applies nothing: the dialog is back with what was entered.
			await step('dialog is back', dialog(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await tab(page, 'alignment');
			if (!(await page.getByTestId('fmt-wrap').isChecked()) || !(await page.getByTestId('fmt-merge').isChecked())) return 'Cancel lost the dialog fields';
			if ((await painted(page, M2)) !== 'lose me') return 'Cancel changed the second value';
			let bad = await waitMerged(page, false);
			if (bad) return bad;
			if ((await stylesOf(page)).includes('wrapText="1"')) return 'Cancel still applied the wrap format';
			await press(page, 'ok');
			await waitWarning(page);
			await press(page, 'ok');
			await waitClosed(page);
			bad = await waitMerged(page, true);
			if (bad) return bad;
			await page.keyboard.press('Control+z');
			await waitPainted(page, 'lose me', M2);
			bad = await waitMerged(page, false);
			if (bad) return bad;
			if ((await stylesOf(page)).includes('wrapText="1"')) return 'one Undo left the wrap format behind';
			return null;
		},
	},
];


// ---- Border and Protection tabs (#1059): a block nothing else in this file touches (P17:R19) ----
const B_ONE = 'P17';
const B_RANGE = 'P17:R19';
const selectRange = async (page, anchor, range) => {
	await selectCell(page, anchor);
	await page.keyboard.press('Shift+ArrowRight');
	await page.keyboard.press('Shift+ArrowRight');
	await page.keyboard.press('Shift+ArrowDown');
	await page.keyboard.press('Shift+ArrowDown');
	await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (sel) => sel === range, { timeout: TIMEOUT, label: `selection ${range}` });
};
const count = (text, needle) => text.split(needle).length - 1;
/** Resolve once the saved styles hold `needle` `n` times (the save is async: polled, not slept). */
const waitStyles = async (page, label, needle, n) => {
	let have = -1;
	for (const deadline = Date.now() + TIMEOUT; Date.now() < deadline; ) {
		have = count(await stylesOf(page), needle);
		if (have === n) return null;
		await new Promise((r) => setTimeout(r, 50)); // poll interval, as pollUntil
	}
	return `${label}: ${have} of ${needle} in the saved styles, wanted ${n}`;
};
const edgeState = (page, name) => page.getByTestId(`fmt-border-${name}`).getAttribute('data-edge-state');
const THICK_RED_TOP = '<top style="thick"><color rgb="FFFF0000"/></top>';
const BORDER_CHECKS = [
	{
		id: 'xlsx.format-cells-border-outline-thick-red-saves-and-undoes',
		// Catches: Outline drawing an inner grid, the picked style or colour lost on the way to styles.xml, a Border
		// OK that needs more than one Undo, and Inside enabled for a single cell.
		fn: async (page) => {
			const before = await stylesOf(page);
			const base = count(before, 'style="thick"');
			await selectRange(page, B_ONE, B_RANGE);
			await openDialog(page);
			await tab(page, 'border');
			await page.getByTestId('fmt-border-style').selectOption({ label: 'Thick' });
			await page.getByTestId('fmt-border-color-FF0000').click();
			await page.getByTestId('fmt-border-preset-outline').click();
			const top = await edgeState(page, 'top');
			if (top !== 'set') return `the Top button shows ${top} after Outline`;
			if ((await edgeState(page, 'insideHorizontal')) !== 'none') return 'Outline drew an inside line in the preview';
			await press(page, 'ok');
			await waitClosed(page);
			// 3x3: eight perimeter cells carry thick red sides; the centre carries none. Four distinct borders hold them
			// (corner, top, bottom ... by position), so count the red sides rather than the entries.
			const bad = await waitStyles(page, 'thick sides', 'style="thick"', base + 12);
			if (bad) return bad;
			if (count(await stylesOf(page), THICK_RED_TOP) < 1) return 'no thick red top edge in the saved styles';
			await page.keyboard.press('Control+z');
			const gone = await waitStyles(page, 'after Undo', 'style="thick"', base);
			if (gone) return gone;
			if ((await stylesOf(page)) !== before) return 'one Undo did not restore styles.xml';
			// One cell: Inside has no shared edge to draw.
			await selectCell(page, B_ONE);
			await openDialog(page);
			await tab(page, 'border');
			if (!(await page.getByTestId('fmt-border-preset-inside').isDisabled())) return 'Inside is enabled for one cell';
			if (!(await page.getByTestId('fmt-border-insideHorizontal').isDisabled())) return 'Inside horizontal is enabled for one cell';
			await press(page, 'cancel');
			await waitClosed(page);
			return null;
		},
	},
	{
		id: 'xlsx.format-cells-border-diagonal-toggles-and-a-block-shows-mixed-edges',
		// Catches: a diagonal button that does not toggle, a diagonal missing its direction flag in the saved file, and a
		// block whose dialog shows the active cell's edge instead of "set only when every cell has it".
		fn: async (page) => {
			const up = count(await stylesOf(page), 'diagonalUp="1"');
			await selectCell(page, B_ONE);
			await openDialog(page);
			await tab(page, 'border');
			await page.getByTestId('fmt-border-diagonalUp').click();
			if ((await edgeState(page, 'diagonalUp')) !== 'set') return 'Diagonal up did not turn on';
			await page.getByTestId('fmt-border-diagonalUp').click();
			if ((await edgeState(page, 'diagonalUp')) !== 'none') return 'Diagonal up did not turn off again';
			await page.getByTestId('fmt-border-diagonalDown').click();
			await page.getByTestId('fmt-border-top').click();
			await press(page, 'ok');
			await waitClosed(page);
			let bad = await waitStyles(page, 'diagonal', 'diagonalDown="1"', 1);
			if (bad) return bad;
			const styles = await stylesOf(page);
			if (count(styles, 'diagonalUp="1"') !== up) return 'the saved file has a diagonal up that was switched off';
			// The one cell shows its top and diagonal; the block around it shows the top as mixed (only P17 has it).
			await selectRange(page, B_ONE, B_RANGE);
			await openDialog(page);
			await tab(page, 'border');
			if ((await edgeState(page, 'top')) !== 'mixed') return `the block shows Top as ${await edgeState(page, 'top')}, not mixed`;
			if ((await edgeState(page, 'diagonalDown')) !== 'mixed') return `the block shows Diagonal down as ${await edgeState(page, 'diagonalDown')}, not mixed`;
			if ((await edgeState(page, 'bottom')) !== 'none') return 'the block shows Bottom as set';
			await press(page, 'cancel');
			await waitClosed(page);
			bad = await waitStyles(page, 'Cancel changes nothing', 'diagonalDown="1"', 1);
			if (bad) return bad;
			await page.keyboard.press('Control+z');
			return await waitStyles(page, 'after Undo', 'diagonalDown="1"', 0);
		},
	},
	{
		id: 'xlsx.format-cells-protection-unlock-saves-and-mixed-stays',
		// Catches: Locked unchecked but not written (`locked="0"`), Excel's note missing, and an untouched indeterminate
		// box overwriting the cell that differs.
		fn: async (page) => {
			const before = await stylesOf(page);
			await selectCell(page, B_ONE);
			await openDialog(page);
			await tab(page, 'protection');
			const note = await page.getByTestId('fmt-protection-note').textContent();
			if (!note.includes('no effect until you protect the worksheet (Review tab, Protect Sheet button)')) return `the note reads: ${note}`;
			if (!(await page.getByTestId('fmt-locked').isChecked())) return 'cells are not locked by default';
			await page.getByTestId('fmt-locked').uncheck();
			await press(page, 'ok');
			await waitClosed(page);
			let bad = await waitStyles(page, 'unlocked', '<protection locked="0"/>', 1);
			if (bad) return bad;
			// Two cells, one unlocked: Locked is indeterminate. Turning Hidden on leaves each cell's Locked alone.
			await selectCell(page, B_ONE);
			await page.keyboard.press('Shift+ArrowRight');
			await pollUntil(page, async () => ((await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? ''), null, (sel) => sel === 'P17:Q17', { timeout: TIMEOUT, label: 'selection P17:Q17' });
			await openDialog(page);
			await tab(page, 'protection');
			if (!(await page.getByTestId('fmt-locked').evaluate((c) => c.indeterminate))) return 'Locked is not indeterminate for a mixed selection';
			await page.getByTestId('fmt-hidden').check();
			await press(page, 'ok');
			await waitClosed(page);
			bad = await waitStyles(page, 'hidden on both, locked kept', 'hidden="1"', 2);
			if (bad) return bad;
			if (count(await stylesOf(page), 'locked="0" hidden="1"') !== 1) return 'the unlocked cell lost Locked=off or the locked one gained it';
			await page.keyboard.press('Control+z');
			await page.keyboard.press('Control+z');
			bad = await waitStyles(page, 'after two Undos', '<protection', count(before, '<protection'));
			return bad;
		},
	},
];

export async function runXlsxFormatCellsChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of [...CHECKS, ...MERGE_CHECKS, ...BORDER_CHECKS].filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					// 1280 x 800 and the grid's scrollbars: Q25 shows half of its row at the bottom edge.
					const context = await browser.newContext({ viewport: { width: 1294, height: 814 } });
					const page = await context.newPage();
					let msg;
					try {
						await open(page, server.url);
						msg = await c.fn(page, server);
					} catch (e) {
						msg = `error: ${String(e.message || e).split('\n')[0]}`;
					}
					rows.push({ case: `${c.id}@${name}`, ok: !msg, detail: msg || '' });
					await context.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	const bad = rows.filter((r) => !r.ok);
	const summary = `xlsx format cells: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxFormatCellsChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
