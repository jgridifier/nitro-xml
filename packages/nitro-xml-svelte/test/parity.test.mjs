#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// Catches: the Svelte wrapper silently lacking a prop, callback, handle member
// or SSR safety that the shared wrapper contract (#749) requires.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { compile } from "svelte/compiler";
import { render } from "svelte/server";

const HERE = dirname(fileURLToPath(import.meta.url));
const contract = JSON.parse(readFileSync(join(HERE, "../../nitro-xml/wrapper-contract.json"), "utf8"));
const dts = readFileSync(join(HERE, "../src/NitroViewer.svelte.d.ts"), "utf8");
const source = readFileSync(join(HERE, "../src/NitroViewer.svelte"), "utf8");
const readme = readFileSync(join(HERE, "../README.md"), "utf8");
const pkg = JSON.parse(readFileSync(join(HERE, "../package.json"), "utf8"));
const core = JSON.parse(readFileSync(join(HERE, "../../nitro-xml/package.json"), "utf8"));

const block = (name) => {
  const m = new RegExp(`export type ${name} = \\{([\\s\\S]*?)\\n\\};`).exec(dts);
  assert.ok(m, `${name} not found in NitroViewer.svelte.d.ts`);
  return m[1];
};
const propsDts = block("NitroViewerProps");
const handleDts = block("NitroViewerHandle");
const declares = (body, name) => new RegExp(`(^|\\n)\\s*(readonly )?${name}\\??\\s*[:(]`).test(body);

const client = compile(source, { generate: "client", filename: "NitroViewer.svelte" }).js.code;
const exportsOf = /var \$\$exports = \{([\s\S]*?)\};/.exec(client)?.[1] ?? "";

test("contract JSON has the documented shape", () => {
  assert.equal(contract.schema, 1);
  for (const e of [...contract.props, ...contract.events, ...contract.methods]) assert.ok(e.name && e.type, JSON.stringify(e));
});

for (const e of [...contract.props, ...contract.events]) {
  test(`NitroViewerProps declares ${e.name}`, () => assert.ok(declares(propsDts, e.name), `missing ${e.name}`));
  test(`component destructures ${e.name} from $props`, () => {
    assert.match(source, new RegExp(`\\b${e.name}\\b`), `${e.name} not read by the component`);
  });
}

for (const e of contract.events.filter((e) => e.element && e.element !== "error")) {
  test(`${e.name} is wired to the ${e.element} element event`, () => {
    assert.ok(source.includes(`"${e.element}"`), `never listens for ${e.element}`);
    assert.match(source, new RegExp(`${e.name}\\?\\.\\(`), `${e.name} is not called from a listener`);
  });
}

for (const m of contract.methods) {
  test(`bind:this handle exposes ${m.name}`, () => {
    assert.ok(declares(handleDts, m.name), `NitroViewerHandle is missing ${m.name}`);
    assert.match(exportsOf, new RegExp(`\\b${m.name}\\b`), `compiled component does not export ${m.name}`);
  });
}

test("theme and live readonly reach the element", () => {
  assert.match(source, /element\.theme\s*=/);
  assert.match(source, /element\.readonly\s*=/);
});

test("SSR render touches no DOM globals and emits only the host div", async () => {
  // Catches: window/document access at import or server render (SvelteKit SSR crash).
  assert.equal(typeof globalThis.window, "undefined");
  assert.equal(typeof globalThis.document, "undefined");
  const dir = mkdtempSync(join(HERE, "../.ssr-"));
  try {
    const out = join(dir, "NitroViewer.js");
    writeFileSync(out, compile(source, { generate: "server", filename: "NitroViewer.svelte" }).js.code);
    const { default: Viewer } = await import(pathToFileURL(out).href);
    const { body } = render(Viewer, { props: { file: new Uint8Array(4), fileName: "a.xlsx", class: "x" } });
    assert.match(body, /<div class="x"><\/div>/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("README documents every contract entry", () => {
  for (const e of [...contract.props, ...contract.events, ...contract.methods]) {
    assert.ok(readme.includes(`\`${e.name}\``), `README is missing ${e.name}`);
  }
});

test("package pins the matching engine release", () => {
  assert.equal(pkg.version, core.version);
  assert.equal(pkg.dependencies["nitro-xml"], `^${core.version}`);
});

test("slide show methods reject with unsupported_format instead of reporting not-ready on non-pptx", () => {
  // Catches: startSlideShow on an xlsx/docx element surfacing NITRO_NOT_READY or a TypeError instead of unsupported_format.
  assert.match(source, /unsupported_format/);
  assert.match(source, /typeof element\[name\] !== "function"/);
});

test("Go To methods hand the element's promise straight back, so its error code reaches the host", () => {
  // Catches: getNames, goTo, recentGoTo or goToSpecial wrapped in a catch that swallows the element's rejection or its code
  for (const [name, args] of [["getNames", ""], ["goTo", "target"], ["recentGoTo", ""], ["goToSpecial", "spec"]]) {
    const line = new RegExp(`export const ${name} = \\(${args}\\) => live\\("${name}"\\)\\(${args}\\);`);
    assert.match(source, line, `${name} must be a bare delegate to the element`);
  }
});
