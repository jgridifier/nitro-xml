// SPDX-License-Identifier: MIT
// Catches: two loader modules storing different state under the same `_private` property name on the viewer element
// (#1016 `_ra` clobbered the docx comment-author getter; #1035 `_nxp` clobbered the input proxy so `el.print()` threw).
//
// Static scan of every loader .js file (eager and lazy) for private (`_name`) properties that are written on an object:
//   recv._x = / ||= / ??= / += / ++ ...   recv is el | host | root | this | self
//   Object.defineProperty(recv, "_x", ...)
//   get _x() / set _x(v) / _x(...) {      class accessors and methods in the element class files
// Names are grouped per object kind, because `this` means different objects in different files:
//   element  : the viewer element (el, host, root everywhere; `this` in the element classes and the files below)
//   wdoc     : WorkerDocument (`this` in worker-host.js and its prototype patches)
//   dsession : DocumentSession (`this` in session.js and session-tick.js)
//   worker   : the worker global (`self` in worker.js)
// Rules: (1) one module owns a name; a second writer fails unless the name is in SHARED with that module listed.
// (2) a new name of 3 chars or fewer, "_" included, fails unless frozen in SHORT_FROZEN.
// To add a property: pick a descriptive name (see lazy/README.md). To share one: add it to SHARED with owner and writers.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const KIND_BY_FILE = {
  'worker-host.js': 'wdoc', 'lazy/wd-layout.js': 'wdoc', 'lazy/wp.js': 'wdoc', 'lazy/recovery.js': 'wdoc',
  'session.js': 'dsession', 'lazy/session-tick.js': 'dsession',
  'worker.js': 'worker',
  'element.js': 'element', 'docx-element.js': 'element', 'xlsx-element.js': 'element', 'pptx-element.js': 'element',
  'lazy/shell-bind.js': 'element', 'lazy/host-ribbon.js': 'element',
};
const ELEMENT_CLASS_FILES = ['element.js', 'docx-element.js', 'xlsx-element.js', 'pptx-element.js'];

/**
 * Names several modules legitimately write. owner = the module that defines the state; writers = the only other
 * modules allowed to write it (reset, wrap or hand-off), with the reason. Reads are never checked.
 * Key: `<kind>:<name>`.
 */
const SHARED = {
  'element:_tc': { owner: 'element.js', writers: [{ file: 'lazy/load-url.js', why: 'each document starts from its own file setting' }, { file: 'lazy/docx-track.js', why: 'ribbon toggle changes this document only' }, { file: 'lazy/docx-review.js', why: 'seeds the toggle from the file' }] },
  'element:_d': { owner: 'element.js', writers: [{ file: 'lazy/load-url.js', why: 'swaps the document on loadUrl()' }] },
  'element:_raf': { owner: 'element.js', writers: [{ file: 'lazy/load-url.js', why: 'resets the paint scheduler on a new document' }, { file: 'lazy/host-position.js', why: 'cancels the pending frame on reload' }] },
  'element:_rd': { owner: 'element.js', writers: [{ file: 'lazy/load-url.js', why: 'resets the paint scheduler on a new document' }] },
  'element:_rr': { owner: 'element.js', writers: [{ file: 'lazy/load-url.js', why: 'resets the paint scheduler on a new document' }] },
  'element:_tick': { owner: 'element.js', writers: [{ file: 'lazy/xlsx-selection.js', why: 'wraps the method to suppress grid repaints during selection' }] },
  'element:_hl': { owner: 'lazy/host-highlights.js', writers: [{ file: 'element.js', why: 'clears the cache on teardown' }] },
  'element:_dy': { owner: 'lazy/dh.js', writers: [{ file: 'lazy/host-position.js', why: 'clears dirty after reload' }] },
  'element:_rvAt': { owner: 'lazy/docx-review.js', writers: [{ file: 'lazy/ribbon/index.js', why: 'adjusts the review cursor after accept/reject' }] },
  'element:_rvSel': { owner: 'lazy/docx-review.js', writers: [{ file: 'lazy/ribbon/index.js', why: 'clears the pending change after accept/reject' }] },
  'element:_emb': { owner: 'lazy/embedded/index.js', writers: [{ file: 'lazy/view/index.js', why: 'mode=view mounts into the same slot; the two modes are mutually exclusive' }] },
  'element:_frameChrome': { owner: 'lazy/ribbon/index.js', writers: [{ file: 'lazy/office-frame.js', why: 'mode=full: no engine ribbon while the frame is still being fetched' }] },
  'element:_tabFree': { owner: 'lazy/shell-bind.js', writers: [{ file: 'lazy/input-proxy.js', why: 'clears the one-shot Tab pass-through' }] },
  'element:_nxFreshBox': { owner: 'lazy/ribbon/place.js', writers: [{ file: 'lazy/pptx-caret.js', why: 'consumes the flag once the box has text' }] },
  'element:_versionTag': { owner: 'lazy/cosave.js', writers: [{ file: 'lazy/load-url.js', why: 'each opened document starts from its own storage version (#698)' }] },
  'element:_mergeBase': { owner: 'lazy/cosave.js', writers: [{ file: 'lazy/load-url.js', why: 'each opened document is its own merge base (#698)' }] },
  'element:_pg': { owner: 'lazy/states.js', writers: [{ file: 'lazy/view/states.js', why: 'view-mode loading state, called from states.js' }] },
  'wdoc:_viewerReloadAttempted': { owner: 'worker-host.js', writers: [{ file: 'lazy/recovery.js', why: 'recovery state machine' }] },
  'wdoc:_editRecoveryAttempted': { owner: 'worker-host.js', writers: [{ file: 'lazy/recovery.js', why: 'recovery state machine' }] },
  'wdoc:_replayingJournal': { owner: 'worker-host.js', writers: [{ file: 'lazy/recovery.js', why: 'recovery state machine' }] },
  'wdoc:_fatalError': { owner: 'worker-host.js', writers: [{ file: 'lazy/recovery.js', why: 'recovery state machine' }] },
  'wdoc:_worker': { owner: 'worker-host.js', writers: [{ file: 'lazy/recovery.js', why: 'swaps the worker after a crash' }] },
  'wdoc:_pendingLayoutReqs': { owner: 'worker-host.js', writers: [{ file: 'lazy/wd-layout.js', why: 'prototype patch that owns layout read-back' }] },
  'wdoc:_measureCanvas': { owner: 'worker-host.js', writers: [{ file: 'lazy/wd-layout.js', why: 'prototype patch that owns layout read-back' }] },
  'dsession:_canvas': { owner: 'session.js', writers: [{ file: 'lazy/session-tick.js', why: 'tick() options override' }] },
  'dsession:_root': { owner: 'session.js', writers: [{ file: 'lazy/session-tick.js', why: 'tick() options override' }] },
  'dsession:_openFrameApplied': { owner: 'session.js', writers: [{ file: 'lazy/session-tick.js', why: 'first-tick bookkeeping' }] },
};

/**
 * Names of 3 characters or fewer that already existed. Frozen: no new short name may be added, and a frozen name may
 * only be written by its owner (or a SHARED writer).
 */
const SHORT_FROZEN = {
  'element:_ok': 'element.js',
  'element:_ao': 'element.js',
  'element:_tc': 'element.js',
  'element:_ra': 'element.js',
  'element:_tk': 'element.js',
  'element:_d': 'element.js',
  'element:_ro': 'element.js',
  'element:_m': 'element.js',
  'element:_c': 'element.js',
  'element:_r': 'element.js',
  'element:_v': 'element.js',
  'element:_s': 'element.js',
  'element:_bx': 'element.js',
  'element:_pr': 'element.js',
  'element:_rd': 'element.js',
  'element:_rr': 'element.js',
  'element:_st': 'element.js',
  'element:_hl': 'lazy/host-highlights.js',
  'element:_ch': 'element.js',
  'element:_wp': 'element.js',
  'element:_tm': 'element.js',
  'element:_th': 'element.js',
  'element:_em': 'element.js',
  'element:_eA': 'lazy/dh.js',
  'element:_eC': 'lazy/dh.js',
  'element:_eN': 'lazy/dh.js',
  'element:_dy': 'lazy/dh.js',
  'element:_dT': 'lazy/dh.js',
  'element:_cm': 'lazy/docx-comments.js',
  'element:_rt': 'lazy/load-url.js',
  'element:_pg': 'lazy/states.js',
  'wdoc:_eR': 'lazy/wp.js',
  'wdoc:_eq': 'lazy/wp.js',
  'wdoc:_er': 'lazy/wp.js',
  'wdoc:_xf': 'lazy/wp.js',
  'wdoc:_ro': 'worker-host.js',
  'wdoc:_t': 'worker-host.js',
};

function walk(dir, out = []) {
  for (const f of readdirSync(dir).sort()) {
    const p = join(dir, f);
    if (statSync(p).isDirectory()) { if (f !== 'test' && f !== 'node_modules') walk(p, out); }
    else if (f.endsWith('.js') && !f.endsWith('.d.ts')) out.push(p);
  }
  return out;
}

const WRITE = /\b(el|host|root|this|self)\._([A-Za-z0-9$]+)\s*(?:=(?![=>])|\|\|=|\?\?=|&&=|[+\-*]=|\+\+|--)/g;
const DEFINE = /Object\.defineProperty\(\s*(el|host|root|this|self)\s*,\s*["'`]_([A-Za-z0-9$]+)["'`]/g;
const ACCESSOR = /^\s*(?:static\s+)?(?:async\s+)?(?:get\s+|set\s+)?_([A-Za-z0-9$]+)\s*\([^)]*\)\s*\{/;

export function scan(files = walk(ROOT).map((p) => [relative(ROOT, p).split(sep).join('/'), readFileSync(p, 'utf8')])) {
  /** key `<kind>:_name` -> Map(file -> first "file:line") */
  const writes = new Map();
  const add = (kind, name, file, line) => {
    const key = `${kind}:_${name}`;
    if (!writes.has(key)) writes.set(key, new Map());
    const m = writes.get(key);
    // The four element class files are one class hierarchy (subclass overrides of _ok, _ao, _css ...), so one module.
    const mod = ELEMENT_CLASS_FILES.includes(file) ? 'element.js' : file;
    if (!m.has(mod)) m.set(mod, `${file}:${line}`);
  };
  for (const [file, text] of files) {
    text.split('\n').forEach((raw, i) => {
      const line = raw.trim();
      if (line.startsWith('//') || line.startsWith('*') || line.startsWith('/*')) return;
      for (const re of [WRITE, DEFINE]) {
        re.lastIndex = 0;
        for (let m; (m = re.exec(raw));) {
          const recv = m[1];
          const kind = recv === 'this' || recv === 'self' ? (KIND_BY_FILE[file] ?? `other:${file}`) : 'element';
          add(kind, m[2], file, i + 1);
        }
      }
      if (ELEMENT_CLASS_FILES.includes(file)) {
        const m = ACCESSOR.exec(raw);
        if (m) add('element', m[1], file, i + 1);
      }
    });
  }
  return writes;
}

export function check(writes, shared = SHARED, shortFrozen = SHORT_FROZEN) {
  const problems = [];
  for (const [key, byFile] of writes) {
    const name = key.slice(key.indexOf(':') + 1);
    const files = [...byFile.keys()];
    const sh = shared[key];
    if (files.length > 1) {
      const allowed = sh ? new Set([sh.owner, ...sh.writers.map((w) => w.file)]) : null;
      if (!sh) {
        const sites = [...byFile.values()].join(' and ');
        problems.push(`${name} is written by ${files.length} modules: ${sites}. Rename one (descriptive, e.g. _nxFeatureThing) or register it in SHARED with an owner.`);
      } else {
        for (const f of files) if (!allowed.has(f)) problems.push(`${name} is owned by ${sh.owner} but also written at ${byFile.get(f)}; rename it there or add the file to SHARED writers with a reason.`);
      }
    }
    if (name.length <= 3) {
      const owner = shortFrozen[key];
      if (!owner) problems.push(`${name} (${[...byFile.values()].join(', ')}) is ${name.length} characters, "_" included. Use a descriptive name; new short names are not allowed.`);
      else if (!files.every((f) => f === owner || (sh && (sh.owner === f || sh.writers.some((w) => w.file === f))))) problems.push(`${name} is frozen with owner ${owner} but written at ${[...byFile.values()].join(', ')}.`);
    }
  }
  for (const key of Object.keys(shared)) if (!writes.get(key)?.has(shared[key].owner)) problems.push(`SHARED ${key} lists owner ${shared[key].owner} but that file does not write it; fix or drop the entry.`);
  for (const key of Object.keys(shortFrozen)) if (!writes.has(key)) problems.push(`SHORT_FROZEN ${key} is no longer written anywhere; drop it.`);
  return problems;
}

test('private property names on the viewer element are unique per module, descriptive, and shared only by registration', () => {
  const problems = check(scan());
  assert.deepEqual(problems, [], `\n${problems.join('\n')}\n`);
});
