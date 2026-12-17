// SPDX-License-Identifier: MIT
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { CSS } from "../lazy/ribbon/style.js";

const gridlines = (tabs) => (tabs.View || []).flatMap((g) => [...(g.big || []), ...(g.rows || []).flat()]).filter((x) => x && x.gl);

describe("PowerPoint View > Gridlines", () => {
  it("is a View > Show toggle in PowerPoint only, drawn over the slide and never in the slide show", () => {
    // Catches: no way to show gridlines while lining shapes up, the toggle sending an engine command (it only changes
    // the view), showing up in Word or Excel, or the lines drawn at a spacing that is not slide inches, or over the
    // slide show.
    for (const edit of [true, false]) {
      const found = gridlines(tabsFor("pptx", "Slide", edit));
      assert.equal(found.length, 1, `edit=${edit}`);
      assert.equal(found[0].c, undefined);
      assert.equal(found[0].p, 1, "it shows as pressed while on");
    }
    assert.equal(gridlines(tabsFor("docx", "Page", true)).length, 0);
    assert.equal(gridlines(tabsFor("xlsx", "Sheet", true)).length, 0);
    const rule = CSS.split("\n").find((l) => l.includes("[data-gridlines]"));
    assert.ok(rule && rule.includes(":not([data-slideshow])") && rule.includes(".pptx-overlay"), rule);
    assert.ok(rule.includes("96px 96px") && rule.includes("16px 16px"), "an inch is 96 slide px; lines every 1/6 inch");
  });
});
