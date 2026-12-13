// SPDX-License-Identifier: MIT
// Catches: successive line-end insertions painting overlapping spans (#1045).
import { createServer } from 'node:http';
import { cpSync, createReadStream, mkdirSync, rmSync, statSync } from 'node:fs';
import { dirname, extname, join, normalize } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/docx-line-overpaint-site');
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.wasm': 'application/wasm' };

rmSync(SITE, { recursive: true, force: true });
mkdirSync(SITE, { recursive: true });
cpSync(join(ROOT, 'demo'), SITE, { recursive: true });
rmSync(join(SITE, 'nitro-xml'), { recursive: true, force: true });
cpSync(join(ROOT, 'packages/nitro-xml/loader'), join(SITE, 'nitro-xml/loader'), { recursive: true, filter: (s) => !s.split(/[/\\]/).includes('test') });
cpSync(join(ROOT, 'packages/nitro-xml/pkg'), join(SITE, 'nitro-xml/pkg'), { recursive: true });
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
await new Promise((r) => server.listen(Number(process.env.NITRO_TEST_PORT || 4603), '127.0.0.1', r));
const base = `http://127.0.0.1:${server.address().port}/demo`;

const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch();
try {
 const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
 await page.goto(`${base}/docx-full.html`);
 await page.waitForFunction(() => document.querySelector('nitro-docx')?.shadowRoot?.querySelector('.dve-print-line'));
 const point = await page.evaluate(() => {
  const line = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')].find(l => l.textContent.startsWith('This sample document'));
  const r = line.getBoundingClientRect();
  return { x: r.right - 2, y: r.y + r.height / 2 };
 });
 await page.mouse.click(point.x, point.y);
 const waitText = async text => page.waitForFunction(text => [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')].some(l => l.textContent.includes(text)), text);
 await page.keyboard.type(' QQ1');
 await waitText('QQ1');
 await page.keyboard.press('End');
 await page.keyboard.type(' QQ2');
 await waitText('QQ2');
 const bytes = Buffer.from(await page.evaluate(async () => Array.from(await document.querySelector('nitro-docx').save())));
 const xml = zipEntries(bytes)['word/document.xml']().toString('utf8');
 const text = xml.replace(/<[^>]*>/g, '');
 if (!text.includes('Rust and QQ1 QQ2 WebAssembly')) throw new Error(`saved text is wrong: ${text}`);
 const spans = await page.evaluate(() => {
  const line = [...document.querySelector('nitro-docx').shadowRoot.querySelectorAll('.dve-print-line')].find(l => l.textContent.includes('QQ1'));
  return [...line.querySelectorAll('span')].map(s => { const r = s.getBoundingClientRect(); return { text: s.textContent, x: r.x, w: r.width }; });
 });
 for (let i = 1; i < spans.length; i++) {
  const a = spans[i-1], b = spans[i];
  if (b.x < a.x + a.w - 0.5) throw new Error(`overlapping spans: ${JSON.stringify([a,b])}`);
 }
 console.log('PASS: line-end typing has non-overlapping spans and correct saved text');
} finally {
 await browser.close();
 await new Promise(r => server.close(r));
}
