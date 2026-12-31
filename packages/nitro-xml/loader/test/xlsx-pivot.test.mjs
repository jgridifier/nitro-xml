// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { CONTEXT_TABS, tabsFor } from "../lazy/ribbon/commands.js";
import { AREAS, autoGroup, homeOf, moved } from "../lazy/xlsx-pivot-pane.js";
import { FUNCTIONS, optionOf } from "../lazy/xlsx-pivot-tools.js";

const engine = (f) => readFileSync(new URL(`../../../../rs/crates/nitro-xml-xlsx/src/${f}`, import.meta.url), "utf8");
const sum = (field) => ({ field, function: "sum", name: `Sum of ${field}` });
const info = () => ({ filters: [4], columns: [], rows: [0, 1, 2], values: [sum(3), sum(5)] });

describe("PivotTable Fields", () => {
  it("puts a dropped field where the line showed", () => {
    // Catches: a chip dragged down landing one place short, a field left on two axes, or a value dragged within Values
    // losing its function and name.
    const drop = (m) => moved(info(), m);
    const rows = (from, to) => drop({ field: info().rows[from], from: { area: "rows", index: from }, to: { area: "rows", index: to } }).rows;
    assert.deepEqual(rows(0, 2), [1, 0, 2]);
    assert.deepEqual(rows(0, 3), [1, 2, 0]);
    assert.deepEqual(rows(2, 0), [2, 0, 1]);
    assert.deepEqual(rows(1, 1), [0, 1, 2]);
    assert.deepEqual(rows(1, 2), [0, 1, 2]);
    const across = drop({ field: 1, from: { area: "rows", index: 1 }, to: { area: "columns", index: 0 } });
    assert.deepEqual([across.rows, across.columns], [[0, 2], [1]]);
    // From the list, a field already in use moves; it is not doubled.
    assert.deepEqual(drop({ field: 4, from: null, to: { area: "rows", index: 1 } }), { ...info(), filters: [], rows: [0, 4, 1, 2] });
    assert.deepEqual(drop({ field: 0, from: null, to: { area: "rows", index: 3 } }).rows, [1, 2, 0]);
    // Values takes a field again, beside its place on an axis.
    assert.deepEqual(drop({ field: 3, from: null, to: { area: "values", index: 2 } }).values, [sum(3), sum(5), { field: 3 }]);
    assert.deepEqual(drop({ field: 5, from: { area: "values", index: 1 }, to: { area: "values", index: 0 } }).values, [sum(5), sum(3)]);
    assert.deepEqual(drop({ field: 3, from: { area: "values", index: 0 }, to: { area: "columns", index: 0 } }), { filters: [4], columns: [3], rows: [0, 1, 2], values: [sum(5)] });
    assert.deepEqual(drop({ field: 1, from: { area: "rows", index: 1 }, to: null }).rows, [0, 2]);
  });

  it("groups dates as they are put in rows or columns, and never again by itself", () => {
    // Catches: a list of every single day, a filter of dates turned into months, or units a person picked thrown away when
    // the field is moved.
    const fields = Array.from({ length: 6 }, (_, i) => ({ name: `F${i}`, dates: [], group: [] }));
    const at = (to, from = null, more = {}) => autoGroup({ ...info(), fields: Object.assign([...fields], { 5: { name: "Date", dates: ["months", "years"], group: [], ...more } }) }, { field: 5, from, to });
    assert.deepEqual(at({ area: "rows", index: 0 }), { group: { Date: ["months", "years"] } });
    assert.deepEqual(at({ area: "columns", index: 0 }), { group: { Date: ["months", "years"] } });
    assert.deepEqual(at({ area: "filters", index: 0 }), {});
    assert.deepEqual(at(null, { area: "values", index: 1 }), {});
    assert.deepEqual(at({ area: "rows", index: 0 }, { area: "columns", index: 0 }), {});
    assert.deepEqual(at({ area: "rows", index: 0 }, null, { group: ["days"] }), {});
    assert.deepEqual(autoGroup({ ...info(), fields }, { field: 5, from: null, to: { area: "rows", index: 0 } }), {});
  });

  it("sends a ticked field home, and speaks the engine's words", () => {
    // Catches: a total of names, an area or a function the engine does not know (the change would be refused).
    assert.equal(homeOf({ numeric: true }), "values");
    assert.equal(homeOf({ numeric: false }), "rows");
    const edit = engine("edit/pivots.rs");
    for (const [area] of AREAS) assert.ok(edit.includes(`"${area}"`), area);
    const known = new Set([...engine("pivot_engine.rs").matchAll(/\(Self::\w+, "(\w+)", "/g)].map((m) => m[1]));
    assert.deepEqual(new Set(FUNCTIONS.map(([f]) => f)), known);
  });
});

describe("PivotTable tabs", () => {
  it("has a working command behind every button", () => {
    // Catches: a button whose command the tools module answers with "not a PivotTable command", or a check that reads a
    // state the grid does not report.
    const tabs = Object.keys(CONTEXT_TABS).filter((t) => CONTEXT_TABS[t] === "pivot");
    assert.deepEqual(tabs, ["PivotTable Analyze", "PivotTable Design"]);
    const all = tabs.flatMap((t) => tabsFor("xlsx", "Sheet", true)[t]).flatMap((g) => [...(g.big || []), ...(g.rows || []).flat()]);
    const ids = all.flatMap((x) => (x.m ? x.m.map((m) => m.c) : [x.c]));
    const own = /^pivot\.(refresh|change-source|field-list|expand|collapse|group|ungroup|calculated-field|clear|remove)$/;
    const tools = readFileSync(new URL("../lazy/xlsx-pivot-tools.js", import.meta.url), "utf8");
    // Insert Slicer is the slicers' own (xlsx-slicer.js).
    for (const id of ids.filter((i) => i !== "insert.slicer")) {
      if (own.test(id)) assert.ok(tools.includes(`"${id}"`), id);
      else {
        const [name, value = ""] = id.slice("pivot.".length).split("=");
        assert.ok(optionOf(name, value, {}), id);
      }
    }
    assert.equal(ids.filter((id) => id.startsWith("pivot.style=PivotStyle")).length, 84);
    const state = engine("edit/pivots.rs").match(/pub fn state_at[\s\S]*?\n\}/)[0];
    for (const x of all.filter((b) => b.pv)) assert.ok(state.includes(`"${x.pv}"`), x.pv);
  });

  it("turns an option over when no value is given", () => {
    // Catches: a check that can be ticked and never unticked.
    assert.deepEqual(optionOf("banded-rows", "", { bandedRows: true }), { bandedRows: false });
    assert.deepEqual(optionOf("banded-rows", "", { bandedRows: false }), { bandedRows: true });
    assert.deepEqual(optionOf("subtotals", "off", { subtotals: false }), { subtotals: false });
    assert.deepEqual(optionOf("grand-totals", "rows", {}), { grandTotalRow: false, grandTotalColumn: true });
    assert.deepEqual(optionOf("style", "none", {}), { style: null });
    assert.equal(optionOf("layout", "wide", {}), null);
  });
});
