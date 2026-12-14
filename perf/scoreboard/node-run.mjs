// SPDX-License-Identifier: MIT
// Headless parse race in Node (V8, the same JS and WASM engine as Chrome) for machines and CI jobs
// that have no browser. Same entrants, bundles, equivalence check and seeded order as run.mjs, plus
// what the browser race cannot see: peak resident memory per parse (getrusage max RSS) and the
// shipped size of each entrant (bundle + wasm, raw and brotli). Each (file, entrant) pair runs in a
// fresh `node --expose-gc` process (node-worker.mjs).
//
// Usage: node node-run.mjs [--corpus=real|tiers|all] [--tiers=S,M,L,XL] [--format=xlsx]
//        [--entrants=a,b] [--files=substr] [--runs=7] [--warmup=2] [--out=file.json]
// Writes results/node/<UTC date>-<sha>-<corpus>.json and, by default, docs/scoreboard/data/node-<corpus>-latest.json.
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import { dirname, extname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { brotliCompressSync, constants as zc } from 'node:zlib';
import { firstDifference } from './lib/normalise.mjs';
import { median, summarise, summariseByTier } from './lib/summary.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, '..', '..');
const args = Object.fromEntries(
	process.argv.slice(2).map((a) => {
		const [k, v] = a.replace(/^--/, '').split('=');
		return [k, v ?? 'true'];
	}),
);
const RUNS = Number(args.runs ?? 7);
const WARMUP = Number(args.warmup ?? 2);
const SEED = Number(args.seed ?? 20261011);
const TIMEOUT_MS = Number(args.timeout ?? 300000);
const FORMATS = args.format ? args.format.split(',') : ['xlsx', 'docx', 'pptx'];
const CORPUS = args.corpus ?? 'all';
// Entrants that need a browser DOM (DOMParser, document) are reported as such, not run.
const NEEDS_DOM = { pptxjs: 'builds HTML into a live DOM (jQuery); browser race only', 'docx-preview': 'parses with the browser DOMParser; browser race only' };

const competitors = JSON.parse(readFileSync(join(here, 'competitors.json'), 'utf8'));
const bundleStatus = existsSync(join(here, 'dist/bundles/status.json')) ? JSON.parse(readFileSync(join(here, 'dist/bundles/status.json'), 'utf8')) : {};
const rustStatus = existsSync(join(here, 'dist/rust/status.json')) ? JSON.parse(readFileSync(join(here, 'dist/rust/status.json'), 'utf8')) : {};
const REFERENCE = competitors.entrants.find((e) => e.reference).id;
const installed = (pkg) => {
	try {
		return JSON.parse(readFileSync(join(here, 'node_modules', pkg, 'package.json'), 'utf8')).version;
	} catch {
		return null;
	}
};

const brotli = (buf) => brotliCompressSync(buf, { params: { [zc.BROTLI_PARAM_QUALITY]: 11 } }).length;
function sizeOf(adapter) {
	const files = [join(here, 'dist', 'bundles', `${adapter}.js`)];
	if (adapter.startsWith('rust-')) files.push(join(here, 'dist', 'rust', adapter.slice(5), 'shim_bg.wasm'));
	for (const a of bundleStatus[adapter]?.wasmAssets ?? []) files.push(join(here, 'dist', 'bundles', a));
	let raw = 0;
	let br = 0;
	for (const f of files) {
		if (!existsSync(f)) continue;
		const b = readFileSync(f);
		raw += b.length;
		br += brotli(b);
	}
	return { rawBytes: raw, brotliBytes: br };
}

const entrants = competitors.entrants.map((e) => {
	const base = { id: e.id, name: e.name, formats: e.formats, version: e.version, licence: e.licence, language: e.language, status: e.status, reason: e.reason ?? null };
	if (e.id === 'sheetjs') {
		const v = installed('xlsx');
		if (v && v !== '0.20.3') base.version = `${v} (npm; the pinned 0.20.3 CDN build was not reachable from this machine)`;
	}
	if (e.status !== 'entered' || !e.races.some((r) => r.startsWith('parse'))) return base;
	if (NEEDS_DOM[e.id]) return { ...base, status: 'not entered', reason: NEEDS_DOM[e.id] };
	const problems = [];
	base.size = {};
	for (const [fmt, bundle] of Object.entries(e.adapters)) {
		const st = bundleStatus[bundle];
		if (!st || !st.built) problems.push(`${fmt} adapter did not build: ${st?.error ?? 'not built'}`);
		if (bundle.startsWith('rust-') && !rustStatus[bundle.slice(5)]?.built) problems.push(`does not build for wasm32 (${rustStatus[bundle.slice(5)]?.error ?? 'not built'})`);
		if (!problems.length) base.size[fmt] = sizeOf(bundle);
	}
	if (problems.length) return { ...base, status: 'not entered', reason: `not entered: ${problems.join('; ')}` };
	return { ...base, adapters: e.adapters, refuses: e.refuses ?? {} };
});
let active = entrants.filter((e) => e.status === 'entered');
if (args.entrants) active = active.filter((e) => args.entrants.split(',').includes(e.id) || e.id === REFERENCE);

function rng(seed) {
	let a = seed >>> 0;
	return () => {
		a = (a + 0x6d2b79f5) >>> 0;
		let t = a;
		t = Math.imul(t ^ (t >>> 15), t | 1);
		t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
		return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
	};
}
const rand = rng(SEED);
const shuffle = (xs) => {
	const a = [...xs];
	for (let i = a.length - 1; i > 0; i--) {
		const j = Math.floor(rand() * (i + 1));
		[a[i], a[j]] = [a[j], a[i]];
	}
	return a;
};

const tierOf = (bytes) => (bytes < 100e3 ? 'S' : bytes < 1e6 ? 'M' : bytes < 10e6 ? 'L' : 'XL');
const fixtures = [];
if (CORPUS === 'real' || CORPUS === 'all') {
	for (const format of FORMATS) {
		const dir = join(repo, 'fixtures', 'real', format);
		for (const f of readdirSync(dir).sort()) {
			if (!/\.(xls[xm]|xltx|doc[xm]|dotx|ppt[xm]|potx)$/.test(f)) continue;
			if (args.files && !f.includes(args.files)) continue;
			const bytes = statSync(join(dir, f)).size;
			fixtures.push({ format, file: f, abs: join(dir, f), bytes, tier: tierOf(bytes), corpus: 'real' });
		}
	}
}
if (CORPUS === 'tiers' || CORPUS === 'all') {
	for (const t of JSON.parse(readFileSync(join(here, '..', 'fixtures.json'), 'utf8')).fixtures) {
		if (!FORMATS.includes(t.format)) continue;
		if (args.tiers && !args.tiers.split(',').includes(t.tier)) continue;
		if (args.files && !t.id.includes(args.files)) continue;
		const abs = join(repo, t.path);
		if (!existsSync(abs)) {
			console.warn(`warning: ${t.id} missing (${t.path}); run python3 fixtures/gen/generate.py --all. Skipped.`);
			continue;
		}
		fixtures.push({ format: t.format, file: t.id, abs, bytes: statSync(abs).size, tier: t.tier, corpus: 'tiers' });
	}
}

function runOne(entrant, fx) {
	// Big files get fewer runs so an XL sweep stays in minutes; the run counts are recorded per file.
	const big = fx.bytes >= 10e6;
	const runs = big ? Math.min(RUNS, 3) : RUNS;
	const warmup = big ? Math.min(WARMUP, 1) : WARMUP;
	const r = spawnSync(process.execPath, ['--expose-gc', '--max-old-space-size=8192', join(here, 'node-worker.mjs'), entrant.adapters[fx.format], fx.abs, fx.format, String(warmup), String(runs)], {
		encoding: 'utf8',
		timeout: TIMEOUT_MS,
		maxBuffer: 1 << 30,
	});
	if (r.error) return { error: r.error.code === 'ETIMEDOUT' ? `timeout after ${TIMEOUT_MS / 1000} s` : String(r.error.message) };
	const line = r.stdout.trim().split('\n').pop();
	try {
		return { ...JSON.parse(line), runs, warmup };
	} catch {
		return { error: `worker exited ${r.status}: ${(r.stderr || '').trim().split('\n').pop()?.slice(0, 200)}` };
	}
}

const git = (...a) => {
	try {
		return execFileSync('git', a, { cwd: repo, encoding: 'utf8' }).trim();
	} catch {
		return null;
	}
};

const files = [];
const started = new Date();
for (const fx of fixtures) {
	const order = shuffle(active.filter((e) => e.formats.includes(fx.format)));
	const results = {};
	const outputs = {};
	for (const entrant of order) {
		const ext = extname(fx.abs).slice(1);
		if (entrant.refuses?.[ext]) {
			results[entrant.id] = { status: 'skipped', reason: entrant.refuses[ext] };
			continue;
		}
		const r = runOne(entrant, fx);
		if (r.error) {
			results[entrant.id] = { status: 'error', error: r.error };
			continue;
		}
		outputs[entrant.id] = r.output;
		results[entrant.id] = {
			status: 'ok',
			runs: r.runs,
			timesMs: r.times.map((t) => Math.round(t * 1000) / 1000),
			medianMs: median(r.times),
			peakRssDeltaBytes: r.peakRssDeltaBytes,
			retainedJsBytes: r.retainedJsBytes,
			wasmMemoryBytes: r.wasmMemoryBytes,
		};
	}
	const ref = outputs[REFERENCE];
	for (const [id, r] of Object.entries(results)) {
		if (r.status !== 'ok') continue;
		if (id === REFERENCE) {
			r.comparable = true;
			continue;
		}
		if (!ref) {
			r.comparable = false;
			r.firstDifference = { reason: 'reference (upstream TS) failed on this file' };
			continue;
		}
		const diff = firstDifference(fx.format, ref, outputs[id]);
		r.comparable = diff === null;
		if (diff) r.firstDifference = diff;
	}
	files.push({ format: fx.format, file: fx.file, bytes: fx.bytes, tier: fx.tier, corpus: fx.corpus, entrantOrder: order.map((e) => e.id), results });
	const line = order.map((e) => {
		const r = results[e.id];
		return `${e.id}=${r.status === 'ok' ? `${r.medianMs.toFixed(2)}ms${r.comparable ? '' : '(nc)'}` : r.status}`;
	});
	process.stdout.write(`${fx.format}/${fx.file} [${fx.tier}]: ${line.join(' ')}\n`);
}

const result = {
	race: 'parse-node',
	schema: 1,
	generatedAt: new Date().toISOString(),
	startedAt: started.toISOString(),
	git: { sha: git('rev-parse', 'HEAD'), short: git('rev-parse', '--short', 'HEAD'), upstream: git('-C', 'upstream', 'rev-parse', 'HEAD') },
	machine: { cpuModel: os.cpus()[0]?.model ?? null, logicalCores: os.cpus().length, ramBytes: os.totalmem(), platform: `${os.type()} ${os.release()} ${os.arch()}`, node: process.version, v8: process.versions.v8 },
	method: {
		engine: `Node ${process.version} (V8 ${process.versions.v8}), the browser bundles from build.mjs, one fresh process per (file, entrant)`,
		warmupRuns: WARMUP,
		timedRuns: RUNS,
		bigFiles: 'files of 10 MB or more: 1 warm-up and at most 3 timed runs',
		timer: 'performance.now() around parse() only; bytes already in memory; a fresh copy per run, made outside the timed span; gc() before every run',
		memory: 'peakRssDeltaBytes = peak RSS (VmHWM, reset after the warm-up runs) minus RSS at that reset; byTier memory = max(that, wasm linear memory size), since linear memory never shrinks and is the wasm entrant\'s own high-water mark',
		size: 'per format: the adapter bundle plus its wasm, raw and brotli (quality 11); adapter glue is included for every entrant alike',
		corpus: CORPUS,
		reference: REFERENCE,
		equivalence: 'see docs/scoreboard-method.md#equivalence',
	},
	entrants,
	files,
	summary: summarise(files, entrants, REFERENCE),
	byTier: summariseByTier(files, entrants),
};
const date = new Date().toISOString().slice(0, 10);
const outFile = args.out ?? join(here, 'results', 'node', `${date}-${result.git.short ?? 'nogit'}-${CORPUS}.json`);
mkdirSync(dirname(outFile), { recursive: true });
writeFileSync(outFile, JSON.stringify(result, null, 1) + '\n');
if (!args.out && !args.files && !args.entrants) {
	const latest = join(repo, 'docs', 'scoreboard', 'data', `node-${CORPUS}-latest.json`);
	writeFileSync(latest, JSON.stringify(result, null, 1) + '\n');
}
console.log(`wrote ${outFile}`);
for (const [key, g] of Object.entries(result.byTier)) {
	for (const [id, r] of Object.entries(g.rows)) {
		const over = r['nitro-xmlOver'];
		const mb = r.approxMemoryBytes != null ? `, peak +${(r.approxMemoryBytes / 2 ** 20).toFixed(1)} MiB` : '';
		console.log(`${key} ${id}: ${r.comparable}/${r.files} comparable, median ${r.medianOfMediansMs?.toFixed(2)} ms${mb}${over ? `, nitro/this ${over.toFixed(2)} on ${r.sharedWithChallenger}` : ''}${r.errors ? `, ${r.errors} errors` : ''}`);
	}
}
