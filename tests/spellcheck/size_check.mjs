// SPDX-License-Identifier: MIT
// Spelling size gate (#685): the en-US word list and the squiggle overlay stay lazy and small.
// Ceilings are ratchet-down only; never raise them to make a change pass.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { brotliCompressSync } from 'node:zlib';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '../..');
const LOADER = join(ROOT, 'packages/nitro-xml/loader');
const DICT_BROTLI_MAX_KB = 275; // measured ~247 KB
const OVERLAY_BROTLI_MAX_KB = 7;
const br = (b) => brotliCompressSync(b).length;
let fail = 0;
const check = (ok, msg) => { console.log(`${ok ? 'ok  ' : 'FAIL'} ${msg}`); if (!ok) fail++; };

const dict = readFileSync(join(LOADER, 'lazy/dict/en-US.txt'));
const dKb = br(dict) / 1024;
check(dKb <= DICT_BROTLI_MAX_KB, `en-US word list ${dKb.toFixed(1)} KB brotli (max ${DICT_BROTLI_MAX_KB})`);
const oKb = br(readFileSync(join(LOADER, 'lazy/spell.js'))) / 1024;
check(oKb <= OVERLAY_BROTLI_MAX_KB, `spell.js ${oKb.toFixed(1)} KB brotli (max ${OVERLAY_BROTLI_MAX_KB})`);
for (const f of ['en-US.LICENSE.txt', 'SOURCE.json']) check(statSync(join(LOADER, 'lazy/dict', f), { throwIfNoEntry: false })?.size > 0, `${f} present (licence and source stay with the word list)`);

// Nothing counted in the first-load budget (loader/**/*.js outside lazy/ and test/) may reference the dictionary or overlay.
const eager = [];
(function walk(d) {
	for (const e of readdirSync(d, { withFileTypes: true })) {
		const p = join(d, e.name);
		if (e.isDirectory()) { if (e.name !== 'lazy' && e.name !== 'test') walk(p); }
		else if (e.name.endsWith('.js')) eager.push(p);
	}
})(LOADER);
const leaks = eager.filter((p) => /en-US\.txt|lazy\/spell\.js|spell-dict/.test(readFileSync(p, 'utf8')));
check(leaks.length === 0, `no eager loader file references the dictionary or overlay${leaks.length ? ': ' + leaks.join(', ') : ''}`);
process.exit(fail ? 1 : 0);
