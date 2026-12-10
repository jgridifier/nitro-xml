// SPDX-License-Identifier: MIT
/**
 * Excel notes (legacy comments) in the xlsx editor (#1197, #1203): real mouse, keyboard and ribbon events on the
 * Excel-written fixture `fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx` (sheet 1: a note on A2, "Legacy note
 * text" by "Fixture Author", and the shadow note of a threaded comment on A3).
 * Covers the red mark and the hover box, Shift+F2 insert and edit (Escape commits), Review > Delete Note, one undo
 * step per action, save and reopen, the screen-reader announcement, and cut-paste / copy-paste carrying the note.
 * Waits on state only: nothing here sleeps.
 * Run: node tests/interaction/xlsx-notes.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { inEl, pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const FIXTURE = readFileSync(join(HERE, '../../fixtures/upstream/xlsx/2ad922a2a025_excel-features.xlsx'));
const TIMEOUT = 15_000;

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

/** Is the fixture's note mark painted on A2 (the default demo workbook has none)? A sync predicate: the old document is torn down while the new one opens. */
const waitFixture = (page) =>
	step('fixture opens', page.waitForFunction(() => {
		const a2 = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="cell-A2"]');
		return !!a2 && !!a2.querySelector('.xg-cm');
	}, null, { timeout: TIMEOUT, polling: 'raf' }));

const upload = (page, buffer) => page.locator('input[type=file]').setInputFiles({ name: 'notes.xlsx', mimeType: 'application/octet-stream', buffer });

/** The demo with the fixture loaded, as an editor whose review author is "Tester". */
const open = async (page, base) => {
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ready(page);
	await page.evaluate(() => {
		window.__errors = [];
		const el = document.querySelector('nitro-xlsx');
		el.reviewAuthor = 'Tester';
		el.addEventListener('error', (e) => window.__errors.push({ code: e.detail && e.detail.code, message: e.detail && e.detail.message }));
	});
	await step('editor chrome is up', page.waitForFunction(() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xfb-name'), null, { timeout: 60_000, polling: 'raf' }));
	await upload(page, FIXTURE);
	await waitFixture(page);
};

/**
 * Where cell `ref` is on screen (its centre), from the column and row headings: an empty cell has no element of its own.
 * The sheet is never scrolled here.
 */
const centre = async (page, ref) => {
	const m = /^([A-Z]+)(\d+)$/.exec(ref);
	return pollUntil(page, (q) => {
		const sr = document.querySelector('nitro-xlsx').shadowRoot;
		const head = (sel, text) => [...sr.querySelectorAll(sel)].find((e) => e.textContent.trim() === text);
		const c = head('.xg-hdr-col .xg-hd', q.col);
		const r = head('.xg-hdr-row .xg-hd', q.row);
		const cb = c && c.getBoundingClientRect();
		const rb = r && r.getBoundingClientRect();
		return cb && rb && cb.width > 0 && rb.height > 0 ? { x: cb.x + cb.width / 2, y: rb.y + rb.height / 2 } : null;
	}, { col: m[1], row: m[2] }, (v) => !!v, { timeout: TIMEOUT, label: `${ref} is not on screen` });
};
const click = async (page, ref) => {
	const p = await centre(page, ref);
	await page.mouse.click(p.x, p.y);
};
const hover = async (page, ref) => {
	const p = await centre(page, ref);
	await page.mouse.move(p.x, p.y);
};

const hasMark = (page, ref) =>
	page.evaluate((r) => {
		const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
		return !!c && !!c.querySelector('.xg-cm');
	}, ref);
const waitMark = (page, ref, want) => pollUntil(page, (r) => {
	const c = document.querySelector('nitro-xlsx').shadowRoot.querySelector(`[data-testid="cell-${r}"]`);
	return !!c && !!c.querySelector('.xg-cm');
}, ref, (v) => v === want, { timeout: TIMEOUT, label: `${ref} ${want ? 'has' : 'has no'} a note mark` });

/** What the yellow hover box says right now: '' while it is hidden. */
const tipNow = (page) => page.evaluate(() => {
	const t = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-tip"]');
	return t && getComputedStyle(t).display !== 'none' ? t.textContent : '';
});
const waitTip = (page, ok, label) => pollUntil(page, () => {
	const t = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-tip"]');
	return t && getComputedStyle(t).display !== 'none' ? t.textContent : '';
}, null, ok, { timeout: TIMEOUT, label });
/** The bold first line of the hover box. */
const tipHead = (page) => page.evaluate(() => {
	const b = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-tip"] b');
	return b ? b.textContent : '';
});

const editorValue = (page) => page.evaluate(() => {
	const t = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-editor"]');
	return t ? t.value : null;
});
const waitEditor = (page, want, label) => pollUntil(page, () => {
	const t = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-editor"]');
	return t ? t.value : null;
}, null, (v) => (want === null ? v === null : v === want), { timeout: TIMEOUT, label });

const errors = (page) => page.evaluate(() => window.__errors.slice());
const noErrors = async (page) => {
	const e = await errors(page);
	return e.length ? `errors: ${JSON.stringify(e)}` : null;
};

/** Saves the workbook through the element and returns its parts by name. */
const saved = async (page) => {
	const arr = await inEl(page, 'xlsx', async (el) => Array.from(await el.save()));
	const z = zipEntries(Buffer.from(arr));
	return { bytes: Buffer.from(arr), text: (name) => (z[name] ? z[name]().toString('utf8') : null), names: Object.keys(z) };
};

/** Shift+F2 on `ref`, then `typed` after the prefilled author line, then Escape: one new note. */
const writeNote = async (page, ref, typed) => {
	await click(page, ref);
	await page.keyboard.press('Shift+F2');
	await step('editor opens prefilled', waitEditor(page, 'Tester:\n', `the editor on ${ref} holds the author line`));
	await page.keyboard.type(typed);
	await page.keyboard.press('Escape');
	await step('editor closes', waitEditor(page, null, 'the editor closes on Escape'));
	await step(`${ref} gets the mark`, waitMark(page, ref, true));
};

/** A cell of the fixture's sheet 1 that holds nothing, so a note there is a plain first note. */
const EMPTY = 'J10';
const OTHER = 'M15';

const CHECKS = [
	{
		id: 'xlsx.notes-mark-and-hover-box-on-an-excel-note',
		// Catches: a noted cell without the red mark, a hover box that never shows or shows the wrong text, the author
		// line not bold, a box that stays up when the pointer leaves, and a threaded comment shown as a plain note.
		fn: async (page) => {
			if (!(await hasMark(page, 'A2'))) return 'A2 has no note mark';
			await click(page, OTHER);
			await hover(page, OTHER);
			if ((await tipNow(page)) !== '') return `the box shows over a cell with no note: ${await tipNow(page)}`;
			await hover(page, 'A2');
			const text = await step('hover shows the note', waitTip(page, (t) => t.includes('Legacy note text'), 'the hover box shows the note'));
			if (!text.includes('Fixture Author')) return `the box lacks the author: ${JSON.stringify(text)}`;
			if (!/Fixture Author/.test(await tipHead(page))) return `the first line is not the bold author: ${JSON.stringify(await tipHead(page))}`;
			await hover(page, OTHER);
			await step('box hides again', waitTip(page, (t) => t === '', 'the box hides once the pointer leaves'));
			await hover(page, 'A3');
			const threaded = await step('threaded comment shows', waitTip(page, (t) => t !== '', 'the box shows the threaded comment'));
			if (!/Threaded comment/.test(await tipHead(page))) return `a threaded comment is not marked as one: ${JSON.stringify(threaded)}`;
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.notes-shift-f2-inserts-edits-and-undoes',
		// Catches: Shift+F2 not opening the editor on the active cell, an editor not prefilled with the author and a colon, an
		// Escape that loses the text, an edit that leaves the old text, an undo that takes more than one step per action, an
		// empty insert that leaves a note behind.
		fn: async (page) => {
			if ((await hasMark(page, EMPTY)) !== false) return `${EMPTY} already has a note`;
			// An insert left empty is discarded: no note, no mark.
			await click(page, EMPTY);
			await page.keyboard.press('Shift+F2');
			await step('empty editor opens', waitEditor(page, 'Tester:\n', 'the editor holds the author line'));
			await page.keyboard.press('Escape');
			await step('empty editor closes', waitEditor(page, null, 'the editor closes'));
			if (await hasMark(page, EMPTY)) return 'an empty insert left a note behind';
			await writeNote(page, EMPTY, 'Check the total');
			await click(page, OTHER);
			await hover(page, EMPTY);
			await step('hover shows the new note', waitTip(page, (t) => t.includes('Check the total'), 'the hover box shows the new note'));
			if ((await tipHead(page)) !== 'Tester:') return `the first line is ${JSON.stringify(await tipHead(page))}, not the bold author`;
			// Edit: Shift+F2 on the noted cell opens its text; Escape commits.
			await click(page, EMPTY);
			await page.keyboard.press('Shift+F2');
			await step('editor holds the note', waitEditor(page, 'Tester:\nCheck the total', 'the editor holds the note text'));
			await page.keyboard.type(' twice');
			await page.keyboard.press('Escape');
			await step('edit closes', waitEditor(page, null, 'the editor closes'));
			await click(page, OTHER);
			await hover(page, EMPTY);
			await step('hover shows the edit', waitTip(page, (t) => t.includes('Check the total twice'), 'the hover box shows the edited note'));
			// One undo step per action: the edit, then the insert.
			await click(page, OTHER);
			await page.keyboard.press('Control+z');
			await hover(page, EMPTY);
			await step('undo takes the edit back', waitTip(page, (t) => t.includes('Check the total') && !t.includes('twice'), 'undo restores the text before the edit'));
			await page.keyboard.press('Control+z');
			await step('undo takes the insert back', waitMark(page, EMPTY, false));
			await page.keyboard.press('Control+y');
			await step('redo brings it back', waitMark(page, EMPTY, true));
			// Clearing every character keeps an empty note (as Excel does); only Delete Note removes it.
			await click(page, EMPTY);
			await page.keyboard.press('Shift+F2');
			await step('editor opens again', waitEditor(page, 'Tester:\nCheck the total', 'the editor holds the note text'));
			await page.keyboard.press('Control+a');
			await page.keyboard.press('Delete');
			await step('editor is empty', waitEditor(page, '', 'the editor is cleared'));
			await page.keyboard.press('Escape');
			await step('empty edit closes', waitEditor(page, null, 'the editor closes'));
			await click(page, OTHER);
			await step('the note is still there', waitMark(page, EMPTY, true));
			await hover(page, EMPTY);
			await step('its box is empty', waitTip(page, (t) => t === 'Tester:' || t === '', 'the empty note shows no text'));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.notes-delete-from-the-review-tab-and-undo',
		// Catches: a Review tab without Delete Note, a delete that leaves the mark, or an undo that does not bring the
		// Excel note back with its text.
		fn: async (page) => {
			await click(page, 'A2');
			await page.getByRole('tab', { name: 'Review', exact: true }).click();
			await page.getByRole('button', { name: 'Delete Note' }).click();
			await step('mark goes', waitMark(page, 'A2', false));
			await click(page, OTHER);
			await page.keyboard.press('Control+z');
			await step('undo brings the mark back', waitMark(page, 'A2', true));
			await click(page, OTHER);
			await hover(page, 'A2');
			await step('note text is back', waitTip(page, (t) => t.includes('Legacy note text'), 'the hover box shows the restored note'));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.notes-show-note-keeps-the-box-up-and-saves-as-visible',
		// Catches: Show/Hide Note that does not keep the box on screen, a shown note that vanishes with the pointer, a
		// Show Note that is not saved as a visible VML shape (so Excel hides it again), and an undo that leaves it up.
		fn: async (page) => {
			const shownBox = (p) => p.evaluate(() => {
				const b = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-shown-A2"]');
				return b && getComputedStyle(b).display !== 'none' ? b.textContent : '';
			});
			const waitShownBox = (want, label) => pollUntil(page, () => {
				const b = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-shown-A2"]');
				return b && getComputedStyle(b).display !== 'none' ? b.textContent : '';
			}, null, want, { timeout: TIMEOUT, label });
			if ((await shownBox(page)) !== '') return 'the Excel note is shown before Show Note';
			await click(page, 'A2');
			await page.getByRole('tab', { name: 'Review', exact: true }).click();
			await page.getByRole('button', { name: 'Show/Hide Note' }).click();
			await step('box stays up', waitShownBox((t) => t.includes('Legacy note text'), 'the shown note stays on screen'));
			await click(page, OTHER);
			if (!(await shownBox(page)).includes('Legacy note text')) return 'a shown note went away with the selection';
			const out = await saved(page);
			const vml = out.text('xl/drawings/vmlDrawing1.vml') || '';
			if (!/visibility:visible/.test(vml)) return 'Show Note is not saved as a visible shape';
			await page.keyboard.press('Control+z');
			await step('undo hides it', waitShownBox((t) => t === '', 'undo takes the shown box away'));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.notes-save-and-reopen-keep-the-notes',
		// Catches: an inserted note missing from the saved file (no comments part, VML drawing with Note ClientData,
		// legacyDrawing or content type) so it vanishes on reopen, and the Excel note or the threaded comment lost on save.
		fn: async (page) => {
			await writeNote(page, EMPTY, 'Saved text');
			const out = await saved(page);
			const sheet = out.text('xl/worksheets/sheet1.xml');
			if (!/<legacyDrawing r:id="[^"]+"\/>/.test(sheet)) return 'sheet1.xml has no <legacyDrawing>';
			const comments = out.text('xl/comments1.xml');
			if (!comments || !comments.includes('Saved text') || !comments.includes('Legacy note text')) return 'comments1.xml lacks the new or the Excel note';
			const vml = out.text('xl/drawings/vmlDrawing1.vml');
			if (!vml || !/ObjectType="Note"/.test(vml) || !/<x:Row>9<\/x:Row>/.test(vml) || !/<x:Column>9<\/x:Column>/.test(vml)) return 'the VML drawing has no Note shape for J10';
			if (!out.names.some((n) => /^xl\/threadedComments\//.test(n))) return 'the threaded comment part was dropped';
			await upload(page, out.bytes);
			await step('reopened file', waitMark(page, EMPTY, true));
			await click(page, OTHER);
			await hover(page, EMPTY);
			await step('reopened note shows', waitTip(page, (t) => t.includes('Saved text'), 'the reopened note shows'));
			await hover(page, 'A2');
			await step('reopened Excel note shows', waitTip(page, (t) => t.includes('Legacy note text'), 'the Excel note survived the save'));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.notes-follow-a-cut-and-a-copy',
		// Catches: #1203, a cut-paste that drops the note (or leaves it behind on the emptied cell), a copy-paste that
		// does not copy it, and an undo that leaves the note on the destination.
		fn: async (page) => {
			await writeNote(page, EMPTY, 'Moves with me');
			await click(page, EMPTY);
			await page.keyboard.press('Control+x');
			await step('cut outline shows', pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-sel-cut'), null, (v) => v === true, { timeout: TIMEOUT, label: 'cut outline shown' }));
			await click(page, OTHER);
			await page.keyboard.press('Control+v');
			await step('note arrives', waitMark(page, OTHER, true));
			await step('note leaves', waitMark(page, EMPTY, false));
			await click(page, 'D3');
			await hover(page, OTHER);
			await step('moved note shows', waitTip(page, (t) => t.includes('Moves with me'), 'the hover box shows the moved note'));
			// Copy: the note is on both cells.
			await click(page, OTHER);
			await page.keyboard.press('Control+c');
			await click(page, EMPTY);
			await page.keyboard.press('Control+v');
			await step('copy brings the note', waitMark(page, EMPTY, true));
			if (!(await hasMark(page, OTHER))) return 'the copied cell lost its note';
			// One undo step takes the paste back.
			await click(page, 'D3');
			await page.keyboard.press('Control+z');
			await step('undo takes the copy back', waitMark(page, EMPTY, false));
			const out = await saved(page);
			const comments = out.text('xl/comments1.xml') || '';
			if (!new RegExp(`ref="${OTHER}"`).test(comments)) return `the saved comments lack a note on ${OTHER}`;
			if (new RegExp(`ref="${EMPTY}"`).test(comments)) return `the saved comments still hold a note on ${EMPTY}`;
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.notes-a-moved-excel-note-keeps-its-text-and-a-threaded-one-is-refused',
		// Catches: a threaded comment (Excel's own conversation) moved or dropped by a cut instead of refused with its
		// code, and the cut Excel note arriving without its text.
		fn: async (page) => {
			await click(page, 'A3');
			await page.keyboard.press('Control+x');
			await step('cut outline shows', pollUntil(page, () => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.nx-sel-cut'), null, (v) => v === true, { timeout: TIMEOUT, label: 'cut outline shown' }));
			await click(page, OTHER);
			await page.keyboard.press('Control+v');
			await step('refusal is reported', pollUntil(page, () => window.__errors.map((e) => e.code), null, (codes) => codes.includes('move_cells_note_threaded'), { timeout: TIMEOUT, label: 'the host got move_cells_note_threaded' }));
			if (await hasMark(page, OTHER)) return 'the threaded comment moved despite the refusal';
			if (!(await hasMark(page, 'A3'))) return 'A3 lost its threaded comment';
			return null;
		},
	},
	{
		id: 'xlsx.notes-cell-menu-offers-insert-edit-and-delete',
		// Catches: a cell menu without Insert Note on a cell with none, or without Edit / Delete Note on one that has a note,
		// and an Insert Note that does not open the editor on the right-clicked cell.
		fn: async (page) => {
			const menu = () => pollUntil(page, () => {
				const m = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[role=menu]');
				return m ? [...m.querySelectorAll('[role=menuitem]')].map((r) => r.textContent.trim()) : null;
			}, null, (v) => !!v, { timeout: TIMEOUT, label: 'the cell menu opens' });
			const rightClick = async (ref) => {
				const p = await centre(page, ref);
				await page.mouse.click(p.x, p.y, { button: 'right' });
				return menu();
			};
			const bare = await rightClick(EMPTY);
			if (!bare.includes('Insert Note') || bare.includes('Edit Note')) return `a cell with no note offers ${JSON.stringify(bare.filter((r) => /Note/.test(r)))}`;
			await page.getByRole('menuitem', { name: 'Insert Note', exact: true }).click();
			await step('editor opens', waitEditor(page, 'Tester:\n', 'Insert Note opens the editor with the author line'));
			await page.keyboard.type('From the menu');
			await page.keyboard.press('Escape');
			await step('mark', waitMark(page, EMPTY, true));
			const noted = await rightClick(EMPTY);
			const wants = ['Edit Note', 'Delete Note', 'Show/Hide Note'];
			if (!wants.every((w) => noted.includes(w)) || noted.includes('Insert Note')) return `a noted cell offers ${JSON.stringify(noted.filter((r) => /Note/.test(r)))}`;
			await page.getByRole('menuitem', { name: 'Delete Note', exact: true }).click();
			await step('delete', waitMark(page, EMPTY, false));
			return noErrors(page);
		},
	},
	{
		id: 'xlsx.notes-the-announcement-reads-the-note',
		// Catches: a cell move that says only "comment" (never the note's text), so a screen-reader user cannot read a note.
		fn: async (page) => {
			await click(page, 'A1');
			await page.keyboard.press('ArrowDown');
			const said = await step('announcement', pollUntil(page, () => {
				const live = document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-nx-sr-live]');
				return live ? live.textContent : '';
			}, null, (t) => /^A2, /.test(t), { timeout: TIMEOUT, label: 'the announcement for A2' }));
			if (!/comment: .*Legacy note text/.test(said)) return `the announcement for A2 is ${JSON.stringify(said)}`;
			return noErrors(page);
		},
	},
];

export async function runXlsxNotesChecks(browserNames) {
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
						const seen = await page.evaluate(() => ({ errors: window.__errors, tip: (document.querySelector('nitro-xlsx').shadowRoot.querySelector('[data-testid="note-tip"]') || {}).textContent })).catch(() => null);
						msg += ` (page: ${JSON.stringify(seen)})`;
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
	const summary = `xlsx notes: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxNotesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
