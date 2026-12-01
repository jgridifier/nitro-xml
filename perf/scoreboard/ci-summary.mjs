// SPDX-License-Identifier: MIT
// Markdown summary of a parse-race result for the CI job summary. Losses are listed exactly like
// wins; not-comparable entrants are shown unranked. Usage: node ci-summary.mjs <result.json>
import { readFileSync } from 'node:fs';
import { TIERS } from './lib/summary.mjs';

const d = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const ref = d.method.reference;
const ms = (x) => (x == null ? '-' : x < 10 ? x.toFixed(2) : x.toFixed(1));
const kb = (x) => (x == null ? '-' : `${(x / 1024).toFixed(0)} KB`);
const name = (id) => d.entrants.find((e) => e.id === id)?.name ?? id;
const out = [`## Parse race at \`${d.git.short}\` (${d.method.timedRuns} timed runs)`, ''];
for (const [fmt, rows] of Object.entries(d.summary)) {
	out.push(`### ${fmt}`, '', '| Entrant | Tier | Files | Median ms | Ratio vs TS | W/L | JS heap growth / wasm memory | Not comparable |', '|---|---|---|---|---|---|---|---|');
	for (const [id, r] of Object.entries(rows)) {
		if (r.status !== 'entered') {
			out.push(`| ${name(id)} | - | - | not entered | - | - | - | - |`);
			continue;
		}
		for (const t of TIERS) {
			const b = r.byTier?.[t];
			if (!b) continue;
			const ratio = id === ref ? '1 (ref)' : b.geomeanRatioVsReference == null ? '-' : b.geomeanRatioVsReference.toFixed(3);
			out.push(`| ${name(id)} | ${t} | ${b.comparable}/${b.files} | ${ms(b.medianOfMediansMs)} | ${ratio} | ${b.winsVsReference}/${b.lossesVsReference} | ${kb(b.medianHeapGrowthBytes)}${b.medianWasmMemoryBytes != null ? ` / ${kb(b.medianWasmMemoryBytes)}` : ''} | ${b.notComparable} |`);
		}
	}
	out.push('');
}
console.log(out.join('\n'));
