// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { NUMBER_FORMATS, QAT, tabsFor } from "../lazy/ribbon/commands.js";
import { ICONS } from "../lazy/ribbon/icons.js";
import { ICONS as EMBEDDED_ICONS } from "../lazy/embedded/icons.js";
import { MANIFEST } from "../lazy/embedded/manifest.js";
import { CSS as RIBBON_CSS } from "../lazy/ribbon/style.js";
import { CSS as EMBEDDED_CSS } from "../lazy/embedded/style.js";
import { THEMES, TOKENS } from "../lazy/theme.js";

describe("icon set and typography consistency (#770)", () => {
  it("maps every ribbon and embedded command id to a valid icon in the single set without placeholder duplicates", () => {
    // Catches: missing icons, divergent embedded/ribbon icon tables, or five identical 'A' glyphs in Styles (#526).
    assert.equal(
      EMBEDDED_ICONS,
      ICONS,
      "embedded/icons.js and ribbon/icons.js must share one canonical ICONS object",
    );

    for (const [name, markup] of Object.entries(ICONS)) {
      assert.ok(typeof markup === "string" && markup.trim().length > 0, `empty SVG markup for ${name}`);
      assert.equal(
        /stroke-width\s*=/.test(markup),
        false,
        `icon ${name} must not override stroke-width inline`,
      );
    }

    const collect = (tabs) =>
      Object.values(tabs)
        .flat()
        .flatMap((g) => [...g.big, ...g.rows.flat()])
        .filter((x) => !x.r)
        .flatMap((x) => [x, ...(x.m || [])]);

    for (const [fmt, unit] of [["xlsx", "Sheet"], ["docx", "Page"], ["pptx", "Slide"]]) {
      for (const item of collect(tabsFor(fmt, unit, true))) {
        assert.ok(item.i && ICONS[item.i], `${fmt} ribbon item "${item.c || item.o || item.l}" missing icon "${item.i}"`);
      }
      for (const g of MANIFEST[fmt].groups) {
        for (const item of g.items) {
          if (item.r) continue;
          assert.ok(item.i && ICONS[item.i], `${fmt} embedded item "${item.c || item.o || item.l}" missing icon "${item.i}"`);
        }
      }
    }
    for (const item of [...QAT, ...NUMBER_FORMATS]) {
      assert.ok(item.i && ICONS[item.i], `item "${item.c || item.l}" missing icon "${item.i}"`);
    }

    // Styles must not share identical placeholder glyphs (#526).
    const docxTabs = tabsFor("docx", "Page", true);
    const stylesGroup = docxTabs.Home.find((g) => g.g === "Styles");
    const styleIcons = stylesGroup.rows.flat().map((x) => x.i);
    assert.equal(new Set(styleIcons).size, styleIcons.length, `Styles icons duplicate: ${styleIcons.join(", ")}`);
    assert.ok(stylesGroup.rows.flat().every((x) => x.gal), "full ribbon Styles buttons must have named gal tiles");

    const embStyles = MANIFEST.docx.groups.find((g) => g.id === "Styles").items.map((x) => x.i);
    assert.equal(new Set(embStyles).size, embStyles.length, `Embedded Styles icons duplicate: ${embStyles.join(", ")}`);

    // Font size vs Grow font must not share the exact same icon.
    const wordFont = docxTabs.Home.find((g) => g.g === "Font").rows.flat();
    const fontSize = wordFont.find((x) => x.c === "home.font-size");
    const growFont = wordFont.find((x) => x.c === "home.grow-font");
    assert.notEqual(fontSize.i, growFont.i, "home.font-size must not reuse home.grow-font's icon");
  });

  it("enforces consistent icon stroke, non-scaling-stroke, type scale, and --nx-* tokens", () => {
    // Catches: mixed stroke-widths, blurry non-grid icon sizes, ad-hoc font sizes, or hard-coded chrome colours.
    assert.match(RIBBON_CSS, /vector-effect:\s*non-scaling-stroke/);
    assert.match(EMBEDDED_CSS, /vector-effect:\s*non-scaling-stroke/);

    // Catches: the shapes gallery, rule icons, SmartArt preview and table styles drawn with the line icons' strokes: fat blobs
    // and dark outlines around every shape and letter.
    for (const rule of [/([^}]*)\{stroke:none;stroke-width:1\}/, /([^}]*)\{vector-effect:none\}/]) {
      const [, selector = ""] = RIBBON_CSS.match(rule) || [];
      for (const pictures of [".sgi", ".cfp", ".sa-prev", ".tgi"]) assert.ok(selector.includes(pictures), `${pictures} keeps the icon strokes`);
    }

    for (const badSize of ["10.5px", "11.5px", "12.5px"]) {
      assert.equal(RIBBON_CSS.includes(badSize), false, `ribbon CSS still has off-scale size ${badSize}`);
      assert.equal(EMBEDDED_CSS.includes(badSize), false, `embedded CSS still has off-scale size ${badSize}`);
    }
    assert.equal(RIBBON_CSS.includes("stroke-width:1.3"), false, "ribbon CSS still overrides stroke-width to 1.3");
    assert.equal(RIBBON_CSS.includes("width:18px;height:18px"), false, "ribbon CSS still scales 24x24 icons to 18px");
    assert.equal(RIBBON_CSS.includes("width:14px;height:14px"), false, "ribbon CSS still scales 24x24 icons to 14px");

    for (const t of ["text-xs", "text-sm", "text-md", "text-lg", "font-mono", "space", "ok", "warn", "danger"]) {
      assert.ok(TOKENS.includes(t), `TOKENS missing ${t}`);
      for (const themeName of ["office", "quiet", "dark"]) {
        assert.ok(THEMES[themeName][t], `THEMES.${themeName} missing ${t}`);
      }
    }
    for (const t of ["text-xs", "text-sm", "text-md", "text-lg", "space"]) {
      assert.ok(RIBBON_CSS.includes(`--nx-${t}`), `ribbon CSS does not read --nx-${t}`);
    }
    for (const t of ["text-xs", "text-sm", "space"]) {
      assert.ok(EMBEDDED_CSS.includes(`--nx-${t}`), `embedded CSS does not read --nx-${t}`);
    }

    const ribbonIndex = readFileSync(new URL("../lazy/ribbon/index.js", import.meta.url), "utf8");
    assert.match(ribbonIndex, /dm\.innerHTML[\s\S]*svg\(m\.i\)/, "dropdown menus (.dm) must render icons");

    const demoIndex = readFileSync(new URL("../../../../demo/index.html", import.meta.url), "utf8");
    assert.equal(demoIndex.includes("◐"), false, "demo/index.html must use SVG icon instead of Unicode ◐");
  });
});
