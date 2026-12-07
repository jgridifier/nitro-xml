// SPDX-License-Identifier: MIT
/**
 * Word Review tab, phase 1 (#628): revision model, Previous / Next selecting the change, Accept /
 * Reject (this, all), one undo step each, the host API, and read-only view mode.
 * Run: node tests/interaction/docx-track-changes.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: Next / Previous scrolling without selecting the change; Accept / Reject resolving the wrong
 * change, all changes, or costing more than one undo step; getRevisions() out of order or missing
 * authors / colours; acceptRevision() & co. failing silently (or without a NitroError code) in a
 * read-only viewer, on an unknown id, or with nothing to resolve; read-only view mode offering
 * Accept / Reject; resolved changes still present in the saved file.
 */
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-track-changes-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(join(SITE, 'fixtures'), { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
cpSync(join(ROOT, 'fixtures/generated/docx/review_two_reviewers.docx'), join(SITE, 'fixtures/two.docx'));
cpSync(join(ROOT, 'fixtures/generated/docx/review_kinds.docx'), join(SITE, 'fixtures/kinds.docx'));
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

/** Open the demo page and wait for the first painted line. */
async function openPage(context, query) {
	const page = await context.newPage();
	await page.goto(`${base}/docx-full.html${query}`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => {
		const e = document.querySelector('nitro-docx');
		return e && e.document && e.shadowRoot && e.shadowRoot.querySelector('.dve-print-line');
	}, null, { timeout: 60_000 });
	return page;
}

try {
	const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
	const page = await openPage(context, '');
	/** Load a fixture; in the edit page wait for the edit session (`nitro-parse-complete`). */
	const load = (pg, url, name, edit) =>
		pg.evaluate(
			async ([u, n, e]) => {
				const el = document.querySelector('nitro-docx');
				const ready = e ? new Promise((r) => el.addEventListener('nitro-parse-complete', r, { once: true })) : null;
				await el.loadBuffer(await (await fetch(u)).arrayBuffer(), n);
				await ready;
			},
			[url, name, edit],
		);
	const docXml = async () => {
		const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
		return zipEntries(bytes)['word/document.xml']().toString('utf8');
	};
	const revs = (pg = page) => pg.evaluate(async () => (await document.querySelector('nitro-docx').getRevisions()).revisions);
	const ids = async (pg = page) => (await revs(pg)).map((r) => r.id).join(',');
	/** The NitroError code a host call rejects with, or null when it resolved. */
	const codeOf = (pg, call) =>
		pg.evaluate(async (c) => {
			try {
				await new Function('el', `return el.${c}`)(document.querySelector('nitro-docx'));
				return null;
			} catch (e) {
				return e.name === 'NitroError' ? e.code : `not a NitroError: ${e && e.name}`;
			}
		}, call);
	/** Run a host call that must succeed; a rejection becomes a failure message (with the document's ids) instead of a crash. */
	const run = async (call, pg = page) => {
		const err = await pg.evaluate(async (c) => {
			try {
				await new Function('el', `return el.${c}`)(document.querySelector('nitro-docx'));
				return null;
			} catch (e) {
				return `${e.code || e.name}: ${e.message}`;
			}
		}, call);
		check(err === null, `${call} rejected: ${err} (revisions now: ${await ids(pg)})`);
	};
	const tab = (pg, name) => pg.locator(`[role=tab][data-t="${name}"]`).click();
	const selectionText = (pg = page) => pg.evaluate(async () => (await document.querySelector('nitro-docx').getSelection()).text);
	const undo = async () => {
		await page.locator('nitro-docx').focus();
		await page.keyboard.press('Control+z');
		await page.waitForTimeout(500);
	};
	const menuCmd = async (verb, id) => {
		await page.locator(`button.rb[data-testid="ribbon-command-${verb}-options"]`).click();
		await page.locator(`[role=menuitem][data-testid="ribbon-command-${id}"]`).click();
		await page.waitForTimeout(500);
	};
	/** Click into the page text so the ribbon commands act on the edit session. */
	const engage = async () => {
		const pt = await page.evaluate(() => {
			const sr = document.querySelector('nitro-docx').shadowRoot;
			const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').trim().length > 4);
			const r = line.getBoundingClientRect();
			return { x: r.x + 6, y: r.y + r.height / 2 };
		});
		await page.mouse.click(pt.x, pt.y);
		await page.waitForTimeout(300);
	};

	// 1. The model: document order, kind, author, date, excerpt, one stable colour per author.
	await load(page, './fixtures/two.docx', 'two.docx', true);
	await engage();
	const list = await revs();
	check(list.map((r) => r.id).join(',') === '1,2,3,4', `revision order: ${list.map((r) => r.id)}`);
	check(list.map((r) => r.kind).join(',') === 'delete,insert,insert,delete', `kinds: ${list.map((r) => r.kind)}`);
	check(list.map((r) => r.text).join('|') === 'late|on time|(revised) |are pending', `excerpts: ${list.map((r) => r.text)}`);
	check(list.every((r) => r.author && r.date && /^#[0-9a-f]{6}$/i.test(r.color)), 'a revision lacks author, date or colour');
	check(list[0].color === list[1].color && list[2].color === list[3].color && list[0].color !== list[2].color, 'colours are not one-per-author and distinct');
	check(
		(await page.evaluate(async () => (await document.querySelector('nitro-docx').getRevisions()).schema)) === 1,
		'getRevisions() has no schema: 1',
	);

	// 2. Review tab: count, Previous / Next select the change, wrapping both ways.
	await tab(page, 'Review');
	const countLabel = page.locator('button.rb[aria-label$="Show the Reviewing Pane"]');
	await page.waitForFunction(() => /4 changes/.test(document.querySelector('button.rb[aria-label$="Show the Reviewing Pane"]')?.getAttribute('aria-label') || ''), null, { timeout: 20_000 });
	check((await countLabel.getAttribute('aria-label')).startsWith('4 changes'), 'ribbon revision count is not 4');
	const next = page.locator('button.rb[aria-label="Go to the next change"]');
	const prev = page.locator('button.rb[aria-label="Go to the previous change"]');
	await next.click();
	await page.waitForTimeout(500);
	check((await selectionText()) === 'late', `Next did not select the first change: "${await selectionText()}"`);
	await next.click();
	await page.waitForTimeout(500);
	check((await selectionText()) === 'on time', `Next did not select the second change: "${await selectionText()}"`);
	await prev.click();
	await page.waitForTimeout(500);
	check((await selectionText()) === 'late', `Previous did not go back: "${await selectionText()}"`);
	await prev.click();
	await page.waitForTimeout(500);
	check((await selectionText()) === 'are pending', `Previous did not wrap to the last change: "${await selectionText()}"`);
	await next.click();
	await page.waitForTimeout(500);
	check((await selectionText()) === 'late', 'Next did not wrap to the first change');

	// 3. Accept resolves exactly the selected change; one Ctrl+Z restores it.
	await page.locator('button.rb[data-testid="ribbon-command-review.accept"]').click();
	await page.waitForTimeout(600);
	check((await ids()) === '2,3,4', `Accept did not resolve exactly the selected change: ${await ids()}`);
	let xml = await docXml();
	check(!/late/.test(xml) && !/w:id="1"/.test(xml), 'accepted deletion is still in the saved file');
	check(/on time/.test(xml) && /w:id="2"/.test(xml), 'accepting one change touched the next one');
	check((await countLabel.getAttribute('aria-label')).startsWith('3 changes'), 'ribbon count did not follow Accept');
	await undo();
	check((await ids()) === '1,2,3,4', `one Ctrl+Z did not undo Accept: ${await ids()}`);

	// 4. Reject: a rejected deletion comes back as plain text, a rejected insertion goes.
	await next.click();
	await page.waitForTimeout(500);
	await page.locator('button.rb[data-testid="ribbon-command-review.reject"]').click();
	await page.waitForTimeout(600);
	xml = await docXml();
	check((await ids()) === '2,3,4' && /<w:t[^>]*>late<\/w:t>/.test(xml) && !/<w:delText[^>]*>late/.test(xml), 'Reject did not restore the deleted run as normal text');
	await undo();
	await next.click();
	await page.waitForTimeout(500);
	await next.click();
	await page.waitForTimeout(500);
	check((await selectionText()) === 'on time', 'Next did not reach the insertion');
	await page.locator('button.rb[data-testid="ribbon-command-review.reject"]').click();
	await page.waitForTimeout(600);
	xml = await docXml();
	check((await ids()) === '1,3,4' && !/on time/.test(xml), 'Reject did not remove the inserted run');
	await undo();

	// 5. Accept All / Reject All through the split menus: one undo step each, no markup left.
	await menuCmd('accept', 'review.accept-all');
	xml = await docXml();
	check((await ids()) === '' && !/<w:(ins|del) /.test(xml), 'Accept All left revisions behind');
	check(/on time/.test(xml) && !/late/.test(xml), 'Accept All wrote the wrong text');
	await undo();
	check((await ids()) === '1,2,3,4', `one Ctrl+Z did not undo Accept All: ${await ids()}`);
	await menuCmd('reject', 'review.reject-all');
	xml = await docXml();
	check((await ids()) === '' && !/<w:(ins|del) /.test(xml), 'Reject All left revisions behind');
	check(/late/.test(xml) && !/on time/.test(xml) && !/delText/.test(xml), 'Reject All wrote the wrong text');
	await undo();
	check((await ids()) === '1,2,3,4', `one Ctrl+Z did not undo Reject All: ${await ids()}`);

	// 6. Host API: by id, all, dirty, and every failure is a NitroError code.
	await run('acceptRevision("2")');
	check((await ids()) === '1,3,4', `acceptRevision("2"): ${await ids()}`);
	// The undos above landed back on the opened state, which now reads clean, so the accept is what flips it (state wait).
	check(
		await page.waitForFunction(() => document.querySelector('nitro-docx').dirty === true, null, { timeout: 15_000 }).then(() => true, () => false),
		'host accept did not mark the document dirty',
	);
	await run('rejectRevision("1")');
	xml = await docXml();
	check((await ids()) === '3,4' && /<w:t[^>]*>late<\/w:t>/.test(xml), 'rejectRevision("1") did not revive the deleted text');
	check((await codeOf(page, 'acceptRevision("99")')) === 'revision_not_found', 'unknown id did not reject revision_not_found');
	check((await codeOf(page, 'acceptRevision(undefined)')) === 'bad_argument', 'missing id did not reject bad_argument');
	await run('acceptAll()');
	check((await ids()) === '', 'acceptAll() left revisions');
	check((await codeOf(page, 'rejectAll()')) === 'no_revisions', 'rejectAll() with nothing to resolve did not reject no_revisions');
	await undo();
	check((await ids()) === '3,4', `one Ctrl+Z did not undo acceptAll(): ${await ids()}`);

	// 7. Every kind through the host API on the generated fixture; the saved file stays valid.
	await load(page, './fixtures/kinds.docx', 'kinds.docx', true);
	await engage();
	check((await ids()) === '1,2,3,6,7,8', `kinds fixture revisions: ${await ids()}`);
	const kinds = await revs();
	check(kinds.find((r) => r.id === '7').paragraphMark === true && kinds.find((r) => r.id === '6').kind === 'formatChange', 'paragraph mark / formatting rows are missing');
	check(new Set(kinds.map((r) => r.author)).size === 3 && new Set(kinds.map((r) => r.color)).size === 3, 'three authors do not get three colours');
	for (const call of ['rejectRevision("6")', 'rejectRevision("7")', 'acceptRevision("8")']) await run(call);
	xml = await docXml();
	check(!/<w:b\/>/.test(xml) && !/rPrChange|pPrChange/.test(xml), 'rejecting a formatting change did not restore the previous formatting');
	check(/Split one/.test(xml) && /Split two/.test(xml) && !/w:id="7"/.test(xml), 'rejecting the inserted paragraph mark lost text or left the mark');
	check(/w:id="1"/.test(xml) && /w:id="2"/.test(xml) && /w:id="3"/.test(xml), 'resolving other kinds touched untouched revisions');
	const ids2 = [...xml.matchAll(/<w:(?:ins|del)\b[^>]*w:id="(\d+)"/g)].map((m) => m[1]);
	check(new Set(ids2).size === ids2.length, 'duplicate revision ids after resolving');

	// 8. Read-only view mode: navigation and the count, no Accept / Reject, and the API refuses with a code.
	const ro = await openPage(context, '?readonly=1');
	await load(ro, './fixtures/two.docx', 'two.docx', false);
	await ro.waitForTimeout(800);
	await tab(ro, 'Review');
	check((await ids(ro)) === '1,2,3,4', 'getRevisions() is empty in a read-only viewer');
	check(await ro.locator('button.rb[aria-label="Go to the next change"]').count() === 1, 'read-only Review tab has no Next');
	check(await ro.locator('button.rb[aria-label="Go to the previous change"]').count() === 1, 'read-only Review tab has no Previous');
	for (const id of ['review.accept', 'review.reject', 'review.accept-all', 'review.reject-all', 'accept-options', 'reject-options']) {
		check(await ro.locator(`button.rb[data-testid="ribbon-command-${id}"]`).count() === 0, `read-only Review tab offers ${id}`);
	}
	await ro.waitForFunction(() => /4 changes/.test(document.querySelector('button.rb[aria-label$="Show the Reviewing Pane"]')?.getAttribute('aria-label') || ''), null, { timeout: 20_000 });
	for (const call of ['acceptRevision("1")', 'rejectRevision("1")', 'acceptAll()', 'rejectAll()']) {
		check((await codeOf(ro, call)) === 'read_only', `${call} in a read-only viewer did not reject read_only`);
	}
	check((await ids(ro)) === '1,2,3,4', 'a refused call changed the read-only document');
} finally {
	await browser.close();
	server.close();
}

if (failures.length) {
	console.error('FAIL docx track changes:\n  ' + failures.join('\n  '));
	process.exit(1);
}
console.log('ok docx track changes: model, next/prev select, accept/reject this and all, undo, host API, view mode');
