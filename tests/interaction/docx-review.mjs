// SPDX-License-Identifier: MIT
/**
 * Word Review tab on the built docx-full demo (Chromium), #628.
 * Run: node tests/interaction/docx-review.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: tracked deletions and insertions painting run together with no markup; the
 * All Markup / No Markup / Original views showing both texts; Accept / Reject not resolving
 * the change (or not being one undo step); Accept All leaving w:ins / w:del in the saved file;
 * the Track Changes toggle not surviving save and reopen (w:trackRevisions in word/settings.xml).
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, readFileSync, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-review-site');
const SHOTS = process.env.DOCX_REVIEW_SHOTS || '';
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(join(SITE, 'fixtures'), { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
cpSync(join(ROOT, 'fixtures/real/docx/poi-delins.docx'), join(SITE, 'fixtures/delins.docx'));
cpSync(join(ROOT, 'fixtures/generated/docx/review_two_reviewers.docx'), join(SITE, 'fixtures/two.docx'));
cpSync(join(ROOT, 'fixtures/generated/docx/pages_10.docx'), join(SITE, 'fixtures/flat.docx'));
const server = createServer((req, rsp) => {
	try {
		const f = normalize(join(SITE, decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '')));
		if (!f.startsWith(SITE) || !statSync(f).isFile()) throw new Error('404');
		rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
		createReadStream(f).pipe(rsp);
	} catch {
		rsp.writeHead(404).end();
	}
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
const failures = [];
const check = (ok, msg) => ok || failures.push(msg);

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await context.newPage();
	await page.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });
	await page.evaluate(async () => {
		const el = document.querySelector('nitro-docx');
		await el.loadBuffer(await (await fetch('./fixtures/delins.docx')).arrayBuffer(), 'delins.docx');
	});
	await page.waitForTimeout(800);

	const shot = async (name) => {
		if (!SHOTS) return;
		mkdirSync(SHOTS, { recursive: true });
		await page.screenshot({ path: join(SHOTS, name) });
	};
	const docXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		return zipEntries(bytes)['word/document.xml']().toString('utf8');
	};
	const marks = (xml) => (xml.match(/<w:(ins|del) /g) || []).length;
	/** Text of painted spans by decoration. */
	const painted = () =>
		page.evaluate(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const out = { struck: '', underlined: '', all: '' };
			for (const s of sr.querySelectorAll('.dve-print-line span, .dve-print-line')) {
				if (s.children.length && s.matches('.dve-print-line')) continue;
				const cs = getComputedStyle(s);
				const t = s.textContent || '';
				out.all += t;
				if (cs.textDecorationLine.includes('line-through')) out.struck += t;
				if (cs.textDecorationLine.includes('underline')) out.underlined += t;
			}
			return out;
		});
	/** Load a document into the edit page and wait for its edit session (`nitro-parse-complete`, posted on the worker's `er`); edits are refused until then. */
	const loadEditable = (url, name) =>
		page.evaluate(
			async ([u, n]) => {
				const el = document.querySelector('nitro-docx');
				const ready = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
				await el.loadBuffer(await (await fetch(u)).arrayBuffer(), n);
				await ready;
			},
			[url, name],
		);
	const tab = (name) => page.locator(`[role=tab][data-t="${name}"]`).click();
	const cmd = async (id) => {
		const direct = page.locator(`button.rb[data-testid="ribbon-command-${id}"]`);
		if (await direct.count()) await direct.click();
		else {
			// Accept All / Reject All live in the split menu beside Accept / Reject.
			const verb = id.startsWith('review.accept') ? 'accept' : 'reject';
			await page.locator(`button.rb[data-testid="ribbon-command-${verb}-options"]`).click();
			await page.locator(`[role=menuitem][data-testid="ribbon-command-${id}"]`).click();
		}
		await page.waitForTimeout(500);
	};

	// Clicking into the page engages edit mode (the ribbon commands act on the edit session).
	const point = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim().length > 4);
		const r = line.getBoundingClientRect();
		return { x: r.x + 6, y: r.y + r.height / 2 };
	});
	await page.mouse.click(point.x, point.y);
	await page.waitForTimeout(400);

	const xml0 = await docXml();
	const n0 = marks(xml0);
	check(n0 > 0, 'fixture has no tracked changes');

	// 1. All Markup paints both kinds, distinctly.
	let p = await painted();
	check(p.struck.length > 0, 'deleted text is not struck through in All Markup');
	check(p.underlined.length > 0, 'inserted text is not underlined in All Markup');
	const allUnderlined = p.underlined.length; // includes the document's own hyperlinks
	await shot('all-markup.png');

	// 2. Review tab + views.
	await tab('Review');
	await page.waitForTimeout(200);
	check(await page.locator('button.rb[data-testid="ribbon-command-accept-options"]').count() > 0, 'Review tab has no Accept split menu (this / all)');
	await cmd('review.view-final');
	p = await painted();
	check(p.struck.length === 0 && p.underlined.length < allUnderlined, 'No Markup still paints markup');
	const finalLen = p.all.length;
	await shot('no-markup.png');
	await cmd('review.view-original');
	p = await painted();
	const origLen = p.all.length;
	check(origLen !== finalLen, 'Original and No Markup paint the same text');
	await shot('original.png');
	await cmd('review.view-all');
	p = await painted();
	check(p.all.length >= Math.max(finalLen, origLen), 'All Markup does not show both texts');

	// 3. Accept one, undo, reject one.
	await cmd('review.accept');
	let xml = await docXml();
	check(marks(xml) < n0, 'Accept did not resolve a change');
	await page.locator('nitro-docx').focus();
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(500);
	xml = await docXml();
	check(marks(xml) === n0, 'one Ctrl+Z did not undo Accept');
	await cmd('review.reject');
	xml = await docXml();
	check(marks(xml) < n0, 'Reject did not resolve a change');

	// 4. Accept All leaves no revisions and saves cleanly.
	await cmd('review.accept-all');
	xml = await docXml();
	check(marks(xml) === 0, 'Accept All left w:ins / w:del in the saved file');
	p = await painted();
	check(p.struck.length === 0 && p.underlined.length < allUnderlined, 'markup still painted after Accept All');
	await shot('accepted-all.png');

	// 4b. Track Changes: typing and deleting write w:ins / w:del for the host-set author.
	await loadEditable('./fixtures/flat.docx', 'flat.docx');
	await page.evaluate(() => {
		const el = document.querySelector('nitro-docx');
		el.reviewAuthor = 'Ada Reviewer';
		el.trackChanges = true;
	});
	await page.waitForTimeout(600);
	const status = await page.evaluate(() => document.querySelector('[data-track]')?.textContent || '');
	check(status.includes('Track Changes: On'), 'status bar does not say Track Changes: On');
	const p2 = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim().length > 4);
		const r = line.getBoundingClientRect();
		return { x: r.x + 30, y: r.y + r.height / 2 };
	});
	await page.mouse.click(p2.x, p2.y);
	await page.waitForTimeout(300);
	await page.keyboard.type('QQ');
	await page.keyboard.press('Backspace');
	await page.waitForTimeout(500);
	xml = await docXml();
	check(/<w:ins [^>]*w:author="Ada Reviewer"/.test(xml), 'tracked typing did not write w:ins for the host author');
	check(/<w:del [^>]*w:author="Ada Reviewer"/.test(xml) || !/QQ/.test(xml) || /<w:ins[^>]*>.*Q<\/w:t>/.test(xml), 'tracked backspace lost the author');
	await shot('tracked-typing.png');
	await page.keyboard.press('Control+z');
	await page.keyboard.press('Control+z');
	await page.waitForTimeout(500);
	xml = await docXml();
	check(!/<w:ins /.test(xml), 'undo did not remove the tracked insertion');

	// 5. Read-only viewer: the Review tab keeps the view modes, with no Accept / Reject.
	const ro = await context.newPage();
	await ro.goto(`${base}/docx-full.html?readonly=1`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await ro.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });
	await ro.evaluate(async () => {
		const el = document.querySelector('nitro-docx');
		await el.loadBuffer(await (await fetch('./fixtures/delins.docx')).arrayBuffer(), 'delins.docx');
	});
	await ro.waitForTimeout(800);
	const roPainted = () =>
		ro.evaluate(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			let struck = '';
			let all = '';
			for (const s of sr.querySelectorAll('.dve-print-line span')) {
				all += s.textContent || '';
				if (getComputedStyle(s).textDecorationLine.includes('line-through')) struck += s.textContent || '';
			}
			return { struck, all };
		});
	let r = await roPainted();
	check(r.struck.length > 0, 'read-only viewer does not show deletions struck through');
	await ro.locator('[role=tab][data-t="Review"]').click();
	check(await ro.locator('button.rb[data-testid="ribbon-command-review.accept"]').count() === 0, 'read-only Review tab offers Accept');
	await ro.locator('button.rb[aria-label="Show the final text with every change applied"]').click();
	await ro.waitForTimeout(600);
	r = await roPainted();
	check(r.struck.length === 0, 'read-only No Markup still paints struck text');
	const finalAll = r.all.length;
	await ro.locator('button.rb[aria-label^="Show the text as it was"]').click();
	await ro.waitForTimeout(600);
	r = await roPainted();
	check(r.all.length !== finalAll && r.struck.length === 0, 'read-only Original matches No Markup');
	await ro.locator('button.rb[aria-label^="Show insertions and deletions"]').click();
	await ro.waitForTimeout(600);
	r = await roPainted();
	check(r.struck.length > 0, 'read-only All Markup did not bring the redlines back');

	// 6. Reviewing Pane (read-only): lists the changes with author and kind, no Accept / Reject.
	await ro.locator('button.rb[aria-label="Show or hide the list of tracked changes"]').click();
	await ro.waitForSelector('.rev-pane:not([hidden]) .rv-item', { timeout: 20_000 });
	const roRows = await ro.locator('.rev-pane .rv-item').count();
	check(roRows > 0, 'Reviewing Pane lists no changes');
	check((await ro.locator('.rev-pane .rv-who').first().textContent()).includes('·'), 'Reviewing Pane row has no author / kind');
	check(await ro.locator('.rev-pane .rv-actions').count() === 0, 'read-only Reviewing Pane offers Accept / Reject');
	await ro.locator('button.rb[aria-label="Go to the next change"]').click();
	await ro.locator('.rev-pane .rv-open').first().click();

	// 7. Reviewing Pane (edit): per-item Accept resolves exactly that change, one undo step.
	await loadEditable('./fixtures/delins.docx', 'delins.docx');
	await page.locator('.dve-print-line').first().click();
	await page.locator('[role=tab][data-t="Review"]').click();
	await page.locator('button.rb[aria-label="Show or hide the list of tracked changes"]').click();
	await page.waitForSelector('.rev-pane:not([hidden]) .rv-item', { timeout: 20_000 });
	const before = await page.locator('.rev-pane .rv-item').count();
	await page.locator('.rev-pane .rv-actions button').first().click();
	await page.waitForFunction((n) => document.querySelectorAll('.rev-pane .rv-item').length < n, before, { timeout: 20_000 });
	check(await page.locator('.rev-pane .rv-item').count() < before, 'pane Accept did not resolve the change');

	// 8. Two reviewers: each author's changes get their own colour, the same author keeps one colour.
	await ro.evaluate(async () => {
		const el = document.querySelector('nitro-docx');
		await el.loadBuffer(await (await fetch('./fixtures/two.docx')).arrayBuffer(), 'two.docx');
	});
	await ro.waitForTimeout(1000);
	const colours = await ro.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const out = {};
		for (const s of sr.querySelectorAll('.dve-print-line span')) {
			const cs = getComputedStyle(s);
			if (cs.textDecorationLine.includes('line-through') || cs.textDecorationLine.includes('underline')) {
				out[(s.textContent || '').trim()] = cs.color;
			}
		}
		return out;
	});
	const aliceColour = colours['late'];
	const bobColour = colours['are'];
	check(!!aliceColour && !!bobColour && aliceColour !== bobColour, `two reviewers share a markup colour: ${JSON.stringify(colours)}`);
	check(colours['on'] === aliceColour, 'one author uses two colours (Alice insert vs delete)');
	check(colours['(revised)'] === bobColour, 'one author uses two colours (Bob insert vs delete)');

	// 9. Change bars: All and Simple Markup draw a bar per line of each changed paragraph (Simple
	// keeps the final text only); No Markup and Original draw none.
	const bars = () => ro.evaluate(() => document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-change-bar').length);
	check((await bars()) > 0, 'All Markup draws no change bars');
	await ro.locator('button.rb[aria-label="Show the final text with a bar beside changed lines"]').click();
	await ro.waitForTimeout(700);
	check((await bars()) > 0, 'Simple Markup draws no change bars');
	r = await roPainted();
	check(r.struck.length === 0, 'Simple Markup still strikes deleted text');
	await ro.locator('button.rb[aria-label="Show the final text with every change applied"]').click();
	await ro.waitForTimeout(700);
	check((await bars()) === 0, 'No Markup draws change bars');
	await ro.locator('button.rb[aria-label^="Show the text as it was"]').click();
	await ro.waitForTimeout(700);
	check((await bars()) === 0, 'Original draws change bars');

	// 10. Tracked typing inside another reviewer's insertion splits their w:ins and saves.
	await loadEditable('./fixtures/two.docx', 'two.docx');
	await page.evaluate(() => {
		const el = document.querySelector('nitro-docx');
		el.reviewAuthor = 'Carol';
		el.trackChanges = true;
	});
	await page.waitForTimeout(600);
	const p3 = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim().length > 4);
		const r = line.getBoundingClientRect();
		return { x: r.x + 6, y: r.y + r.height / 2 };
	});
	await page.mouse.click(p3.x, p3.y);
	await page.waitForTimeout(300);
	await page.keyboard.press('Home');
	for (let i = 0; i < 22; i++) await page.keyboard.press('ArrowRight');
	await page.keyboard.type('Z');
	await page.waitForTimeout(500);
	xml = await docXml();
	check(/w:author="Carol"/.test(xml), 'tracked typing in a redlined paragraph did not save as Carol');
	check((xml.match(/w:author="Alice Reviewer"/g) || []).length >= 3, 'Alice\'s redlines were lost or merged on save');
	check(/w:ins [^>]*w:author="Alice Reviewer"[^>]*>(?:(?!<\/w:ins>).)*<\/w:ins><w:ins [^>]*w:author="Carol"/.test(xml), 'Alice\'s insertion was not split around Carol\'s');

	// 11. Tracked Enter writes an inserted paragraph mark; a tracked join strikes the mark.
	await page.keyboard.press('Enter');
	await page.waitForTimeout(500);
	xml = await docXml();
	check(/<w:pPr><w:rPr><w:ins [^>]*w:author="Carol"/.test(xml), 'tracked Enter did not write an inserted paragraph mark');
	await page.keyboard.press('Backspace');
	await page.waitForTimeout(500);
	xml = await docXml();
	check(!/<w:pPr><w:rPr><w:ins [^>]*w:author="Carol"/.test(xml), 'Backspace over your own tracked Enter left the mark behind');

	// Catches: Track Changes living only in the session (#1073), so a saved file reopens with the toggle off.
	// 12. Toggling writes w:trackRevisions; a fresh viewer opening the saved bytes shows it pressed. Waits are on state only.
	const trackBtn = 'button.rb[data-testid="ribbon-command-track-changes"]';
	const fresh = await context.newPage();
	await fresh.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	// The demo loads its own sample first; wait for that so its parse-complete is not taken for ours.
	const sampleShown = (pg) =>
		pg.waitForFunction(() => {
			const e = document.querySelector('nitro-docx');
			return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
		}, null, { timeout: 60_000 });
	const open = (pg, args) =>
		pg.evaluate(async ([u, n, arr]) => {
			const el = document.querySelector('nitro-docx');
			const ready = new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true }));
			const buf = arr ? new Uint8Array(arr).buffer : await (await fetch(u)).arrayBuffer();
			await el.loadBuffer(buf, n);
			await ready;
		}, args);
	await sampleShown(fresh);
	await open(fresh, ['./fixtures/flat.docx', 'flat.docx', null]);
	await fresh.locator('[role=tab][data-t="Review"]').click();
	await fresh.locator(`${trackBtn}[aria-pressed="false"]`).waitFor({ timeout: 30_000 });
	// The pressed state flips at once; `nitro-track-changes` fires once the engine has the mode, so save after it.
	await fresh.evaluate(() => {
		const el = document.querySelector('nitro-docx');
		window.__trackApplied = new Promise((r) => el.addEventListener('nitro-track-changes', r, { once: true }));
	});
	await fresh.locator(trackBtn).click();
	await fresh.locator(`${trackBtn}[aria-pressed="true"]`).waitFor({ timeout: 30_000 });
	await fresh.evaluate(() => window.__trackApplied);
	const savedTrack = await fresh.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save()));
	const settings = zipEntries(Buffer.from(savedTrack))['word/settings.xml']?.().toString('utf8') || '';
	check(/<w:trackRevisions\/>/.test(settings), 'toggling Track Changes did not write w:trackRevisions to word/settings.xml');
	const reopened = await context.newPage();
	await reopened.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await sampleShown(reopened);
	await open(reopened, [null, 'saved.docx', savedTrack]);
	await reopened.locator('[role=tab][data-t="Review"]').click();
	await reopened
		.locator(`${trackBtn}[aria-pressed="true"]`)
		.waitFor({ timeout: 30_000 })
		.catch(() => check(false, 'a saved file with w:trackRevisions did not open with Track Changes pressed'));
	await reopened.close();
	await fresh.close();

	// Catches: Track Changes carrying over from one document to the next in the same element (#1073), so an untouched file
	// is saved with w:trackRevisions, or a tracked file opens with the toggle off.
	// 13. One page, several documents: each starts from its own file; a host-set trackChanges stands as an override.
	await ro.close();
	const multi = await context.newPage();
	await multi.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await sampleShown(multi);
	const pressed = (on) => multi.locator(`${trackBtn}[aria-pressed="${on}"]`).waitFor({ timeout: 30_000 });
	const savedSettings = async () => {
		const bytes = Buffer.from(await multi.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		return zipEntries(bytes)['word/settings.xml']?.().toString('utf8') || '';
	};
	// The engine has the mode once `nitro-track-changes` fires for the document now showing.
	await multi.evaluate(() => {
		const el = document.querySelector('nitro-docx');
		el.addEventListener('nitro-track-changes', (e) => (window.__trackSeen = { on: e.detail.on, doc: el.document }));
	});
	const trackedAs = (on) =>
		multi.waitForFunction((v) => window.__trackSeen && window.__trackSeen.on === v && window.__trackSeen.doc === document.querySelector('nitro-docx').document, on, { timeout: 30_000 });
	const setOverride = (v) => multi.evaluate((on) => (document.querySelector('nitro-docx').trackChanges = on), v);
	await open(multi, ['./fixtures/flat.docx', 'flat.docx', null]);
	await multi.locator('[role=tab][data-t="Review"]').click();
	await pressed(false);
	await multi.locator(trackBtn).click();
	await pressed(true);
	await trackedAs(true);
	await open(multi, ['./fixtures/two.docx', 'two.docx', null]);
	await pressed(false);
	check(!/trackRevisions/.test(await savedSettings()), 'a second untracked document inherited Track Changes from the first');
	await open(multi, ['./fixtures/delins.docx', 'delins.docx', null]);
	await pressed(true);
	// A host-set property is a standing override, saved when it differs from the file.
	await setOverride(true);
	await open(multi, ['./fixtures/two.docx', 'two.docx', null]);
	await trackedAs(true);
	await pressed(true);
	check(/<w:trackRevisions\/>/.test(await savedSettings()), 'the host trackChanges override was not saved into the next document');
	await setOverride(false);
	await open(multi, ['./fixtures/delins.docx', 'delins.docx', null]);
	await trackedAs(false);
	await pressed(false);
	check(!/trackRevisions/.test(await savedSettings()), 'the host trackChanges=false override did not turn off a tracked document');
	await multi.close();

	// Catches: seeding the Track Changes toggle from the file sending an engine command, so a document that was only opened reads as edited.
	// 14. A tracked file opened and not touched: the ribbon is pressed, no Track Changes command went to the engine, nothing reads dirty, and Save returns the input bytes.
	const clean = await context.newPage();
	await clean.goto(`${base}/docx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await sampleShown(clean);
	await clean.evaluate(() => {
		const el = document.querySelector('nitro-docx');
		const inner = el.shellAction.bind(el);
		window.__cmds = [];
		el.shellAction = (op, arg) => (op === 'cmd' && window.__cmds.push(String(arg)), inner(op, arg));
	});
	await open(clean, ['./fixtures/delins.docx', 'delins.docx', null]);
	await clean.locator('[role=tab][data-t="Review"]').click();
	await clean.locator(`${trackBtn}[aria-pressed="true"]`).waitFor({ timeout: 30_000 });
	// Let the edit session settle and a worker round trip finish, so a command the seed would send has been sent.
	await clean.evaluate(async () => {
		const el = document.querySelector('nitro-docx');
		await el.document.whenEditReady();
		await el.shellAction('ui');
	});
	// The ribbon's own markup-view command is not ours; any track or author command from the seed would be.
	const sent = await clean.evaluate(() => window.__cmds.filter((c) => /^review\.(track|author)/.test(c)));
	check(sent.length === 0, 'opening a tracked file sent engine commands: ' + sent.join());
	check(await clean.evaluate(() => !document.querySelector('nitro-docx').dirty), 'a tracked file that was only opened reads dirty');
	check(await clean.evaluate(() => !document.querySelector('nitro-docx').shadowRoot.querySelector('[data-dirty]')), 'the ribbon shows unsaved changes on a tracked file that was only opened');
	const cleanSaved = Buffer.from(await clean.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
	check(cleanSaved.equals(readFileSync(join(ROOT, 'fixtures/real/docx/poi-delins.docx'))), 'saving an untouched tracked file changed its bytes');
	await clean.close();
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error('FAIL docx review:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx review: markup paints, views switch, accept/reject resolve, accept all clears');
