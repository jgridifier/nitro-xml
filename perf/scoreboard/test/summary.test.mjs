// SPDX-License-Identifier: MIT
import test from 'node:test';
import assert from 'node:assert/strict';
import { summarise, tierOf } from '../lib/summary.mjs';

const KB = 1024;
const ok = (ms, comparable = true) => ({ status: 'ok', medianMs: ms, comparable, approxHeapBeforeBytes: 100, approxHeapAfterBytes: 100 + ms });
const ent = (id) => ({ id, formats: ['xlsx'], status: 'entered' });

test('tier boundaries follow fixtures/manifest.json (S <100KB, M <1MB, L <10MB, XL >=10MB)', () => {
	// Catches: off-by-one at the boundary putting a 100 KB file in tier S.
	assert.deepEqual([99 * KB, 100 * KB, 1024 * KB - 1, 1024 * KB, 10 * 1024 * KB - 1, 10 * 1024 * KB].map(tierOf), ['S', 'M', 'M', 'L', 'L', 'XL']);
});

test('a not-comparable entrant is never ranked inside its tier', () => {
	// Catches: a fast but wrong output counting as a win in the per-tier numbers.
	const files = [
		{ format: 'xlsx', file: 'a', bytes: 10 * KB, results: { ref: ok(10), fast: ok(1, false), real: ok(5) } },
		{ format: 'xlsx', file: 'b', bytes: 200 * KB, results: { ref: ok(10), fast: ok(1), real: ok(20) } },
	];
	const s = summarise(files, [ent('ref'), ent('fast'), ent('real')], 'ref').xlsx;
	assert.equal(s.fast.byTier.S.comparable, 0);
	assert.equal(s.fast.byTier.S.notComparable, 1);
	assert.equal(s.fast.byTier.S.medianOfMediansMs, null);
	assert.equal(s.fast.byTier.M.winsVsReference, 1);
	assert.equal(s.real.byTier.M.lossesVsReference, 1);
	assert.equal(s.real.byTier.S.medianHeapGrowthBytes, 5);
	assert.equal(s.real.byTier.L, undefined);
});
