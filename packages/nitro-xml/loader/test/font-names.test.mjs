// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import { DEFAULT_FONT_NAMES, fontNamesFor } from "../lazy/font-names.js";
import { css2Href, expandFonts, lfw, parseFontFaces, prep } from "../lazy/load-fonts.js";
import { fontSections } from "../lazy/ribbon/font-list.js";
import { tabsFor } from "../lazy/ribbon/commands.js";
import { _fd } from "../font-source.js";
import { setDefaultFontNames } from "../../theme/index.js";

afterEach(() => {
  delete _fd.n;
  delete _fd.f;
});

describe("Font names the pickers list (fontNames)", () => {
  it("lists the host's names: an array replaces the list, a function edits the default", () => {
    // Catches: a picker that ignores the developer's font list and keeps offering the built-in ten.
    assert.deepEqual(fontNamesFor({ fontNames: ["Inter", "Brand Serif", "inter", " ", 7] }), ["Inter", "Brand Serif"]);
    assert.deepEqual(fontNamesFor({ fontNames: (d) => ["Inter", ...d.filter((n) => n !== "Comic Sans MS")] }).slice(0, 2), ["Inter", "Calibri"]);
    assert.deepEqual(fontNamesFor({ fontNames: () => "not a list" }), DEFAULT_FONT_NAMES, "a bad answer keeps the default");
    setDefaultFontNames(["Aptos"]);
    assert.deepEqual(fontNamesFor({}), ["Aptos"], "setDefaultFontNames() is the default for every element");
    assert.deepEqual(fontNamesFor({ fontNames: ["Inter"] }), ["Inter"], "the element's own list wins");
  });

  it("adds the families the host supplies in fonts when it sets no list", () => {
    // Catches: a font the host loaded (or mapped a name to) missing from the picker, so nobody can choose it.
    const el = { fonts: [{ family: "Inter", url: "/i.woff2" }, { family: "Calibri", use: "Inter" }, "/x.css", { limits: {} }] };
    const names = fontNamesFor(el);
    assert.ok(names.includes("Inter"));
    assert.equal(names.filter((n) => n === "Calibri").length, 1, "Calibri is listed once");
    // PowerPoint's All Fonts uses the same names beside the deck's own.
    const s = fontSections({ major: null, minor: null, used: ["Zapfino"] }, [], "", fontNamesFor({ fontNames: ["Inter"] }, []));
    assert.deepEqual(s.all, ["Inter", "Zapfino"]);
  });

  it("gives Word a Font box with a list, like PowerPoint and Excel", () => {
    // Catches: Word's Font control being a plain button that could not take a font name.
    const word = Object.values(tabsFor("docx", "Page", true)).flat().flatMap((g) => g.rows.flat());
    const box = word.find((x) => x.c === "home.font-name");
    assert.equal(box.box, "font");
    assert.ok(box.m.every((m) => m.c.startsWith("home.font-name=")));
  });
});

describe("Mapping a document font name to another font ({ family, use })", () => {
  it("copies another entry's files, every weight, under the document's name", async () => {
    // Catches: a mapping that registers only one weight (bold text then drawn as faked bold), or loses the
    // `{limits}` entry that rides the same list.
    const fonts = [{ family: "Calibri", use: "Inter" }, { family: "Inter", url: "/i.woff2", weight: "400" }, { family: "Inter", url: "/ib.woff2", weight: "700" }, { limits: { maxParts: 9 } }];
    const out = await expandFonts(fonts, "off");
    const calibri = out.filter((f) => f.family === "Calibri");
    assert.deepEqual(calibri.map((f) => [f.url, f.weight]), [["/i.woff2", "400"], ["/ib.woff2", "700"]]);
    assert.ok(out.some((f) => f.limits), "limits survive");
    assert.ok(!out.some((f) => f.use), "no mapping reaches the worker as it is");
  });

  it("reads a web font only from a fontSource the host set to a URL, else uses the device's fonts", async () => {
    // Catches: a mapping fetching from Google although the host set no font source (the docs promise no Google
    // request when `fonts` is set), or a fetched sheet's faces losing their weight, style or unicode-range.
    const seen = [];
    const css = "@font-face{font-family:'Carlito';font-style:italic;font-weight:700;src:url(https://fonts.example/c-bi.woff2) format('woff2');unicode-range:U+0000-00FF}";
    globalThis.fetch = async (u) => (seen.push(String(u)), { ok: true, text: async () => css });
    try {
      const local = await expandFonts([{ family: "Calibri", use: ["Carlito", 'Ari"al'] }], undefined);
      assert.deepEqual(local, [{ family: "Calibri", src: 'local("Carlito"), local("Arial")' }]);
      assert.equal(seen.length, 0, "no request without a font source URL");
      const base = "https://fonts.example/css2";
      const web = await expandFonts([{ family: "Calibri", use: "Carlito" }], base);
      assert.deepEqual(seen, [css2Href(base, "Carlito")]);
      assert.ok(seen[0].includes("family=Carlito%3Aital%2Cwght%400%2C400"), seen[0]);
      assert.deepEqual(web, [{ family: "Calibri", src: "url(https://fonts.example/c-bi.woff2) format('woff2')", weight: "700", style: "italic", unicodeRange: "U+0000-00FF" }]);
      await expandFonts([{ family: "Cambria", use: "Carlito" }], base);
      assert.equal(seen.length, 1, "a sheet is read once per page");
    } finally {
      delete globalThis.fetch;
    }
  });

  it("hands the worker the mapped faces, which it loads under the document's name", async () => {
    // Catches: prep passing the original list on, so the worker (which measures and draws) never had the mapping.
    _fd.f = [{ family: "Calibri", use: "Inter" }, { family: "Inter", url: "/i.woff2" }];
    const [f] = await prep(undefined, "off");
    assert.ok(f.some((x) => x.family === "Calibri" && x.url === "/i.woff2"));
    const added = [];
    globalThis.FontFace = class {
      constructor(family, src, d) {
        Object.assign(this, { family, src, d });
      }
      async load() {}
    };
    globalThis.self = { fonts: { add: (x) => added.push(x) }, postMessage() {} };
    try {
      await lfw([{ family: "Calibri", src: "url(/a.woff2)", weight: "700", unicodeRange: "U+0-FF" }]);
      assert.deepEqual([added[0].family, added[0].src, added[0].d], ["Calibri", "url(/a.woff2)", { weight: "700", style: "normal", unicodeRange: "U+0-FF" }]);
    } finally {
      delete globalThis.FontFace;
      delete globalThis.self;
    }
  });

  it("parses only url() faces from a stylesheet", () => {
    // Catches: a local() or empty block in a mirror's sheet becoming a face that never loads.
    assert.equal(parseFontFaces("@font-face{font-family:X;src:local(Y)} @font-face{ }").length, 0);
    assert.equal(parseFontFaces("@font-face{src:url(a.woff2)}")[0].weight, "normal");
  });
});
