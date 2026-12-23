// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { CHART_TYPES, tabsFor } from "../lazy/ribbon/commands.js";
import { titlesCommand } from "../lazy/ribbon/chart-look-dialog.js";

const engine = readFileSync(new URL("../../../../rs/crates/nitro-xml-opc/src/chart/restyle.rs", import.meta.url), "utf8");

describe("Chart Design", () => {
  it("offers every chart type the engine writes, in both apps", () => {
    // Catches: a type the engine gained that no menu offers, or a menu entry the engine refuses.
    const known = [...engine.match(/CHART_TYPES: &\[&str\] = &\[([^\]]*)\]/)[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    assert.deepEqual(CHART_TYPES.map(([k]) => k), known);
    for (const [format, unit] of [["xlsx", "Sheet"], ["pptx", "Slide"]]) {
      const type = tabsFor(format, unit, true)["Chart Design"].find((g) => g.g === "Type").big[0];
      assert.deepEqual(type.m.map((m) => m.c), known.map((k) => `chart.type=${k}`), format);
    }
  });

  it("gives each app its own controls", () => {
    // Catches: one page with a workbook and a deck, where the second ribbon's keys replaced the first's and its menus went dead.
    const of = (format, unit) => tabsFor(format, unit, true)["Chart Design"].flatMap((g) => g.big);
    const a = of("xlsx", "Sheet");
    const keys = a.map((x) => x.k);
    of("pptx", "Slide");
    assert.deepEqual(a.map((x) => x.k), keys);
  });

  it("sends only the titles that changed", () => {
    // Catches: an untouched title sent back as plain text, which would drop the formatting it has in the file.
    const chart = { title: "Revenue", valueTitle: "$m" };
    assert.equal(titlesCommand(chart, { title: "Revenue", categoryTitle: "", valueTitle: "$m" }), null);
    assert.equal(titlesCommand(chart, { title: "Revenue", categoryTitle: "Year", valueTitle: "" }), 'chart.titles={"categoryTitle":"Year","valueTitle":""}');
  });
});
