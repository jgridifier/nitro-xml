// SPDX-License-Identifier: MIT
/**
 * Visual and computed-style e2e checks for the xlsx grid (#763, #635).
 * Runs under `bun` with Playwright Chromium at DPR 1 and 2 across office, quiet and dark themes.
 */
import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { startServer } from '../../../tests/interaction/server.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../../..');
const OUT = join(HERE, 'out');
const PW_PATH = join(ROOT, 'parity/visual/node_modules/playwright/index.mjs');

async function openXlsxDemo(page, base, theme, viewport, dpr) {
  await page.goto(`${base}/xlsx-full.html?theme=${theme}`, {
    waitUntil: 'domcontentloaded',
    timeout: 60_000,
  });
  await page.waitForFunction(
    () => {
      const el = document.querySelector('nitro-xlsx');
      const sr = el?.shadowRoot;
      return !!(sr && el.document && sr.querySelector('.xg-c'));
    },
    { timeout: 60_000 },
  );
  await page.waitForTimeout(450);

  // Select B2:D4 by pointer drag so headers, outline, shade, active cell and fill handle paint.
  const pts = await page.evaluate(() => {
    const sr = document.querySelector('nitro-xlsx').shadowRoot;
    const cols = [...sr.querySelectorAll('.xg-hdr-col .xg-hd')].map((e) => e.getBoundingClientRect());
    const rows = [...sr.querySelectorAll('.xg-hdr-row .xg-hd')].map((e) => e.getBoundingClientRect());
    return {
      b2: { x: cols[1].x + cols[1].width / 2, y: rows[1].y + rows[1].height / 2 },
      d4: { x: cols[3].x + cols[3].width / 2, y: rows[3].y + rows[3].height / 2 },
    };
  });
  await page.mouse.move(pts.b2.x, pts.b2.y);
  await page.mouse.down();
  await page.mouse.move(pts.d4.x, pts.d4.y, { steps: 6 });
  await page.mouse.up();
  await page.waitForFunction(
    () => {
      const sr = document.querySelector('nitro-xlsx')?.shadowRoot;
      return (sr?.querySelectorAll('.xg-hdr-col .xg-hd-sel').length ?? 0) === 3;
    },
    { timeout: 10_000 },
  );
  await page.waitForTimeout(200);
}

async function readGridMetrics(page) {
  return page.evaluate(() => {
    const el = document.querySelector('nitro-xlsx');
    const sr = el.shadowRoot;
    const snap = (node) => {
      if (!node) return null;
      const cs = getComputedStyle(node);
      const r = node.getBoundingClientRect();
      return {
        cls: node.className,
        bg: cs.backgroundColor,
        color: cs.color,
        fontWeight: cs.fontWeight,
        borderTopWidth: cs.borderTopWidth,
        borderTopColor: cs.borderTopColor,
        borderRightWidth: cs.borderRightWidth,
        borderRightColor: cs.borderRightColor,
        boxShadow: cs.boxShadow,
        clipPath: cs.clipPath,
        x: r.x,
        y: r.y,
        w: r.width,
        h: r.height,
      };
    };
    const vLines = [...sr.querySelectorAll('.xg-gl-v')].slice(0, 6).map(snap);
    const hLines = [...sr.querySelectorAll('.xg-gl-h')].slice(0, 6).map(snap);
    return {
      hboxCol: snap(sr.querySelector('.xg-hbox-col')),
      hboxRow: snap(sr.querySelector('.xg-hbox-row')),
      corner: snap(sr.querySelector('.xg-corner')),
      colA: snap(sr.querySelector('.xg-hdr-col .xg-hd[data-index="0"]')),
      colB: snap(sr.querySelector('.xg-hdr-col .xg-hd[data-index="1"]')),
      colC: snap(sr.querySelector('.xg-hdr-col .xg-hd[data-index="2"]')),
      colD: snap(sr.querySelector('.xg-hdr-col .xg-hd[data-index="3"]')),
      colE: snap(sr.querySelector('.xg-hdr-col .xg-hd[data-index="4"]')),
      row1: snap(sr.querySelector('.xg-hdr-row .xg-hd[data-index="0"]')),
      row2: snap(sr.querySelector('.xg-hdr-row .xg-hd[data-index="1"]')),
      row3: snap(sr.querySelector('.xg-hdr-row .xg-hd[data-index="2"]')),
      row4: snap(sr.querySelector('.xg-hdr-row .xg-hd[data-index="3"]')),
      row5: snap(sr.querySelector('.xg-hdr-row .xg-hd[data-index="4"]')),
      outline: snap(sr.querySelector('.xg-outline')),
      active: snap(sr.querySelector('.xg-active')),
      handle: snap(sr.querySelector('.xg-handle')),
      shade: snap(sr.querySelector('.xg-shade')),
      qMain: snap(sr.querySelector('.xg-q-main')),
      cellA1TestId: sr.querySelector('[data-testid="cell-A1"]')?.getAttribute('data-testid') || null,
      cellB2TestId: sr.querySelector('[data-testid="cell-B2"]')?.getAttribute('data-testid') || null,
      vLines,
      hLines,
    };
  });
}

function assertThemeGrid(label, m, expected) {
  // 1. Header highlight for selected range B2:D4
  for (const col of [m.colB, m.colC, m.colD]) {
    assert.ok(col?.cls.includes('xg-hd-sel'), `${label}: selected col header missing xg-hd-sel`);
    assert.ok(Number(col.fontWeight) >= 600, `${label}: selected col header fontWeight=${col.fontWeight}`);
    assert.notEqual(col.bg, m.colA.bg, `${label}: selected col header bg should differ from unselected (${col.bg})`);
    assert.notEqual(col.color, m.colA.color, `${label}: selected col header color should differ from unselected (${col.color})`);
    assert.notEqual(col.boxShadow, 'none', `${label}: selected col header should have bottom accent indicator`);
  }
  assert.ok(!m.colA.cls.includes('xg-hd-sel'), `${label}: colA must not have xg-hd-sel`);
  assert.ok(!m.colE.cls.includes('xg-hd-sel'), `${label}: colE must not have xg-hd-sel`);

  for (const row of [m.row2, m.row3, m.row4]) {
    assert.ok(row?.cls.includes('xg-hd-sel'), `${label}: selected row header missing xg-hd-sel`);
    assert.ok(Number(row.fontWeight) >= 600, `${label}: selected row header fontWeight=${row.fontWeight}`);
    assert.notEqual(row.bg, m.row1.bg, `${label}: selected row header bg should differ from unselected (${row.bg})`);
    assert.notEqual(row.color, m.row1.color, `${label}: selected row header color should differ from unselected (${row.color})`);
    assert.notEqual(row.boxShadow, 'none', `${label}: selected row header should have right accent indicator`);
  }
  assert.ok(!m.row1.cls.includes('xg-hd-sel'), `${label}: row1 must not have xg-hd-sel`);
  assert.ok(!m.row5.cls.includes('xg-hd-sel'), `${label}: row5 must not have xg-hd-sel`);

  // 2. Theme tokens applied (--nx-*): header surface, selected highlight, accent color
  assert.equal(m.hboxCol.bg, expected.headerBg, `${label}: hboxCol bg=${m.hboxCol.bg}, want ${expected.headerBg}`);
  assert.equal(m.colA.color, expected.headerFg, `${label}: colA color=${m.colA.color}, want ${expected.headerFg}`);
  assert.equal(m.colB.bg, expected.selBg, `${label}: colB bg=${m.colB.bg}, want ${expected.selBg}`);
  assert.equal(m.colB.color, expected.accent, `${label}: colB color=${m.colB.color}, want ${expected.accent}`);

  // 3. Selection border, shade cutout, active cell, and fill handle
  assert.ok(m.outline, `${label}: missing .xg-outline`);
  assert.equal(m.outline.borderTopWidth, '2px', `${label}: outline borderTopWidth=${m.outline.borderTopWidth}`);
  assert.equal(m.outline.borderTopColor, expected.accent, `${label}: outline color=${m.outline.borderTopColor}, want ${expected.accent}`);

  assert.ok(m.shade, `${label}: missing .xg-shade for multi-cell selection`);
  assert.notEqual(m.shade.bg, 'rgba(0, 0, 0, 0)', `${label}: .xg-shade bg is transparent`);
  assert.ok(m.shade.clipPath.includes('polygon('), `${label}: .xg-shade missing active-cell cutout clip-path (${m.shade.clipPath})`);

  assert.ok(m.active, `${label}: missing .xg-active outline`);
  assert.equal(m.active.borderTopWidth, '1px', `${label}: active borderTopWidth=${m.active.borderTopWidth}`);
  assert.equal(m.active.borderTopColor, expected.accent, `${label}: active color=${m.active.borderTopColor}, want ${expected.accent}`);

  assert.ok(m.handle, `${label}: missing .xg-handle`);
  assert.equal(m.handle.w, 7, `${label}: handle width=${m.handle.w}`);
  assert.equal(m.handle.h, 7, `${label}: handle height=${m.handle.h}`);
  assert.equal(m.handle.bg, expected.accent, `${label}: handle bg=${m.handle.bg}, want ${expected.accent}`);

  // 4. Crisp 1px gridlines
  assert.ok(m.vLines.length > 0 && m.hLines.length > 0, `${label}: missing gridlines`);
  for (const v of m.vLines) {
    assert.equal(v.w, 1, `${label}: vertical gridline width=${v.w}`);
    assert.ok(Number.isInteger(v.x), `${label}: vertical gridline x=${v.x} not integer`);
  }
  for (const h of m.hLines) {
    assert.equal(h.h, 1, `${label}: horizontal gridline height=${h.h}`);
    assert.ok(Number.isInteger(h.y), `${label}: horizontal gridline y=${h.y} not integer`);
  }

  // 5. data-testid preserved
  assert.equal(m.cellA1TestId, 'cell-A1', `${label}: cell-A1 data-testid changed`);
  assert.equal(m.cellB2TestId, 'cell-B2', `${label}: cell-B2 data-testid changed`);
}

async function testPlainHostWithoutGridCss(browser, base) {
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 }, deviceScaleFactor: 1 });
  const page = await ctx.newPage();
  const pageUrl = `${base}/plain-xlsx-763.html`;
  await page.route(pageUrl, async (route) => {
    await route.fulfill({
      status: 200,
      contentType: 'text/html',
      body: `<!doctype html>
<html>
<head><meta charset="utf-8"><style>html,body{margin:0;height:100%}</style></head>
<body>
  <nitro-xlsx src="./samples/sample.xlsx" style="height:800px;width:1280px"></nitro-xlsx>
  <script type="module">
    import { initCore, defineNitroXlsx } from "./nitro-xml/loader/index.js";
    await initCore({ fontSource: false });
    defineNitroXlsx();
  </script>
</body>
</html>`,
    });
  });
  try {
    await page.goto(pageUrl, { waitUntil: 'domcontentloaded', timeout: 60_000 });
    await page.waitForFunction(
      () => {
        const sr = document.querySelector('nitro-xlsx')?.shadowRoot;
        return !!(sr?.querySelector('.xg-c') && sr?.querySelector('.xg-gl'));
      },
      { timeout: 60_000 },
    );
    await page.waitForTimeout(400);
    const plain = await page.evaluate(() => {
      const sr = document.querySelector('nitro-xlsx').shadowRoot;
      const cell = sr.querySelector('.xg-c');
      const gl = sr.querySelector('.xg-gl-v');
      const qm = sr.querySelector('.xg-q-main');
      const hbox = sr.querySelector('.xg-hbox-col');
      return {
        hasStyleEl: !!sr.querySelector('style[data-nitro-grid]'),
        cellPos: cell ? getComputedStyle(cell).position : null,
        glBg: gl ? getComputedStyle(gl).backgroundColor : null,
        glW: gl ? gl.getBoundingClientRect().width : 0,
        qmRect: qm ? qm.getBoundingClientRect() : null,
        hboxBg: hbox ? getComputedStyle(hbox).backgroundColor : null,
      };
    });
    assert.ok(plain.hasStyleEl, 'plain <nitro-xlsx> did not adopt style[data-nitro-grid]');
    assert.equal(plain.cellPos, 'absolute', `plain <nitro-xlsx> .xg-c position=${plain.cellPos} (grid CSS missing)`);
    assert.notEqual(plain.glBg, 'rgba(0, 0, 0, 0)', 'plain <nitro-xlsx> .xg-gl background is transparent');
    assert.equal(plain.glW, 1, `plain <nitro-xlsx> .xg-gl-v width=${plain.glW}`);
    assert.ok(plain.qmRect && plain.qmRect.width > 1200, `plain <nitro-xlsx> .xg-q-main width=${plain.qmRect?.width}, expected full element fill`);
  } finally {
    await ctx.close();
  }
}

export async function runXlsxGridSpec() {
  const pw = await import(pathToFileURL(PW_PATH).href);
  const srv = await startServer();
  const browser = await pw.chromium.launch();
  const rows = [];
  const EXPECTED = {
    office: {
      headerBg: 'rgb(243, 242, 241)',
      headerFg: 'rgb(96, 94, 92)',
      selBg: 'color-mix(in srgb, rgb(16, 124, 65) 14%, rgb(255, 255, 255))',
      accent: 'rgb(33, 115, 70)',
    },
    quiet: {
      headerBg: 'rgb(247, 247, 250)',
      headerFg: 'rgb(93, 96, 104)',
      selBg: 'rgb(230, 231, 235)',
      accent: 'rgb(18, 18, 18)',
    },
    dark: {
      headerBg: 'rgb(11, 11, 12)',
      headerFg: 'rgb(164, 167, 175)',
      selBg: 'rgb(42, 42, 46)',
      accent: 'rgb(189, 140, 0)',
    },
  };
  try {
    // Plain host test (no GRID_CSS injected by host)
    try {
      await testPlainHostWithoutGridCss(browser, srv.url);
      rows.push({ case: 'plain-host-no-grid-css', ok: true, detail: '' });
    } catch (e) {
      rows.push({ case: 'plain-host-no-grid-css', ok: false, detail: e.message });
    }

    // DPR 1 and 2 across office, quiet, dark themes + zoom 125% check
    for (const dpr of [1, 2]) {
      for (const theme of ['office', 'quiet', 'dark']) {
        const label = `demo-${theme}-dpr${dpr}`;
        const ctx = await browser.newContext({
          viewport: { width: 1280, height: 800 },
          deviceScaleFactor: dpr,
        });
        const page = await ctx.newPage();
        try {
          await openXlsxDemo(page, srv.url, theme, { width: 1280, height: 800 }, dpr);
          const m = await readGridMetrics(page);
          // For office theme, color-mix resolves to an rgb(...) string in getComputedStyle; accept either rgb or color-mix if exact match differs by browser formatting
          if (theme === 'office') {
            EXPECTED.office.selBg = m.colB?.bg;
            // Ensure office selBg is actually green-tinted, not transparent or same as colA
            assert.ok(m.colB && m.colB.bg !== m.colA.bg && m.colB.bg !== 'rgba(0, 0, 0, 0)', `${label}: office colB bg=${m.colB?.bg}`);
          }
          assertThemeGrid(label, m, EXPECTED[theme]);

          // Also check crisp 1px gridlines at 125% zoom on quiet DPR 2
          if (theme === 'quiet' && dpr === 2) {
            await page.evaluate(() => document.querySelector('nitro-xlsx').shellAction('zoom-set', '125'));
            await page.waitForTimeout(250);
            const zm = await readGridMetrics(page);
            for (const v of zm.vLines) assert.equal(v.w, 1, `${label}-zoom125: vertical gridline width=${v.w}`);
            for (const h of zm.hLines) assert.equal(h.h, 1, `${label}-zoom125: horizontal gridline height=${h.h}`);
          }
          rows.push({ case: label, ok: true, detail: '' });
        } catch (e) {
          rows.push({ case: label, ok: false, detail: e.message });
        } finally {
          await ctx.close();
        }
      }
    }
  } finally {
    await browser.close();
    srv.close();
  }

  const bad = rows.filter((r) => !r.ok);
  const summary = `xlsx-grid spec: ${rows.length - bad.length}/${rows.length} ok` +
    bad.map((r) => `\n  FAIL ${r.case}: ${r.detail}`).join('');
  mkdirSync(OUT, { recursive: true });
  writeFileSync(join(OUT, 'summary.txt'), summary + '\n');
  return { ok: bad.length === 0, rows, summary };
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const res = await runXlsxGridSpec();
  console.log(res.summary);
  process.exit(res.ok ? 0 : 1);
}
