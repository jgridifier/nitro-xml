// SPDX-License-Identifier: MIT
/**
 * xlsx Name Box, named ranges and Go To (#1060): the ▾ list (visible names only, each with its reference and scope; a pick
 * switches sheet), type-to-go (a name, `Sheet!ref`, a range), an entry that leads nowhere refused with Excel's message and the
 * selection left alone, a new name typed over a selection defined as one undo step and saved as a `definedName`, F5 Go To,
 * and the host API (`el.getNames()`, `el.goTo`, `nitro-goto`). Real keyboard and mouse against the xlsx demo (Chromium by default).
 * Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-name-box.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';
import { zip } from './xlsx-rules-fixture.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;

const XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n';
const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const CT = 'application/vnd.openxmlformats-officedocument.spreadsheetml';
const REL = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships';

/**
 * Two sheets, `Inputs` (numbers in A1:B20, a value far down at A500) and `My Sheet`, and one of every kind of name:
 * workbook-wide, scoped to `My Sheet`, hidden, a built-in print area and a constant.
 */
const workbook = () => {
	const rows = [];
	for (let r = 1; r <= 20; r++) rows.push(`<row r="${r}"><c r="A${r}"><v>${r}</v></c><c r="B${r}"><v>${r * 10}</v></c></row>`);
	rows.push('<row r="500"><c r="A500"><v>500</v></c></row>');
	const inputs = `${XML}<worksheet ${NS}><sheetData>${rows.join('')}</sheetData></worksheet>`;
	const mine = `${XML}<worksheet ${NS}><sheetData><row r="3"><c r="C3"><v>33</v></c></row></sheetData></worksheet>`;
	const names =
		'<definedName name="Revenue">Inputs!$B$2:$B$13</definedName>' +
		'<definedName name="TaxRate">Inputs!$A$1</definedName>' +
		'<definedName name="Local" localSheetId="1">\'My Sheet\'!$C$3</definedName>' +
		'<definedName name="Secret" hidden="1">Inputs!$A$2</definedName>' +
		'<definedName name="_xlnm.Print_Area" localSheetId="0">Inputs!$A$1:$B$9</definedName>' +
		'<definedName name="Rate">0.2</definedName>';
	return zip([
		['[Content_Types].xml', `${XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="${CT}.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="${CT}.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="${CT}.styles+xml"/></Types>`],
		['_rels/.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>`],
		['xl/workbook.xml', `${XML}<workbook ${NS} xmlns:r="${REL}"><sheets><sheet name="Inputs" sheetId="1" r:id="rId1"/><sheet name="My Sheet" sheetId="2" r:id="rId2"/></sheets><definedNames>${names}</definedNames></workbook>`],
		['xl/_rels/workbook.xml.rels', `${XML}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="${REL}/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="${REL}/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="${REL}/styles" Target="styles.xml"/></Relationships>`],
		['xl/styles.xml', `${XML}<styleSheet ${NS}><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf/></cellStyleXfs><cellXfs count="1"><xf/></cellXfs></styleSheet>`],
		['xl/worksheets/sheet1.xml', inputs],
		['xl/worksheets/sheet2.xml', mine],
	]);
};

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

/** The demo with this test's workbook loaded, an editor, with the host's `nitro-goto` and `error` events recorded. */
const open = async (page, base, bytes = workbook()) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		window.__goto = [];
		window.__enter = null;
		const el = document.querySelector('nitro-xlsx');
		// Where focus was when Enter went down, for a failure's diagnostics.
		document.addEventListener('keydown', (e) => {
			if (e.key !== 'Enter') return;
			const a = el.shadowRoot.activeElement;
			window.__enter = a ? `${a.tagName}.${a.className}` : null;
		}, true);
		el.addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
		el.addEventListener('nitro-goto', (e) => window.__goto.push(e.detail));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('input[type=file]').setInputFiles({ name: 'names.xlsx', mimeType: 'application/octet-stream', buffer: bytes });
	// Sync predicate (the old document is torn down while the new one opens): the sheet tabs of the new workbook are up.
	await step('workbook opens', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		const tabs = [...el.shadowRoot.querySelectorAll('[data-a=sheet]')].map((t) => t.textContent.trim());
		return tabs.join() === 'Inputs,My Sheet' && !!el.shadowRoot.querySelector('.xfb-name');
	}, null, { timeout: TIMEOUT, polling: 'raf' }));
	await step('Inputs is active', waitState(page, (s) => s.sheet === 'Inputs'));
};

/** Selection and active sheet name, from the engine. */
const state = (page) =>
	inEl(page, 'xlsx', async (el) => {
		const ui = (await el.shellAction('ui')).ui;
		return { selection: ui.selection, sheet: (ui.tabs.find((t) => t.active) || {}).name };
	});
const waitState = (page, ok) => pollUntil(page, async () => {
	const el = document.querySelector('nitro-xlsx');
	const ui = (await el.shellAction('ui')).ui;
	// Diagnostics for a timeout: what the Name Box held, whether it refused, and what the page saw.
	const sr = el.shadowRoot;
	const alert = document.querySelector('[data-testid="name-box-alert"]') || sr.querySelector('[data-testid="name-box-alert"]');
	const active = sr.activeElement;
	return {
		selection: ui.selection, sheet: (ui.tabs.find((t) => t.active) || {}).name,
		box: (sr.querySelector('.xfb-name') || {}).value,
		alert: alert ? (alert.textContent || '').trim() : null,
		active: active ? `${active.tagName}.${active.className}` : null,
		goto: window.__goto, errors: window.__errors, enterFocus: window.__enter,
		shadowGetSelection: typeof ShadowRoot.prototype.getSelection,
	};
}, null, ok, { timeout: TIMEOUT, label: 'selection and sheet' });

const names = (page) => inEl(page, 'xlsx', (el) => el.getNames());
const nameBox = (page) => page.locator('.xfb-name');
const boxText = (page) => inEl(page, 'xlsx', (el, sr) => sr.querySelector('.xfb-name')?.value.trim() ?? '');

/** Type into the Name Box and press Enter (the click selects what was there, so typing replaces it). */
const typeToGo = async (page, text) => {
	await nameBox(page).click();
	await page.keyboard.type(text);
	await page.keyboard.press('Enter');
};
const waitBox = (page, text) => pollUntil(page, async () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').value.trim(), null, (t) => t === text, { timeout: TIMEOUT, label: `Name Box reads ${text}` });
const alertBox = (page) => page.getByTestId('name-box-alert');
const closeAlert = async (page) => {
	await page.getByTestId('name-box-alert-ok').click();
	await step('alert closes', alertBox(page).waitFor({ state: 'detached', timeout: TIMEOUT }));
};
const saved = async (page) => Buffer.from(await inEl(page, 'xlsx', async (el) => Array.from(await el.save())));
const errors = (page) => page.evaluate(() => window.__errors.slice());

const CHECKS = [
	{
		id: 'xlsx.name-box-second-click-places-the-caret',
		// Catches: every press into the Name Box re-selecting the entry, so a click to place the caret then replaces the text.
		fn: async (page) => {
			await nameBox(page).click();
			await page.keyboard.type('B2');
			await step('typed', pollUntil(page, async () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').value, null, (v) => v === 'B2', { timeout: TIMEOUT, label: 'box text' }));
			await nameBox(page).click({ position: { x: 2, y: 10 } });
			await page.keyboard.type('A');
			await step('inserted at the caret', pollUntil(page, async () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').value, null, (v) => v === 'AB2', { timeout: TIMEOUT, label: 'box text after the second click' }));
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.name-box-survives-a-chrome-repaint-while-typing',
		// Catches: a chrome patch (formula-bar `hf` or full `h`) replacing the focused Name Box mid-typing, which drops focus
		// to the grid and puts the engine's address back, so the rest of the entry goes nowhere.
		fn: async (page) => {
			await nameBox(page).click();
			await page.keyboard.type('B2:');
			const focusedBox = () => inEl(page, 'xlsx', (el, sr) => {
				const a = sr.activeElement;
				return { active: a ? `${a.tagName}.${a.className}` : null, value: sr.querySelector('.xfb-name').value, same: a === window.__nb };
			});
			await step('typing reached the box', pollUntil(page, async () => {
				const sr = document.querySelector('nitro-xlsx').shadowRoot;
				window.__nb = sr.querySelector('.xfb-name');
				return { active: sr.activeElement === window.__nb, value: window.__nb.value };
			}, null, (o) => o.active && o.value === 'B2:', { timeout: TIMEOUT, label: 'box focused with the typed text' }));
			// The product's own patch function, fed the formula bar and then the whole chrome as the engine sends them.
			await inEl(page, 'xlsx', async (el) => {
				const { applyChromePatch } = await import(new URL('./nitro-xml/loader/lazy/chrome-patch.js', location.href).href);
				applyChromePatch(el._ch, { hf: el._ch.querySelector('.xfb').outerHTML });
				applyChromePatch(el._ch, { h: el._ch.innerHTML });
			});
			const seen = await focusedBox();
			if (!seen.same || !seen.active.includes('xfb-name') || seen.value !== 'B2:') return `a chrome repaint disturbed the Name Box: ${JSON.stringify(seen)}`;
			await page.keyboard.type('D9');
			await page.keyboard.press('Enter');
			await step('typed entry went to', waitState(page, (st) => st.selection === 'B2:D9'));
			return null;
		},
	},
	{
		id: 'xlsx.name-box-list-shows-visible-names-and-a-pick-switches-sheet',
		// Catches: a Name Box with no list, one that lists hidden names, built-ins (print area) or constants, one that drops
		// the sheet scope or the reference, and a pick that does not follow the name to its sheet.
		fn: async (page) => {
			const listed = await names(page);
			const want = [
				{ name: 'Revenue', ref: 'Inputs!$B$2:$B$13', scope: 'Workbook' },
				{ name: 'TaxRate', ref: 'Inputs!$A$1', scope: 'Workbook' },
				{ name: 'Local', ref: "'My Sheet'!$C$3", scope: 'My Sheet' },
			];
			if (JSON.stringify(listed) !== JSON.stringify(want)) return `el.getNames() is ${JSON.stringify(listed)}`;
			await page.getByTestId('shell-name-list').click();
			await step('list opens', page.getByTestId('name-box-list').waitFor({ state: 'visible', timeout: TIMEOUT }));
			const shown = await page.getByTestId('name-box-option').allTextContents();
			if (shown.length !== 3 || !shown[0].includes('Revenue') || !shown[0].includes('Inputs!$B$2:$B$13') || !shown[2].includes('My Sheet')) return `the list shows ${JSON.stringify(shown)}`;
			await page.getByTestId('name-box-option').filter({ hasText: 'Local' }).click();
			await step('Local selects on My Sheet', waitState(page, (s) => s.sheet === 'My Sheet' && s.selection === 'C3'));
			await page.getByTestId('shell-name-list').click();
			await page.getByTestId('name-box-option').filter({ hasText: 'Revenue' }).click();
			await step('Revenue selects on Inputs', waitState(page, (s) => s.sheet === 'Inputs' && s.selection === 'B2:B13'));
			await step('the Name Box shows the picked name', waitBox(page, 'Revenue'));
			return null;
		},
	},
	{
		id: 'xlsx.name-box-shows-the-matching-name',
		// Catches: the Name Box showing the address for a selection that is exactly a defined name (after a pick, Go To, or a
		// hand selection by drag or keys), keeping the name once the selection is one cell larger, or a path (the live
		// selection echo against the engine's chrome) that disagrees with the others about which one it shows.
		fn: async (page) => {
			await step('the first cell is TaxRate', waitBox(page, 'TaxRate'));
			await page.getByTestId('shell-name-list').click();
			await page.getByTestId('name-box-option').filter({ hasText: 'Revenue' }).click();
			await step('a pick shows the name', waitBox(page, 'Revenue'));
			await page.getByTestId('cell-A5').click();
			await step('another cell shows its address', waitBox(page, 'A5'));
			const from = await page.getByTestId('cell-B2').boundingBox();
			const to = await page.getByTestId('cell-B13').boundingBox();
			if (!from || !to) return 'B2 or B13 is not on screen';
			await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
			await page.mouse.down();
			await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 6 });
			await page.mouse.up();
			await step('a drag onto the exact range shows the name', waitBox(page, 'Revenue'));
			await page.keyboard.press('Shift+ArrowDown');
			await step('one cell more shows the active cell, not the range (#1260)', waitBox(page, 'B2'));
			await page.keyboard.press('Shift+ArrowUp');
			await step('back to the range by keys shows the name', waitBox(page, 'Revenue'));
			await typeToGo(page, 'B2:B12');
			await step('Go To one cell short shows the active cell (#1260)', waitBox(page, 'B2'));
			await typeToGo(page, '$B$2:$B$13');
			await step('Go To the same range by address shows the name', waitBox(page, 'Revenue'));
			await typeToGo(page, 'A1:B9');
			await step('a built-in print area shows as Print_Area', waitBox(page, 'Print_Area'));
			return null;
		},
	},
	{
		id: 'xlsx.name-box-type-to-go-and-refusals',
		// Catches: Enter in the Name Box doing nothing, a name, `Sheet!ref`, `'My Sheet'!ref` or a range leading to the
		// wrong place, an entry that leads nowhere (or a name Excel refuses) silently ignored or moving the selection, and
		// the refused text left in the box.
		fn: async (page) => {
			await typeToGo(page, 'revenue');
			await step('name', waitState(page, (s) => s.selection === 'B2:B13' && s.sheet === 'Inputs'));
			await typeToGo(page, 'B2:D9');
			await step('range', waitState(page, (s) => s.selection === 'B2:D9'));
			await typeToGo(page, "'My Sheet'!B3");
			await step('quoted sheet', waitState(page, (s) => s.selection === 'B3' && s.sheet === 'My Sheet'));
			await typeToGo(page, 'Inputs!$D$4');
			await step('Sheet!ref', waitState(page, (s) => s.selection === 'D4' && s.sheet === 'Inputs'));
			for (const [text, why] of [
				['Nowhere!A1', "Reference isn't valid."],
				['Inputs!Nope', "Reference isn't valid."],
				['two words', 'not valid'],
				['R', 'not valid'],
			]) {
				await typeToGo(page, text);
				await step(`${text} is refused`, alertBox(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
				const said = await page.getByTestId('name-box-alert-text').textContent();
				if (!said.includes(why)) return `${text}: the message is ${JSON.stringify(said)}`;
				await closeAlert(page);
				const s = await state(page);
				if (s.selection !== 'D4' || s.sheet !== 'Inputs') return `${text} moved the selection to ${s.sheet}!${s.selection}`;
				if ((await boxText(page)) !== 'D4') return `${text} left ${JSON.stringify(await boxText(page))} in the Name Box`;
			}
			if ((await names(page)).length !== 3) return 'a refused entry defined a name';
			const got = await page.evaluate(() => window.__goto.map((d) => `${d.source}:${d.target}`));
			if (got.join() !== "name-box:revenue,name-box:B2:D9,name-box:'My Sheet'!B3,name-box:Inputs!$D$4") return `nitro-goto fired ${got.join()}`;
			return null;
		},
	},
	{
		id: 'xlsx.name-box-define-name-undo-collision-and-save',
		// Catches: a new name typed over a selection not being defined, one that takes several undos or survives Undo, a name
		// that does not reach the saved workbook.xml (or the reopened file), a name that collides with an existing one defined
		// again instead of selected (Excel selects the existing name), and a refused name changing anything.
		fn: async (page, server) => {
			await typeToGo(page, 'B2:B5');
			await step('range', waitState(page, (s) => s.selection === 'B2:B5'));
			await typeToGo(page, 'Growth');
			const growth = { name: 'Growth', ref: 'Inputs!$B$2:$B$5', scope: 'Workbook' };
			await step('Growth is defined', pollUntil(page, async () => document.querySelector('nitro-xlsx').getNames(), null, (n) => n.some((x) => x.name === 'Growth'), { timeout: TIMEOUT, label: 'Growth in el.getNames()' }));
			if (JSON.stringify((await names(page)).at(-1)) !== JSON.stringify(growth)) return `Growth is ${JSON.stringify((await names(page)).at(-1))}`;
			if ((await state(page)).selection !== 'B2:B5') return 'defining a name moved the selection';
			const xml = zipEntries(await saved(page))['xl/workbook.xml']().toString('utf8');
			if (!xml.includes('<definedName name="Growth">Inputs!$B$2:$B$5</definedName>')) return `workbook.xml has no Growth: ${xml}`;
			const again = await page.context().newPage();
			await again.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
			await ready(again);
			await again.locator('input[type=file]').setInputFiles({ name: 'growth.xlsx', mimeType: 'application/octet-stream', buffer: await saved(page) });
			await step('reopened has Growth', pollUntil(again, async () => document.querySelector('nitro-xlsx').getNames().catch(() => []), null, (n) => n.some((x) => x.name === 'Growth' && x.ref === 'Inputs!$B$2:$B$5'), { timeout: TIMEOUT, label: 'Growth after reopen' }));
			await again.close();
			// One Undo removes it, Redo brings it back.
			await page.keyboard.press('Control+z');
			await step('undo removes Growth', pollUntil(page, async () => document.querySelector('nitro-xlsx').getNames(), null, (n) => n.length === 3 && !n.some((x) => x.name === 'Growth'), { timeout: TIMEOUT, label: 'one Undo' }));
			await page.keyboard.press('Control+y');
			await step('redo restores Growth', pollUntil(page, async () => document.querySelector('nitro-xlsx').getNames(), null, (n) => n.some((x) => x.name === 'Growth'), { timeout: TIMEOUT, label: 'Redo' }));
			// A name that exists (any case) is selected, not defined again.
			await typeToGo(page, 'D1');
			await step('moved off', waitState(page, (s) => s.selection === 'D1'));
			await typeToGo(page, 'growth');
			await step('collision selects the existing name', waitState(page, (s) => s.selection === 'B2:B5'));
			if ((await names(page)).filter((x) => x.name.toLowerCase() === 'growth').length !== 1) return 'a colliding name was defined twice';
			// A name Excel refuses defines nothing.
			const before = (await names(page)).length;
			await typeToGo(page, 'R');
			await step('R is refused', alertBox(page).waitFor({ state: 'visible', timeout: TIMEOUT }));
			await closeAlert(page);
			if ((await names(page)).length !== before) return 'a refused name was defined';
			const errs = await errors(page);
			if (errs.length) return `the viewer reported ${JSON.stringify(errs)}`;
			return null;
		},
	},
	{
		id: 'xlsx.go-to-dialog-f5-lists-names-and-refuses-bad-references',
		// Catches: F5 or Ctrl+G doing nothing (or reloading the page), a Go To list without the names, a pick or a typed
		// reference that does not go there, and a bad reference that closes the dialog or moves the selection instead of
		// saying "Reference isn't valid." and staying open.
		fn: async (page) => {
			await page.getByTestId('cell-A5').click();
			await step('A5 selected', waitState(page, (s) => s.selection === 'A5'));
			await page.keyboard.press('F5');
			await step('F5 opens Go To', page.getByTestId('goto-dialog').waitFor({ state: 'visible', timeout: TIMEOUT }));
			const shown = await page.getByTestId('goto-option').allTextContents();
			if (shown.length !== 3 || !shown.some((t) => t.includes('Revenue')) || !shown.some((t) => t.includes('Local (My Sheet)'))) return `Go To lists ${JSON.stringify(shown)}`;
			await page.getByTestId('goto-option').filter({ hasText: 'Local' }).click();
			if ((await page.getByTestId('goto-ref').inputValue()) !== "'My Sheet'!Local") return `the Reference box reads ${await page.getByTestId('goto-ref').inputValue()}`;
			await page.getByTestId('goto-ok').click();
			await step('dialog closes', page.getByTestId('goto-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
			await step('Local selects', waitState(page, (s) => s.sheet === 'My Sheet' && s.selection === 'C3'));
			await page.keyboard.press('Control+g');
			await step('Ctrl+G opens Go To', page.getByTestId('goto-dialog').waitFor({ state: 'visible', timeout: TIMEOUT }));
			await page.getByTestId('goto-ref').fill('Nope!A1');
			await page.keyboard.press('Enter');
			await step('bad reference says so', page.getByTestId('goto-error').filter({ hasText: "Reference isn't valid." }).waitFor({ timeout: TIMEOUT }));
			if (!(await page.getByTestId('goto-dialog').isVisible())) return 'a bad reference closed the dialog';
			await page.getByTestId('goto-ref').fill('Inputs!B7:C9');
			await page.keyboard.press('Enter');
			await step('Enter goes there', waitState(page, (s) => s.sheet === 'Inputs' && s.selection === 'B7:C9'));
			await step('dialog closes after a good reference', page.getByTestId('goto-dialog').waitFor({ state: 'detached', timeout: TIMEOUT }));
			return null;
		},
	},
	{
		id: 'xlsx.go-to-lists-recent-references-first-most-recent-first',
		// Catches: Go To keeping no recent references (or listing them below the names), listing them oldest first, as relative
		// refs without the sheet, twice when repeated, past Excel's four, or remembering a Go To that was refused.
		fn: async (page) => {
			const asked = (target) => inEl(page, 'xlsx', async (el, sr, t) => el.goTo(t).then(() => null, (e) => e.code), target);
			const recent = (p) => inEl(p, 'xlsx', (el) => el.recentGoTo());
			const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
			let got = await recent(page);
			if (got.length) return `a fresh workbook already has recent references ${JSON.stringify(got)}`;
			if (await asked('Revenue')) return 'goTo(Revenue) failed';
			await typeToGo(page, "'My Sheet'!C3:D4");
			await step('Name Box entry goes there', waitState(page, (s) => s.sheet === 'My Sheet' && s.selection === 'C3:D4'));
			got = await recent(page);
			const two = ["'My Sheet'!$C$3:$D$4", 'Inputs!$B$2:$B$13'];
			if (!same(got, two)) return `after two Go Tos recentGoTo() is ${JSON.stringify(got)}`;
			if ((await asked('Nowhere')) !== 'reference_invalid') return 'goTo(Nowhere) should reject';
			if (!same(await recent(page), two)) return 'a refused Go To was remembered';

			await page.keyboard.press('F5');
			await step('F5 opens Go To', page.getByTestId('goto-dialog').waitFor({ state: 'visible', timeout: TIMEOUT }));
			const order = await page.getByTestId('goto-list').locator('[role=option]').evaluateAll((rows) => rows.map((r) => r.dataset.testid + ':' + (r.dataset.ref || r.dataset.name)));
			const want = ["goto-recent:'My Sheet'!$C$3:$D$4", 'goto-recent:Inputs!$B$2:$B$13', 'goto-option:Revenue', 'goto-option:TaxRate', 'goto-option:Local'];
			if (!same(order, want)) return `Go To lists ${JSON.stringify(order)}`;
			await page.getByTestId('goto-recent').filter({ hasText: 'Inputs!$B$2:$B$13' }).click();
			if ((await page.getByTestId('goto-ref').inputValue()) !== 'Inputs!$B$2:$B$13') return `the Reference box reads ${await page.getByTestId('goto-ref').inputValue()}`;
			await page.getByTestId('goto-ok').click();
			await step('a recent reference goes there', waitState(page, (s) => s.sheet === 'Inputs' && s.selection === 'B2:B13'));
			// Going to one already listed moves it to the front; the list does not grow.
			if (!same(await recent(page), ['Inputs!$B$2:$B$13', "'My Sheet'!$C$3:$D$4"])) return `a repeat gave ${JSON.stringify(await recent(page))}`;

			for (const r of ['A1', 'B1', 'C1', 'D1', 'E1']) if (await asked(`Inputs!${r}`)) return `goTo(${r}) failed`;
			got = await recent(page);
			if (!same(got, ['Inputs!$E$1', 'Inputs!$D$1', 'Inputs!$C$1', 'Inputs!$B$1'])) return `the cap gave ${JSON.stringify(got)}`;
			return null;
		},
	},
	{
		id: 'xlsx.host-api-names-and-goto',
		// Catches: `el.goTo` not selecting or not switching sheet, not scrolling a far target into view, an unknown target
		// resolved silently (or moving the selection) instead of rejecting, no `nitro-goto` event, and `el.getNames()` leaking
		// the hidden or built-in names.
		fn: async (page) => {
			const asked = (target) => inEl(page, 'xlsx', async (el, sr, t) => el.goTo(t).then((d) => ({ ok: d }), (e) => ({ code: e.code, message: e.message })), target);
			const rev = await asked('Revenue');
			if (!rev.ok || rev.ok.ref !== 'B2:B13' || rev.ok.sheetName !== 'Inputs' || rev.ok.source !== 'api') return `goTo(Revenue) gave ${JSON.stringify(rev)}`;
			await step('Revenue selected', waitState(page, (s) => s.selection === 'B2:B13'));
			await step('the Name Box follows', pollUntil(page, async () => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name').value.trim(), null, (t) => t === 'Revenue', { timeout: TIMEOUT, label: 'Name Box text' }));
			await step('the outline follows', page.waitForFunction(() => { const o = document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-sel-outline, .xg-outline'); return !!o && o.getBoundingClientRect().height > 100; }, null, { timeout: TIMEOUT, polling: 'raf' }));
			const far = await asked('Inputs!A500');
			if (!far.ok) return `goTo(A500) gave ${JSON.stringify(far)}`;
			await step('A500 is scrolled into view', page.getByTestId('cell-A500').waitFor({ state: 'visible', timeout: TIMEOUT }));
			const local = await asked('Local');
			if (local.ok) return `goTo(Local) from Inputs should not find a sheet-scoped name: ${JSON.stringify(local)}`;
			const scoped = await asked("'My Sheet'!Local");
			if (!scoped.ok || scoped.ok.sheetName !== 'My Sheet' || scoped.ok.ref !== 'C3') return `goTo('My Sheet'!Local) gave ${JSON.stringify(scoped)}`;
			await step('on My Sheet', waitState(page, (s) => s.sheet === 'My Sheet' && s.selection === 'C3'));
			for (const bad of ['Nowhere', 'Inputs!', '_xlnm.Print_Area', 'Rate']) {
				const r = await asked(bad);
				if (r.code !== 'reference_invalid') return `goTo(${bad}) gave ${JSON.stringify(r)}`;
			}
			const empty = await asked('  ');
			if (empty.code !== 'bad_argument') return `goTo('') gave ${JSON.stringify(empty)}`;
			const s = await state(page);
			if (s.sheet !== 'My Sheet' || s.selection !== 'C3') return `a refused goTo moved the selection to ${s.sheet}!${s.selection}`;
			const events = await page.evaluate(() => window.__goto.map((d) => `${d.source}:${d.sheetName}!${d.ref}`));
			if (events.join() !== 'api:Inputs!B2:B13,api:Inputs!A500,api:My Sheet!C3') return `nitro-goto fired ${events.join()}`;
			return null;
		},
	},
];

export async function runXlsxNameBoxChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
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
	const summary = `xlsx name box: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxNameBoxChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
