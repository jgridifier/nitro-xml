// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { CONTEXT_TABS, tabsFor } from "../lazy/ribbon/commands.js";
import { refusalTitle } from "../lazy/xlsx-refusal.js";

const engine = readFileSync(new URL("../../../../rs/crates/nitro-xml-xlsx/src/edit/table_design.rs", import.meta.url), "utf8");
const controls = () => tabsFor("xlsx", "Sheet", true)["Table Design"].flatMap((g) => [...g.big, ...g.rows.flat()]);

describe("Excel's Table Design tab", () => {
  it("ticks its checks from what the engine reports", () => {
    // Catches: a check bound to a name the engine's table state does not have, which would never be ticked.
    assert.equal(CONTEXT_TABS["Table Design"], "table");
    const reported = new Set([...engine.match(/fn options_json[\s\S]*?\}\)\n\}/)[0].matchAll(/"(\w+)":/g)].map((m) => m[1]));
    const checks = controls().filter((x) => x.cb);
    assert.equal(checks.length, 7);
    for (const x of checks) assert.ok(reported.has(x.xt), `${x.l}: ${x.xt}`);
  });

  it("keeps Home's gallery and its own apart", () => {
    // Catches: one list of styles shared by two buttons, where the second ribbon page takes the keys of the first and its
    // tiles go dead; and Convert to Range listed twice on the tab.
    const tabs = tabsFor("xlsx", "Sheet", true);
    const home = tabs.Home.flatMap((g) => [...g.big, ...g.rows.flat()]).find((x) => x.tid === "home.format-as-table");
    const own = controls().find((x) => x.tid === "table.styles");
    assert.equal(own.m.length, 60);
    assert.equal(home.m.length, 61);
    assert.notEqual(own.m[0].k, home.m[0].k);
  });

  it("says why a change was refused, except where a dialog does", () => {
    // Catches: a refused table name that only goes to the console, or a second box over the Resize Table dialog.
    assert.equal(refusalTitle("table.name=two words", "table_name"), "Table Design");
    assert.equal(refusalTitle("table.total-row", "edit_failed"), "Table Design");
    assert.equal(refusalTitle("table.resize=A2:B3", "table_range"), null);
    assert.equal(refusalTitle("home.font-size=900", "font_size_invalid"), "Font");
    assert.equal(refusalTitle("home.fill-down", "fill_nothing"), null);
  });
});
