// SPDX-License-Identifier: MIT
/**
 * xlsx keyboard parity (#728, #729): Shift+Space / Ctrl+Space select the row / column (a second press selects the sheet,
 * Space still types while editing), Ctrl+- / Ctrl+Shift+= delete / insert whole rows and columns at once and ask
 * Excel's Insert / Delete question on a cell range (shift cells, entire row or column, one undo step each), and the Name
 * Box names the cell the outline sits on after every move. Real keyboard and mouse against the xlsx demo (Chromium by default).
 * Run: node tests/interaction/xlsx-keyboard.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { openDemo, inEl, uiState } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const sleep = (page, ms) => page.waitForTimeout(ms);
const until = async (page, fn, ms = 4000) => {
	let v;
	for (let t = 0; t < ms; t += 100) {
		v = await fn();
		if (v) return v;
		await sleep(page, 100);
	}
	return v;
};

const geom = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const m = (s, a, b) => [...sr.querySelectorAll(s)].map((e) => { const r = e.getBoundingClientRect(); return [r[a], r[b], e.textContent.trim()]; });
		return { cols: m('.xg-hdr-col .xg-hd', 'x', 'width'), rows: m('.xg-hdr-row .xg-hd', 'y', 'height') };
	});
const centre = (g, c, r) => ({ x: g.cols[c][0] + g.cols[c][1] / 2, y: g.rows[r][0] + g.rows[r][1] / 2 });
const selection = async (page) => (await uiState(page, 'xlsx')).selection;
const nameBox = (page) => inEl(page, 'xlsx', (el, sr) => el._ch.querySelector('.xfb-name')?.value?.trim() ?? '');
/** A1-style label of the cell the visible outline's top-left corner sits on (null: no outline in view). */
const outlineCell = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const a = sr.querySelector('.nx-sel-active, .xg-outline:not([hidden])');
		if (!a) return null;
		const r = a.getBoundingClientRect();
		const hit = (list, p, s) => list.find((h) => { const b = h.getBoundingClientRect(); return p >= b[s] - 2 && p < b[s] + (s === 'x' ? b.width : b.height) - 2; });
		const col = hit([...sr.querySelectorAll('.xg-hdr-col .xg-hd')], r.x, 'x');
		const row = hit([...sr.querySelectorAll('.xg-hdr-row .xg-hd')], r.y, 'y');
		return col && row ? col.textContent.trim() + row.textContent.trim() : null;
	});
/** The same for whichever outline shows (the engine's, or the live one the page draws after a key), and only when that cell is whole inside the grid. */
const outlineInView = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const shown = [...sr.querySelectorAll('.nx-sel-outline, .xg-outline:not([hidden])')].map((e) => e.getBoundingClientRect()).find((r) => r.width > 0 && r.height > 0);
		if (!shown) return null;
		const g = sr.querySelector('.xg-root').getBoundingClientRect();
		const [x, y] = [shown.x + shown.width / 2, shown.y + shown.height / 2];
		const col = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => { const b = h.getBoundingClientRect(); return x >= b.left && x < b.right; });
		const row = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].find((h) => { const b = h.getBoundingClientRect(); return y >= b.top && y < b.bottom; });
		if (!col || !row) return null;
		const b = row.getBoundingClientRect();
		return b.top >= g.top - 1 && b.bottom <= g.bottom + 1 ? col.textContent.trim() + row.textContent.trim() : `${row.textContent.trim()} is cut off`;
	});
/** Poll the painted outline every 50 ms until it sits on `want` (or no outline is in view), capped at `ms`. The chrome updates before the grid repaints, so one read can see the previous cell. */
const paintedOutline = async (page, want, ms = 10000) => {
	const end = Date.now() + ms;
	let o = await outlineCell(page);
	while (o !== want && o !== null && Date.now() < end) {
		await sleep(page, 50);
		o = await outlineCell(page);
	}
	return o;
};
const editorText = (page) => inEl(page, 'xlsx', (el, sr) => [...sr.querySelectorAll('.xg-edit')].map((e) => e.textContent).join('|'));
/** Values of `ref` as tab/newline text, read without touching the selection (a read must not race the command under test). */
const peek = (page, ref) =>
	inEl(page, 'xlsx', async (el, sr, r) => {
		const d = el._d;
		const msg = await d._request('sa', () => d._worker.postMessage({ type: 'sa', op: 'host-selection', arg: `0\t${r}` }));
		return JSON.parse(msg.result).values.map((row) => row.map((v) => (v === null ? '' : String(v))).join('\t')).join('\n');
	}, ref);
const dialog = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		const d = sr.querySelector('.nx-cs-dlg');
		if (!d) return null;
		return {
			role: d.getAttribute('role'),
			modal: d.getAttribute('aria-modal'),
			title: d.querySelector('h2')?.textContent,
			labelledBy: d.getAttribute('aria-labelledby'),
			radios: [...d.querySelectorAll('input[type=radio]')].map((r) => ({ label: r.parentElement.textContent.trim(), checked: r.checked })),
			focusInside: d.contains(sr.activeElement),
			buttons: [...d.querySelectorAll('button')].map((b) => b.textContent),
		};
	});
const chooseRadio = (page, label) =>
	inEl(page, 'xlsx', (el, sr, l) => {
		const r = [...sr.querySelectorAll('.nx-cs-dlg input[type=radio]')].find((x) => x.parentElement.textContent.trim() === l);
		if (!r) return false;
		r.click();
		return true;
	}, label);
const pressButton = (page, text) =>
	inEl(page, 'xlsx', (el, sr, t) => {
		const b = [...sr.querySelectorAll('.nx-cs-dlg button')].find((x) => x.textContent === t);
		if (!b) return false;
		b.click();
		return true;
	}, text);

/**
 * Opt-in focus trace for a focus failure: records focusin / focusout / blur (capture, composed) with targets and timestamps, every
 * HTMLElement.focus() call (target, connected, laid out, activeElement after) and removals of dialog nodes. Read back by `focusTrace`.
 */
const traceFocus = (page) =>
	inEl(page, 'xlsx', (el, sr) => {
		if (window.__nxFt) return;
		const log = (window.__nxFt = []);
		const t0 = performance.now();
		const tag = (n) => (n && n.localName ? `${n.localName}${n.className ? '.' + String(n.className).split(' ')[0] : ''}${n.dataset?.testid ? '[' + n.dataset.testid + ']' : ''}${n.textContent && n.localName === 'button' ? '"' + n.textContent + '"' : ''}` : String(n));
		const at = () => `${(performance.now() - t0).toFixed(1)}ms`;
		const act = () => `doc=${tag(document.activeElement)} shadow=${tag(sr.activeElement)}`;
		for (const ev of ['focusin', 'focusout', 'blur', 'focus']) {
			window.addEventListener(ev, (e) => log.push(`${at()} ${ev} target=${tag(e.composedPath()[0])} related=${tag(e.relatedTarget)} ${act()}`), true);
		}
		const orig = HTMLElement.prototype.focus;
		HTMLElement.prototype.focus = function (...a) {
			const dlg = sr.querySelector('.nx-cs-dlg');
			const r = this.getBoundingClientRect();
			orig.apply(this, a);
			let hid = 'none';
			for (let n = this; n; n = n.parentNode instanceof ShadowRoot ? n.parentNode.host : n.parentElement) {
				const c = getComputedStyle(n);
				if (c.display === 'none' || c.visibility === 'hidden' || c.contentVisibility === 'hidden') { hid = `${tag(n)} display=${c.display} visibility=${c.visibility} cv=${c.contentVisibility}`; break; }
			}
			log.push(`${at()} focus() ${tag(this)} hiddenBy=${hid} connected=${this.isConnected} inDialog=${!!dlg && dlg.contains(this)} laidOut=${r.width > 0 && r.height > 0} -> ${act()}`);
		};
		new MutationObserver((ms) => {
			for (const m of ms) for (const n of m.removedNodes) if (n.nodeType === 1 && (n.classList.contains('nx-cs-trap') || n.querySelector?.('.nx-cs-dlg'))) log.push(`${at()} removed ${tag(n)} ${act()}`);
			for (const m of ms) for (const n of m.addedNodes) if (n.nodeType === 1 && n.classList.contains('nx-cs-trap')) log.push(`${at()} added ${tag(n)} role=${n.firstChild?.getAttribute('role')} ${act()}`);
		}).observe(sr, { childList: true, subtree: true });
		for (const k of ['_show', '_clr', '_fail', '_st']) {
			const f = el[k];
			el[k] = function (...a) {
				log.push(`${at()} el.${k}(${a.map((x) => (x && x.code) || (typeof x === 'string' ? x.slice(0, 40) : '')).join(',')}) v.display=${JSON.stringify(el._v?.style?.display)}${k === '_fail' ? ' at ' + (new Error().stack.split('\n').slice(2, 6).map((l) => l.trim().replace(/^at /, '').replace(/\(?https?:[^)]*\/([^/)]*)\)?$/, '$1')).join(' < ')) : ''}`);
				return f.apply(this, a);
			};
		}
		requestAnimationFrame(() => log.push(`${at()} raf ${act()}`));
	});
const focusTrace = (page) => inEl(page, 'xlsx', () => (window.__nxFt || []).join('\n  '));

/** Click D7 (col 3, row 6) and let the first keystroke's formula bar settle the grid before measuring. */
async function start(page) {
	await sleep(page, 400);
	let g = await geom(page);
	const p = centre(g, 3, 6);
	await page.mouse.click(p.x, p.y);
	await page.keyboard.press('ArrowDown');
	await page.keyboard.press('ArrowUp');
	await until(page, async () => (await nameBox(page)) === 'D7', 4000);
	await sleep(page, 400);
	g = await geom(page);
	return g;
}
const clickCell = async (page, c, r) => {
	const g = await geom(page);
	const p = centre(g, c, r);
	await page.mouse.click(p.x, p.y);
	await sleep(page, 400);
};
/** Extend the selection one cell right and down from the keyboard. */
async function selectBlock(page, want = 'D7:E8') {
	await page.keyboard.press('Shift+ArrowRight');
	await page.keyboard.press('Shift+ArrowDown');
	await until(page, async () => (await selection(page)) === want);
	await sleep(page, 300);
}
const rowsOf = (tsv) => tsv.split('\n');

const CHECKS = [
	{
		id: 'xlsx.kb-name-box-follows-every-move',
		// Catches: #729 the Name Box keeping the cell the move left: Ctrl+Home / Ctrl+arrow (keys the viewer handles itself),
		// Enter / Tab / Shift+Enter / Shift+Tab after typing, plain arrows, and a click on another cell while editing.
		async fn(page) {
			await start(page);
			const bad = [];
			const expect = async (what, want) => {
				const ok = await until(page, async () => (await nameBox(page)) === want && (await selection(page)) === want, 3000);
				const o = await paintedOutline(page, want, 10000);
				if (!ok) bad.push(`${what}: name box "${await nameBox(page)}", selection "${await selection(page)}", want ${want}`);
				else if (o && o !== want) bad.push(`${what}: outline on ${o}, want ${want}`);
			};
			await page.keyboard.press('ArrowRight');
			await expect('ArrowRight', 'E7');
			await page.keyboard.type('x');
			await sleep(page, 300);
			await page.keyboard.press('Tab');
			await expect('type+Tab', 'F7');
			await page.keyboard.type('x');
			await sleep(page, 300);
			await page.keyboard.press('Enter');
			await expect('type+Enter returns to the Tab origin column', 'E8');
			await page.keyboard.type('x');
			await sleep(page, 300);
			await page.keyboard.press('Shift+Tab');
			await expect('type+Shift+Tab', 'D8');
			await page.keyboard.type('x');
			await sleep(page, 300);
			await page.keyboard.press('Shift+Enter');
			await expect('type+Shift+Enter', 'D7');
			await page.keyboard.press('Tab');
			await expect('Tab', 'E7');
			await page.keyboard.press('Shift+Tab');
			await expect('Shift+Tab', 'D7');
			await page.keyboard.press('Control+ArrowRight');
			await expect('Ctrl+ArrowRight', 'T7');
			await page.keyboard.press('Control+Home');
			await expect('Ctrl+Home', 'A1');
			await page.keyboard.press('ArrowDown');
			await expect('ArrowDown', 'A2');
			await page.keyboard.type('x');
			await sleep(page, 400);
			const g = await geom(page);
			const p = centre(g, 2, 4);
			await page.mouse.click(p.x, p.y);
			await expect('click another cell while editing', 'C5');
			return bad.length ? bad.join('; ') : null;
		},
	},
	{
		id: 'xlsx.kb-shift-space-ctrl-space-select-lines',
		// Catches: Shift+Space / Ctrl+Space doing nothing or typing a space, not covering the whole selection's rows / columns,
		// a second press (or the other key) not selecting the sheet, or Space not typing while a cell is edited.
		async fn(page) {
			await start(page);
			// The Name Box shows the active cell (D7 throughout: every selection here grows from it), not the range (#1260).
			const at = async (what, want) => {
				const ok = await until(page, async () => (await selection(page)) === want && (await nameBox(page)) === 'D7', 3000);
				return ok ? null : `${what}: selection "${await selection(page)}", name box "${await nameBox(page)}", want ${want} with D7`;
			};
			await page.keyboard.press('Shift+Space');
			let m = await at('Shift+Space on D7', '7:7');
			if (m) return m;
			if ((await editorText(page)) !== '') return 'Shift+Space started an edit';
			await page.keyboard.press('Shift+Space');
			if ((m = await at('Shift+Space again', '1:1048576'))) return m;
			await clickCell(page, 3, 6);
			await page.keyboard.press('Control+Space');
			if ((m = await at('Ctrl+Space on D7', 'D:D'))) return m;
			await page.keyboard.press('Control+Space');
			if ((m = await at('Ctrl+Space again', '1:1048576'))) return m;
			await clickCell(page, 3, 6);
			await selectBlock(page);
			await page.keyboard.press('Shift+Space');
			if ((m = await at('Shift+Space on D7:E8', '7:8'))) return m;
			await page.keyboard.press('Control+Space');
			if ((m = await at('Ctrl+Space with rows selected', '1:1048576'))) return m;
			await clickCell(page, 3, 6);
			await selectBlock(page);
			await page.keyboard.press('Control+Space');
			if ((m = await at('Ctrl+Space on D7:E8', 'D:E'))) return m;
			await page.keyboard.press('Shift+Space');
			if ((m = await at('Shift+Space with columns selected', '1:1048576'))) return m;
			await clickCell(page, 3, 6);
			await page.keyboard.type('a');
			await sleep(page, 300);
			await page.keyboard.press('Shift+Space');
			await page.keyboard.type('b');
			await until(page, async () => (await editorText(page)).startsWith('a'), 3000);
			const typed = await until(page, async () => (await editorText(page)) === 'a b', 3000);
			if (!typed) return `Space while editing: editor shows "${await editorText(page)}", want "a b"`;
			await page.keyboard.press('Escape');
			return null;
		},
	},
	{
		id: 'xlsx.kb-ctrl-minus-ctrl-plus-whole-lines',
		// Catches: Ctrl+- / Ctrl+Shift+= doing nothing on whole rows or columns, asking the dialog when nothing is to be asked,
		// deleting or inserting the wrong line, or taking more than one undo step.
		async fn(page) {
			await start(page);
			const sheet = await peek(page, 'A1:F12');
			const lines = rowsOf(sheet);
			await page.keyboard.press('Shift+Space');
			await sleep(page, 300);
			await page.keyboard.press('Control+Minus');
			await sleep(page, 500);
			const gone = await until(page, async () => rowsOf(await peek(page, 'A1:F12'))[6] === lines[7], 3000);
			if (!gone) return `Ctrl+- on row 7: row 7 is now "${rowsOf(await peek(page, 'A1:F12'))[6]}", want the old row 8`;
			if (await dialog(page)) return 'Ctrl+- on a whole row asked a question';
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:F12')) === sheet, 3000))) return 'one Ctrl+Z did not undo the row delete';
			await page.keyboard.press('Control+Shift+Equal');
			await sleep(page, 500);
			const made = await until(page, async () => { const r = rowsOf(await peek(page, 'A1:F12')); return r[7] === lines[6] && /^\t*$/.test(r[6]); }, 3000);
			if (!made) return 'Ctrl+Shift+= on row 7 did not open an empty row 7';
			if (await dialog(page)) return 'Ctrl+Shift+= on a whole row asked a question';
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:F12')) === sheet, 3000))) return 'one Ctrl+Z did not undo the row insert';
			await clickCell(page, 3, 6);
			await page.keyboard.press('Control+Space');
			await sleep(page, 300);
			await page.keyboard.press('Control+Minus');
			await sleep(page, 500);
			const cols = (t) => rowsOf(t).map((r) => r.split('\t'));
			const before = cols(sheet);
			const colGone = await until(page, async () => { const a = cols(await peek(page, 'A1:F12')); return a[2][3] === before[2][4]; }, 3000);
			if (!colGone) return 'Ctrl+- on column D did not delete the column';
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:F12')) === sheet, 3000))) return 'one Ctrl+Z did not undo the column delete';
			return null;
		},
	},
	{
		id: 'xlsx.kb-delete-dialog-on-a-cell-range',
		// Catches: Ctrl+- on a cell range deleting whole rows (or doing nothing) instead of asking, a dialog that is not a labelled
		// modal dialog with radios and a default, Escape not cancelling, a shift that moves the neighbouring columns, or an undo that takes two steps.
		async fn(page) {
			await start(page);
			const sheet = await peek(page, 'A1:H28');
			const L = (t) => t.split('\n').map((r) => r.split('\t'));
			const before = L(sheet);
			await clickCell(page, 3, 19);
			await selectBlock(page, 'D20:E21');
			await page.keyboard.press('Control+Minus');
			await sleep(page, 500);
			const d = await until(page, () => dialog(page), 3000);
			if (!d) return 'Ctrl+- on D20:E21 opened no dialog';
			if (d.role !== 'dialog' || d.modal !== 'true' || !d.labelledBy) return `dialog is not a labelled modal: ${JSON.stringify(d)}`;
			if (d.title !== 'Delete') return `dialog title "${d.title}"`;
			const labels = d.radios.map((r) => r.label).join('|');
			if (labels !== 'Shift cells left|Shift cells up|Entire row|Entire column') return `delete options: ${labels}`;
			if (d.radios.filter((r) => r.checked).length !== 1 || !d.radios[0].checked) return 'the default option is not Shift cells left';
			if (!d.focusInside) return 'focus did not move into the dialog';
			await page.keyboard.press('Escape');
			if (await until(page, async () => !(await dialog(page)), 2000) !== true) return 'Escape did not close the dialog';
			if ((await peek(page, 'A1:H28')) !== sheet) return 'Escape changed the sheet';
			await page.keyboard.press('Control+Minus');
			await sleep(page, 500);
			await until(page, () => dialog(page), 3000);
			await chooseRadio(page, 'Shift cells up');
			await pressButton(page, 'OK');
			const after = await until(page, async () => { const a = L(await peek(page, 'A1:H28')); return a[19][3] === before[21][3] ? a : null; }, 3000);
			if (!after) return `Shift cells up did not pull D22 into D20 (D20:E23 now ${JSON.stringify(await peek(page, 'D20:E23'))}, selection ${await selection(page)})`;
			if (after[19][4] !== before[21][4] || after[20][3] !== before[22][3] || after[20][4] !== before[22][4]) return 'the E column or the second row did not shift up';
			for (const r of [0, 5, 18, 19, 20, 24]) if (after[r][2] !== before[r][2] || after[r][5] !== before[r][5]) return `columns C and F moved in row ${r + 1}`;
			if (await selection(page) !== 'D20:E21') return `selection became ${await selection(page)}`;
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:H28')) === sheet, 3000))) return 'one Ctrl+Z did not undo the shift up';
			await page.keyboard.press('Control+Minus');
			await sleep(page, 500);
			const again = await until(page, () => dialog(page), 3000);
			if (!again || !again.radios[1].checked) return 'the dialog did not remember the last choice (Shift cells up)';
			await chooseRadio(page, 'Shift cells left');
			await pressButton(page, 'OK');
			const left = await until(page, async () => { const a = L(await peek(page, 'A1:H28')); return a[19][3] === before[19][5] ? a : null; }, 3000);
			if (!left) return 'Shift cells left did not pull F20 into D20';
			if (left[21][3] !== before[21][3] || left[19][2] !== before[19][2]) return 'Shift cells left moved cells outside rows 20-21 or left of D';
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:H28')) === sheet, 3000))) return 'one Ctrl+Z did not undo the shift left';
			return null;
		},
	},
	{
		id: 'xlsx.kb-insert-dialog-on-a-cell-range',
		// Catches: Ctrl+Shift+= on a cell range inserting whole rows (or doing nothing) instead of asking, shift down / right moving the
		// neighbouring columns or rows, the opened cells not being empty, entire row / column in the dialog acting on the wrong line, or more than one undo step.
		async fn(page) {
			await start(page);
			const sheet = await peek(page, 'A1:H28');
			const L = (t) => t.split('\n').map((r) => r.split('\t'));
			const before = L(sheet);
			await clickCell(page, 3, 19);
			await selectBlock(page, 'D20:E21');
			await page.keyboard.press('Control+Shift+Equal');
			await sleep(page, 500);
			const d = await until(page, () => dialog(page), 3000);
			if (!d) return 'Ctrl+Shift+= on D20:E21 opened no dialog';
			if (d.title !== 'Insert') return `dialog title "${d.title}"`;
			const labels = d.radios.map((r) => r.label).join('|');
			if (labels !== 'Shift cells right|Shift cells down|Entire row|Entire column') return `insert options: ${labels}`;
			await chooseRadio(page, 'Shift cells down');
			await pressButton(page, 'OK');
			const down = await until(page, async () => { const a = L(await peek(page, 'A1:H28')); return a[21][3] === before[19][3] ? a : null; }, 3000);
			if (!down) return 'Shift cells down did not push D20 to D22';
			if (down[19][3] !== '' || down[19][4] !== '' || down[20][3] !== '' || down[20][4] !== '') return 'the inserted cells D20:E21 are not empty';
			if (down[22][4] !== before[20][4]) return 'E21 did not move to E23';
			for (const r of [0, 5, 18, 19, 20, 21, 25]) if (down[r][2] !== before[r][2] || down[r][5] !== before[r][5]) return `columns C and F moved in row ${r + 1}`;
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:H28')) === sheet, 3000))) return 'one Ctrl+Z did not undo the shift down';
			await page.keyboard.press('Control+Shift+Equal');
			await sleep(page, 500);
			await until(page, () => dialog(page), 3000);
			await chooseRadio(page, 'Shift cells right');
			await pressButton(page, 'OK');
			const right = await until(page, async () => { const a = L(await peek(page, 'A1:H28')); return a[19][5] === before[19][3] ? a : null; }, 3000);
			if (!right) return 'Shift cells right did not push D20 to F20';
			if (right[19][3] !== '' || right[20][4] !== '') return 'the inserted cells are not empty';
			if (right[21][3] !== before[21][3] || right[18][3] !== before[18][3]) return 'Shift cells right moved cells outside rows 20-21';
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:H28')) === sheet, 3000))) return 'one Ctrl+Z did not undo the shift right';
			await page.keyboard.press('Control+Shift+Equal');
			await sleep(page, 500);
			await until(page, () => dialog(page), 3000);
			await chooseRadio(page, 'Entire column');
			await pressButton(page, 'OK');
			const col = await until(page, async () => { const a = L(await peek(page, 'A1:H28')); return a[13][5] === before[13][3] ? a : null; }, 3000);
			if (!col) return 'Entire column did not insert columns D:E';
			if (col[13][3] !== '' || col[13][4] !== '') return 'the inserted columns are not empty';
			await page.keyboard.press('Control+z');
			await sleep(page, 500);
			if (!(await until(page, async () => (await peek(page, 'A1:H28')) === sheet, 3000))) return 'one Ctrl+Z did not undo the column insert';
			return null;
		},
	},
	{
		id: 'xlsx.kb-refused-shift-shows-a-message-and-changes-nothing',
		// Catches: a refused Insert Cells (a filled cell would be pushed off the sheet) failing silently, throwing an unhandled
		// error, or leaving the sheet half shifted; the message box must name the reason and OK must return to the grid.
		async fn(page) {
			await start(page);
			await inEl(page, 'xlsx', (el) => el._d.applyEdit(JSON.stringify({ command: 'setCellInput', sheet: 0, row: 1048575, col: 0, text: 'last' })));
			await clickCell(page, 0, 0);
			const sheet = await peek(page, 'A1:H14');
			const last = await peek(page, 'A1048576');
			await traceFocus(page);
			await page.keyboard.press('Control+Shift+Equal');
			await until(page, () => dialog(page), 3000);
			await chooseRadio(page, 'Shift cells down');
			await pressButton(page, 'OK');
			const box = await until(page, () => inEl(page, 'xlsx', (el, sr) => {
				const d = sr.querySelector('.nx-cs-dlg[role=alertdialog]');
				const tag = (n) => (n ? `${n.localName}.${n.className}[${n.dataset?.testid || ''}]` : 'none');
				return d ? { title: d.querySelector('h2').textContent, text: d.textContent, focusInside: d.contains(sr.activeElement), where: `document.activeElement=${tag(document.activeElement)} shadow.activeElement=${tag(sr.activeElement)}` } : null;
			}), 3000);
			if (!box) return 'a refused Insert showed no message box';
			if (!/pushed off the sheet/.test(box.text)) return `message does not give the reason: ${box.text}`;
			if (!box.focusInside) {
				const now = await inEl(page, 'xlsx', (el, sr) => { const d = sr.querySelector('.nx-cs-dlg'); const r = d?.getBoundingClientRect(); return `dialog connected=${!!d?.isConnected} visible=${!!r && r.width > 0 && r.height > 0} hasFocus=${document.hasFocus()}`; });
				return `focus is not in the message box (${box.where}); ${now}\n  ${await focusTrace(page)}`;
			}
			await pressButton(page, 'OK');
			if ((await until(page, async () => !(await inEl(page, 'xlsx', (el, sr) => !!sr.querySelector('.nx-cs-dlg'))), 2000)) !== true) return 'OK did not close the message box';
			if ((await peek(page, 'A1:H14')) !== sheet || (await peek(page, 'A1048576')) !== last) return 'the refused insert changed the sheet';
			await page.keyboard.press('ArrowDown');
			if (!(await until(page, async () => (await nameBox(page)) === 'A2', 3000))) return `after the message box the keyboard did not return to the grid (name box "${await nameBox(page)}")`;
			return null;
		},
	},
	{
		id: 'xlsx.enter-in-the-last-row-on-screen-scrolls-to-the-next',
		// Catches: a column of values typed with Enter going below the screen: the cell typed in and its outline out of sight.
		fn: async (page) => {
			await start(page);
			const g = await geom(page);
			const grid = await inEl(page, 'xlsx', (el) => { const r = el.getBoundingClientRect(); return r.bottom; });
			const last = g.rows.filter((r) => r[0] + r[1] < grid - 24).pop();
			await page.mouse.click(g.cols[3][0] + 10, last[0] + last[1] / 2);
			const row = Number(last[2]);
			for (let k = 1; k <= 6; k++) {
				await page.keyboard.type(String(k));
				await page.keyboard.press('Enter');
			}
			const want = `D${row + 6}`;
			if (!(await until(page, async () => (await nameBox(page)) === want))) return `six values and Enters from D${row}: the Name Box says ${await nameBox(page)}, not ${want}`;
			const seen = await until(page, async () => (await outlineInView(page)) === want);
			if (!seen) return `the cell to type in next (${want}) is not on the screen: outline on ${await outlineInView(page)}`;
			return null;
		},
	},
];

export async function runXlsxKeyboardChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	const only = process.env.XLSXKB_ONLY || '';
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS.filter((x) => x.id.includes(only))) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					const rate = Number(process.env.XLSXKB_THROTTLE || 0);
					if (rate > 1 && name === 'chromium') await (await context.newCDPSession(page)).send('Emulation.setCPUThrottlingRate', { rate }); // opt-in stress: slow the page to widen races
					let msg;
					try {
						await openDemo(page, server.url, 'xlsx');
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
	const summary = `xlsx keyboard: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runXlsxKeyboardChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
