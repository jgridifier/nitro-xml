// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { CONTEXT_TABS, tabsFor } from "../lazy/ribbon/commands.js";
import { suggest } from "../lazy/xlsx-sparklines.js";

const engine = readFileSync(new URL("../../../../rs/crates/nitro-xml-xlsx/src/edit/sparkline_ops.rs", import.meta.url), "utf8");

describe("Sparklines", () => {
  it("offers the cells beside the numbers", () => {
    // Catches: a place on top of the data, or one with another number of cells than the data has rows.
    assert.deepEqual(suggest("B2:M8"), { data: "B2:M8", location: "N2:N8" });
    assert.deepEqual(suggest("$Y$3:$Z$3"), { data: "Y3:Z3", location: "AA3" });
    assert.deepEqual(suggest("C2:C9"), { data: "C2:C9", location: "C10" });
    assert.deepEqual(suggest("F4"), { data: "", location: "F4" });
    assert.deepEqual(suggest(""), { data: "", location: "" });
  });

  it("ticks its checks from what the engine reports", () => {
    // Catches: a check bound to a name the engine's state does not have, which would never be ticked.
    assert.equal(CONTEXT_TABS.Sparkline, "spark");
    const reported = new Set([...engine.match(/pub fn state_at[\s\S]*?\n\}/)[0].matchAll(/"(\w+)":/g)].map((m) => m[1]));
    const all = tabsFor("xlsx", "Sheet", true).Sparkline.flatMap((g) => [...g.big, ...g.rows.flat()]);
    const checks = all.filter((x) => x.cb);
    assert.equal(checks.length, 8);
    for (const x of checks) assert.ok(reported.has(x.st), `${x.l}: ${x.st}`);
  });
});
