// SPDX-License-Identifier: MIT
// Gate for `scripts/ci/scoreboard.sh`: reads a parse-race result file and fails when the race itself is
// untrustworthy. It does not gate on speed (perf.sh / perf_beats_ts.sh own that); it reports every win and
// loss to the job summary, losses first. Fails when:
//   - the reference (upstream TS) or Nitro XML is not entered, or errored on any file;
//   - Nitro XML's output is not equivalent to the reference on any file (a fast wrong answer is not ranked);
// A third-party library that errors or differs on a real file is a result, not a harness failure: it is shown
// in the table (errors, comparable < files) and the method page says how it is handled.
// Usage: node check.mjs <parse-result.json> [summary.md]
import { appendFileSync, readFileSync } from 'node:fs';

const [file, summaryPath] = process.argv.slice(2);
if (!file) {
	console.error('usage: node check.mjs <parse-result.json> [summary.md]');
	process.exit(2);
}
const res = JSON.parse(readFileSync(file, 'utf8'));
const failures = [];
const name = (f) => (typeof f === 'string' ? f : (f.file ?? JSON.stringify(f)));
const lines = [`### Scoreboard: parse race @ ${res.git?.short ?? '?'} (${res.browser?.version ?? '?'})`, '', '| format | entrant | files | comparable | wins | losses | ties | geomean vs upstream TS | errors |', '|---|---|---|---|---|---|---|---|---|'];
const reference = res.method.reference;

for (const [format, rows] of Object.entries(res.summary)) {
	const ordered = Object.entries(rows).sort((a, b) => (b[1].lossesVsReference ?? 0) - (a[1].lossesVsReference ?? 0));
	for (const [id, s] of ordered) {
		if (s.status !== 'entered') {
			lines.push(`| ${format} | ${id} | not entered | | | | | | |`);
			continue;
		}
		const ratio = s.geomeanRatioVsReference == null ? 'n/a' : `${s.geomeanRatioVsReference.toFixed(3)}x (n=${s.sharedWithReference})`;
		lines.push(`| ${format} | ${id} | ${s.files} | ${s.comparable} | ${s.winsVsReference ?? ''} | ${s.lossesVsReference ?? ''} | ${s.tiesVsReference ?? ''} | ${ratio} | ${s.errors} |`);
		if ((id === 'nitro-xml' || id === reference) && s.errors > 0) failures.push(`${format}/${id}: errored on ${s.errors} file(s): ${s.errorFiles.slice(0, 3).map(name).join(', ')}`);
		if (id === 'nitro-xml' && s.notComparable > 0) failures.push(`${format}/nitro-xml: output differs from ${reference} on ${s.notComparable} file(s): ${s.notComparableFiles.slice(0, 3).map(name).join(', ')}`);
	}
	for (const id of [reference, 'nitro-xml']) {
		if (rows[id]?.status !== 'entered') failures.push(`${format}/${id}: not entered (${rows[id]?.reason ?? 'no reason recorded'})`);
	}
}
lines.push('', failures.length ? `**FAILED**\n${failures.map((f) => `- ${f}`).join('\n')}` : 'Equivalence holds for Nitro XML on every file; no errors for Nitro XML or the reference.');
const text = lines.join('\n') + '\n';
console.log(text);
if (summaryPath) appendFileSync(summaryPath, text);
process.exit(failures.length ? 1 : 0);
