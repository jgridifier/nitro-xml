// SPDX-License-Identifier: MIT
// Recomputes the `summary` block of a parse-race result from its recorded per-file results
// (no re-measurement). Usage: node resummarise.mjs <result.json>...
import { readFileSync, writeFileSync } from 'node:fs';
import { summarise } from './lib/summary.mjs';

for (const file of process.argv.slice(2)) {
	const d = JSON.parse(readFileSync(file, 'utf8'));
	d.summary = summarise(d.files, d.entrants, d.method.reference);
	writeFileSync(file, JSON.stringify(d, null, 1) + '\n');
	console.log(`resummarised ${file}`);
}
