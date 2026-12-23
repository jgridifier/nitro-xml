// SPDX-License-Identifier: MIT
/**
 * pptx Format Painter depth (#1310): Ctrl+Shift+C on a shape with space before and after and a bullet character, then
 * Ctrl+Shift+V on another shape, carries all three into the drawn slide and the saved file, in one undo step.
 * Chromium by default. Waits on state only: nothing here sleeps for a fixed time.
 * Run: node tests/interaction/pptx-painter-depth.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const WAIT = { timeout: 15_000, polling: 'raf' };
const SOURCE = { index: 1, name: 'TextBox 2' };
const TARGET = { index: 0, name: 'TextBox 1' };

const open = async (page, base) => {
	await page.goto(`${base}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(
		() => !!document.querySelector('nitro-pptx')?.document && !!document.querySelector('nitro-pptx').shadowRoot?.querySelector('[aria-roledescription=slide]'),
		null,
		{ timeout: 60_000, polling: 'raf' },
	);
	await page.evaluate(() => {
		// Count finished chrome commands, so a command is awaited by state.
		window.__done = {};
		window.__errors = [];
		const el = document.querySelector('nitro-pptx');
		el.addEventListener('error', (e) => window.__errors.push(e.detail && e.detail.code));
		const act = el.shellAction.bind(el);
		el.shellAction = (op, arg) => {
			const p = act(op, arg);
			if (op === 'cmd') {
				const note = () => { window.__done[arg] = (window.__done[arg] || 0) + 1; };
				p.then(note, note);
			}
			return p;
		};
	});
};

/** Run a ribbon command on the selection and wait for it to finish. */
const command = async (page, id) => {
	const before = await page.evaluate((c) => window.__done[c] || 0, id);
	await page.evaluate((c) => { document.querySelector('nitro-pptx').shellAction('cmd', c); }, id);
	await page.waitForFunction(([c, n]) => (window.__done[c] || 0) > n, [id, before], WAIT);
};

/** Select a shape, not its text. The first click of a session starts the edit session, so click until it shows. */
const select = async (page, index) => {
	for (let attempt = 0; attempt < 6; attempt++) {
		const p = await page.evaluate((i) => {
			const r = [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-element]')][i].getBoundingClientRect();
			return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
		}, index);
		await page.mouse.click(p.x, p.y);
		const ok = await page
			.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel').length === 1, null, { timeout: 2500, polling: 'raf' })
			.then(() => true, () => false);
		if (!ok) continue;
		if (await page.evaluate(() => document.querySelector('nitro-pptx')._nxPptxEditing())) await page.keyboard.press('Escape');
		await page.waitForFunction(() => document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptx-sel[data-mode=select]').length === 1, null, WAIT);
		return;
	}
	throw new Error(`could not select shape ${index}`);
};

const savedShape = async (page, name) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-pptx').save())));
	const xml = zipEntries(bytes)['ppt/slides/slide1.xml']().toString('utf8');
	return xml.split('<p:sp>').find((sp) => sp.includes(`name="${name}"`)) || '';
};

const drawnText = (page, index) =>
	page.evaluate((i) => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-element]')][i].textContent, index);

const spacing = (sp) => (sp.match(/<a:spcBef>.*?<\/a:spcBef><a:spcAft>.*?<\/a:spcAft>/) || [])[0];
const bulletChar = (sp) => (sp.match(/<a:buChar char="([^"]*)"/) || [])[1];

async function check(page) {
	await select(page, SOURCE.index);
	// Bullets first: the list marker the Bullets command puts in front does not keep spacing set before it.
	for (const id of ['home.bullets=check', 'home.paragraph=before:12;after:6']) await command(page, id);
	const source = await savedShape(page, SOURCE.name);
	const want = { spacing: spacing(source), bullet: bulletChar(source) };
	if (!want.spacing || !want.bullet) return `the source did not take spacing and a bullet: ${JSON.stringify(await page.evaluate(() => ({ errors: window.__errors, done: window.__done })))} ${source}`;
	const plain = await savedShape(page, TARGET.name);
	if (spacing(plain) || bulletChar(plain)) return 'the target already has spacing or a bullet';
	if ((await drawnText(page, TARGET.index)).includes(want.bullet)) return 'the target already draws the bullet';

	await command(page, 'home.format-copy');
	await select(page, TARGET.index);
	await command(page, 'home.format-paste');
	const painted = await savedShape(page, TARGET.name);
	if (spacing(painted) !== want.spacing) return `space before/after not painted: ${painted}`;
	if (bulletChar(painted) !== want.bullet) return `bullet character not painted: ${painted}`;
	await page.waitForFunction(
		([i, c]) => [...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-element]')][i].textContent.includes(c),
		[TARGET.index, want.bullet],
		WAIT,
	);
	await page.keyboard.press('Control+z');
	await page.waitForFunction(
		([i, c]) => !([...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('[data-pptx-element]')][i].textContent.includes(c)),
		[TARGET.index, want.bullet],
		WAIT,
	);
	const undone = await savedShape(page, TARGET.name);
	if (spacing(undone) || bulletChar(undone)) return 'one Undo did not take the paint back';
	const errors = await page.evaluate(() => window.__errors);
	return errors.length ? `errors: ${errors.join(', ')}` : null;
}

const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
const server = await startServer();
let failed = false;
try {
	for (const name of (process.env.SELECTION_BROWSERS || 'chromium').split(',')) {
		const browser = await pw[name].launch();
		try {
			const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
			const page = await context.newPage();
			await open(page, server.url);
			const problem = await check(page);
			if (problem) {
				failed = true;
				console.error(`FAIL pptx painter depth@${name}: ${problem}`);
			} else console.log(`ok pptx painter depth@${name}: space before/after and bullet character painted`);
		} finally {
			await browser.close();
		}
	}
} finally {
	server.close();
}
process.exit(failed ? 1 : 0);
