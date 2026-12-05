// SPDX-License-Identifier: MIT
// Catches: React callbacks declared but not receiving the element's event detail
// (nitro-change/-hyperlink/-mode), theme not forwarded, and handle methods not
// delegating to the element.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

const source = readFileSync(new URL('../src/NitroViewer.tsx', import.meta.url), 'utf8');
const js = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX } }).outputText;

async function mount(props) {
  const listeners = new Map();
  const calls = [];
  const el = {
    rev: [], style: {}, setAttribute() {}, remove() {},
    addEventListener: (t, fn) => listeners.set(t, fn),
    removeEventListener: t => listeners.delete(t),
    loadBuffer: async () => {},
    getSelection: async () => ({ format: 'docx' }),
    getContent: async o => ({ schema: 1, opts: o }),
    getRange: async (a, o) => ({ range: a, opts: o }),
    getRevisions: async () => ({ schema: 1, count: 0, revisions: [] }),
    acceptRevision: async id => { el.rev.push(['acceptRevision', id]); },
    rejectRevision: async id => { el.rev.push(['rejectRevision', id]); },
    acceptAll: async () => { el.rev.push(['acceptAll']); },
    rejectAll: async () => { el.rev.push(['rejectAll']); },
    getPosition: () => ({ page: 2, scrollTop: 0, scrollLeft: 0 }),
    setPosition: async p => { calls.push(['setPosition', p]); },
    reload: async (b, o) => { calls.push(['reload', o]); },
  };
  let handle, n = 0;
  const react = {
    forwardRef: fn => fn,
    useRef: v => ({ current: n++ === 0 ? { replaceChildren() {} } : v }),
    useEffect: fn => { fn(); },
    useImperativeHandle: (_, fn) => { handle = fn(); },
  };
  const loader = { checkInputSize() {}, defineNitroXlsx() {}, defineNitroDocx() {}, defineNitroPptx() {} };
  const exports = {};
  const prev = globalThis.document;
  globalThis.document = { createElement: () => el };
  try {
    new Function('require', 'exports', js)(name => {
      if (name === 'react') return react;
      if (name === 'react/jsx-runtime') return { jsx: () => ({}) };
      if (name === 'nitro-xml/loader') return loader;
      throw new Error(name);
    }, exports);
    exports.NitroViewer({ file: new ArrayBuffer(0), fileName: 'a.docx', ...props }, {});
    await new Promise(r => setImmediate(r));
  } finally { globalThis.document = prev; }
  return { el, listeners, handle, calls };
}

test('element events reach the React callbacks with their detail', async () => {
  const seen = [];
  const { el, listeners } = await mount({
    onProgress: p => seen.push(['progress', p]),
    onLoad: target => seen.push(['load', target]),
    onDirtyChange: d => seen.push(['dirty', d]),
    onHyperlink: l => seen.push(['link', l]),
    onModeChange: m => seen.push(['mode', m]),
  });
  listeners.get('nitro-progress')({ detail: { phase: 'parse', loaded: 1, total: 4 } });
  listeners.get('nitro-load')({ detail: {} });
  listeners.get('nitro-change')({ detail: { dirty: true } });
  listeners.get('nitro-hyperlink')({ detail: { href: 'https://x.test', text: 'x' } });
  listeners.get('nitro-mode')({ detail: { readonly: false } });
  assert.deepEqual(seen, [
    ['progress', { phase: 'parse', loaded: 1, total: 4 }],
    ['load', el],
    ['dirty', true],
    ['link', { href: 'https://x.test', text: 'x' }],
    ['mode', { readonly: false }],
  ]);
});

test('theme is forwarded and handle methods delegate to the element', async () => {
  const { el, handle, calls } = await mount({ theme: { accent: '#0b6e4f' } });
  assert.deepEqual(el.theme, { accent: '#0b6e4f' });
  assert.deepEqual(await handle.getSelection(), { format: 'docx' });
  assert.deepEqual(await handle.getContent({ limit: 5 }), { schema: 1, opts: { limit: 5 } });
  assert.deepEqual(await handle.getRange('A1:B2', { formulas: true }), { range: 'A1:B2', opts: { formulas: true } });
  assert.equal((await handle.getRevisions()).schema, 1);
  await handle.acceptRevision('7');
  await handle.rejectRevision('8');
  await handle.acceptAll();
  await handle.rejectAll();
  assert.deepEqual(el.rev, [['acceptRevision', '7'], ['rejectRevision', '8'], ['acceptAll'], ['rejectAll']]);
  assert.equal(handle.getPosition().page, 2);
  await handle.setPosition({ page: 3 });
  await handle.reload(new Uint8Array(1), { keepPosition: false });
  assert.deepEqual(calls, [['setPosition', { page: 3 }], ['reload', { keepPosition: false }]]);
});

test('handle methods reject with NITRO_NOT_READY before the element exists', async () => {
  const { handle } = await mount({ file: null });
  assert.throws(() => handle.getPosition(), { code: 'NITRO_NOT_READY' });
});
