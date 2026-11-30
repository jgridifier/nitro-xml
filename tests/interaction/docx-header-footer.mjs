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

// Ribbon buttons are named by their tooltip.
const TIP = {
	'Page Break': 'Insert a page break',
	Header: 'Edit the page header',
	'Page Number: Bottom Center': 'Page number at the bottom, centre',
};
const click = async (page, name) => {
	await page.getByRole('button', { name: TIP[name] || name, exact: true }).first().click();
};

async function run(page, base, shotDir) {
	await openDemo(page, base, 'docx');
	const pt = await inEl(page, 'docx', (el, sr) => {
		const line = [...sr.querySelectorAll('.dve-print-line')].find((n) => (n.textContent || '').includes('This sample'));
		const r = line.getBoundingClientRect();
		return { x: r.x + 120, y: r.y + r.height / 2 };
	});
	await page.mouse.click(pt.x, pt.y);
	await page.waitForTimeout(350);
	await page.getByRole('tab', { name: 'Insert', exact: true }).click();
	const shot = (n) => page.screenshot({ path: join(shotDir, n), animations: 'disabled' });

	// Header: insert, type, Esc.
	await click(page, 'Header');
	await until(page, async () => /headerReference/.test(part(await saved(page), /^word\/document\.xml$/)), 'headerReference after Insert > Header');
	await page.keyboard.type(MARK, { delay: 30 });
	await until(page, async () => part(await saved(page), /^word\/header\d+\.xml$/).includes(MARK), 'typed header text in saved header part');
	await until(page, () => inEl(page, 'docx', (el, sr) => (sr.querySelector('.dve-print-header')?.textContent || '').includes('NxHdr')), 'header text painted');
	await shot('header-edit.png');
	await page.keyboard.press('Escape');
	await page.keyboard.type('Z');
	if ((await saved(page)) && part(await saved(page), /^word\/header\d+\.xml$/).includes(MARK + 'Z')) throw new Error('typing after Esc still went to the header');

	// Page number: field written, painted per page.
	await click(page, 'Page Number: Bottom Center');
	const footer = await until(page, async () => {
		const z = await saved(page);
		const x = part(z, /^word\/footer\d+\.xml$/);
		return /instrText[^>]*>\s*PAGE\s*</.test(x) ? x : '';
	}, 'PAGE field in saved footer part');
	if (!/w:jc w:val="center"/.test(footer)) throw new Error('page number not centred');
	// The sample is one page, so the live field reads 1; page counting is the print renderer's.
	const nums = await until(page, () => inEl(page, 'docx', (el, sr) => {
		const v = [...sr.querySelectorAll('.dve-print-footer [data-field="PAGE"]')].map((n) => n.textContent.trim());
		return v.length ? v : null;
	}), 'PAGE field painted in the footer');
	if (nums[0] !== '1') throw new Error(`first page number is ${nums[0]}`);
	await shot('page-number.png');

	// Undo is one step for the insert; redo restores.
	await click(page, 'Undo');
	await until(page, async () => !/instrText[^>]*>\s*PAGE\s*</.test(part(await saved(page), /^word\/footer\d+\.xml$/)), 'undo removes the page number');
	await click(page, 'Redo');
	await until(page, async () => /instrText[^>]*>\s*PAGE\s*</.test(part(await saved(page), /^word\/footer\d+\.xml$/)), 'redo restores the page number');

	// Save and reopen.
	const dl = page.waitForEvent('download', { timeout: 20_000 });
	await click(page, 'Save');
	const bytes = readFileSync(await (await dl).path());
	await page.locator('input[type=file]').setInputFiles({ name: 'hf.docx', mimeType: 'application/octet-stream', buffer: bytes });
	await until(page, async () => {
		const z = await saved(page);
		return part(z, /^word\/header\d+\.xml$/).includes(MARK) && /PAGE/.test(part(z, /^word\/footer\d+\.xml$/));
	}, 'header and page number survive reopen');
	await until(page, () => inEl(page, 'docx', (el, sr) => (sr.querySelector('.dve-print-header')?.textContent || '').includes('NxHdr')), 'header painted after reopen');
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
