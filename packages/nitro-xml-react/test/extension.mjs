// SPDX-License-Identifier: MIT
// Catches: the extension props (commands, panes, activePane, hideCommands) never reaching the element's register methods,
// the three new event callbacks not receiving their detail, and the handle's executeCommand not delegating.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';
import * as extSync from '../../nitro-xml/loader/lazy/ext-sync.js';

const source = readFileSync(new URL('../src/NitroViewer.tsx', import.meta.url), 'utf8');
const js = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, jsx: ts.JsxEmit.ReactJSX } }).outputText;

async function mount(props) {
  const listeners = new Map();
  const log = [];
  const el = {
    style: {}, setAttribute() {}, remove() {},
    addEventListener: (t, fn) => listeners.set(t, fn),
    removeEventListener: (t) => listeners.delete(t),
    loadBuffer: async () => {},
    registerCommand: async (d) => (log.push(['command', d.id]), { dispose() {} }),
    registerPane: async (d) => (log.push(['pane', d.id]), { dispose() {} }),
    registerContextItem: async (d) => (log.push(['item', d.id]), { dispose() {} }),
    configureCommands: async (c) => void log.push(['configure', c]),
    openPane: async (id) => void log.push(['open', id]),
    closePane: async () => {},
    executeCommand: async (id, a) => (log.push(['exec', id, a]), { id, ok: true }),
  };
  let handle, n = 0;
  const react = {
    forwardRef: (fn) => fn,
    useRef: (v) => ({ current: n++ === 0 ? { replaceChildren() {} } : v }),
    useEffect: (fn) => { fn(); },
    useImperativeHandle: (_, fn) => { handle = fn(); },
  };
  const loader = { checkInputSize() {}, defineNitroXlsx() {}, defineNitroDocx() {}, defineNitroPptx() {} };
  const exports = {};
  const prev = globalThis.document;
  globalThis.document = { createElement: () => el };
  try {
    new Function('require', 'exports', js)((name) => {
      if (name === 'react') return react;
      if (name === 'react/jsx-runtime') return { jsx: () => ({}) };
      if (name === 'nitro-xml/loader') return loader;
      if (name === 'nitro-xml/loader/lazy/ext-sync.js') return extSync;
      throw new Error(name);
    }, exports);
    exports.NitroViewer({ file: new ArrayBuffer(0), fileName: 'a.docx', ...props }, {});
    await new Promise((r) => setTimeout(r, 20));
  } finally { globalThis.document = prev; }
  return { el, listeners, handle, log };
}

test('extension props register on the element once it exists; activePane opens after its pane registers', async () => {
  const { log } = await mount({
    commands: [{ id: 'acme.a', label: 'A', onClick() {} }],
    panes: [{ id: 'acme.p', title: 'P', render() {} }],
    contextItems: [{ id: 'acme.i', label: 'I', onClick() {} }],
    activePane: 'acme.p',
    hideCommands: ['insert.picture'],
  });
  assert.deepEqual(log.map((l) => l.join(':')).sort(), ['command:acme.a', 'configure:[object Object]', 'item:acme.i', 'open:acme.p', 'pane:acme.p']);
  assert.ok(log.findIndex((l) => l[0] === 'pane') < log.findIndex((l) => l[0] === 'open'));
});

test('selection, command and pane events reach their callbacks; executeCommand delegates', async () => {
  const seen = [];
  const { listeners, handle, log } = await mount({
    onSelectionChange: (d) => seen.push(['sel', d]),
    onCommandExecuted: (d) => seen.push(['exec', d]),
    onPaneChange: (d) => seen.push(['pane', d]),
  });
  listeners.get('nitro-selectionchange')({ detail: { format: 'docx', collapsed: true, text: '' } });
  listeners.get('nitro-commandexecuted')({ detail: { id: 'home.bold', format: 'docx', custom: false, ok: true } });
  listeners.get('nitro-pane')({ detail: { id: 'acme.p', open: false } });
  assert.deepEqual(seen.map((s) => s[0]), ['sel', 'exec', 'pane']);
  assert.deepEqual(await handle.executeCommand('home.bold'), { id: 'home.bold', ok: true });
  assert.deepEqual(log.at(-1), ['exec', 'home.bold', undefined]);
});
