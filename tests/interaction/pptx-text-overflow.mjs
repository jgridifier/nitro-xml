// SPDX-License-Identifier: MIT
/**
 * A PowerPoint text body lays out inside its shape (Chromium, pptx-full demo).
 * Run: node tests/interaction/pptx-text-overflow.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg).
 *
 * Catches: `.pptxv-text` painted at width/height 100% plus a:bodyPr insets as padding without border-box, so the text
 * box is bigger than its shape: the wrap column ignores the insets, the box pokes out past the shape's right and bottom
 * edges, and a click near the bottom edge lands on the text box outside the shape.
 */
import { mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { assemble, startBuilt } from './demo-edit.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const SITE = join(HERE, 'out/pptx-text-overflow/site');

mkdirSync(SITE, { recursive: true });
assemble(SITE);
const server = await startBuilt(SITE);
const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
const browser = await pw.chromium.launch(process.env.NITRO_CHROME ? { executablePath: process.env.NITRO_CHROME } : {});
const failures = [];
try {
	const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
	await page.goto(`${server.url}/pptx-full.html`, { waitUntil: 'domcontentloaded', timeout: 60_000 });
	await page.waitForFunction(() => !!document.querySelector('nitro-pptx')?.shadowRoot?.querySelector('.pptxv-text'), null, { timeout: 60_000 });
	const rows = await page.evaluate(() =>
		[...document.querySelector('nitro-pptx').shadowRoot.querySelectorAll('.pptxv-text')].map((t) => {
			const p = t.parentElement.getBoundingClientRect();
			const r = t.getBoundingClientRect();
			return { rotated: t.style.transform !== '' || t.parentElement.style.transform !== '', text: t.textContent.slice(0, 24), dx: r.right - p.right, dy: r.bottom - p.bottom, dl: p.left - r.left, dt: p.top - r.top };
		}),
	);
	const flat = rows.filter((r) => !r.rotated);
	if (flat.length === 0) failures.push('no unrotated .pptxv-text on the sample slide');
	for (const r of flat) {
		const worst = Math.max(r.dx, r.dy, r.dl, r.dt);
		if (worst > 0.5) failures.push(`"${r.text}" text box pokes ${worst.toFixed(1)}px outside its shape (right ${r.dx.toFixed(1)}, bottom ${r.dy.toFixed(1)}, left ${r.dl.toFixed(1)}, top ${r.dt.toFixed(1)})`);
	}
	console.log(`pptx-text-overflow: ${flat.length} text boxes measured`);
} finally {
	await browser.close();
	server.close();
}
if (failures.length) {
	console.error(failures.join('\n'));
	console.error('pptx-text-overflow FAIL');
	process.exit(1);
}
console.log('pptx-text-overflow OK');
