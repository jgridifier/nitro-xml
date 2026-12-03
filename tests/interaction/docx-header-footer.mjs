// SPDX-License-Identifier: MIT
/**
 * Word Insert > Header & Footer on the built docx-full demo (#579): insert a header, type into it,
 * leave with Esc, insert a footer page number, undo and redo, save, reopen.
 *
 * Catches: a header or page number that paints but is not written to the saved package (no
 * header/footer part, no PAGE field), a page number frozen at "1", and undo that needs more
 * than one step. Rides scripts/ci/selection_parity.sh with demo-edit.mjs.
 */
import { cpSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { createServer } from 'node:http';
import { createReadStream } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { inEl, openDemo, zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const MARK = 'NxHdr';
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png' };

function assemble(dir) {
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(dir, { recursive: true });
	cpSync(join(ROOT, 'demo'), dir, { recursive: true });
	rmSync(join(dir, 'nitro-xml'), { recursive: true, force: true });
	cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(dir, 'nitro-xml/loader'), {
		recursive: true,
		filter: (src) => !src.split(/[/\\]/).includes('test'),
	});
	if (!statSync(join(ROOT, 'packages/nitro-xml/pkg/nitro_xml_wasm_bg.wasm'), { throwIfNoEntry: false })) {
		throw new Error('docx-header-footer: missing wasm pkg; run scripts/build-wasm.sh');
	}
	cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(dir, 'nitro-xml/pkg'), { recursive: true });
}

function serve(dir) {
	return new Promise((resolve) => {
		const s = createServer((req, rsp) => {
			const rel = decodeURIComponent(new URL(req.url, 'http://x').pathname).replace(/^\/demo\/?/, '');
			const f = normalize(join(dir, rel));
			try {
				if (!f.startsWith(dir) || !statSync(f).isFile()) throw new Error('404');
				rsp.writeHead(200, { 'content-type': MIME[extname(f)] || 'application/octet-stream', 'cache-control': 'no-store' });
				createReadStream(f).pipe(rsp);
			} catch {
				rsp.writeHead(404).end('not found');
			}
		});
		s.listen(0, '127.0.0.1', () => resolve({ url: `http://127.0.0.1:${s.address().port}/demo`, close: () => s.close() }));
	});
}

const saved = async (page) => zipEntries(Buffer.from(await inEl(page, 'docx', async (el) => Array.from(await el.save()))));
const part = (z, re) => Object.entries(z).filter(([n]) => re.test(n)).map(([, g]) => g().toString('utf8')).join('\n');

async function until(page, fn, label) {
	const end = Date.now() + 12_000;
	let last = null;
	while (Date.now() < end) {
		try {
			const v = await fn();
			if (v) return v;
		} catch (e) {
			last = e; // the element is briefly disposed while a reopened file loads; the timeout reports it
		}
		await page.waitForTimeout(200);
	}
	throw new Error(`timeout: ${label}${last ? ` (${String(last.message || last).split('\n')[0]})` : ''}`);
}

// Ribbon buttons are named by their tooltip or data-testid.
const TIP = {
	'Page Break': 'Insert a page break',
	Header: 'Edit the page header',
	Footer: 'Edit the page footer',
	'Page Number': 'Insert page number',
	Bold: 'Bold (Ctrl+B)',
	Center: 'Center',
	Undo: 'Undo (Ctrl+Z)',
	Redo: 'Redo (Ctrl+Y)',
	Save: 'Save (Ctrl+S): download the edited file',
};
const click = async (page, name) => {
	await page.getByRole('button', { name: TIP[name] || name, exact: true }).first().click();
};

async function run(page, base, shotDir) {
	await openDemo(page, base, 'docx');
	// Font and Paragraph ribbon groups must stay <= 2 rows.
	const rowCounts = await page.evaluate(() => {
		const groups = ['Font', 'Paragraph'];
		return groups.map((g) => {
			const el = document.querySelector(`.rg[aria-label="${g}"]`);
			return el ? el.querySelectorAll('.r1').length : 0;
		});
	});
	if (rowCounts.some((n) => n === 0 || n > 2)) throw new Error(`unexpected Font/Paragraph rows: ${rowCounts}`);

	const pt = await inEl(page, 'docx', (el, sr) => {
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes('This sample'));
		const r = line.getBoundingClientRect();
		return { x: r.x + 120, y: r.y + r.height / 2 };
	});
	await page.mouse.click(pt.x, pt.y);
	await page.waitForTimeout(350);
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	const shot = (n) => page.screenshot({ path: join(shotDir, n), animations: 'disabled' });

	// 1. Insert > Header: label appears, body caret hides into header, type, format (Bold + Center), Esc leaves.
	await click(page, 'Header');
	await until(page, async () => /headerReference/.test(part(await saved(page), /^word\/document\.xml$/)), 'headerReference after Insert > Header');
	await until(page, () => inEl(page, 'docx', (el, sr) => (sr.querySelector('.dve-print-story-label')?.textContent || '').trim() === 'Header'), 'visible Header label');
	await page.keyboard.type(MARK, { delay: 30 });
	await until(page, async () => part(await saved(page), /^word\/header\d+\.xml$/).includes(MARK), 'typed header text in saved header part');
	await until(page, () => inEl(page, 'docx', (el, sr) => (sr.querySelector('.dve-print-header')?.textContent || '').includes(MARK)), 'header text painted');

	// Typography in the header uses the same font and paragraph commands as the body.
	await page.getByRole('tab', { name: 'Home', exact: true }).click();
	await click(page, 'Bold');
	await click(page, 'Center');
	await until(page, () => inEl(page, 'docx', (el, sr) => {
		const p = sr.querySelector('.dve-print-header p');
		const s = p?.querySelector('span:not([data-field])');
		return p && s && getComputedStyle(p).textAlign === 'center' && Number(getComputedStyle(s).fontWeight) >= 700;
	}), 'header bold and centered');
	await shot('header-edit.png');

	await page.keyboard.press('Escape');
	await until(page, () => inEl(page, 'docx', (el, sr) => !sr.querySelector('.dve-print-story-label')), 'Header label cleared after Esc');
	await page.keyboard.type('Z');
	if (part(await saved(page), /^word\/header\d+\.xml$/).includes(MARK + 'Z')) throw new Error('typing after Esc still went to the header');

	// 2. Double-clicking bottom margin enters Footer edit; double-clicking body leaves.
	const margins = await inEl(page, 'docx', (el, sr) => {
		const p = sr.querySelector('.dve-print-page').getBoundingClientRect();
		const c = sr.querySelector('.dve-print-column').getBoundingClientRect();
		return {
			top: { x: p.left + p.width / 2, y: p.top + (c.top - p.top) / 2 },
			bottom: { x: p.left + p.width / 2, y: c.bottom + (p.bottom - c.bottom) / 2 },
		};
	});
	await page.mouse.dblclick(margins.bottom.x, margins.bottom.y);
	await until(page, () => inEl(page, 'docx', (el, sr) => (sr.querySelector('.dve-print-story-label')?.textContent || '').trim() === 'Footer'), 'visible Footer label on bottom-margin dblclick');
	await page.keyboard.type('FtrNote', { delay: 25 });
	await until(page, () => inEl(page, 'docx', (el, sr) => (sr.querySelector('.dve-print-footer')?.textContent || '').includes('FtrNote')), 'footer text painted');
	await page.mouse.dblclick(pt.x, pt.y);
	await until(page, () => inEl(page, 'docx', (el, sr) => !sr.querySelector('.dve-print-story-label')), 'Footer label cleared after body dblclick');

	// 3. Make a 3-page document, insert Page Number via dropdown, verify 1, 2, 3; undo & redo.
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	await click(page, 'Page Break');
	await until(page, () => inEl(page, 'docx', (el, sr) => sr.querySelectorAll('.dve-print-page').length >= 2), 'page 2 created');
	await click(page, 'Page Break');
	await until(page, () => inEl(page, 'docx', (el, sr) => sr.querySelectorAll('.dve-print-page').length >= 3), 'page 3 created');

	await click(page, 'Page Number');
	await page.locator('[data-testid="ribbon-command-insert.page-number.bottom-center"]').click();
	const footer = await until(page, async () => {
		const z = await saved(page);
		const x = part(z, /^word\/footer\d+\.xml$/);
		return /instrText[^>]*>\s*PAGE\s*</.test(x) ? x : '';
	}, 'PAGE field in saved footer part');
	if (!/w:jc w:val="center"/.test(footer)) throw new Error('page number not centred');
	const nums = await until(page, () => inEl(page, 'docx', (el, sr) => {
		const v = [...sr.querySelectorAll('.dve-print-footer [data-field="PAGE"]')].map((n) => n.textContent.trim());
		return v.length === 3 ? v : null;
	}), '3 PAGE fields painted across 3 pages');
	if (nums.join(',') !== '1,2,3') throw new Error(`expected 1,2,3 page numbers, got ${nums.join(',')}`);
	await shot('page-number.png');

	// Undo is one step for the page-number insert; redo restores 1,2,3.
	await click(page, 'Undo');
	await until(page, async () => !/instrText[^>]*>\s*PAGE\s*</.test(part(await saved(page), /^word\/footer\d+\.xml$/)), 'undo removes the page number');
	await click(page, 'Redo');
	await until(page, async () => /instrText[^>]*>\s*PAGE\s*</.test(part(await saved(page), /^word\/footer\d+\.xml$/)), 'redo restores the page number');

	// 4. Save and reopen: header, footer, and 1,2,3 page numbers survive; reopened file stays clean and editable.
	const dl = page.waitForEvent('download', { timeout: 20_000 });
	await click(page, 'Save');
	const bytes = readFileSync(await (await dl).path());
	await page.locator('input[type=file]').setInputFiles({ name: 'hf.docx', mimeType: 'application/octet-stream', buffer: bytes });
	await until(page, async () => {
		const z = await saved(page);
		return part(z, /^word\/header\d+\.xml$/).includes(MARK) && /PAGE/.test(part(z, /^word\/footer\d+\.xml$/));
	}, 'header and page number survive reopen');
	const reNums = await until(page, () => inEl(page, 'docx', (el, sr) => {
		const hdr = (sr.querySelector('.dve-print-header')?.textContent || '').includes(MARK);
		const v = [...sr.querySelectorAll('.dve-print-footer [data-field="PAGE"]')].map((n) => n.textContent.trim());
		return hdr && v.length === 3 ? v : null;
	}), 'header and 3 page numbers painted after reopen');
	if (reNums.join(',') !== '1,2,3') throw new Error(`reopened page numbers ${reNums.join(',')}`);

	// Reopened file with existing headers stays clean until edited, and top-margin dblclick edits the existing header.
	await page.waitForTimeout(500);
	const cleanAfterOpen = await page.evaluate(() => !/Unsaved changes/.test(document.body.innerText));
	if (!cleanAfterOpen) throw new Error('reopened file with headers marked dirty on open');
	await page.mouse.dblclick(margins.top.x, margins.top.y);
	await until(page, () => inEl(page, 'docx', (el, sr) => (sr.querySelector('.dve-print-story-label')?.textContent || '').trim() === 'Header'), 'existing header editable by top-margin dblclick');
	await shot('reopened.png');
}

const [VW, VH] = (process.env.HF_VIEWPORT || '1440x900').split('x').map(Number);
const names = (process.env.HF_BROWSERS || 'chromium').split(',').map((s) => s.trim()).filter(Boolean);
const shotDir = process.env.HF_SHOTS || join(HERE, 'out/docx-header-footer');
const site = join(HERE, 'out/pages-demo-hf');
assemble(site);
const server = await serve(site);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
let failed = false;
try {
	for (const name of names) {
		const browser = await pw[name].launch();
		const context = await browser.newContext({ viewport: { width: VW, height: VH }, acceptDownloads: true });
		const page = await context.newPage();
		page.on('dialog', (d) => d.accept());
		mkdirSync(join(shotDir, name), { recursive: true });
		try {
			await run(page, server.url, join(shotDir, name));
			console.log(`ok docx-header-footer@${name}`);
		} catch (e) {
			failed = true;
			console.log(`FAIL docx-header-footer@${name}: ${String(e.message || e).split('\n')[0]}`);
			await page.screenshot({ path: join(shotDir, name, 'fail.png') }).catch((err) => console.log(`no fail shot: ${err.message}`));
		}
		await browser.close();
	}
} finally {
	server.close();
}
process.exit(failed ? 1 : 0);
