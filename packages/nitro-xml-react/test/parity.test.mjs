#!/usr/bin/env node
// SPDX-License-Identifier: MIT
// Catches: the React wrapper silently lacking a prop, event or handle method
// that the shared wrapper contract (#749) requires, or a README that drifted.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { renderReadme, README, CONTRACT } from "../scripts/gen-readme-props.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const contract = JSON.parse(readFileSync(CONTRACT, "utf8"));
const dts = readFileSync(join(HERE, "../dist/NitroViewer.d.ts"), "utf8");
const js = readFileSync(join(HERE, "../dist/NitroViewer.js"), "utf8");

const block = (name) => {
  const m = new RegExp(`export type ${name} = \\{([\\s\\S]*?)\\n\\};`).exec(dts);
  assert.ok(m, `${name} not found in NitroViewer.d.ts`);
  return m[1];
};
const propsDts = block("NitroViewerProps");
const handleDts = block("NitroViewerHandle");
const declares = (body, name) => new RegExp(`(^|\\n)\\s*(readonly )?${name}\\??\\s*[:(]`).test(body);

test("contract JSON has the documented shape", () => {
  assert.equal(contract.schema, 1);
  for (const k of ["props", "events", "methods", "deferred"]) assert.ok(Array.isArray(contract[k]), k);
  for (const e of [...contract.props, ...contract.events, ...contract.methods]) {
    assert.ok(e.name && e.type, `entry needs name and type: ${JSON.stringify(e)}`);
  }
});

for (const p of ["props", "events"]) {
  for (const e of contract[p]) {
    test(`NitroViewerProps declares ${e.name}`, () => {
      assert.ok(declares(propsDts, e.name), `NitroViewerProps is missing ${e.name}`);
    });
  }
}

for (const e of contract.events.filter((e) => e.element && e.element !== "error")) {
  test(`${e.name} is wired to the ${e.element} element event`, () => {
    assert.ok(js.includes(`"${e.element}"`), `compiled NitroViewer never listens for ${e.element}`);
    assert.ok(js.includes(`${e.name}Ref`), `${e.name} is not forwarded from the element listener`);
  });
}

for (const m of contract.methods) {
  test(`NitroViewerHandle exposes ${m.name}`, () => {
    assert.ok(declares(handleDts, m.name), `NitroViewerHandle is missing ${m.name}`);
  });
}

test("theme and live readonly reach the element", () => {
  assert.ok(/\.theme\s*=/.test(js), "theme prop is never assigned to the element");
  assert.ok(/\.readonly\s*=/.test(js), "editable change never toggles element.readonly in place");
});

test("README props tables match the contract", () => {
  const cur = readFileSync(README, "utf8");
  assert.equal(cur, renderReadme(cur, contract), "run node scripts/gen-readme-props.mjs");
});
