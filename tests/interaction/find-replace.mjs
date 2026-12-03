// SPDX-License-Identifier: MIT
// Catches: Word replace-all failing to preserve styled body/table text, save, or one-step undo.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { mkdirSync, readFileSync } from 'node:fs';
import { zipEntries } from './lib.mjs';
import { startServer } from './server.mjs';
const require = createRequire(new URL('../../parity/visual/package.json', import.meta.url));
const { chromium } = require('playwright');
const server = await startServer(4568);
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH });
try {
 const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
 await page.goto(`${process.env.DEMO_URL || server.url}/docx-full.html`);
 page.on('pageerror', e => console.error('pageerror', e.message));
 const el = page.locator('nitro-docx');
 await el.locator('.dve-print-page').waitFor();
 const save = async () => Buffer.from(await el.evaluate(async e => Array.from(await e.save())));
 const xml = bytes => zipEntries(bytes)['word/document.xml']().toString();
 const before = xml(await save());
 await el.locator('.dom').click({ position: { x: 300, y: 200 } });
 await page.keyboard.press('Control+h');
 await el.getByRole('textbox', { name: 'Replace with', exact: true }).fill('Q4');
 await el.getByRole('searchbox', { name: 'Find', exact: true }).fill('Q3');
 await el.getByRole('button', { name: 'Replace all', exact: true }).click();
 await el.getByText('Replaced 2', { exact: true }).waitFor({ timeout: 10000 }).catch(async e => { console.error(await el.locator('.f').innerText()); throw e; });
 await page.locator('.ox[data-dirty]').waitFor();
 const changed = await save();
 assert.equal(xml(changed).includes('Q3'), false);
 assert.equal((xml(changed).match(/Q4/g) || []).length, 2);
 const shots = process.env.REPLACE_SHOTS || fileURLToPath(new URL('./out', import.meta.url));
 mkdirSync(shots, { recursive: true });
 for (const [width, height] of [[1280, 800], [1440, 900]]) {
  await page.setViewportSize({ width, height });
  await page.screenshot({ path: `${shots}/docx-${width}x${height}.png` });
 }
 await page.keyboard.press('Control+z');
 await page.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.querySelector('.dom').textContent.includes('Q3'));
 assert.equal(xml(await save()), before);
 await page.waitForFunction(() => !document.querySelector('.ox')?.hasAttribute('data-dirty'));
 // Reopen through the demo's public element API, then inspect both rendered text and saved XML.
 await page.locator('input[type=file]').setInputFiles({ name: 'replaced.docx', mimeType: 'application/octet-stream', buffer: changed });
 await page.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.querySelector('.dom').textContent.includes('Q4'));
 await el.locator('.dve-print-page').waitFor();
 assert.equal(xml(await save()).includes('Q3'), false);
 await el.locator('.dom').click({ position: { x: 300, y: 200 } });
 await page.keyboard.press('Control+h');
 await el.getByRole('searchbox', { name: 'Find', exact: true }).fill('Q4');
 await el.locator('.fs').filter({ hasText: 'of 2' }).waitFor();
 await el.getByRole('textbox', { name: 'Replace with', exact: true }).fill('');
 await el.getByRole('button', { name: 'Find next', exact: true }).click();
 await el.locator('.fs').filter({ hasText: '2 of 2' }).waitFor();
 await el.locator('.nx-replace').getByRole('button', { name: 'Replace', exact: true }).click();
 await el.getByText('Replaced 1', { exact: true }).waitFor();
 const single = xml(await save());
 assert.equal((single.match(/Q4/g) || []).length, 1);
 assert.match(single, /Q4 summary/);
 console.log('PASS Word replace-all, single Ctrl+Z, save/reopen, selected table match and empty replacement');
 await page.close();
 for (const format of ['xlsx', 'pptx']) {
  // Fresh page per format: the previous document's worker must not be able to affect this one.
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  page.on('pageerror', e => console.error('pageerror', e.message));
  await page.goto(`${process.env.DEMO_URL || server.url}/${format}-full.html`);
  const app = page.locator(`nitro-${format}:not([inert])`);
  const replaceButton = page.getByTestId('ribbon-command-replace');
  await replaceButton.waitFor();
  // The demo's built-in sample must be open before the file input handler is armed.
  await page.waitForFunction(tag => document.querySelector(`${tag}:not([inert])`)?.document, `nitro-${format}`);
  const fixture = readFileSync(new URL(`../../fixtures/generated/find-replace/replace.${format}`, import.meta.url));
  await page.locator('input[type=file]').setInputFiles({ name: `replace.${format}`, mimeType: 'application/octet-stream', buffer: fixture });
  await app.locator('.dom').filter({ hasText: 'food FOO' }).waitFor();
  const saved = async () => Buffer.from(await app.evaluate(async e => Array.from(await e.save())));
  const part = format === 'xlsx' ? 'xl/worksheets/sheet1.xml' : 'ppt/slides/slide1.xml';
  // Edited xlsx strings are saved to the shared string table (old entries stay, unreferenced); inline the
  // strings the sheet actually references so counts reflect cell text.
  const contents = bytes => {
   const xml = zipEntries(bytes)[part]().toString();
   if (format !== 'xlsx') return xml;
   const sst = [...zipEntries(bytes)['xl/sharedStrings.xml']().toString().matchAll(/<si[^>]*>(.*?)<\/si>/gs)].map(m => m[1].replace(/<[^>]+>/g, ''));
   return xml.replace(/<c([^>]*?) t="s"([^>]*)><v>(\d+)<\/v>/g, (_, pre, post, i) => `<c${pre} t="inlineStr"${post}><is><t>${sst[i]}</t></is>`);
  };
  const original = contents(await saved());
  await replaceButton.click();
  await app.getByRole('searchbox', { name: 'Find', exact: true }).fill('foo');
  await app.getByLabel('Match case', { exact: true }).check();
  await app.getByLabel('Whole word', { exact: true }).check();
  const count = format === 'xlsx' ? 3 : 2;
  await app.locator('.fs').filter({ hasText: `of ${count}` }).waitFor();
  await app.getByRole('textbox', { name: 'Replace with', exact: true }).fill('=literal');
  await app.getByRole('button', { name: 'Replace all', exact: true }).click();
  await app.getByText(`Replaced ${count}`, { exact: true }).waitFor();
  const changed = await saved();
  const edited = contents(changed);
  assert.equal((edited.match(/=literal/g) || []).length, count);
  assert.match(edited, /food FOO/);
  if (format === 'xlsx') assert.match(edited, /<f>(?:&quot;|")foo(?:&quot;|")<\/f>/);
  for (const [width, height] of [[1280, 800], [1440, 900]]) {
   await page.setViewportSize({ width, height });
   await page.screenshot({ path: `${shots}/${format}-${width}x${height}.png` });
  }
  await page.keyboard.press('Control+z');
  await app.evaluate(async e => { await e.shellAction('ui'); });
  assert.equal(contents(await saved()), original);
  await page.waitForFunction(() => !document.querySelector('.ox')?.hasAttribute('data-dirty'));
  await page.locator('input[type=file]').setInputFiles({ name: `replaced.${format}`, mimeType: 'application/octet-stream', buffer: changed });
  await app.locator('.dom').filter({ hasText: '=literal' }).waitFor();
  await replaceButton.click();
  await app.getByRole('searchbox', { name: 'Find', exact: true }).fill('=literal');
  await app.locator('.fs').filter({ hasText: `of ${count}` }).waitFor();
  assert.equal(contents(await saved()), edited);
  await app.getByRole('textbox', { name: 'Replace with', exact: true }).fill('');
  await app.getByRole('button', { name: 'Find next', exact: true }).click();
  await app.locator('.fs').filter({ hasText: `2 of ${count}` }).waitFor();
  await app.locator('.nx-replace').getByRole('button', { name: 'Replace', exact: true }).click();
  await app.getByText('Replaced 1', { exact: true }).waitFor();
  assert.equal((contents(await saved()).match(/=literal/g) || []).length, count - 1);
  await page.close();
  console.log(`PASS ${format} options, replace-all, one-step undo, save/reopen and selected occurrence`);
 }
} finally { await browser.close(); server.close(); }
