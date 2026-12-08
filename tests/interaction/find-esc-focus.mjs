// SPDX-License-Identifier: MIT
// Catches #1046: Escape strands focus in search, and search swallows Save.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { chromium } from '../../parity/visual/node_modules/playwright/index.mjs';
import { openDemo, savedContains, zipEntries } from './lib.mjs';

const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_EXECUTABLE_PATH });
const base = process.env.BASE_URL || 'http://127.0.0.1:4604/_site/demo';
let failures = 0;
try {
  for (const fmt of ['docx', 'xlsx', 'pptx']) for (const key of ['f', 'h']) for (const action of ['escape', 'save']) {
    const page = await browser.newPage({ acceptDownloads: true });
    try {
      await openDemo(page, base, fmt);
      if (fmt === 'docx') {
        await page.locator('nitro-docx .dve-print-line').filter({ hasText: 'This sample document' }).first().click();
        await page.keyboard.type('ZX1046');
        await page.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.textContent.includes('ZX1046'));
        assert(await savedContains(page, fmt, 'ZX1046'));
      } else await page.locator(`nitro-${fmt}`).first().evaluate(el => el._v.focus());
      await page.keyboard.press(`Control+${key}`);
      const searchFocused = () => page.evaluate(() => {
        let a = document.activeElement;
        while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement;
        return a?.tagName === 'INPUT';
      });
      await page.waitForTimeout(200);
      assert(await searchFocused(), 'find input focused');
      if (action === 'save') {
        // Save must work without moving focus; native input undo must remain local.
        await page.keyboard.type('search1046');
        await page.keyboard.press('Control+z');
        assert.equal(await page.evaluate(() => {
          let a = document.activeElement;
          while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement;
          return a.value;
        }), '');
        await page.keyboard.press('Control+y');
        assert.equal(await page.locator('input:focus').inputValue(), 'search1046');
        if (fmt === 'docx') assert(await savedContains(page, fmt, 'ZX1046'), 'input undo must not undo document edits');
        const download = page.waitForEvent('download', { timeout: 6000 });
        await page.keyboard.press('Control+s');
        const file = await download;
        assert(Object.keys(zipEntries(readFileSync(await file.path()))).length > 0);
        assert(await searchFocused(), 'Save preserves input focus');
      }
      await page.keyboard.press('Escape');
      await page.waitForFunction(tag => {
        const el = document.querySelector(tag);
        let a = document.activeElement;
        while (a?.shadowRoot?.activeElement) a = a.shadowRoot.activeElement;
        return a === el._nxpTa || a === el._v;
      }, `nitro-${fmt}`, { timeout: 3000 });
      if (fmt === 'docx') {
        await page.keyboard.type('AFTER1046');
        await page.waitForFunction(() => document.querySelector('nitro-docx').shadowRoot.textContent.includes('ZX1046AFTER1046'));
        const download = page.waitForEvent('download', { timeout: 6000 });
        await page.keyboard.press('Control+s');
        const file = await download;
        const parts = zipEntries(readFileSync(await file.path()));
        assert(parts['word/document.xml']().toString().includes('ZX1046AFTER1046'), 'typing resumes at retained caret in downloaded document');
      }
      console.log(`PASS ${fmt} Ctrl+${key} ${action}: save, Escape, retained caret`);
    } catch (e) { failures++; console.error(`FAIL ${fmt} Ctrl+${key} ${action}: ${e.message}`); }
    finally { await page.close(); }
  }
} finally { await browser.close(); }
process.exitCode = failures ? 1 : 0;
