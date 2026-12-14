// SPDX-License-Identifier: MIT
// One (entrant, file) measurement in its own Node process, for node-run.mjs. Loads the same
// browser bundle the Chrome race uses (dist/bundles/<adapter>.js), times parse() only, and reports
// peak memory from the OS (peak RSS during the timed runs, minus RSS before them), which the browser
// race cannot measure. Prints one JSON line on stdout.
// Usage: node --expose-gc node-worker.mjs <adapter> <fixture path> <format> <warmup> <runs>
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { dirname, join } from 'node:path';
import { canon } from './lib/normalise.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const [adapterName, fixture, format, warmupArg, runsArg] = process.argv.slice(2);
const WARMUP = Number(warmupArg);
const RUNS = Number(runsArg);

// wasm-bindgen `--target web` glue and BetterOffice fetch their .wasm with fetch(new URL(..., import.meta.url)).
const realFetch = globalThis.fetch;
globalThis.fetch = async (input, init) => {
	const url = input instanceof URL ? input : new URL(String(input), pathToFileURL(here + '/'));
	if (url.protocol === 'file:') {
		const body = readFileSync(fileURLToPath(url));
		return new Response(body, { headers: { 'content-type': url.pathname.endsWith('.wasm') ? 'application/wasm' : 'application/octet-stream' } });
	}
	return realFetch(input, init);
};

const out = (o) => process.stdout.write(JSON.stringify(o) + '\n');
try {
	const adapter = await import(pathToFileURL(join(here, 'dist', 'bundles', `${adapterName}.js`)).href);
	if (adapter.init) await adapter.init();
	const bytes = new Uint8Array(readFileSync(fixture));
	// Linux: VmHWM (peak RSS) can be reset by writing 5 to /proc/self/clear_refs. It is reset after
	// the warm-up runs, so wasm tier-up compiles and lazy JS compiles there do not count as parse memory.
	const hwm = () => {
		try {
			return Number(/VmHWM:\s+(\d+)/.exec(readFileSync('/proc/self/status', 'utf8'))[1]) * 1024;
		} catch {
			return process.resourceUsage().maxRSS * 1024;
		}
	};
	let rssBase = 0;
	const resetPeak = () => {
		globalThis.gc?.();
		try {
			writeFileSync('/proc/self/clear_refs', '5');
		} catch {}
		rssBase = process.memoryUsage().rss;
	};
	const rssAfterSetup = process.memoryUsage().rss;
	if (WARMUP === 0) resetPeak();
	const times = [];
	let model = null;
	let heapBefore = null;
	let heapAfter = null;
	for (let i = 0; i < WARMUP + RUNS; i++) {
		const input = bytes.slice();
		adapter.prepare?.(input);
		globalThis.gc?.();
		const last = i === WARMUP + RUNS - 1;
		if (last) heapBefore = process.memoryUsage();
		const t0 = performance.now();
		model = await adapter.parse(input);
		const t1 = performance.now();
		if (i >= WARMUP) times.push(t1 - t0);
		if (i === WARMUP - 1) {
			adapter.dispose?.(model);
			adapter.cleanup?.();
			model = null;
			resetPeak();
			continue;
		}
		if (last) heapAfter = process.memoryUsage();
		else {
			adapter.dispose?.(model);
			adapter.cleanup?.();
			model = null;
		}
	}
	const maxRss = hwm();
	const wasmBytes = adapter.wasmMemoryBytes?.() ?? null;
	const output = canon[format](adapter.extract(model));
	out({
		times,
		// Peak resident memory growth while parsing (all runs), from getrusage; includes wasm linear memory.
		peakRssDeltaBytes: Math.max(0, maxRss - rssBase),
		rssAfterSetupBytes: rssAfterSetup,
		retainedJsBytes: heapAfter.heapUsed + heapAfter.external - (heapBefore.heapUsed + heapBefore.external),
		wasmMemoryBytes: wasmBytes,
		output,
	});
} catch (e) {
	out({ error: String(e?.message ?? e).split('\n')[0].slice(0, 300) });
}
