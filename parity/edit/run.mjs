// SPDX-License-Identifier: MIT
/**
 * E0 edit-script harness (#50): TS-vs-TS apply → save over edits/*.json.
 *
 *   bun parity/edit/run.mjs
 *   bun parity/edit/run.mjs --format xlsx
 *   bun parity/edit/run.mjs --id xlsx-set-cell-number
 *
 * Writes:
 *   parity/edit/out/summary.json
 *   parity/edit/out/expected-diffs.json  (input→output part losses for Rust #63+)
 *   parity/edit/out/gate-summary.txt
 */

import { mkdirSync, writeFileSync, readFileSync } from 'node:fs';
import { execSync } from 'node:child_process';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import JSZip from 'jszip';
import { comparePackages } from '../roundtrip/compare.mjs';
import { validateOpenXml, errorSubset, libreOfficeReopen } from '../roundtrip/validate.mjs';
import { familyOf, packageKind } from '../roundtrip/corpus.mjs';
import { applyAndSave, applyDocxModel } from './apply.mjs';
import { loadEditScripts, resolveFixture, fixtureAbs, ROOT } from './scripts.mjs';
import { rustDocxSave } from './rust-docx.mjs';
import { rustXlsxSave } from './rust-xlsx.mjs';
import { snapshotDocx, stableStringify } from '../undo/snapshot.mjs';
import { rustPptxSave } from './rust-pptx.mjs';
import { checkPartIdentity, expectedPptxGeometry, expectedPptxNames, checkReopenedModel, docxDocumentDiffersOnlyByParaIds } from './persistence.mjs';

/** Shape ops implemented by the #84 host. Scripts that need #85/#86 are soft-skipped. */
const PPTX_SHAPE_OPS = new Set([
	'setShapeText',
	'patchShapeGeometry',
	'setShapeTextStyle',
	'addShape',
	'deleteShape',
	'duplicateShape',
	'bringForward',
	'sendBackward',
	'bringToFront',
	'sendToBack',
	'groupShapes',
	'ungroupShapes',
	'setShapeFill',
	'setShapeLine',
	'reorderSlide',
]);

const HERE = dirname(fileURLToPath(import.meta.url));
const OUT = join(HERE, 'out');

function parseArgs(argv) {
	const out = {
		format: null,
		id: null,
		ci: false,
		rustDocx: false,
		rustXlsx: false,
		rustPptx: false,
		negativeControl: false,
		onePerOp: false,
	};
	for (let i = 2; i < argv.length; i++) {
		const a = argv[i];
		if (a === '--format') out.format = argv[++i];
		else if (a === '--id') out.id = argv[++i];
		else if (a === '--ci') out.ci = true;
		else if (a === '--rust-docx') out.rustDocx = true;
		else if (a === '--rust-xlsx') out.rustXlsx = true;
		else if (a === '--rust-pptx') out.rustPptx = true;
		else if (a === '--negative-control') out.negativeControl = true;
		else if (a === '--one-per-op') out.onePerOp = true;
		else if (a === '--help' || a === '-h') {
			console.log(
				'Usage: bun run.mjs [--ci] [--format xlsx|docx|pptx] [--id script-id] [--rust-docx] [--rust-xlsx] [--rust-pptx] [--negative-control] [--one-per-op]',
			);
			process.exit(0);
		}
	}
	return out;
}

function isDocPropsLoss(loss) {
	if (loss.category === 'docProps') return true;
	const part = loss.part ? String(loss.part) : '';
	return part.startsWith('docProps/') || part.toLowerCase().includes('docprops');
}

async function documentXmlRewritten(inputBytes, outputBytes) {
	const cmp = await comparePackages(inputBytes, outputBytes);
	return (cmp.losses || []).some(
		(l) => l.category === 'xml-rewrite' && l.part === 'word/document.xml',
	);
}

async function workbookHasFullCalc(bytes) {
	const zip = await JSZip.loadAsync(bytes);
	const file = zip.file('xl/workbook.xml');
	if (!file) return false;
	const xml = await file.async('string');
	return /fullCalcOnLoad\s*=\s*"1"/.test(xml);
}

function pptxShapeScript(script) {
	return (script.ops || []).every((op) => PPTX_SHAPE_OPS.has(op.op));
}

async function slideXmlRewritten(inputBytes, outputBytes) {
	const cmp = await comparePackages(inputBytes, outputBytes);
	return (cmp.losses || []).some(
		(l) =>
			l.category === 'xml-rewrite' &&
			typeof l.part === 'string' &&
			l.part.startsWith('ppt/slides/slide') &&
			l.part.endsWith('.xml'),
	);
}

function assertPin() {
	const up = process.env.UPSTREAM_DIR || join(ROOT, 'upstream');
	let head;
	try {
		head = execSync('git rev-parse HEAD', { cwd: up, encoding: 'utf8' }).trim();
	} catch {
		throw new Error(`upstream missing at ${up}`);
	}
	const pin = 'e66aaec24adc0b68472eae1fc42aa4598e09c352';
	if (head !== pin) throw new Error(`upstream not at pin ${pin} (got ${head})`);
}

/**
 * Fingerprint of part-level losses for the Rust editor to match.
 * @param {import('../roundtrip/compare.mjs').CompareResult} cmp
 */
function diffFingerprint(cmp) {
	return {
		lossless: cmp.lossless,
		partCounts: cmp.partCounts,
		losses: (cmp.losses || []).map((l) => ({
			category: l.category,
			part: l.part,
			detail: l.detail,
		})),
	};
}

async function runOne(script) {
	const row = resolveFixture(script);
	const abs = fixtureAbs(row);
	const kind = packageKind(row);
	const fam = familyOf(kind);
	const input = new Uint8Array(readFileSync(abs));

	// Model-only scripts (#82 revisions/comments): skip package save when TS/Rust
	// package rewrite cannot round-trip (poi-delins / comments.xml).
	if (script.modelOnly) {
		/** @type {string | null} */
		let applyError = null;
		/** @type {any} */
		let snap1 = null;
		/** @type {any} */
		let snap2 = null;
		try {
			snap1 = snapshotDocx(await applyDocxModel(input, script));
			snap2 = snapshotDocx(await applyDocxModel(input, script));
		} catch (e) {
			applyError = String(e && e.message ? e.message : e).slice(0, 400);
		}
		const deterministic =
			!applyError && stableStringify(snap1) === stableStringify(snap2);
		return {
			id: script.id,
			format: script.format,
			fixture: script.fixture,
			description: script.description,
			ok: deterministic,
			modelOnly: true,
			deterministic,
			applyError,
			expectedDiff: null,
			validator: { skipped: true, reason: 'modelOnly' },
			libreoffice: { skipped: true, reason: 'modelOnly' },
			family: fam,
			kind,
		};
	}

	/** @type {Uint8Array | null} */
	let out1 = null;
	/** @type {Uint8Array | null} */
	let out2 = null;
	/** @type {string | null} */
	let applyError = null;

	try {
		out1 = await applyAndSave(input, script);
		out2 = await applyAndSave(input, script);
	} catch (e) {
		applyError = String(e && e.message ? e.message : e).slice(0, 400);
	}

	if (applyError || !out1 || !out2) {
		const negative =
			String(script.id).includes('negative') &&
			applyError &&
			/not a table|rejected/i.test(applyError);
		return {
			id: script.id,
			format: script.format,
			fixture: script.fixture,
			ok: !!negative,
			deterministic: !!negative,
			applyError: negative ? null : applyError,
			negative: !!negative,
			expectedDiff: null,
			validator: { skipped: true },
			libreoffice: { skipped: true },
		};
	}

	const det = await comparePackages(out1, out2);
	// Double-save can drift only in docProps timestamps (dcterms:modified).
	const deterministic =
		det.lossless ||
		det.losses.every(
			(l) => l.category === 'docProps' || (l.part && String(l.part).startsWith('docProps/')),
		);
	const vsInput = await comparePackages(input, out1);

	const vIn = validateOpenXml(abs);
	let validator = { skipped: vIn.skipped, reason: vIn.reason };
	if (!vIn.skipped) {
		const tmp = join(OUT, `_tmp_${script.id}.${kind || script.format}`);
		writeFileSync(tmp, out1);
		const vOut = validateOpenXml(tmp);
		const sub = errorSubset(vIn.errors, vOut.errors || []);
		validator = {
			skipped: false,
			ok: sub.ok,
			inputErrors: (vIn.errors || []).length,
			outputErrors: (vOut.errors || []).length,
			extras: sub.extras.length,
		};
	}

	let libreoffice = { skipped: true };
	if (kind) {
		const lo = libreOfficeReopen(input, out1, kind);
		libreoffice = lo;
	}

	const ok = deterministic && (validator.skipped || validator.ok !== false);

	return {
		id: script.id,
		format: script.format,
		fixture: script.fixture,
		description: script.description,
		ok,
		deterministic,
		determinismLosses: deterministic ? [] : det.losses,
		expectedDiff: diffFingerprint(vsInput),
		outputBytes: out1.length,
		inputBytes: input.length,
		validator,
		libreoffice: {
			skipped: !!libreoffice.skipped,
			ok: libreoffice.ok,
			reason: libreoffice.reason,
		},
		family: fam,
		kind,
	};
}

async function main() {
	const args = parseArgs(process.argv);
	assertPin();
	mkdirSync(OUT, { recursive: true });

	let scripts = loadEditScripts({ format: args.format || undefined, id: args.id || undefined });
	if (!scripts.length) {
		console.error('edit: no scripts matched');
		process.exit(1);
	}

	// --one-per-op: pick the first script per distinct primary op, so the CI save gate can
	// run a lightweight representative subset that covers every supported edit type.
	if (args.onePerOp) {
		const seen = new Set();
		scripts = scripts.filter((s) => {
			// Keep rejection cases, but also select a saved output for their op's validators.
			if (String(s.id).includes('negative')) return true;
			const firstOp = s.ops?.[0]?.op;
			if (!firstOp || seen.has(firstOp)) return false;
			seen.add(firstOp);
			return true;
		});
		console.log(`edit-parity: --one-per-op: ${scripts.length} representative scripts`);
	}

	/** @type {any[]} */
	const rows = [];
	for (const script of scripts) {
		process.stdout.write(`edit: ${script.id} … `);
		const row = await runOne(script);
		rows.push(row);
		console.log(row.ok ? 'ok' : `FAIL${row.applyError ? ' ' + row.applyError : ''}`);
	}

	const byFormat = {};
	for (const f of ['xlsx', 'docx', 'pptx']) {
		const subset = rows.filter((r) => r.format === f);
		byFormat[f] = {
			total: subset.length,
			ok: subset.filter((r) => r.ok).length,
			fail: subset.filter((r) => !r.ok).length,
		};
	}

	/**
	 * @param {string} label
	 * @param {typeof scripts} subset
	 * @param {(input: Uint8Array, scriptPath: string) => Uint8Array} saveFn
	 */
	async function compareRust(label, subset, saveFn) {
		/** @type {{ id: string, losses: object[] }[]} */
		const failures = [];
		for (const script of subset) {
			process.stdout.write(`${label}: ${script.id} … `);
			try {
				const input = new Uint8Array(readFileSync(fixtureAbs(resolveFixture(script))));
				let tsOut = await applyAndSave(input, script);
				if (script.format === 'pptx') tsOut = await expectedPptxNames(await expectedPptxGeometry(tsOut, script), script);
				const rustOut = saveFn(input, script.path);
				// Reopen XLSX through the oracle before XML comparison. The writer keeps
				// source SST indices; the oracle rebuilds them in sheet order. Comparing
				// both reopened saves verifies every cell value/style/formula without
				// forcing unrelated sheets or shared strings to change on disk.
				const cmp = script.format === 'xlsx'
					? await comparePackages(
						await applyAndSave(tsOut, { ...script, ops: [] }),
						await applyAndSave(rustOut, { ...script, ops: [] }),
					)
					: await comparePackages(tsOut, rustOut);
				const paraIdOnly = script.format === 'docx'
					&& await docxDocumentDiffersOnlyByParaIds(tsOut, rustOut);
				const losses = (cmp.losses || []).filter((l) => {
					if (isDocPropsLoss(l)) return false;
					if (paraIdOnly && l.part === 'word/document.xml') return false;
					return true;
				});
				losses.push(...await checkReopenedModel(script.format, tsOut, rustOut));
				// Per-part identity: input vs rust output. Fail if unexpected parts changed.
				const identityLosses = await checkPartIdentity(script, input, rustOut);
				if (identityLosses.length) {
					failures.push({ id: script.id, losses: identityLosses });
					const sample = identityLosses
						.slice(0, 3)
						.map((l) => `unexpected-change:${l.part || ''} ${l.detail}`)
						.join(' | ');
					console.log(`FAIL per-part-identity ${identityLosses.length} (${sample})`);
					continue;
				}
				if (losses.length) {
					failures.push({ id: script.id, losses });
					const sample = losses
						.slice(0, 3)
						.map((l) => `${l.category}:${l.part || ''} ${l.detail}`)
						.join(' | ');
					console.log(`FAIL ${losses.length} (${sample})`);
				} else {
					console.log('ok');
				}
			} catch (e) {
				const message = String(e && e.message ? e.message : e).slice(0, 300);
				failures.push({ id: script.id, losses: [{ category: 'error', detail: message }] });
				console.log(`FAIL ${message}`);
			}
		}
		return failures;
	}

	const rustDocxFailures = args.rustDocx
		? await compareRust('rust-docx', scripts.filter((s) => s.format === 'docx' && !s.modelOnly), (input, scriptPath) =>
				rustDocxSave(input, scriptPath, { skipDocumentRewrite: false }),
			)
		: [];
	const rustXlsxFailures = args.rustXlsx
		? await compareRust('rust-xlsx', scripts.filter((s) => s.format === 'xlsx'), (input, scriptPath) =>
				rustXlsxSave(input, scriptPath, { omitFullCalc: false }),
			)
		: [];

	/** @type {string[]} */
	const rustPptxSkipped = [];
	/** @type {{ id: string, losses: object[] }[]} */
	let rustPptxFailures = [];
	if (args.rustPptx) {
		const shapeScripts = [];
		for (const script of scripts.filter((s) => s.format === 'pptx')) {
			if (!pptxShapeScript(script)) {
				rustPptxSkipped.push(script.id);
				console.log(`rust-pptx: ${script.id} … skip (needs #85/#86)`);
			} else {
				shapeScripts.push(script);
			}
		}
		rustPptxFailures = await compareRust(
			'rust-pptx',
			shapeScripts,
			(input, scriptPath) => rustPptxSave(input, scriptPath, { skipSlideRewrite: false }),
		);
	}
	const rustPptxCompared = args.rustPptx
		? scripts.filter((s) => s.format === 'pptx').length - rustPptxSkipped.length
		: 0;

	// Each writer's negative control runs when that writer is selected.
	// With no --rust-* flag, every control runs (same as selecting all three).
	if (args.negativeControl) {
		const script = scripts.find(s => !s.modelOnly);
		const input = new Uint8Array(readFileSync(fixtureAbs(resolveFixture(script))));
		const zip = await JSZip.loadAsync(input);
		const part = '_rels/.rels';
		zip.file(part, (await zip.file(part).async('string')) + '\n');
		const rewritten = await zip.generateAsync({ type: 'uint8array' });
		if (!(await checkPartIdentity(script, input, rewritten)).some(l => l.part === part)) {
			throw new Error('part-identity negative control missed a byte-only rewrite of untouched relationships');
		}
		console.log('negative-control part-identity: PASS (byte-only XML rewrite rejected)');
	}
	const anyRust = args.rustDocx || args.rustXlsx || args.rustPptx;
	const runDocxControl = args.negativeControl && (!anyRust || args.rustDocx);
	const runXlsxControl = args.negativeControl && (!anyRust || args.rustXlsx);
	const runPptxControl = args.negativeControl && (!anyRust || args.rustPptx);

	let negativeControlDocx = null;
	if (runDocxControl) {
		const script =
			scripts.find((s) => s.id === 'docx-set-para0-text') ||
			scripts.find((s) => s.format === 'docx');
		if (!script) {
			console.error('negative-control docx: FAIL (no docx script)');
			process.exit(1);
		}
		const input = new Uint8Array(readFileSync(fixtureAbs(resolveFixture(script))));
		const dirty = rustDocxSave(input, script.path, { skipDocumentRewrite: false });
		const skipped = rustDocxSave(input, script.path, { skipDocumentRewrite: true });
		const dirtyRewrote = await documentXmlRewritten(input, dirty)
			&& (await checkReopenedModel('docx', dirty, input)).length > 0;
		const skipRewrote = await documentXmlRewritten(input, skipped);
		if (!dirtyRewrote) {
			negativeControlDocx = 'fail-missing-on-dirty';
			console.error(
				'negative-control docx: FAIL (dirty save did not rewrite word/document.xml; detector had nothing to reject)',
			);
		} else if (skipRewrote) {
			negativeControlDocx = 'fail-skip-ignored';
			console.error(
				'negative-control docx: FAIL (--skip-document-rewrite still changed word/document.xml)',
			);
		} else {
			negativeControlDocx = 'pass';
			console.log(
				'negative-control docx: detector FAIL (document.xml unchanged) — expected for --skip-document-rewrite',
			);
			console.log('negative-control docx: PASS');
		}
	}

	let negativeControlXlsx = null;
	if (runXlsxControl) {
		const script =
			scripts.find((s) => s.id === 'xlsx-insert-row-formula') ||
			scripts.find((s) => s.format === 'xlsx');
		if (!script) {
			console.error('negative-control xlsx: FAIL (no xlsx script)');
			process.exit(1);
		}
		const input = new Uint8Array(readFileSync(fixtureAbs(resolveFixture(script))));
		const dirty = rustXlsxSave(input, script.path, { omitFullCalc: false });
		const omitted = rustXlsxSave(input, script.path, { omitFullCalc: true });
		const dirtyHas = await workbookHasFullCalc(dirty);
		const omitHas = await workbookHasFullCalc(omitted);
		if (!dirtyHas) {
			negativeControlXlsx = 'fail-missing-on-dirty';
			console.error(
				'negative-control xlsx: FAIL (dirty save missing fullCalcOnLoad="1"; detector had nothing to reject)',
			);
		} else if (omitHas) {
			negativeControlXlsx = 'fail-omit-ignored';
			console.error(
				'negative-control xlsx: FAIL (omit-full-calc still wrote fullCalcOnLoad="1")',
			);
		} else {
			negativeControlXlsx = 'pass';
			console.log(
				'negative-control xlsx: detector FAIL (fullCalcOnLoad absent) — expected for --omit-full-calc',
			);
			console.log('negative-control xlsx: PASS');
		}
	}

	let negativeControlPptx = null;
	if (runPptxControl) {
		const script =
			scripts.find((s) => s.id === 'pptx-set-text-s0') ||
			scripts.find((s) => s.format === 'pptx' && pptxShapeScript(s));
		if (!script) {
			console.error('negative-control pptx: FAIL (no pptx shape script)');
			process.exit(1);
		}
		const input = new Uint8Array(readFileSync(fixtureAbs(resolveFixture(script))));
		const dirty = rustPptxSave(input, script.path, { skipSlideRewrite: false });
		const skipped = rustPptxSave(input, script.path, { skipSlideRewrite: true });
		const dirtyRewrote = await slideXmlRewritten(input, dirty)
			&& (await checkReopenedModel('pptx', dirty, input)).length > 0;
		const skipRewrote = await slideXmlRewritten(input, skipped);
		if (!dirtyRewrote) {
			negativeControlPptx = 'fail-missing-on-dirty';
			console.error(
				'negative-control pptx: FAIL (dirty save did not rewrite ppt/slides/slideN.xml; detector had nothing to reject)',
			);
		} else if (skipRewrote) {
			negativeControlPptx = 'fail-skip-ignored';
			console.error(
				'negative-control pptx: FAIL (--skip-slide-rewrite still changed ppt/slides/slideN.xml)',
			);
		} else {
			negativeControlPptx = 'pass';
			console.log(
				'negative-control pptx: detector FAIL (slide XML unchanged) — expected for --skip-slide-rewrite',
			);
			console.log('negative-control pptx: PASS');
		}
	}

	const negativeControl =
		negativeControlDocx || negativeControlXlsx || negativeControlPptx
			? {
					docx: negativeControlDocx,
					xlsx: negativeControlXlsx,
					pptx: negativeControlPptx,
				}
			: null;

	const failed = rows.filter((r) => !r.ok);
	const summary = {
		gate: 'edit-parity',
		issue: 50,
		scripts: rows.length,
		ok: rows.length - failed.length,
		fail: failed.length,
		byFormat,
		failedIds: failed.map((r) => r.id),
		rustDocx: args.rustDocx
			? {
					compared: scripts.filter((s) => s.format === 'docx' && !s.modelOnly).length,
					fail: rustDocxFailures.length,
				}
			: null,
		rustXlsx: args.rustXlsx
			? {
					compared: scripts.filter((s) => s.format === 'xlsx').length,
					fail: rustXlsxFailures.length,
				}
			: null,
		rustPptx: args.rustPptx
			? {
					compared: rustPptxCompared,
					fail: rustPptxFailures.length,
					skipped: rustPptxSkipped,
				}
			: null,
		negativeControl,
	};

	const expectedDiffs = Object.fromEntries(
		rows.filter((r) => r.expectedDiff).map((r) => [r.id, r.expectedDiff]),
	);

	writeFileSync(join(OUT, 'summary.json'), JSON.stringify({ summary, rows }, null, 2) + '\n');
	writeFileSync(join(OUT, 'expected-diffs.json'), JSON.stringify(expectedDiffs, null, 2) + '\n');

	const lines = [
		`edit-parity: ${summary.ok}/${summary.scripts} scripts ok`,
		`  xlsx ${byFormat.xlsx.ok}/${byFormat.xlsx.total}`,
		`  docx ${byFormat.docx.ok}/${byFormat.docx.total}`,
		`  pptx ${byFormat.pptx.ok}/${byFormat.pptx.total}`,
	];
	if (failed.length) {
		lines.push(`  FAIL: ${failed.map((r) => r.id).join(', ')}`);
	}
	if (args.rustDocx) {
		const compared = scripts.filter((s) => s.format === 'docx' && !s.modelOnly).length;
		lines.push(
			`  rust-docx ${compared - rustDocxFailures.length}/${compared} match TS (docProps allowed)`,
		);
		if (rustDocxFailures.length) {
			lines.push(`  rust-docx FAIL: ${rustDocxFailures.map((r) => r.id).join(', ')}`);
		}
	}
	if (args.rustXlsx) {
		const compared = scripts.filter((s) => s.format === 'xlsx').length;
		lines.push(
			`  rust-xlsx ${compared - rustXlsxFailures.length}/${compared} match TS (docProps allowed)`,
		);
		if (rustXlsxFailures.length) {
			lines.push(`  rust-xlsx FAIL: ${rustXlsxFailures.map((r) => r.id).join(', ')}`);
		}
	}
	if (args.rustPptx) {
		lines.push(
			`  rust-pptx ${rustPptxCompared - rustPptxFailures.length}/${rustPptxCompared} match TS (docProps allowed)`,
		);
		if (rustPptxSkipped.length) {
			lines.push(`  rust-pptx skip: ${rustPptxSkipped.join(', ')}`);
		}
		if (rustPptxFailures.length) {
			lines.push(`  rust-pptx FAIL: ${rustPptxFailures.map((r) => r.id).join(', ')}`);
		}
	}
	if (negativeControlDocx) {
		lines.push(`  negative-control docx: ${negativeControlDocx}`);
	}
	if (negativeControlXlsx) {
		lines.push(`  negative-control xlsx: ${negativeControlXlsx}`);
	}
	if (negativeControlPptx) {
		lines.push(`  negative-control pptx: ${negativeControlPptx}`);
	}
	const gateText = lines.join('\n') + '\n';
	writeFileSync(join(OUT, 'gate-summary.txt'), gateText);
	process.stdout.write(gateText);

	const rustBad =
		rustDocxFailures.length > 0 || rustXlsxFailures.length > 0 || rustPptxFailures.length > 0;
	const controlBad =
		(negativeControlDocx && negativeControlDocx !== 'pass') ||
		(negativeControlXlsx && negativeControlXlsx !== 'pass') ||
		(negativeControlPptx && negativeControlPptx !== 'pass');

	// When NITRO_REQUIRE_VALIDATORS=1 (or --ci from the save gate), treat skipped
	// validators as failures — missing tools are a CI configuration error, not a pass.
	// Negative rows (apply correctly rejected) produce no output, so there is nothing to validate.
	const requireValidators =
		args.ci ||
		process.env.NITRO_REQUIRE_VALIDATORS === '1' ||
		process.env.NITRO_REQUIRE_VALIDATORS === 'true';
	let validatorSkipBad = false;
	if (requireValidators) {
		const ooxmlSkipped = rows.filter((r) => !r.modelOnly && !r.negative && r.validator?.skipped);
		const loSkipped = rows.filter((r) => !r.modelOnly && !r.negative && r.libreoffice?.skipped);
		if (ooxmlSkipped.length || loSkipped.length) {
			console.error(
				`edit-parity: validators required but skipped (openxml=${ooxmlSkipped.length}, lo=${loSkipped.length}); ` +
					`openxml cases: ${ooxmlSkipped.map((r) => r.id).join(', ') || 'none'}; ` +
					`lo cases: ${loSkipped.map((r) => r.id).join(', ') || 'none'}; ` +
					`run scripts/ci/setup-validators.sh`,
			);
			validatorSkipBad = true;
		}
	}

	if (failed.length || rustBad || controlBad || validatorSkipBad) process.exit(1);
}

main().catch((e) => {
	console.error(e);
	process.exit(1);
});
