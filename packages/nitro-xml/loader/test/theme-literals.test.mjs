// Catches: chrome literal radius/shadow/colour bypassing --nx tokens
// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { CSS as EMBEDDED } from "../lazy/embedded/style.js";
import { DIALOG_CSS } from "../lazy/ribbon/dialog-frame.js";
import { CSS as RIBBON } from "../lazy/ribbon/style.js";

const src = (f) => readFileSync(fileURLToPath(new URL(`../lazy/${f}`, import.meta.url)), "utf8");
/** The CSS template literal(s) of a lazy file that is not itself a CSS export. */
const template = (f, name) => new RegExp("const " + name + " = `([^`]*)`").exec(src(f))[1];

const SHEETS = {
  "ribbon/style.js": RIBBON,
  "ribbon/dialog-frame.js": DIALOG_CSS,
  "embedded/style.js": EMBEDDED,
  "ctxmenu.js": template("ctxmenu.js", "STYLE"),
  "find-replace.js": template("find-replace.js", "STYLE"),
  "xlsx-cell-shift.js": template("xlsx-cell-shift.js", "STYLE"),
  "pptx-notes.js": template("pptx-notes.js", "CSS"),
};

/** Explicit exceptions: [sheet, exact snippet, why]. Keep this short. */
const ALLOW = [
  ["ribbon/style.js", ".pane button .th[data-live]{background:#fff}", "a painted slide thumbnail is document paper and stays white in every theme"],
  ["ribbon/style.js", ".ic-grid .ic{background:#fff}", "Insert > Icons previews black icons as they land on a slide, so the tile stays white in every theme"],
];

/** Drop every `var(--x, fallback)`: a fallback is the unthemed default, the one place a literal may live. */
function stripVars(css) {
  let out = "";
  for (let i = 0; i < css.length; ) {
    if (css.startsWith("var(", i)) {
      let depth = 0;
      let j = i + 3;
      for (; j < css.length; j++) {
        if (css[j] === "(") depth++;
        else if (css[j] === ")" && --depth === 0) break;
      }
      out += "VAR";
      i = j + 1;
    } else out += css[i++];
  }
  return out;
}

const LITERAL = [
  ["literal border-radius", /border-radius:\s*\d+(\.\d+)?px/g],
  ["box-shadow with a literal colour", /box-shadow:[^;}]*(#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(|\b(black|white)\b)/gi],
  ["hex colour", /#[0-9a-f]{3,8}\b/gi],
];

describe("chrome CSS uses tokens, not literals", () => {
  it("has no literal radius, shadow colour or hex colour outside var() fallbacks", () => {
    const found = [];
    for (const [file, css] of Object.entries(SHEETS)) {
      let text = css;
      for (const [f, snippet] of ALLOW) if (f === file) text = text.replace(snippet, "");
      const bare = stripVars(text.replace(/\/\*[\s\S]*?\*\//g, ""));
      for (const [what, re] of LITERAL) for (const m of bare.matchAll(re)) found.push(`${file}: ${what}: ${m[0]}`);
    }
    assert.deepEqual(found, []);
  });

  it("the allow-list entries still exist (a stale exception hides nothing)", () => {
    for (const [f, snippet] of ALLOW) assert.ok(SHEETS[f].includes(snippet), `stale allow-list entry in ${f}: ${snippet}`);
  });
});
