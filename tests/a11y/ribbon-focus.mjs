// SPDX-License-Identifier: MIT
/**
 * Ribbon keyboard walk (#771, part of #611): tab through the Office frame chrome of the xlsx demo and
 * assert every stop shows a :focus-visible ring (WCAG 2.2 AA 2.4.7 / 2.4.11 / 2.4.13: >= 2px, >= 3:1
 * against both the control fill and the surface behind it), in the light and dark skins; then click a
 * ribbon tab and assert Ctrl+S still reaches the document (focus returns to the host, #611).
 *
 * Catches: `.ox :focus-visible` losing the cascade to the later `all:unset` rules (tabs, File, title-bar
 * and collapse buttons showed no ring), rings the same colour as the control they sit on (File), and
 * ribbon clicks leaving focus where Ctrl+S is swallowed.
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { mkdirSync, writeFileSync } from 'node:fs';
import { a11yBrowsersFromEnv, loadBrowserType, A11Y } from './host.mjs';
import { startServer } from '../interaction/server.mjs';

const MIN_RING = 3;
const MIN_WIDTH = 2;
const MAX_STOPS = 80;

/** Runs in the page: describe the focused element's ring and what it is drawn against. */
function probe() {
	const deep = (r) => (r && r.activeElement && r.activeElement.shadowRoot ? deep(r.activeElement.shadowRoot) : r && r.activeElement);
	const el = deep(document);
	if (!el || el === document.body) return null;
	const cs = getComputedStyle(el);
	const cv = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
	const rgba = (c) => {
		cv.clearRect(0, 0, 1, 1);
		cv.fillStyle = '#000';
		cv.fillStyle = c;
		cv.fillRect(0, 0, 1, 1);
		const d = cv.getImageData(0, 0, 1, 1).data;
		return [d[0], d[1], d[2], d[3] / 255];
	};
	const over = (top, under) => {
		const a = top[3];
		return [0, 1, 2].map((i) => top[i] * a + under[i] * (1 - a)).concat(1);
	};
	// Composite the stack of backgrounds up the (shadow-piercing) ancestor chain; opaque white base.
	const stack = [];
	for (let n = el.parentElement || el.getRootNode().host; n; n = n.parentElement || (n.getRootNode() && n.getRootNode().host)) {
		const bg = rgba(getComputedStyle(n).backgroundColor);
		if (bg[3] > 0) stack.push(bg);
		if (bg[3] === 1) break;
	}
	let surface = [255, 255, 255, 1];
	for (const bg of stack.reverse()) surface = over(bg, surface);
	const own = rgba(cs.backgroundColor);
	const ownFill = own[3] > 0 ? over(own, surface) : surface;
	const label =
		el.getAttribute('aria-label') || el.getAttribute('title') || (el.textContent || '').trim().slice(0, 30) || el.className;
	const key = el.dataset && (el.dataset.t || el.dataset.g || el.dataset.a || el.dataset.f || el.dataset.k);
	return {
		tag: el.tagName.toLowerCase(),
		label: `${label}${key ? ` [${key}]` : ''}`,
		style: cs.outlineStyle,
		width: parseFloat(cs.outlineWidth) || 0,
		offset: parseFloat(cs.outlineOffset) || 0,
		ring: over(rgba(cs.outlineColor), ownFill),
		fill: ownFill,
		surface,
		inFrame: !!el.closest && !!el.closest('.ox'),
		visible: el.getClientRects().length > 0,
	};
}

const lum = (c) => {
	const f = (v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
	return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
};
const contrast = (a, b) => {
	const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
	return (hi + 0.05) / (lo + 0.05);
};

/** Problems with one tab stop; empty when the ring passes. */
function judge(s) {
	const bad = [];
	if (s.style === 'none' || s.width < MIN_WIDTH) bad.push(`no ring (outline ${s.style} ${s.width}px)`);
	else {
		// An inset ring sits on the control; an outset one on the surface around it.
		const against = s.offset < 0 ? s.fill : s.surface;
		const c = contrast(s.ring, against);
		if (c < MIN_RING) bad.push(`ring contrast ${c.toFixed(2)}:1 < ${MIN_RING}:1`);
	}
	return bad;
}

async function walk(page, theme) {
	const stops = [];
	// Start above the frame: the xlsx demo opens with the grid focused, and Tab after a blur goes on from where the focus was.
	// A button there is a starting point every engine keeps; Firefox forgets a body that is focusable only for a moment.
	await page.evaluate(() => {
		const start = document.createElement('button');
		start.textContent = 'start of the walk';
		document.body.prepend(start);
		start.focus();
		window.scrollTo(0, 0);
	});
	let first = null;
	for (let i = 0; i < MAX_STOPS; i++) {
		await page.keyboard.press('Tab');
		const s = await page.evaluate(probe);
		if (!s) break;
		const id = `${s.tag}|${s.label}`;
		if (first === id) break;
		first ??= id;
		if (!s.inFrame || !s.visible) continue;
		stops.push({ ...s, theme, problems: judge(s) });
	}
	return stops;
}

/** Bound for each stage of the save (cold first run under CI load); a stage that never happens fails by name. */
const STAGE_MS = 60_000;

/**
 * Click a ribbon tab, press Ctrl+S and wait on state, stage by stage: keydown reached the page, the element
 * produced the save bytes (`nitro-save`), the browser got the download. Returns { ok, stage, diag }.
 */
async function saveAfterRibbonClick(page) {
	await page.evaluate(() => {
		const t = { keydown: null, saved: null, path: null, active: null, prevented: null };
		window.__ctrlS = t;
		const host = document.querySelector('nitro-xlsx');
		const deep = (r) => (r && r.activeElement && r.activeElement.shadowRoot ? deep(r.activeElement.shadowRoot) : r && r.activeElement);
		const desc = (n) => (n && n.tagName ? `${n.tagName.toLowerCase()}${n.className ? '.' + String(n.className).split(' ')[0] : ''}` : String(n));
		document.addEventListener(
			'keydown',
			(e) => {
				if (!(e.ctrlKey && e.key.toLowerCase() === 's')) return;
				t.keydown = performance.now();
				t.active = desc(deep(document));
				t.path = e.composedPath().slice(0, 4).map(desc).join('>');
				setTimeout(() => (t.prevented = e.defaultPrevented), 0);
			},
			true,
		);
		host.addEventListener('nitro-save', () => (t.saved = performance.now()));
	});
	const tab = page.locator('.ox .tabs [role=tab][data-t]').nth(1);
	await tab.click();
	const download = page.waitForEvent('download', { timeout: STAGE_MS * 2 }).then(
		() => true,
		() => false,
	);
	const t0 = Date.now();
	await page.keyboard.press('Control+s');
	const snap = () => page.evaluate(() => window.__ctrlS);
	const wait = (key) =>
		page
			.waitForFunction((k) => window.__ctrlS[k] !== null, key, { timeout: STAGE_MS })
			.then(() => true, () => false);
	let stage = 'ok';
	if (!(await wait('keydown'))) stage = 'Ctrl+S keydown never reached the document';
	else if (!(await wait('saved'))) stage = 'keydown arrived but the element never produced a save (nitro-save)';
	else if (!(await download)) stage = 'save bytes produced but the browser never got a download';
	const diag = { ...(await snap()), ms: Date.now() - t0 };
	return { ok: stage === 'ok', stage, diag };
}

export async function runRibbonFocusChecks() {
	const browsers = a11yBrowsersFromEnv();
	const server = await startServer();
	const lines = [];
	let ok = true;
	try {
		for (const name of browsers) {
			const type = await loadBrowserType(name);
			const browser = await type.launch({ headless: true });
			try {
				for (const theme of ['office', 'dark']) {
					const open = async () => {
						const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, acceptDownloads: true });
						const page = await ctx.newPage();
						await page.goto(`${server.url}/xlsx-full.html?theme=${theme}`, { waitUntil: 'domcontentloaded' });
						await page.waitForSelector('.ox .tabs [role=tab]', { timeout: 60_000 });
						await page.waitForFunction(() => document.querySelector('nitro-xlsx')?.document, null, { timeout: 60_000 });
						// The lazy text-input proxy is what receives Ctrl+S; wait for it so the check is not a race against its attach.
						await page.waitForFunction(() => document.querySelector('nitro-xlsx')?._nxpTa, null, { timeout: 60_000 });
						// The demo gives the grid the focus once the workbook is open; a walk that starts before that is thrown off it.
						await page.waitForFunction(() => document.activeElement === document.querySelector('nitro-xlsx'), null, { timeout: 60_000 });
						return { ctx, page };
					};
					// Each check gets a pristine page so one cannot leave focus somewhere lucky for the other.
					const a = await open();
					const saved = await saveAfterRibbonClick(a.page);
					await a.ctx.close();
					const { ctx, page } = await open();
					const stops = await walk(page, theme);
					const failed = stops.filter((s) => s.problems.length);
					const need = stops.some((s) => s.label.includes('[File]') || s.tag === 'button');
					const pass = stops.length >= 8 && need && !failed.length && saved.ok;
					ok &&= pass;
					lines.push(
						`[${name}/${theme}] ${pass ? 'OK' : 'FAIL'}: ${stops.length} tab stops, ${failed.length} without a >=${MIN_RING}:1 ring; Ctrl+S after ribbon click ${saved.ok ? 'saves' : 'DID NOT SAVE'}`,
					);
					if (!saved.ok) lines.push(`    - ${saved.stage}; diag ${JSON.stringify(saved.diag)}`);
					for (const f of failed) lines.push(`    - ${f.tag} "${f.label}": ${f.problems.join('; ')}`);
					if (stops.length < 8) lines.push(`    - only ${stops.length} stops reached; ribbon not walkable`);
					await ctx.close();
				}
			} finally {
				await browser.close();
			}
		}
	} finally {
		server.close();
	}
	mkdirSync(join(A11Y, 'out'), { recursive: true });
	writeFileSync(join(A11Y, 'out/ribbon-focus.txt'), lines.join('\n') + '\n');
	return { ok, summary: [`ribbon-focus: ${ok ? 'PASS' : 'FAIL'} (#771)`, ...lines].join('\n') };
}

if (import.meta.url === pathToFileURL(process.argv[1] || '').href) {
	const r = await runRibbonFocusChecks();
	console.log(r.summary);
	process.exit(r.ok ? 0 : 1);
}
