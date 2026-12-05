// SPDX-License-Identifier: MIT
/**
 * Word comments on the built docx-full demo (Chromium): the comments pane, Ctrl+Alt+M, reply, resolve,
 * delete, undo, and the read-only viewer.
 * Run: node tests/interaction/docx-comments.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: a pane with no cards for a commented file; card and range not linked; Ctrl+Alt+M or the
 * pane controls not reaching the document (or not being one undo step); saved parts missing the
 * thread links or resolved flag; the read-only viewer offering edit controls; unlabelled controls.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-comments-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(join(SITE, 'fixtures'), { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
cpSync(join(ROOT, 'fixtures/real/docx/python-docx-comments-rich-para.docx'), join(SITE, 'fixtures/rich.docx'));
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
const step = (m) => process.env.DOCX_COMMENTS_TRACE && console.error(`[docx-comments] ${(performance.now() / 1000).toFixed(1)}s ${m}`);

/** Open a demo page, load `fixture`, wait for the edit session (editable) or the first paint. */
async function open(context, query, fixture) {
	const page = await context.newPage();
	page.setDefaultTimeout(8000);
	page.on('pageerror', (e) => failures.push(`page error: ${e.message}`));
	await page.goto(`${base}/docx-full.html${query}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });
	await page.evaluate(async ([u, evt]) => {
		const el = document.querySelector('nitro-docx');
		// The editor's session reports `nitro-parse-complete`; the read-only viewer only `nitro-load`.
		const ready = new Promise((r, j) => {
			el.addEventListener(evt, r, { once: true });
			setTimeout(() => j(new Error(`no ${evt} within 30s`)), 30_000);
		});
		await el.loadBuffer(await (await fetch(u)).arrayBuffer(), 'doc.docx');
		await ready;
		window.__events = [];
		el.addEventListener('nitro-comment-change', (e) => window.__events.push(e.detail));
	}, [`./fixtures/${fixture}`, query ? 'nitro-load' : 'nitro-parse-complete']);
	await page.waitForTimeout(800);
	return page;
}
const cards = (page) => page.locator('.cm-pane .cm-card');
const saved = async (page) => {
	const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
	const z = zipEntries(bytes);
	const get = (n) => (z[n] ? z[n]().toString('utf8') : '');
	return { doc: get('word/document.xml'), comments: get('word/comments.xml'), ext: get('word/commentsExtended.xml'), ct: get('[Content_Types].xml') };
};
const clickLine = async (page) => {
	const pt = await page.evaluate(() => {
		const sr = document.querySelector('nitro-docx').shadowRoot;
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim().length > 12);
		const r = line.getBoundingClientRect();
		return { x: r.x + 40, y: r.y + r.height / 2 };
	});
	await page.mouse.click(pt.x, pt.y);
	await page.waitForTimeout(300);
};
const settle = (page) => page.waitForTimeout(700);

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });

	step('existing');
	// 1. Existing comments: pane, cards, accessibility, card <-> range.
	{
		const page = await open(context, '', 'rich.docx');
		await page.waitForSelector('.cm-pane:not([hidden]) .cm-card', { timeout: 15_000 }).catch(() => {});
		const n = await cards(page).count();
		check(n === 4, `pane shows ${n} cards, want 4 (rich-para fixture has 4 threads)`);
		const pane = await page.evaluate(() => {
			const p = document.querySelector('.cm-pane');
			return { tag: p && p.tagName, label: p && p.getAttribute('aria-label'), hidden: p && p.hidden };
		});
		check(pane.tag === 'ASIDE' && pane.label === 'Comments' && !pane.hidden, `pane is not a labelled visible aside: ${JSON.stringify(pane)}`);
		const a11y = await page.evaluate(() => {
			const p = document.querySelector('.cm-pane');
			const cs = [...p.querySelectorAll('.cm-card')];
			const unnamed = [...p.querySelectorAll('button')].filter((b) => !(b.getAttribute('aria-label') || b.textContent || '').trim()).length;
			return { unfocusable: cs.filter((c) => c.tabIndex < 0).length, unnamed, cards: cs.length };
		});
		check(a11y.unfocusable === 0 && a11y.unnamed === 0, `pane a11y: ${JSON.stringify(a11y)}`);
		const painted = await page.evaluate(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			return sr.querySelectorAll('[data-cids]').length;
		});
		check(painted > 0, 'anchored ranges are not highlighted');
		// Card -> range.
		const second = cards(page).nth(1);
		const id = await second.getAttribute('data-id');
		await second.click();
		await page.waitForTimeout(300);
		check(await page.evaluate((i) => document.querySelector('nitro-docx')._cm.active === i, id), 'clicking a card does not make it active');
		// Range -> card: click a painted range carrying exactly one comment.
		const target = await page.evaluate(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const s = [...sr.querySelectorAll('[data-cids]')].find((n) => n.dataset.cids.split(' ').length === 1 && n.getBoundingClientRect().width > 8);
			if (!s) return null;
			s.scrollIntoView({ block: 'center' });
			const r = s.getBoundingClientRect();
			const x = r.x + r.width / 2;
			const y = r.y + r.height / 2;
			const top = sr.elementFromPoint(x, y);
			return { id: s.dataset.cids, x, y, hit: top && top.closest('[data-cids]') ? top.closest('[data-cids]').dataset.cids : null };
		});
		check(!!target, 'no painted range with a single comment');
		check(!target || target.hit === target.id, `range under the click point carries ${target && target.hit}, want ${target && target.id}`);
		if (target) {
			await page.mouse.click(target.x, target.y);
			await page.waitForTimeout(400);
			const cur = await page.evaluate(() => document.querySelector('.cm-pane .cm-card[aria-current]')?.dataset.id ?? null);
			check(cur === target.id, `clicking a range focuses card ${cur}, want ${target.id}`);
		}
		await page.close();
	}

	step('add');
	// 2. Add, reply, resolve, undo, delete on a document with no comments part.
	{
		const page = await open(context, '', 'flat.docx');
		const before = await saved(page);
		check(!before.comments, 'fixture already has comments.xml');
		await clickLine(page);
		step('ctrl-alt-m');
		await page.keyboard.press('Control+Alt+m');
		await page.waitForSelector('.cm-pane textarea', { timeout: 5_000 }).catch(() => {});
		check(await page.locator('.cm-pane textarea').count() === 1, 'Ctrl+Alt+M did not open the comment draft');
		await page.locator('.cm-pane textarea').fill('First note');
		await page.locator('.cm-pane button[aria-label$=": post"]').click();
		await settle(page);
		check(await cards(page).count() === 1, 'added comment has no card');
		let s = await saved(page);
		check(s.comments.includes('First note') && s.ct.includes('comments+xml') && s.doc.includes('commentRangeStart'), 'add did not write comments part and anchors');

		step('reply');
		await page.locator('.cm-pane button[aria-label^="Reply to comment"]').first().click();
		await page.locator('.cm-pane .cm-ed textarea').fill('A reply');
		await page.locator('.cm-pane .cm-ed button[aria-label$=": post"]').click();
		await settle(page);
		s = await saved(page);
		check((s.comments.match(/<w:comment /g) || []).length === 2 && /paraIdParent=/.test(s.ext), 'reply is not threaded in comments.xml/commentsExtended.xml');

		step('resolve');
		await page.locator('.cm-pane button[aria-label^="Resolve comment"]').first().click();
		await settle(page);
		s = await saved(page);
		check(/w15:done="1"/.test(s.ext), 'resolve did not set done in commentsExtended.xml');
		check(await page.locator('.cm-pane button[aria-label^="Reopen comment"]').count() > 0, 'resolved thread offers no Reopen');

		step('undo');
		await clickLine(page);
		await page.keyboard.press('Control+z');
		await settle(page);
		s = await saved(page);
		check(!/w15:done="1"/.test(s.ext), 'undo did not reopen the resolved thread');
		check(await cards(page).count() === 1 && await page.locator('.cm-pane .cm-done').count() === 0, 'undo left the card resolved');

		step('delete');
		await page.locator('.cm-pane button[aria-label^="Delete comment"]').first().click();
		await settle(page);
		s = await saved(page);
		check(await cards(page).count() === 0, 'deleting the thread left a card');
		check(!s.doc.includes('commentRangeStart') && !s.doc.includes('commentReference'), 'delete left anchors in document.xml');
		const ev = await page.evaluate(() => window.__events.map((e) => e.action));
		check(['add', 'reply', 'resolve', 'delete'].every((a) => ev.includes(a)), `nitro-comment-change actions: ${ev}`);
		await page.close();
	}

	step('readonly');
	// 3. Read-only viewer: pane and navigation, no editing.
	{
		const page = await open(context, '?readonly', 'rich.docx');
		await page.waitForSelector('.cm-pane:not([hidden]) .cm-card', { timeout: 15_000 }).catch(() => {});
		check(await cards(page).count() === 4, 'read-only pane shows no cards');
		const edit = await page.locator('.cm-pane button[aria-label^="Reply"], .cm-pane button[aria-label^="Resolve"], .cm-pane button[aria-label^="Delete"], .cm-pane button[aria-label^="Edit"], .cm-pane textarea').count();
		check(edit === 0, `read-only pane has ${edit} edit controls`);
		await page.locator('[role=tab][data-t="Review"]').click();
		await page.waitForTimeout(200);
		await page.locator('button.rb[title="Go to the next comment"]').click();
		await page.waitForTimeout(400);
		const first = await page.evaluate(() => document.querySelector('.cm-pane .cm-card[aria-current]')?.dataset.id ?? null);
		await page.locator('button.rb[title="Go to the next comment"]').click();
		await page.waitForTimeout(400);
		const next = await page.evaluate(() => document.querySelector('.cm-pane .cm-card[aria-current]')?.dataset.id ?? null);
		check(first && next && first !== next, `Next Comment did not move: ${first} -> ${next}`);
		check(await page.locator('button.rb[title="Go to the previous comment"]').count() === 1, 'no Previous Comment button');
		await page.locator('nitro-docx').focus();
		await page.keyboard.press('Control+Alt+m');
		await page.waitForTimeout(300);
		check(await page.locator('.cm-pane textarea').count() === 0, 'Ctrl+Alt+M opened a draft in read-only mode');
		const rejects = await page.evaluate(async () => {
			try {
				await document.querySelector('nitro-docx').addComment({ text: 'x', selection: true });
				return 'resolved';
			} catch (e) {
				return e.code;
			}
		});
		check(rejects === 'read_only', `addComment in read-only: ${rejects}`);
		await page.close();
	}
} catch (e) {
	failures.push(`unexpected error: ${e && e.stack ? e.stack : e}`);
} finally {
	await browser.close();
	server.close();
}

if (failures.length) {
	console.error(`docx-comments FAIL (${failures.length}):\n - ${failures.join('\n - ')}`);
	process.exit(1);
}
console.log('docx-comments: ok');
