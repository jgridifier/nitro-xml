// SPDX-License-Identifier: MIT
// Per-format scoreboard summary from the per-file results. Entrants are only ranked on files
// where they are comparable (same canonical output as the reference); every number carries the
// file count it is based on.

export const median = (xs) => {
	if (!xs.length) return null;
	const s = [...xs].sort((a, b) => a - b);
	const m = s.length >> 1;
	return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
};

const geomean = (xs) => (xs.length ? Math.exp(xs.reduce((a, x) => a + Math.log(x), 0) / xs.length) : null);

// Size tiers as in fixtures/manifest.json: S <100KB, M <1MB, L <10MB, XL >=10MB.
export const tierOf = (bytes) => (bytes < 100 * 1024 ? 'S' : bytes < 1024 * 1024 ? 'M' : bytes < 10 * 1024 * 1024 ? 'L' : 'XL');
export const TIERS = ['S', 'M', 'L', 'XL'];

// Per-tier numbers for one entrant on one format: same ranking rule as the per-format row
// (only files where the entrant is comparable to the reference), plus the JS-heap growth
// of the retained model and the wasm linear memory size after parsing. Neither is a peak (see
// docs/scoreboard-method.md); a true peak-memory measurement is still open in #40.
function tierRows(fmtFiles, entrantId, referenceId) {
	const out = {};
	for (const tier of TIERS) {
		const tf = fmtFiles.filter((f) => tierOf(f.bytes) === tier);
		if (!tf.length) continue;
		const medians = [];
		const ratios = [];
		const heapGrowth = [];
		const wasmMem = [];
		let comparable = 0;
		let notComparable = 0;
		let errors = 0;
		let wins = 0;
		let losses = 0;
		for (const f of tf) {
			const r = f.results[entrantId];
			if (!r || r.status === 'skipped') continue;
			if (r.status === 'error') {
				errors++;
				continue;
			}
			if (!r.comparable) {
				notComparable++;
				continue;
			}
			comparable++;
			medians.push(r.medianMs);
			if (r.approxHeapBeforeBytes != null && r.approxHeapAfterBytes != null) heapGrowth.push(r.approxHeapAfterBytes - r.approxHeapBeforeBytes);
			if (r.wasmMemoryAfterBytes != null) wasmMem.push(r.wasmMemoryAfterBytes);
			const ref = f.results[referenceId];
			if (entrantId !== referenceId && ref && ref.status === 'ok' && ref.comparable) {
				ratios.push(r.medianMs / ref.medianMs);
				if (r.medianMs < ref.medianMs) wins++;
				else if (r.medianMs > ref.medianMs) losses++;
			}
		}
		out[tier] = {
			files: tf.length,
			comparable,
			notComparable,
			errors,
			medianOfMediansMs: median(medians),
			medianHeapGrowthBytes: median(heapGrowth),
			medianWasmMemoryBytes: median(wasmMem),
			geomeanRatioVsReference: entrantId === referenceId ? 1 : geomean(ratios),
			sharedWithReference: ratios.length,
			winsVsReference: wins,
			lossesVsReference: losses,
		};
	}
	return out;
}

export function summarise(files, entrants, referenceId) {
	const out = {};
	for (const format of ['xlsx', 'docx', 'pptx']) {
		const fmtFiles = files.filter((f) => f.format === format);
		const rows = {};
		for (const e of entrants) {
			if (!e.formats.includes(format)) continue;
			if (e.status !== 'entered') {
				rows[e.id] = { status: e.status, reason: e.reason };
				continue;
			}
			const row = {
				status: 'entered',
				files: fmtFiles.length,
				ran: 0,
				errors: 0,
				skipped: 0,
				comparable: 0,
				notComparable: 0,
				medianOfMediansMs: null,
				sharedWithReference: 0,
				geomeanRatioVsReference: null,
				winsVsReference: 0,
				lossesVsReference: 0,
				tiesVsReference: 0,
				notComparableFiles: [],
				errorFiles: [],
			};
			const medians = [];
			const ratios = [];
			for (const f of fmtFiles) {
				const r = f.results[e.id];
				if (!r) continue;
				if (r.status === 'skipped') {
					row.skipped++;
					continue;
				}
				if (r.status === 'error') {
					row.errors++;
					row.errorFiles.push({ file: f.file, error: r.error });
					continue;
				}
				row.ran++;
				if (!r.comparable) {
					row.notComparable++;
					row.notComparableFiles.push({ file: f.file, firstDifference: r.firstDifference });
					continue;
				}
				row.comparable++;
				medians.push(r.medianMs);
				const ref = f.results[referenceId];
				if (e.id !== referenceId && ref && ref.status === 'ok' && ref.comparable) {
					row.sharedWithReference++;
					ratios.push(r.medianMs / ref.medianMs);
					if (r.medianMs < ref.medianMs) row.winsVsReference++;
					else if (r.medianMs > ref.medianMs) row.lossesVsReference++;
					else row.tiesVsReference++;
				}
			}
			row.medianOfMediansMs = median(medians);
			row.geomeanRatioVsReference = e.id === referenceId ? 1 : geomean(ratios);
			row.byTier = tierRows(fmtFiles, e.id, referenceId);
			rows[e.id] = row;
		}
		out[format] = rows;
	}
	return out;
}
