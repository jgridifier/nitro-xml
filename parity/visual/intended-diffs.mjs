// SPDX-License-Identifier: MIT
/**
 * Intended visual differences: cases where the Rust renderer is right and the
 * upstream TS reference is wrong (Jared, Dec 14 2026: "Yes, fix and mark them").
 *
 * Each entry in `intended-diffs.json` names a case id, the issue, a reason, and
 * the spec section or Office behaviour the Rust output matches, plus per-DPR
 * ceilings set just above the measured difference. The case stays hard: the
 * ceilings replace the format threshold and the pptx tile-guard limit for the
 * TS-vs-Rust comparisons only (TS-vs-TS self-checks keep the normal limits), so
 * a further regression on top of the intended difference still fails.
 */

import { readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { THRESHOLDS, PPTX_TILE_GUARD } from './thresholds.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));

/**
 * Largest ceilings an entry may set; past these the case should be informational instead. A page of nothing but two
 * large charts (docx poi-61745) differs by almost 13% when the charts are drawn as Office draws them.
 */
export const INTENDED_MAX = Object.freeze({ mismatch: 0.14, tile: 1 });

function fail(i, msg) {
	throw new Error(`intended-diffs.json entry ${i}: ${msg}`);
}

/**
 * Throws when an entry lacks its case, issue, reason, spec reference or ceilings.
 * @param {unknown} doc parsed intended-diffs.json
 * @returns {Map<string, object>} case id → entry
 */
export function validateIntendedDiffs(doc) {
	const entries = doc?.entries;
	if (!Array.isArray(entries)) throw new Error('intended-diffs.json: `entries` must be an array');
	const byCase = new Map();
	entries.forEach((e, i) => {
		if (typeof e?.case !== 'string' || !e.case) fail(i, 'missing `case` id');
		if (byCase.has(e.case)) fail(i, `duplicate case ${e.case}`);
		if (!Number.isInteger(e.issue) || e.issue <= 0) fail(i, `${e.case}: missing \`issue\` number`);
		if (typeof e.reason !== 'string' || e.reason.trim().length < 20) fail(i, `${e.case}: needs a \`reason\``);
		if (typeof e.matches !== 'string' || e.matches.trim().length < 10) {
			fail(i, `${e.case}: needs \`matches\` (spec section or Office behaviour)`);
		}
		const ceilings = e.ceilings;
		if (!ceilings || typeof ceilings !== 'object') fail(i, `${e.case}: missing \`ceilings\``);
		for (const dpr of ['1', '2']) {
			const c = ceilings[dpr];
			if (!c) fail(i, `${e.case}: missing ceilings for DPR ${dpr}`);
			for (const k of ['mismatch', 'tile']) {
				const v = c[k];
				if (typeof v !== 'number' || !(v > 0) || v > INTENDED_MAX[k]) {
					fail(i, `${e.case}: ceilings[${dpr}].${k} must be in (0, ${INTENDED_MAX[k]}]`);
				}
			}
		}
		byCase.set(e.case, e);
	});
	return byCase;
}

let cached;
/** case id → entry, loaded once from intended-diffs.json. */
export function intendedDiffs() {
	cached ??= validateIntendedDiffs(JSON.parse(readFileSync(join(HERE, 'intended-diffs.json'), 'utf8')));
	return cached;
}

/** The intended-difference entry for a case, if any. */
export function intendedDiffFor(c, table = intendedDiffs()) {
	return table.get(c.id);
}

/**
 * Mismatch limit for a TS-vs-Rust comparison at `dpr`: an intended entry's
 * ceiling when there is one, else the case or format default.
 */
export function intendedThreshold(c, dpr = 1, table = intendedDiffs()) {
	const e = intendedDiffFor(c, table);
	if (e) return e.ceilings[String(dpr)].mismatch;
	return c.threshold ?? THRESHOLDS[c.format];
}

/** Tile guard for a TS-vs-Rust comparison, with an intended entry's per-DPR tile ceilings. */
export function intendedTileGuard(c, table = intendedDiffs()) {
	const e = intendedDiffFor(c, table);
	const base = c.format === 'pptx' ? PPTX_TILE_GUARD : undefined;
	if (!e) return base;
	const guard = base ?? { tile: 32, stride: 16, maxRatio: 1 };
	return {
		...guard,
		maxRatioByDpr: { 1: e.ceilings['1'].tile, 2: e.ceilings['2'].tile },
	};
}
