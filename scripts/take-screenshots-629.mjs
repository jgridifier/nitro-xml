// SPDX-License-Identifier: MIT
// Take the 5 required screenshots for issue #629 (column/row header resize).
// Usage: node scripts/take-screenshots-629.mjs
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '..');
const OUT = join(ROOT, 'docs/screenshots/xlsx-header-resize-629');

// Use the interaction test server (no build needed)
const { startServer } = await import(join(ROOT, 'tests/interaction/server.mjs').replaceAll('\\', '/'));
// Use playwright from an adjacent worktree that has it installed
const PW_PATH = '/workspace/nitro-xml-work/agy-541/parity/visual/node_modules/playwright/index.mjs';
const { default: pw } = await import(PW_PATH);

const server = await startServer();
const browser = await pw.chromium.launch();
const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
const page = await context.newPage();

page.on('pageerror', (e) => console.error('page error:', String(e).slice(0, 300)));

try {
  await page.goto(`${server.url}/xlsx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
  // Wait for grid to paint
  await page.waitForFunction(
    () => {
      const el = document.querySelector('nitro-xlsx');
      const sr = el && el.shadowRoot;
      return !!(sr && sr.querySelector('.xg-c'));
    },
    { timeout: 60_000 }
  );
  await page.waitForTimeout(500);

  // Helper: get header info from the shadow DOM
  const colHdr = async (col) =>
    page.evaluate((c) => {
      const el = document.querySelector('nitro-xlsx');
      const sr = el && el.shadowRoot;
      if (!sr) return null;
      const hbox = sr.querySelector('.xg-hbox-col');
      if (!hbox) return null;
      const hboxR = hbox.getBoundingClientRect();
      const hd = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].find((h) => +h.dataset.index === c);
      if (!hd) return null;
      const r = hd.getBoundingClientRect();
      return { rightX: r.right, centerY: (hboxR.top + hboxR.bottom) / 2, width: r.width };
    }, col);

  // Click a cell to open the editor chrome and settle the grid
  const hdr1 = await colHdr(1);
  if (hdr1) {
    await page.mouse.click(hdr1.rightX - 50, hdr1.centerY + 40);
    await page.waitForTimeout(400);
  }

  // 1. before-hover.png: grid at rest, no cursor change
  await page.screenshot({ path: join(OUT, 'before-hover.png') });
  console.log('✓ before-hover.png');

  // Move near the right border of column B → cursor changes
  const hB = await colHdr(1);
  if (!hB) throw new Error('column B header not found');
  await page.mouse.move(hB.rightX - 2, hB.centerY);
  await page.waitForTimeout(200);

  // 2. after-drag-tip.png: guide + size tip visible (taken mid-drag)
  await page.mouse.down();
  await page.mouse.move(hB.rightX + 30, hB.centerY, { steps: 3 });
  await page.waitForTimeout(100);
  await page.screenshot({ path: join(OUT, 'after-drag-tip.png') });
  console.log('✓ after-drag-tip.png');
  await page.mouse.move(hB.rightX + 58, hB.centerY, { steps: 3 });
  await page.mouse.up();
  await page.waitForTimeout(500);

  // 3. after-resized.png: column B wider after drag
  await page.screenshot({ path: join(OUT, 'after-resized.png') });
  console.log('✓ after-resized.png');

  // Double-click to AutoFit (reverts custom width)
  const hBnew = await colHdr(1);
  if (hBnew) {
    await page.mouse.move(hBnew.rightX - 2, hBnew.centerY);
    await page.waitForTimeout(100);
    await page.mouse.dblclick(hBnew.rightX - 2, hBnew.centerY);
    await page.waitForTimeout(500);
  }

  // 4. after-autofit.png: column B back to default width
  await page.screenshot({ path: join(OUT, 'after-autofit.png') });
  console.log('✓ after-autofit.png');

  // 5. after-dark.png: dark theme with a resized column
  await page.evaluate(() => {
    const el = document.querySelector('nitro-xlsx');
    if (el) el.theme = 'dark';
  });
  await page.waitForTimeout(300);
  // Resize column C a bit in dark mode
  const hC = await colHdr(2);
  if (hC) {
    await page.mouse.move(hC.rightX - 2, hC.centerY);
    await page.waitForTimeout(100);
    await page.mouse.down();
    await page.mouse.move(hC.rightX + 40, hC.centerY, { steps: 4 });
    await page.mouse.up();
    await page.waitForTimeout(500);
  }
  await page.screenshot({ path: join(OUT, 'after-dark.png') });
  console.log('✓ after-dark.png');

  console.log('\nAll screenshots saved to', OUT);
} finally {
  await browser.close();
  server.close();
}
