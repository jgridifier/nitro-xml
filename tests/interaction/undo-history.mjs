// SPDX-License-Identifier: MIT
/**
 * The Undo and Redo lists (#1262, #1285): the arrow beside Undo and Redo in the Quick Access Toolbar lists the steps newest
 * first in the app's words, a choice takes that step and every newer one as one operation, the Redo list gets them in order,
 * Alt+Down / arrows / Enter drive it from the keyboard, and an empty stack disables the arrow with the button.
 * Real mouse and keyboard in the built xlsx and pptx demos (Chromium by default); each result is read from the saved file.
 * Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/undo-history.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil, trackErrors, zipEntries } from './lib.mjs';
import { DAMAGED } from './repair-on-open.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const TIMEOUT = 15_000;
const BTN = (cmd) => `.ox [data-testid="ribbon-command-${cmd}"]`;
const RBTN = (cmd) => `.ox .rbn [data-testid="ribbon-command-${cmd}"]`;
const UNDO = BTN('edit.undo');
const UNDO_ARROW = BTN('edit.undo-options');
const REDO_ARROW = BTN('edit.redo-options');

const step = (label, p) =>
	p.catch((e) => {
		throw new Error(`${label}: ${String(e.message || e).split('\n')[0]}`);
	});

/** Poll `fn` (node side, may be async) every frame until it returns something truthy; the label names what never happened. */
const until = async (page, label, fn, diag = null) => {
	for (const deadline = Date.now() + TIMEOUT; ; ) {
		const v = await fn();
		if (v) return v;
		if (Date.now() >= deadline) throw new Error(`${label}: not met within ${TIMEOUT} ms${diag ? `; last seen ${JSON.stringify(await diag())}` : ''}`);
		await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
	}
};

// ---- xlsx ----
const openXlsx = async (page, base) => {
	await trackErrors(page);
	await page.goto(`${base}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('workbook ready', page.waitForFunction(() => {
		const el = document.querySelector('nitro-xlsx');
		return !!(el && el.shadowRoot && el.document && !el.document._eR && el.shadowRoot.querySelector('.xg-c'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await step('the ribbon is built', page.waitForFunction(() => !!document.querySelector('.ox [data-testid="ribbon-command-home.bold"]') && !!document.querySelector('.ox [data-testid="ribbon-command-edit.undo-options"]'), null, { timeout: TIMEOUT, polling: 'raf' }));
};
const savedXlsx = async (page) => zipEntries(Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-xlsx').save()))));
/** The saved cell: its text, whether its font is bold and whether its fill is solid yellow. */
const cellOf = async (page, ref) => {
	const z = await savedXlsx(page);
	const part = (n) => (z[n] ? z[n]().toString('utf8') : '');
	const sheet = part('xl/worksheets/sheet1.xml');
	const styles = part('xl/styles.xml');
	const m = new RegExp(`<c r="${ref}"([^>]*?)(?:/>|>([\\s\\S]*?)</c>)`).exec(sheet);
	if (!m) return { text: '', bold: false, yellow: false };
	const attrs = m[1];
	const body = m[2] ?? '';
	let text = '';
	if (/\bt="s"/.test(attrs)) {
		const shared = [...part('xl/sharedStrings.xml').matchAll(/<si\b[^>]*>([\s\S]*?)<\/si>/g)].map((s) => [...s[1].matchAll(/<t[^>]*>([^<]*)<\/t>/g)].map((t) => t[1]).join(''));
		text = shared[Number(/<v>(\d+)<\/v>/.exec(body)?.[1])] ?? '';
	} else if (/\bt="inlineStr"/.test(attrs)) text = [...body.matchAll(/<t[^>]*>([^<]*)<\/t>/g)].map((t) => t[1]).join('');
	else text = /<v>([^<]*)<\/v>/.exec(body)?.[1] ?? '';
	const s = Number(/\bs="(\d+)"/.exec(attrs)?.[1] ?? 0);
	const list = (tag) => (new RegExp(`<${tag}s count="\\d+">([\\s\\S]*?)</${tag}s>`).exec(styles)?.[1].match(new RegExp(`<${tag}>[\\s\\S]*?</${tag}>|<${tag}/>`, 'g')) ?? []);
	const xf = (/<cellXfs count="\d+">([\s\S]*?)<\/cellXfs>/.exec(styles)?.[1].match(/<xf [^>]*?(?:\/>|>[\s\S]*?<\/xf>)/g) ?? [])[s] ?? '';
	const font = list('font')[Number(/fontId="(\d+)"/.exec(xf)?.[1] ?? 0)] ?? '';
	const fill = list('fill')[Number(/fillId="(\d+)"/.exec(xf)?.[1] ?? 0)] ?? '';
	return { text, bold: /<b\/>|<b val="1"\/>/.test(font), yellow: /<fgColor rgb="FFFFFF00"\/>/.test(fill) };
};
const waitCell = (page, label, ref, want) =>
	until(page, label, async () => want(await cellOf(page, ref)), () => cellOf(page, ref));
const selectCell = async (page, ref) => {
	await page.getByTestId(`cell-${ref}`).click();
	await step(`${ref} selected`, pollUntil(page, async () => (await document.querySelector('nitro-xlsx').shellAction('ui')).ui?.selection ?? '', null, (s) => s === ref, { timeout: TIMEOUT, label: `selection ${ref}` }));
};
/** B2 typed "abc", then bold, then yellow fill: three steps. */
const editThree = async (page) => {
	await selectCell(page, 'B2');
	await page.keyboard.type('abc');
	await page.keyboard.press('Enter');
	await waitCell(page, 'abc is saved in B2', 'B2', (c) => c.text === 'abc');
	await selectCell(page, 'B2');
	await page.locator(RBTN('home.bold')).locator('visible=true').first().click();
	await waitCell(page, 'B2 is bold', 'B2', (c) => c.bold);
	await page.locator(RBTN('home.fill-color')).locator('visible=true').first().click();
	await waitCell(page, 'B2 is filled', 'B2', (c) => c.yellow);
};

// ---- the list, as the page shows it ----
const listOf = (page, kind) => page.evaluate((k) => {
	const m = document.querySelector(`.ox [data-testid="${k}-list"]`);
	return m && !m.hidden ? [...m.querySelectorAll('button[data-i]')].map((b) => b.textContent.trim()) : null;
}, kind);
const waitList = (page, kind) => until(page, `the ${kind} list opens`, () => listOf(page, kind), () => page.evaluate(() => [...document.querySelectorAll('.ox .uhm')].map((m) => [m.dataset.testid, m.hidden])));
const footer = (page, kind) => page.evaluate((k) => document.querySelector(`.ox [data-testid="${k}-list-footer"]`)?.textContent ?? null, kind);
const waitClosed = (page, kind) => until(page, `the ${kind} list closes`, async () => (await listOf(page, kind)) === null);
const openList = async (page, arrow, kind) => {
	await page.locator(arrow).click();
	return waitList(page, kind);
};
/** What a failed wait on Undo's state needs: each control's disabled and aria state, the engine's list lengths, and the errors seen. */
const stackDiag = (page) =>
	page.evaluate(async ([ids]) => {
		const state = (id) => {
			const b = document.querySelector(`.ox [data-testid="ribbon-command-${id}"]`);
			return b && { disabled: b.disabled, hidden: b.hidden, expanded: b.getAttribute('aria-expanded'), haspopup: b.getAttribute('aria-haspopup') };
		};
		let engine;
		try {
			const raw = await document.querySelector('nitro-xlsx').shellAction('host-undo-history', '');
			const r = typeof raw === 'string' ? JSON.parse(raw) : raw;
			engine = { undo: r.undo.length, redo: r.redo.length };
		} catch (e) {
			engine = `read failed: ${e && e.message}`;
		}
		return { controls: Object.fromEntries(ids.map((id) => [id, state(id)])), engine, errors: window.__nxErrs.slice() };
	}, [['edit.undo', 'edit.undo-options', 'edit.redo', 'edit.redo-options']]);
const errorsSeen = (page) => page.evaluate(() => window.__nxErrs.slice());

// ---- pptx ----
const SLIDE = 'ppt/slides/slide2.xml';
const BODY_NAME = 'TextBox 13';
const openPptx = async (page, base) => {
	await trackErrors(page);
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await step('viewer ready', page.waitForFunction(() => {
		const e = document.querySelector('nitro-pptx');
		return !!(e && e.document && e.shadowRoot && e.shadowRoot.querySelector('[aria-roledescription=slide]'));
	}, null, { timeout: 60_000, polling: 'raf' }));
	await page.locator('.ox .pl > button').nth(1).click();
	await step('slide 2 painted', page.waitForFunction(() => !!document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-12"]'), null, { timeout: TIMEOUT, polling: 'raf' }));
	await step('the ribbon is built', page.waitForFunction(() => !!document.querySelector('.ox [data-testid="ribbon-command-edit.undo-options"]'), null, { timeout: TIMEOUT, polling: 'raf' }));
};
const bodyXml = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const xml = zipEntries(bytes)[SLIDE]().toString('utf8');
	const sp = xml.split('<p:sp>').find((s) => s.includes(`name="${BODY_NAME}"`)) || '';
	return sp.slice(0, sp.indexOf('</p:sp>'));
};
const offOf = (sp) => /<a:off x="(-?\d+)" y="(-?\d+)"\/>/.exec(sp)?.slice(1).join(',') ?? null;
const waitBody = (page, label, pred) => until(page, label, async () => pred(await bodyXml(page)), async () => (await bodyXml(page)).slice(0, 600));
const bodyBox = (page) =>
	page.evaluate(() => {
		const r = document.querySelector('nitro-pptx').shadowRoot.querySelector('[data-element-id$="slide2.xml-shape-12"]').getBoundingClientRect();
		return { x: r.x, y: r.y, w: r.width, h: r.height };
	});

const CHECKS = [
	{
		id: 'xlsx.undo-list-names-steps-newest-first-and-undoes-the-picked-one-with-the-newer-ones',
		// Catches: a list that shows internal op ids or a generic label for every style change ("Format"); one that is oldest first;
		// a pick that undoes only the picked step or the wrong count, so the typing goes with it or the fill stays; a Redo list that
		// does not hold the undone steps next-redo first; a footer that does not count the marked steps.
		fn: async (page) => {
			await openXlsx(page, page.__base);
			await editThree(page);
			const undo = await openList(page, UNDO_ARROW, 'undo');
			const want = ['Fill Color', 'Bold', "Typing 'abc' in B2"];
			if (JSON.stringify(undo) !== JSON.stringify(want)) return `the Undo list is ${JSON.stringify(undo)}, want ${JSON.stringify(want)}`;
			await page.locator('.ox [data-testid="undo-list-item"]').nth(1).hover();
			await until(page, 'the footer counts two', async () => (await footer(page, 'undo')) === 'Undo 2 Actions', () => footer(page, 'undo'));
			const marked = await page.evaluate(() => [...document.querySelectorAll('.ox [data-testid="undo-list-item"]')].map((b) => b.hasAttribute('data-on')));
			if (JSON.stringify(marked) !== JSON.stringify([true, true, false])) return `hovering the 2nd entry marks ${JSON.stringify(marked)}, want the 2 newest`;
			await page.locator('.ox [data-testid="undo-list-item"]').nth(1).click();
			await waitClosed(page, 'undo');
			await waitCell(page, 'Bold and Fill are undone and the typing stays', 'B2', (c) => c.text === 'abc' && !c.bold && !c.yellow);
			const redo = await openList(page, REDO_ARROW, 'redo');
			if (JSON.stringify(redo) !== JSON.stringify(['Bold', 'Fill Color'])) return `the Redo list is ${JSON.stringify(redo)}, want Bold then Fill Color`;
			await page.keyboard.press('Escape');
			await waitClosed(page, 'redo');
			const errs = await errorsSeen(page);
			return errs.length ? `errors: ${errs.join(' | ')}` : null;
		},
	},
	{
		id: 'xlsx.undo-list-keyboard-alt-down-arrows-enter-and-escape',
		// Catches: Alt+Down on the focused Undo button doing nothing; Down not moving the mark so Enter takes one step; Escape that
		// leaves the list open or leaves focus on the button instead of the document.
		fn: async (page) => {
			await openXlsx(page, page.__base);
			const original = (await cellOf(page, 'B2')).text;
			await selectCell(page, 'B2');
			await page.keyboard.type('abc');
			await page.keyboard.press('Enter');
			await waitCell(page, 'abc is saved in B2', 'B2', (c) => c.text === 'abc');
			await selectCell(page, 'B2');
			await page.locator(RBTN('home.bold')).locator('visible=true').first().click();
			await waitCell(page, 'B2 is bold', 'B2', (c) => c.bold);
			await page.locator(UNDO).focus();
			await page.keyboard.press('Alt+ArrowDown');
			const list = await waitList(page, 'undo');
			if (JSON.stringify(list) !== JSON.stringify(['Bold', "Typing 'abc' in B2"])) return `the Undo list is ${JSON.stringify(list)}`;
			await page.keyboard.press('Escape');
			await waitClosed(page, 'undo');
			const focusOnDoc = await page.evaluate(() => !document.activeElement?.closest?.('.qat'));
			if (!focusOnDoc) return 'after Escape focus is still in the toolbar, not the document';
			await page.locator(UNDO).focus();
			await page.keyboard.press('Alt+ArrowDown');
			await waitList(page, 'undo');
			await page.keyboard.press('ArrowDown');
			await until(page, 'the footer counts two', async () => (await footer(page, 'undo')) === 'Undo 2 Actions', () => footer(page, 'undo'));
			await page.keyboard.press('Enter');
			await waitClosed(page, 'undo');
			await waitCell(page, 'both steps are undone', 'B2', (c) => c.text === original && !c.bold);
			const redo = await openList(page, REDO_ARROW, 'redo');
			if (redo.length !== 2) return `the Redo list holds ${redo.length} entries, want 2`;
			const errs = await errorsSeen(page);
			return errs.length ? `errors: ${errs.join(' | ')}` : null;
		},
	},
	{
		id: 'xlsx.undo-arrow-is-disabled-with-an-empty-stack',
		// Catches: an arrow that stays enabled on an empty stack (it would open an empty list), or one that does not follow the
		// button once there is a step to undo.
		fn: async (page) => {
			await openXlsx(page, page.__base);
			await step('Undo and its arrow are disabled', until(page, 'both disabled', () => page.evaluate(([a, b]) => document.querySelector(a)?.disabled && document.querySelector(b)?.disabled, [UNDO, UNDO_ARROW]), () => stackDiag(page)));
			const redoOff = await page.evaluate((s) => document.querySelector(s).disabled, REDO_ARROW);
			if (!redoOff) return 'the Redo arrow is enabled with nothing to redo';
			await selectCell(page, 'B2');
			await page.keyboard.type('abc');
			await page.keyboard.press('Enter');
			await until(page, 'the arrow enables with Undo', () => page.evaluate(([a, b]) => !document.querySelector(a).disabled && !document.querySelector(b).disabled, [UNDO, UNDO_ARROW]));
			return null;
		},
	},
	{
		id: 'xlsx.undo-enables-after-a-mouse-drag-on-a-repaired-file',
		// Catches: a repaired file (unsaved from the start) whose tracker stops reporting edits, so a mouse drag as the first
		// edit leaves Undo disabled.
		fn: async (page) => {
			await page.route('**/samples/sample.xlsx', (r) => r.fulfill({ contentType: 'application/octet-stream', body: DAMAGED }));
			await openXlsx(page, page.__base);
			await step('the repaired file reads unsaved', page.waitForFunction(() => !!document.querySelector('[data-dirty]'), null, { timeout: TIMEOUT, polling: 'raf' }));
			await step('Undo is disabled before any edit', until(page, 'disabled', () => page.evaluate((s) => document.querySelector(s).disabled, UNDO)));
			const border = await until(page, 'the column B header', () => page.evaluate(() => {
				const root = document.querySelector('nitro-xlsx').shadowRoot;
				const bar = root.querySelector('.xg-hbox-col')?.getBoundingClientRect();
				const head = [...root.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => h.dataset.index === '1')?.getBoundingClientRect();
				return bar && head ? { x: head.right - 2, y: (bar.top + bar.bottom) / 2 } : null;
			}));
			await page.mouse.move(border.x, border.y);
			await step('the resize cursor', page.waitForFunction(() => document.querySelector('nitro-xlsx').shadowRoot.querySelector('.v').style.cursor === 'col-resize', null, { timeout: TIMEOUT, polling: 'raf' }));
			await page.mouse.down();
			await page.mouse.move(border.x + 60, border.y, { steps: 6 });
			await page.mouse.up();
			await step('Undo and its arrow enable', until(page, 'both enabled', () => page.evaluate(([a, b]) => !document.querySelector(a).disabled && !document.querySelector(b).disabled, [UNDO, UNDO_ARROW]), () => stackDiag(page)));
			return null;
		},
	},
	{
		id: 'pptx.undo-list-names-move-and-font-color-and-one-pick-takes-both',
		// Catches: a deck list that shows op ids ("patchShapeGeometry") or "Format" for a colour change; a pick of the 2nd entry that
		// leaves the shape moved; a Redo arrow in PowerPoint (its Redo has no list on Windows).
		fn: async (page) => {
			await openPptx(page, page.__base);
			if ((await page.locator(REDO_ARROW).count()) !== 0) return 'PowerPoint has a Redo arrow';
			const home = offOf(await bodyXml(page));
			const at = await bodyBox(page);
			await page.mouse.click(at.x + 3, at.y + 40);
			await step('the shape is selected', page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: TIMEOUT, polling: 'raf' }));
			if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) {
				await page.keyboard.press('Escape');
				await step('selected, not edited', page.waitForFunction(() => !document.querySelector('nitro-pptx')._nxPptxEditing(), null, { timeout: TIMEOUT, polling: 'raf' }));
			}
			await page.keyboard.press('ArrowDown');
			await waitBody(page, 'the move is saved', (sp) => offOf(sp) !== home);
			await page.locator(RBTN('home.font-color-options')).locator('visible=true').first().click();
			await page.getByRole('menuitem', { name: 'Dark Red', exact: true }).click();
			await waitBody(page, 'the font colour is saved', (sp) => /<a:srgbClr val="C00000"\/>/.test(sp));
			const list = await openList(page, UNDO_ARROW, 'undo');
			if (list[0] !== 'Font Color' || list[1] !== 'Move Object') return `the Undo list starts ${JSON.stringify(list.slice(0, 3))}, want Font Color then Move Object`;
			await page.locator('.ox [data-testid="undo-list-item"]').nth(1).click();
			await waitClosed(page, 'undo');
			await waitBody(page, 'one pick puts the shape back and drops the colour', (sp) => offOf(sp) === home && !/<a:srgbClr val="C00000"\/>/.test(sp));
			const errs = await errorsSeen(page);
			return errs.length ? `errors: ${errs.join(' | ')}` : null;
		},
	},
];

export async function runUndoHistoryChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((k) => !process.env.ONLY || k.id.includes(process.env.ONLY))) {
					const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
					const page = await context.newPage();
					page.__base = server.url;
					let msg;
					try {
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
	const summary = `undo history: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runUndoHistoryChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
