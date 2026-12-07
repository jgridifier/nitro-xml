// Catches: an xlsx Office frame (state strip, no [data-a="cmd"] controls) staying disabled forever, or an empty pre-load chrome counting as ready.
import test from "node:test";
import assert from "node:assert/strict";
import { cmdReader, ready } from "../lazy/cmd-state.js";

const chrome = (strip, cmds = false) => ({
  querySelector: (s) => (s === ".nx-cs" ? strip : s === '[data-a="cmd"]' && cmds ? {} : null),
});

test("readiness follows the command-state source", () => {
  assert.equal(ready(null), false);
  assert.equal(ready(chrome(null)), false);
  assert.equal(ready(chrome({ dataset: { cs: "" } })), false);
  assert.equal(ready(chrome(null, true)), true);
  const strip = { dataset: { cs: "home.bold:7 home.italic:1" } };
  assert.equal(ready(chrome(strip)), true);
  const rd = cmdReader(chrome(strip));
  assert.deepEqual(rd("home.bold"), { has: true, dis: false, on: true, pr: true });
  assert.equal(rd("home.italic").dis, false);
  assert.equal(rd("home.nope").has, false);
});
