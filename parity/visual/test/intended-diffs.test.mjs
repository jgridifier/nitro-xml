// SPDX-License-Identifier: MIT
// Catches: an intended visual difference marked without a reason or spec reference, a stale
// entry for a case that no longer exists, or ceilings leaking into normal cases.
import { test, expect } from 'bun:test';
import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
	validateIntendedDiffs,
	intendedDiffs,
	intendedThreshold,
	intendedTileGuard,
} from '../intended-diffs.mjs';
import { THRESHOLDS, PPTX_TILE_GUARD } from '../thresholds.mjs';
import { pptxVisualCorpus } from '../pptx-corpus.mjs';
import { docxVisualCorpus } from '../docx-corpus.mjs';
import { VISUAL_CASES } from '../registry.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const raw = JSON.parse(readFileSync(join(HERE, '..', 'intended-diffs.json'), 'utf8'));

const good = {
	case: 'pptx-x',
	issue: 1,
	reason: 'Reference renderer draws this the wrong way round.',
	matches: 'ECMA-376 §1.2.3 something',
	ceilings: { 1: { mismatch: 0.02, tile: 0.4 }, 2: { mismatch: 0.03, tile: 0.5 } },
};

test('every checked-in entry has an issue, reason, spec reference and sane ceilings', () => {
	const table = validateIntendedDiffs(raw);
	expect(table.size).toBe(raw.entries.length);
	for (const e of table.values()) {
		expect(e.reason.length).toBeGreaterThan(20);
		expect(e.matches.length).toBeGreaterThan(10);
	}
});

test('an entry without a reason or spec reference is rejected (negative control)', () => {
	expect(() => validateIntendedDiffs({ entries: [good] })).not.toThrow();
	expect(() => validateIntendedDiffs({ entries: [{ ...good, reason: '' }] })).toThrow(/reason/);
	expect(() => validateIntendedDiffs({ entries: [{ ...good, matches: undefined }] })).toThrow(/matches/);
	expect(() => validateIntendedDiffs({ entries: [{ ...good, issue: undefined }] })).toThrow(/issue/);
	expect(() => validateIntendedDiffs({ entries: [good, good] })).toThrow(/duplicate/);
	const noDpr2 = { ...good, ceilings: { 1: good.ceilings[1] } };
	expect(() => validateIntendedDiffs({ entries: [noDpr2] })).toThrow(/DPR 2/);
	const huge = { ...good, ceilings: { ...good.ceilings, 2: { mismatch: 0.5, tile: 0.5 } } };
	expect(() => validateIntendedDiffs({ entries: [huge] })).toThrow(/mismatch/);
});

test('every entry names a case that exists and is still hard', () => {
	const prev = process.env.VISUAL_PPTX_MAX;
	delete process.env.VISUAL_PPTX_MAX;
	try {
		const all = new Map([...VISUAL_CASES, ...pptxVisualCorpus(), ...docxVisualCorpus()].map((c) => [c.id, c]));
		for (const id of intendedDiffs().keys()) {
			const c = all.get(id);
			expect(c, `intended entry ${id} has no visual case`).toBeDefined();
			expect(Boolean(c.informational), `${id} should stay hard`).toBe(false);
		}
	} finally {
		if (prev !== undefined) process.env.VISUAL_PPTX_MAX = prev;
	}
});

test('ceilings apply per DPR to marked cases only', () => {
	const table = validateIntendedDiffs({ entries: [good] });
	const marked = { id: 'pptx-x', format: 'pptx' };
	const other = { id: 'pptx-y', format: 'pptx' };
	expect(intendedThreshold(marked, 1, table)).toBe(0.02);
	expect(intendedThreshold(marked, 2, table)).toBe(0.03);
	expect(intendedTileGuard(marked, table).maxRatioByDpr).toEqual({ 1: 0.4, 2: 0.5 });
	expect(intendedTileGuard(marked, table).tile).toBe(PPTX_TILE_GUARD.tile);
	expect(intendedThreshold(other, 2, table)).toBe(THRESHOLDS.pptx);
	expect(intendedTileGuard(other, table)).toBe(PPTX_TILE_GUARD);
	expect(intendedTileGuard({ id: 'docx-z', format: 'docx' }, table)).toBeUndefined();
	expect(intendedThreshold({ id: 'docx-z', format: 'docx', threshold: 0.001 }, 1, table)).toBe(0.001);
});
