// SPDX-License-Identifier: MIT
/**
 * Hostile files in Chromium (docs/security/hostile-files.md). Files are built here in memory and served by a
 * route; a zip bomb is only ever a ~100 KB download and is never inflated by this script or by the viewer.
 * State waits only (pollUntil): no async waitForFunction.
 * Run: node tests/interaction/hostile-files.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 */
import { deflateRawSync, crc32 } from 'node:zlib';
import { join, dirname } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from './server.mjs';
import { pollUntil } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));

function zip(entries) {
	const out = [];
	const cd = [];
	let off = 0;
	for (const [name, data, stream] of entries) {
		const raw = Buffer.from(name);
		const packed = stream ?? deflateRawSync(data);
		const h = Buffer.alloc(30);
		h.writeUInt32LE(0x04034b50, 0); h.writeUInt16LE(20, 4); h.writeUInt16LE(8, 8);
		h.writeUInt32LE(crc32(data), 14); h.writeUInt32LE(packed.length, 18); h.writeUInt32LE(data.length, 22); h.writeUInt16LE(raw.length, 26);
		out.push(h, raw, packed);
		const c = Buffer.alloc(46);
		c.writeUInt32LE(0x02014b50, 0); c.writeUInt16LE(20, 4); c.writeUInt16LE(20, 6); c.writeUInt16LE(8, 10);
		c.writeUInt32LE(crc32(data), 16); c.writeUInt32LE(packed.length, 20); c.writeUInt32LE(data.length, 24); c.writeUInt16LE(raw.length, 28); c.writeUInt32LE(off, 42);
		cd.push(c, raw);
		off += 30 + raw.length + packed.length;
	}
	const cdBuf = Buffer.concat(cd);
	const e = Buffer.alloc(22);
	e.writeUInt32LE(0x06054b50, 0); e.writeUInt16LE(entries.length, 8); e.writeUInt16LE(entries.length, 10); e.writeUInt32LE(cdBuf.length, 12); e.writeUInt32LE(off, 16);
	return Buffer.concat([...out, cdBuf, e]);
}

const NS = 'xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"';
const xlsx = (sheet, extra = []) =>
	zip([
		['[Content_Types].xml', Buffer.from('<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>')],
		['_rels/.rels', Buffer.from('<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>')],
		['xl/workbook.xml', Buffer.from(`<?xml version="1.0"?><workbook ${NS} xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>`)],
		['xl/_rels/workbook.xml.rels', Buffer.from('<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>')],
		['xl/worksheets/sheet1.xml', Buffer.from(sheet)],
		...extra,
	]);

const SMALL = `<?xml version="1.0"?><worksheet ${NS}><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>hello</t></is></c></row></sheetData></worksheet>`;
// 100 MiB of spaces deflates to about 100 KB: ratio far over the 1000x guard.
const BOMB = (() => {
	const sheet = Buffer.alloc(100 << 20, 0x20);
	return xlsx('', []).length && zip([
		['[Content_Types].xml', Buffer.from('<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>')],
		['xl/worksheets/sheet1.xml', sheet],
	]);
})();
const DIM = xlsx(`<?xml version="1.0"?><worksheet ${NS}><dimension ref="A1:XFD1048576"/><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>dimension ok</t></is></c></row><row r="1048576"><c r="XFD1048576"><v>1</v></c></row></sheetData></worksheet>`);

const CF = xlsx(
	`<?xml version="1.0"?><worksheet ${NS}><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>` +
		Array.from({ length: 300 }, (_, i) => `<conditionalFormatting sqref="A${i + 1}"><cfRule type="cellIs" priority="${i + 1}" operator="greaterThan"><formula>1</formula></cfRule></conditionalFormatting>`).join('') +
		'</worksheet>',
);

const PAGE = `<!doctype html><meta charset="utf-8"><body style="margin:0">
<nitro-xlsx style="height:480px"></nitro-xlsx>
<script type="module">
import { initCore, defineNitroXlsx } from './nitro-xml/loader/index.js';
await initCore({ fontSource: false });
defineNitroXlsx();
const el = document.querySelector('nitro-xlsx');
window.__beats = 0;
const beat = () => { window.__beats++; requestAnimationFrame(beat); };
requestAnimationFrame(beat);
window.__errors = [];
el.addEventListener('nitro-error', (e) => window.__errors.push(e.detail));
window.__load = async (url, limits) => {
  if (limits) el.limits = limits;
  const buf = await (await fetch(url)).arrayBuffer();
  return el.loadBuffer(buf, 'x.xlsx').then(() => 'ok', (e) => 'rejected:' + (e && e.code));
};
window.__ready = true;
</script>`;

const FILES = { '/demo/bomb.xlsx': BOMB, '/demo/dim.xlsx': DIM, '/demo/small.xlsx': xlsx(SMALL), '/demo/cf.xlsx': CF };

const CHECKS = [
	{
		id: 'hostile.zip-bomb-shows-limit-card-and-page-stays-live',
		// Catches: a 100 MiB-inflating zip hanging the worker or tab, or an error card with no limit detail.
		fn: async (page) => {
			const beats0 = await page.evaluate(() => window.__beats);
			const t0 = Date.now();
			await page.evaluate(() => { window.__done = window.__load('./bomb.xlsx'); });
			const card = await pollUntil(
				page,
				() => {
					const sr = document.querySelector('nitro-xlsx').shadowRoot;
					const code = sr && sr.querySelector('[data-nx-code]');
					return code ? { code: code.textContent, text: sr.querySelector('.cd').textContent, beats: window.__beats } : null;
				},
				null,
				(v) => !!v,
				{ timeout: 10_000, label: 'limit error card' },
			);
			if (card.code !== 'compression_ratio') return `error code ${card.code}, want compression_ratio`;
			if (!/xl\/worksheets\/sheet1\.xml/.test(card.text) || !/limit 1,?000/.test(card.text)) return `card does not name the part and limit: ${card.text}`;
			if (Date.now() - t0 > 10_000) return `card took ${Date.now() - t0} ms`;
			if (card.beats <= beats0) return `page stopped ticking (rAF beats ${beats0} -> ${card.beats})`;
			const errs = await page.evaluate(() => window.__errors);
			if (!errs.some((e) => e.code === 'over_limit')) return `no nitro-error over_limit: ${JSON.stringify(errs)}`;
			return null;
		},
	},
	{
		id: 'hostile.host-limits-option-refuses-with-named-code',
		// Catches: el.limits never reaching the worker, or an unnamed refusal.
		fn: async (page) => {
			const r = await page.evaluate(() => window.__load('./small.xlsx', { maxParts: 2 }));
			if (r !== 'rejected:too_many_parts') return `got ${r}, want rejected:too_many_parts`;
			return null;
		},
	},
	{
		id: 'hostile.truncation-is-visible-with-limit-fields',
		// Catches: a structural limit that truncates the open but shows the user nothing, or a notice without part/limit/actual.
		fn: async (page) => {
			const r = await page.evaluate(() => window.__load('./cf.xlsx', { maxCfBlocks: 100 }));
			if (r !== 'ok') return `open ${r}`;
			const notice = await pollUntil(
				page,
				() => {
					const find = (root) => {
						const hit = root.querySelector('[data-limit-code]');
						if (hit) return hit;
						for (const e of root.querySelectorAll('*')) if (e.shadowRoot) { const h = find(e.shadowRoot); if (h) return h; }
						return null;
					};
					const hit = find(document.querySelector('nitro-xlsx').shadowRoot);
					return hit ? { text: hit.textContent, shown: hit.getBoundingClientRect().height > 0 } : null;
				},
				null,
				(v) => !!v,
				{ timeout: 15_000, label: 'limit notice' },
			);
			if (!notice.shown) return 'notice is in the DOM but not visible';
			if (!/only the first 100/.test(notice.text) || !/300/.test(notice.text)) return `notice lacks limit/actual: ${notice.text}`;
			return null;
		},
	},
	{
		id: 'hostile.max-used-range-opens-bounded',
		// Catches: <dimension ref="A1:XFD1048576"/> reserving 17 GB and aborting the worker.
		fn: async (page) => {
			const r = await page.evaluate(() => window.__load('./dim.xlsx'));
			if (r !== 'ok') return `open ${r}`;
			await pollUntil(
				page,
				() => !!document.querySelector('nitro-xlsx').shadowRoot.querySelector('.xg-c'),
				null,
				(v) => v,
				{ timeout: 15_000, label: 'grid painted' },
			);
			return null;
		},
	},
];

export async function runHostileFilesChecks(browserNames) {
	const pw = await import(pathToFileURL(join(HERE, '../../parity/visual/node_modules/playwright/index.mjs')).href);
	const server = await startServer();
	const rows = [];
	try {
		for (const name of browserNames) {
			const browser = await pw[name].launch(process.env.CHROME_PATH ? { executablePath: process.env.CHROME_PATH } : {});
			try {
				for (const c of CHECKS) {
					const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
					const page = await context.newPage();
					await page.route('**/hostile.html', (r) => r.fulfill({ contentType: 'text/html', body: PAGE }));
					for (const [path, body] of Object.entries(FILES)) await page.route(`**${path}`, (r) => r.fulfill({ contentType: 'application/octet-stream', body }));
					let msg;
					try {
						await page.goto(`${server.url}/hostile.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
						await pollUntil(page, () => window.__ready === true, null, (v) => v, { timeout: 30_000, label: 'page ready' });
						msg = await c.fn(page);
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
	const summary = `hostile files: ${rows.length - bad.length}/${rows.length} ok` + bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
	return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
	const res = await runHostileFilesChecks((process.env.SELECTION_BROWSERS || 'chromium').split(','));
	console.log(res.summary);
	process.exit(res.ok ? 0 : 1);
}
