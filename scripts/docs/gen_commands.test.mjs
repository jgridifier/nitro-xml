// Catches: docs/COMMANDS.md or docs/SHORTCUTS.md drifting from the command tables and shortcut map in code
// SPDX-License-Identifier: MIT
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { ROOT, IDS_PATH, readSources, render, renderIds } from './gen_commands.mjs';

const GEN = join(ROOT, 'scripts/docs/gen_commands.mjs');
const committed = {
  commands: readFileSync(join(ROOT, 'docs/COMMANDS.md'), 'utf8'),
  shortcuts: readFileSync(join(ROOT, 'docs/SHORTCUTS.md'), 'utf8'),
};

test('CLI output matches the committed docs', () => {
  const dir = mkdtempSync(join(tmpdir(), 'gen-commands-'));
  try {
    execFileSync(process.execPath, [GEN, dir], { stdio: 'pipe' });
    assert.equal(readFileSync(join(dir, 'COMMANDS.md'), 'utf8'), committed.commands);
    assert.equal(readFileSync(join(dir, 'SHORTCUTS.md'), 'utf8'), committed.shortcuts);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('the extension API id list matches the command tables', () => {
	// Catches: the loader's built-in id and shortcut list (validation for executeCommand and custom shortcuts) drifting from the tables
	assert.equal(readFileSync(join(ROOT, IDS_PATH), 'utf8'), renderIds(readSources()));
});

test('known commands and shortcuts are documented', () => {
  assert.match(committed.commands, /^\| insert\.shape \| Shape \| — \| no \|$/m);
  assert.match(committed.commands, /^\| home\.autosum \| AutoSum \| — \| no \|$/m);
  assert.match(committed.shortcuts, /^\| pptx \| Mod\+M \| insert\.slide \| New Slide \|$/m);
});

test('an extra command in code produces a docs diff', () => {
  const sources = readSources();
  const anchor = 'pptx_cmd!("file.save", "Save", Some("Ctrl+S"), true),';
  assert.ok(sources.pptx.includes(anchor), 'anchor row missing from pptx command table');
  const base = render(sources);
  const extra = render({
    ...sources,
    pptx: sources.pptx.replace(anchor, `${anchor}\n    pptx_cmd!("fixture.extra", "Extra", None, false),`),
  });
  assert.notEqual(extra.commands, base.commands);
  assert.match(extra.commands, /^\| fixture\.extra \| Extra \| — \| yes \|$/m);
  assert.equal(base.commands, committed.commands);
});
