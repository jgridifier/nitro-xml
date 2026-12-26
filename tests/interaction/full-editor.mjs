// SPDX-License-Identifier: MIT
/**
 * `mode="full"` on a bare host page (#603): the page writes one element and nothing else, and gets the Office frame.
 *
 * Catches: the plain grey toolbar where the ribbon should be; a frame larger than the element's box, or one that takes the
 * page's focus; typing, the ribbon's own fields and Save not working inside the element's shadow root; two editors on a page
 * sharing keys or state; `toolbar="plain"` and a later `mode` change ignored, or losing the open document; every key typed
 * twice after the element moved in the page; two frames when the host mounts its own.
 * Run: node tests/interaction/full-editor.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const SAMPLE = { xlsx: 'sample.xlsx', docx: 'notes.docx', pptx: 'deck.pptx' };
const PAINTED = '.dve-print-line, .xg-c, [aria-roledescription=slide]';

/** A host page of its own style: nothing but the elements in `body`, each opened with its sample. */
const hostPage = (body) => `<!doctype html><meta charset="utf-8">
<style>body{margin:0;padding:24px;font:16px/1.6 Georgia,serif} button{background:#c00;border-radius:20px;padding:20px;text-transform:uppercase} h1{color:#c00;font-size:40px}</style>
<h1 id="own">The host's page</h1>${body}
<script type="module">
import { initCore, defineNitroXlsx, defineNitroDocx, defineNitroPptx } from './nitro-xml/loader/index.js';
window.errors = [];
window.addEventListener('error', (e) => window.errors.push(String((e.detail && e.detail.message) || e.message)), true);
await initCore({ fontSource: false });
defineNitroXlsx(); defineNitroDocx(); defineNitroPptx();
const samples = ${JSON.stringify(SAMPLE)};
window.opened = Promise.all([...document.querySelectorAll('nitro-xlsx,nitro-docx,nitro-pptx')].map(async (el) => {
  const name = samples[el.localName.slice(6)];
  await el.loadBuffer(await (await fetch('./samples/' + name)).arrayBuffer(), name);
}));
</script>`;

const el = (fmt, attrs = '', style = 'height:640px') => `<nitro-${fmt} id="${fmt}" mode="full" readonly="false" ${attrs} style="${style}"></nitro-${fmt}>`;

async function open(page, base, body) {
	await page.route('**/host.html', (r) => r.fulfill({ contentType: 'text/html', body: hostPage(body) }));
	await page.goto(`${base}/host.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => window.opened, null, { timeout: 60_000 });
	await page.evaluate(() => window.opened);
	await painted(page);
}
const painted = (page) =>
	page.waitForFunction((s) => [...document.querySelectorAll('nitro-xlsx,nitro-docx,nitro-pptx')].every((e) => e.document && e.shadowRoot.querySelector(s)), PAINTED, { timeout: 60_000 });

/** What a person can check by eye: the ribbon's tabs, and every box of the frame against the element's. */
const look = (page, id) =>
	page.evaluate((i) => {
		const e = document.getElementById(i);
		const box = e.shadowRoot.querySelector('.nx-frame');
		if (!box) return { frame: false, plain: !!e.shadowRoot.querySelector('.chrome .xve-ribbon, .chrome .oxe'), embedded: !!e.shadowRoot.querySelector('.nx[role=toolbar]') };
		const ox = box.shadowRoot.querySelector('.ox');
		const rect = (n) => n.getBoundingClientRect();
		const [host, frame, view] = [rect(e), rect(ox), rect(e.shadowRoot.querySelector('.v'))];
		const seen = (n) => !!n && n.getClientRects().length > 0 && rect(n).width > 0;
		const out = [...ox.children].filter((n) => seen(n) && (rect(n).left < host.left - 0.5 || rect(n).right > host.right + 0.5 || rect(n).bottom > host.bottom + 0.5 || rect(n).top < host.top - 0.5));
		return {
			frame: true,
			frames: e.shadowRoot.querySelectorAll('.nx-frame').length,
			tabs: [...box.shadowRoot.querySelectorAll('[role=tablist][aria-label="Ribbon tabs"] [role=tab]')].filter(seen).map((t) => t.textContent),
			fills: Math.abs(frame.width - host.width) <= 1 && Math.abs(frame.height - host.height) <= 1,
			out: out.map((n) => n.className),
			view: { inside: view.top > host.top + 60 && view.bottom < host.bottom && view.right <= host.right + 0.5, height: Math.round(view.height) },
			grey: [...e.shadowRoot.querySelectorAll('.chrome .b, .chrome .xve-ribbon')].some(seen),
			demo: ['[data-mode]', '[data-f=sample]', '[data-f=close]', '[data-q=theme]'].filter((s) => box.shadowRoot.querySelector(s)),
			// The page styles its own buttons loudly; the ribbon must not hear of it.
			hostCss: getComputedStyle(box.shadowRoot.querySelector('.rbn .rb')).textTransform,
			title: box.shadowRoot.querySelector('[data-doc]').textContent,
		};
	}, id);

/** Centre of a cell of `#id`, from its headers (0-based). */
const cell = (page, id, col, row) =>
	page.evaluate(
		([i, c, r]) => {
			const sr = document.getElementById(i).shadowRoot;
			const hd = (s, k) => [...sr.querySelectorAll(s)].find((h) => Number(h.dataset.index) === k).getBoundingClientRect();
			const [a, b] = [hd('.xg-hdr-col .xg-hd', c), hd('.xg-hdr-row .xg-hd', r)];
			return { x: a.x + a.width / 2, y: b.y + b.height / 2 };
		},
		[id, col, row],
	);
const selected = (page, id) => page.evaluate(async (i) => (await document.getElementById(i).getSelection()).range, id);
const pickCell = async (page, id, col, row, ref) => {
	const p = await cell(page, id, col, row);
	await page.mouse.click(p.x, p.y);
	await pollUntil(page, async (i) => (await document.getElementById(i).getSelection())?.range, id, (r) => r === ref, { label: `${ref} selected` });
};
const typeCell = async (page, id, col, row, ref, text) => {
	await pickCell(page, id, col, row, ref);
	await page.keyboard.type(text);
	await page.keyboard.press('Enter');
};
const value = (page, id, ref) => page.evaluate(async ([i, r]) => (await document.getElementById(i).getRange(r)).values[0][0], [id, ref]);
const waitValue = (page, id, ref, want) =>
	pollUntil(page, async ([i, r]) => (await document.getElementById(i).getRange(r)).values[0][0], [id, ref], (v) => v === want, { label: `${id}!${ref} = ${want}` });

const CHECKS = [
	{
		id: 'full.ribbon-fills-the-element',
		fn: async (page, base, check) => {
			for (const fmt of ['xlsx', 'docx', 'pptx']) {
				await open(page, base, el(fmt));
				const g = await look(page, fmt);
				check(g.frame && g.frames === 1 && ['Home', 'Insert', 'View'].every((t) => g.tabs.includes(t)), `${fmt}: no Office ribbon: ${JSON.stringify(g)}`);
				check(g.fills && !g.out.length, `${fmt}: the frame is not the element's box: ${JSON.stringify(g)}`);
				check(g.view?.inside && g.view.height > 240, `${fmt}: the document is not in the frame's stage: ${JSON.stringify(g.view)}`);
				check(!g.grey && !g.demo?.length && g.hostCss === 'none' && g.title === SAMPLE[fmt], `${fmt}: ${JSON.stringify(g)}`);
				const doc = await page.evaluate(() => ({ focus: document.activeElement === document.body, wide: document.documentElement.scrollWidth <= innerWidth, theme: document.documentElement.dataset.theme ?? null, errors: window.errors }));
				check(doc.focus && doc.wide && doc.theme === null && !doc.errors.length, `${fmt}: the page around it changed: ${JSON.stringify(doc)}`);
			}
		},
	},
	{
		id: 'full.narrow-and-short-boxes',
		fn: async (page, base, check) => {
			for (const [style, name] of [['height:420px;width:480px', 'narrow'], ['height:300px', 'short']]) {
				await open(page, base, el('xlsx', '', style));
				const g = await look(page, 'xlsx');
				check(g.fills && !g.out.length, `${name}: ${JSON.stringify(g)}`);
			}
		},
	},
	{
		id: 'full.edit-and-save',
		fn: async (page, base, check) => {
			await open(page, base, el('xlsx'));
			await typeCell(page, 'xlsx', 6, 2, 'G3', '4217');
			await waitValue(page, 'xlsx', 'G3', 4217);
			await page.waitForFunction(() => document.getElementById('xlsx').dirty);
			await page.locator('#xlsx [data-state]').filter({ hasText: 'Unsaved changes' }).waitFor({ timeout: 5000 });
			// A ribbon button acts on the selection and gives the keyboard back to the grid.
			await pickCell(page, 'xlsx', 6, 2, 'G3');
			await page.locator('#xlsx [data-testid="ribbon-command-home.bold"]').click();
			await page.locator('#xlsx [data-testid="ribbon-command-home.bold"][aria-pressed=true]').waitFor({ timeout: 5000 });
			await page.keyboard.press('ArrowDown');
			await pollUntil(page, async () => (await document.getElementById('xlsx').getSelection()).range, null, (r) => r === 'G4', { label: 'the arrow key after Bold' });
			// Keys typed in a field of the ribbon stay there.
			const font = page.locator('#xlsx [data-box=font]');
			await font.click();
			await page.keyboard.press('Home');
			await page.keyboard.press('ArrowRight');
			check((await selected(page, 'xlsx')) === 'G4', `an arrow key in the Font box moved the selection to ${await selected(page, 'xlsx')}`);
			await page.keyboard.press('Escape');
			// Save through the ribbon: the host gets the bytes.
			const saved = page.evaluate(() => new Promise((ok) => document.getElementById('xlsx').addEventListener('nitro-save', (e) => ok(Array.from(e.detail)), { once: true })));
			await page.locator('#xlsx .file').click();
			await page.locator('#xlsx [data-f=save]').click();
			const z = zipEntries(Buffer.from(await saved));
			const xml = Object.entries(z).filter(([n]) => /worksheets\/sheet\d+\.xml$/.test(n)).map(([, read]) => String(read())).join('');
			check(xml.includes('4217'), 'the saved workbook lacks the typed value');
			await page.waitForFunction(() => !document.getElementById('xlsx').dirty);
			// `el.save()` by the host cleans the title bar too.
			await typeCell(page, 'xlsx', 6, 4, 'G5', '7');
			await page.locator('#xlsx [data-state]').filter({ hasText: 'Unsaved changes' }).waitFor({ timeout: 5000 });
			await page.evaluate(() => document.getElementById('xlsx').save());
			await page.locator('#xlsx [data-s=clean]').waitFor({ timeout: 5000 });
		},
	},
	{
		id: 'full.two-elements',
		fn: async (page, base, check) => {
			await open(page, base, el('xlsx', '', 'height:480px') + el('docx', '', 'height:480px;margin-top:16px'));
			const [a, b] = [await look(page, 'xlsx'), await look(page, 'docx')];
			check(a.fills && b.fills && a.frames === 1 && b.frames === 1, `two frames: ${JSON.stringify([a, b])}`);
			await typeCell(page, 'xlsx', 6, 2, 'G3', '11');
			await page.waitForFunction(() => document.getElementById('xlsx').dirty);
			check(!(await page.evaluate(() => document.getElementById('docx').dirty)), 'typing in the workbook made the document unsaved');
			await page.keyboard.press('Control+f');
			check(await page.evaluate(() => document.getElementById('docx').shadowRoot.querySelector('.nx-frame').shadowRoot.querySelector('.nav-pane').hidden), 'Ctrl+F in the workbook opened the Navigation pane of the document');
		},
	},
	{
		id: 'full.opt-out-and-live-changes',
		fn: async (page, base, check) => {
			await open(page, base, el('xlsx', 'toolbar="plain"'));
			// The editor's own toolbar comes a moment after the first paint.
			let g;
			const drawn = Date.now() + 10_000;
			do g = await look(page, 'xlsx');
			while (!g.plain && Date.now() < drawn);
			check(!g.frame && g.plain, `toolbar="plain": ${JSON.stringify(g)}`);
			await typeCell(page, 'xlsx', 6, 2, 'G3', '55');
			await waitValue(page, 'xlsx', 'G3', 55);
			const set = async (js, want) => {
				await page.evaluate((s) => new Function('e', s)(document.getElementById('xlsx')), `window.before = e.document; ${js}`);
				const end = Date.now() + 10_000;
				do g = await look(page, 'xlsx');
				while (!want(g) && Date.now() < end);
				check(want(g), `after ${js}: ${JSON.stringify(g)}`);
				check(await page.evaluate(() => document.getElementById('xlsx').document === window.before), `${js} closed the document`);
				check((await value(page, 'xlsx', 'G3')) === 55, `${js} lost the edit`);
			};
			await set('e.removeAttribute("toolbar")', (x) => x.frame && x.fills && x.tabs.includes('Insert'));
			await set('e.readonly = true', (x) => x.frame && !x.tabs.includes('Insert'));
			await set('e.readonly = false', (x) => x.frame && x.tabs.includes('Insert'));
			await set('e.mode = "embedded"', (x) => !x.frame && x.embedded);
			await set('e.mode = "full"', (x) => x.frame && x.fills && !x.embedded);
			await typeCell(page, 'xlsx', 6, 3, 'G4', '56');
			await waitValue(page, 'xlsx', 'G4', 56);
		},
	},
	{
		id: 'full.moved-in-the-page',
		fn: async (page, base, check) => {
			await open(page, base, `${el('xlsx')}<div id="other"></div>`);
			await page.evaluate(async () => {
				const e = document.getElementById('xlsx');
				document.getElementById('other').append(e);
				await e.loadBuffer(await (await fetch('./samples/sample.xlsx')).arrayBuffer(), 'sample.xlsx');
			});
			await painted(page);
			const g = await look(page, 'xlsx');
			check(g.frames === 1 && g.fills, `after a move: ${JSON.stringify(g)}`);
			await typeCell(page, 'xlsx', 6, 2, 'G3', '12');
			await waitValue(page, 'xlsx', 'G3', 12);
			await pickCell(page, 'xlsx', 6, 2, 'G3');
			await page.keyboard.press('ArrowDown');
			await pollUntil(page, async () => (await document.getElementById('xlsx').getSelection()).range, null, (r) => r === 'G4', { label: 'one step per arrow key after a move' });
		},
	},
	{
		id: 'full.host-mounts-its-own-frame',
		fn: async (page, base, check) => {
			await open(page, base, `${el('xlsx')}<div id="shell" style="height:600px"></div>`);
			const n = await page.evaluate(async () => {
				const { mountOffice } = await import('./nitro-xml/loader/lazy/ribbon/index.js');
				const e = document.getElementById('xlsx');
				mountOffice({ container: document.getElementById('shell'), el: e, format: 'xlsx', mode: 'full', edit: true, onMode() {}, onFile() {} });
				await new Promise((r) => setTimeout(r, 500));
				return { own: e.shadowRoot.querySelectorAll('.nx-frame').length, host: document.querySelectorAll('#shell .ox').length };
			});
			check(n.own === 0 && n.host === 1, `frames: ${JSON.stringify(n)}`);
		},
	},
];

export async function runFullEditorChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch();
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					const bad = [];
					try {
						await c.fn(page, server.url, (ok, msg) => ok || bad.push(msg));
					} catch (e) {
						const errors = await page.evaluate(() => window.errors).catch((x) => [`page gone: ${x.message}`]);
						bad.push(`error: ${String(e.message || e).split('\n')[0]}; page errors ${JSON.stringify(errors)}`);
					}
					rows.push({ case: `${c.id}@${name}`, ok: !bad.length, detail: bad.join('\n       ') });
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
	const summary = `full editor: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runFullEditorChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
