// SPDX-License-Identifier: MIT
/**
 * Oracle input fix for docx (#1390). Word shows the runs inside inline content controls, smart
 * tags and inline custom XML; the upstream TS reference drops them. Before a docx reaches the
 * reference we hand it a copy with those wrappers unwrapped (office_visible_docx.py), so the
 * comparison still checks every other field exactly. The Rust side always reads the original
 * file, and its output is the same for both, so a Rust regression still fails the gate.
 */

import { existsSync, mkdirSync, statSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join, dirname } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const SCRIPT = join(dirname(fileURLToPath(import.meta.url)), 'office_visible_docx.py');
const CACHE = join(tmpdir(), 'nitro-parity-office-visible');

/** Fixtures this fix changed during this run (for gate notes). */
export const officeVisibleChanged = new Set<string>();

/**
 * The file to give the TS reference for `fixturePath`: an unwrapped copy when the package holds
 * inline wrappers Word displays, else the original path. `layout`: the copy for the layout comparison, where a
 * table style's paragraph spacing is spelled out on the table's paragraphs (Word applies it, the reference does not).
 */
export function officeVisibleDocx(fixturePath: string, layout = false): string {
	const st = statSync(fixturePath);
	const key = createHash('sha1').update(`${fixturePath}:${st.size}:${st.mtimeMs}${layout ? ':layout' : ''}`).digest('hex');
	mkdirSync(CACHE, { recursive: true });
	const out = join(CACHE, `${key}.docx`);
	const marker = join(CACHE, `${key}.unchanged`);
	if (existsSync(out)) {
		officeVisibleChanged.add(fixturePath);
		return out;
	}
	if (existsSync(marker)) return fixturePath;
	const r = spawnSync('python3', ['-I', SCRIPT, ...(layout ? ['--layout'] : []), fixturePath, out], { encoding: 'utf8' });
	if (r.status !== 0) throw new Error(`office_visible_docx failed on ${fixturePath}: ${r.stderr}`);
	if (r.stdout.trim() === 'changed') {
		officeVisibleChanged.add(fixturePath);
		return out;
	}
	spawnSync('touch', [marker]);
	return fixturePath;
}
