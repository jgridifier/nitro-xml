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
			rows[e.id] = row;
		}
		out[format] = rows;
	}
	return out;
}

// Per (format, tier) view: for each entrant, the median of its per-file medians on comparable files,
// plus the geometric-mean ratio entrant/challenger on files where both are comparable. Used to rank
// Nitro XML against every competitor tier by tier (a ratio below 1 means the entrant is faster).
export function summariseByTier(files, entrants, challengerId = 'nitro-xml') {
	const out = {};
	for (const f of files) {
		const key = `${f.format}/${f.tier ?? '?'}`;
		(out[key] ??= { format: f.format, tier: f.tier ?? null, files: [] }).files.push(f);
	}
	const res = {};
	for (const [key, g] of Object.entries(out)) {
		const rows = {};
		for (const e of entrants) {
			if (e.status !== 'entered' || !e.formats.includes(g.format)) continue;
			const medians = [];
			const ratios = [];
			let errors = 0;
			let notComparable = 0;
			const heap = [];
			for (const f of g.files) {
				const r = f.results[e.id];
				if (!r) continue;
				if (r.status === 'error') errors++;
				if (r.status !== 'ok') continue;
				if (!r.comparable) {
					notComparable++;
					continue;
				}
				medians.push(r.medianMs);
				const mem = r.peakRssDeltaBytes != null ? Math.max(r.peakRssDeltaBytes, r.wasmMemoryBytes ?? 0) : (r.approxHeapAfterBytes ?? 0) - (r.approxHeapBeforeBytes ?? 0) + Math.max(0, r.wasmMemoryAfterBytes ?? 0);
				heap.push(mem);
				const c = f.results[challengerId];
				if (e.id !== challengerId && c?.status === 'ok' && c.comparable) ratios.push(c.medianMs / r.medianMs);
			}
			rows[e.id] = {
				files: g.files.length,
				comparable: medians.length,
				errors,
				notComparable,
				medianOfMediansMs: median(medians),
				approxMemoryBytes: median(heap),
				[`${challengerId}Over`]: geomean(ratios),
				sharedWithChallenger: ratios.length,
			};
		}
		res[key] = { format: g.format, tier: g.tier, rows };
	}
	return res;
}
