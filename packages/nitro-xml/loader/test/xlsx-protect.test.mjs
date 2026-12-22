// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { tabsFor } from "../lazy/ribbon/commands.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const engine = read("../../../../rs/crates/nitro-xml-xlsx/src/edit/protection.rs");
const dialog = read("../lazy/xlsx-protect.js");

describe("Protect Sheet", () => {
  it("offers only what the engine knows, and all it acts on", () => {
    // Catches: a tick in the dialog under a name the engine refuses, or an allowance it honours that nobody can give.
    const flags = [...engine.match(/const FLAGS[\s\S]*?\];/)[0].matchAll(/\("(\w+)"/g)].map((m) => m[1]);
    const offered = [...dialog.match(/const ALLOW = \[[\s\S]*?\n\];/)[0].matchAll(/\["(\w+)"/g)].map((m) => m[1]);
    assert.deepEqual(flags.filter((f) => !f.startsWith("select")).sort(), offered.sort());
  });

  it("is on Review and on Home > Format, with Lock Cell", () => {
    // Catches: one control object shared by two tabs, whose second key makes the first button dead.
    const tabs = tabsFor("xlsx", "Sheet", true);
    const all = (t) => tabs[t].flatMap((g) => [...(g.big || []), ...(g.rows || []).flat()]);
    const review = all("Review").find((x) => x.c === "review.protect-sheet");
    const menu = all("Home").find((x) => (x.m || []).some((m) => m.c === "format.lock-cell")).m;
    const entry = menu.find((m) => m.c === "review.protect-sheet");
    assert.ok(review.prot && entry.prot);
    assert.notEqual(review.k, entry.k);
  });
});
