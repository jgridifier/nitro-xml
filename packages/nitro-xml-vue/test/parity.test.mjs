// SPDX-License-Identifier: MIT
// Catches: the Vue wrapper silently lacking a prop, event or handle method that
// the shared wrapper contract (#749) requires; window access at import / SSR.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createSSRApp } from "vue";
import { renderToString } from "vue/server-renderer";

const HERE = dirname(fileURLToPath(import.meta.url));
const contract = JSON.parse(readFileSync(join(HERE, "../../nitro-xml/wrapper-contract.json"), "utf8"));
const dts = readFileSync(join(HERE, "../dist/NitroViewer.d.ts"), "utf8");
const js = readFileSync(join(HERE, "../dist/NitroViewer.js"), "utf8");

assert.equal(typeof globalThis.window, "undefined", "test must run without a DOM");
const { NitroViewer } = await import("../dist/index.js");

// Vue spelling of the contract's React-style names: `file` is `src`; `onFooBar` is `foo-bar`.
const prop = (n) => (n === "file" ? "src" : n);
const event = (n) => n.replace(/^on/, "").replace(/[A-Z]/g, (c, i) => (i ? "-" : "") + c.toLowerCase());
const handleDts = /export type NitroViewerHandle = \{([\s\S]*?)\n\};/.exec(dts)?.[1] ?? "";

for (const p of contract.props) {
  test(`prop ${p.name} -> ${prop(p.name)}`, () => {
    assert.ok(prop(p.name) in NitroViewer.props, `NitroViewer lacks prop ${prop(p.name)}`);
  });
}

for (const e of [...contract.events, ...contract.deferred.filter((d) => d.name.startsWith("on"))]) {
  test(`event ${e.name} -> @${event(e.name)}`, () => {
    assert.ok(NitroViewer.emits.includes(event(e.name)), `NitroViewer does not emit ${event(e.name)}`);
  });
}

for (const e of [...contract.events.filter((e) => e.element), ...contract.deferred]) {
  if (e.element === "error") continue;
  test(`${e.element} is listened for`, () => {
    assert.ok(js.includes(`"${e.element}"`), `compiled NitroViewer never listens for ${e.element}`);
  });
}

for (const m of contract.methods) {
  test(`handle exposes ${m.name}`, () => {
    assert.match(handleDts, new RegExp(`(^|\\n)\\s*(readonly )?${m.name}\\??\\s*[:(]`), `handle is missing ${m.name}`);
    assert.ok(js.includes(m.name), `${m.name} not implemented`);
  });
}

test("theme and live readonly reach the element", () => {
  assert.ok(/\.theme\s*=/.test(js));
  assert.ok(/\.readonly\s*=/.test(js));
});

test("SSR renders a plain host div without window or WASM", async () => {
  const html = await renderToString(createSSRApp(NitroViewer, { src: "/x.xlsx" }));
  assert.equal(html, "<div></div>");
});
