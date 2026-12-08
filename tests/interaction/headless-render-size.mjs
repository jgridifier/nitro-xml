// SPDX-License-Identifier: MIT
/**
 * Headless render of a deck (tools/render/nitro_render.py, #223) comes out at the deck's own slide size (Chromium), #870.
 * Runs the real tool on demo/samples/deck.pptx (16:9) and 4x3.pptx and reads the size back out of every PNG and PDF.
 * Run: node tests/interaction/headless-render-size.mjs  (needs scripts/build-wasm.sh output in packages/nitro-xml/pkg;
 * PY=<python with playwright> picks the interpreter, default python3).
 *
 * Catches: a slide that renders into the viewer's desk frame (the padded, fit-scaled box around the slide) instead of
 * at 100%: 1280x741 for a 1280x720 slide, a PDF page bigger than the slide, or a 4:3 deck rendered at the 16:9 size.
 */
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { zipEntries } from './lib.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, '../..');
const EMU_PER_PX = 9525;

const slideSize = (deck) => {
	const xml = zipEntries(readFileSync(deck))['ppt/presentation.xml']().toString('utf8');
	const m = /<p:sldSz[^>]*\bcx="(\d+)"[^>]*\bcy="(\d+)"/.exec(xml) || /<p:sldSz[^>]*\bcy="(\d+)"[^>]*\bcx="(\d+)"/.exec(xml);
	if (!m) throw new Error(`${deck}: no p:sldSz`);
	return [Math.round(+m[1] / EMU_PER_PX), Math.round(+m[2] / EMU_PER_PX)];
};
const pngSize = (f) => {
	const b = readFileSync(f);
	return [b.readUInt32BE(16), b.readUInt32BE(20)];
};
const pdfBox = (f) => {
	const m = /\/MediaBox\s*\[\s*0\s+0\s+([\d.]+)\s+([\d.]+)\s*\]/.exec(readFileSync(f, 'latin1'));
	return m ? [Math.round((+m[1] * 96) / 72), Math.round((+m[2] * 96) / 72)] : null;
};

const failures = [];
const out = mkdtempSync(join(tmpdir(), 'nitro-render-size-'));
try {
	const pw = await import(pathToFileURL(join(ROOT, 'parity/visual/node_modules/playwright/index.mjs')).href);
	const chrome = process.env.NITRO_RENDER_CHROME || process.env.HOST_API_CHROME || pw.chromium.executablePath();
	for (const name of ['deck.pptx', '4x3.pptx']) {
		const deck = join(ROOT, 'demo/samples', name);
		const want = slideSize(deck);
		const dir = join(out, name);
		execFileSync(process.env.PY || 'python3', [join(ROOT, 'tools/render/nitro_render.py'), deck, '--out', dir, '--format', 'png,pdf'], {
			env: { ...process.env, NITRO_RENDER_CHROME: chrome },
			stdio: ['ignore', 'ignore', 'inherit'],
			timeout: 240_000,
		});
		const files = readdirSync(dir).sort();
		const pngs = files.filter((f) => f.endsWith('.png'));
		const pdfs = files.filter((f) => f.endsWith('.pdf'));
		if (pngs.length < 1 || pdfs.length !== pngs.length) failures.push(`${name}: expected one PNG and one PDF per slide, got ${files.join(', ')}`);
		for (const f of pngs) {
			const got = pngSize(join(dir, f));
			if (got[0] !== want[0] || got[1] !== want[1]) failures.push(`${name}/${f}: PNG is ${got.join('x')}, the slide is ${want.join('x')}`);
		}
		for (const f of pdfs) {
			const got = pdfBox(join(dir, f));
			if (!got || Math.abs(got[0] - want[0]) > 1 || Math.abs(got[1] - want[1]) > 1) failures.push(`${name}/${f}: PDF page is ${got ? got.join('x') : 'unreadable'}, the slide is ${want.join('x')}`);
		}
	}
} catch (e) {
	failures.push(`error: ${String(e.message || e).split('\n')[0]}`);
} finally {
	rmSync(out, { recursive: true, force: true });
}
console.log(failures.length ? `headless render size: FAIL\n  ${failures.join('\n  ')}` : 'headless render size: ok (every slide of deck.pptx and 4x3.pptx renders at its slide size, PNG and PDF)');
process.exit(failures.length ? 1 : 0);
