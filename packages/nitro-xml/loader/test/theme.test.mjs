// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { CSS as EMBEDDED } from "../lazy/embedded/style.js";
import { CSS as RIBBON } from "../lazy/ribbon/style.js";
import { GRID_CSS } from "../lazy/xlsx-grid-css.js";
import { CORE_CHROME_CSS, NEW_TOKENS, THEMES, TOKENS, applyTheme, resolveTheme } from "../lazy/theme.js";

const fake = () => {
  const vars = new Map();
  const attrs = new Map();
  return {
    vars,
    attrs,
    style: { setProperty: (k, v) => vars.set(k, v), removeProperty: (k) => vars.delete(k) },
    setAttribute: (k, v) => attrs.set(k, v),
    removeAttribute: (k) => attrs.delete(k),
  };
};

describe("chrome theme tokens", () => {
  it("sets data-theme and --nx-* on the host, and a switch drops the previous theme's variables", () => {
    // Catches: switching quiet -> custom leaving the old accent/font behind on the host.
    const el = fake();
    applyTheme(el, "quiet");
    assert.equal(el.attrs.get("data-theme"), "quiet");
    assert.equal(el.vars.get("--nx-accent"), THEMES.quiet.accent);
    assert.ok(el.vars.get("--nx-ink") && el.vars.get("--nx-bg-subtle") && el.vars.get("--nx-font-sans"));
    applyTheme(el, { "--nx-accent": "#0a7", fontSans: "Georgia" });
    assert.equal(el.attrs.get("data-theme"), "custom");
    assert.equal(el.vars.get("--nx-accent"), "#0a7");
    assert.equal(el.vars.get("--nx-font-sans"), "Georgia");
    assert.equal(el.vars.has("--nx-ink"), false);
    applyTheme(el, null);
    assert.equal(el.vars.size, 0);
    assert.equal(el.attrs.has("data-theme"), false);
  });

  it("office leaves the per-app accent to the frame; quiet and dark set their own", () => {
    // Catches: office pinning one accent so Excel green / PowerPoint orange collapse to the same colour.
    assert.equal("accent" in THEMES.office, false);
    assert.ok(THEMES.quiet.accent && THEMES.dark.accent);
  });

  it("rejects unknown names and declaration-injection values", () => {
    // Catches: a host-supplied token value such as `red;} body{display:none` escaping its declaration.
    assert.throws(() => resolveTheme("nope"), /unknown theme/);
    assert.deepEqual(resolveTheme({ accent: "red;} body{display:none", ink: "#111" }).vars, { ink: "#111" });
    assert.equal(resolveTheme('{"accent":"#123"}').vars.accent, "#123");
  });

  it("ribbon and embedded styles read every core token (no hard-coded chrome palette)", () => {
    // Catches: a restyle that re-hardcodes chrome colours so hosts can no longer theme without forking.
    for (const t of ["ink", "ink-muted", "bg", "bg-subtle", "border", "accent", "accent-contrast", "sel", "font-sans", "radius", "ok", "warn", "danger"])
      assert.ok(RIBBON.includes(`--nx-${t}`), `ribbon CSS does not read --nx-${t}`);
    for (const t of ["ink", "bg-subtle", "border", "accent", "font-sans", "radius"])
      assert.ok(EMBEDDED.includes(`--nx-${t}`), `embedded CSS does not read --nx-${t}`);
    assert.ok(THEMES.office.highlight && THEMES.quiet.highlight && THEMES.dark.highlight);
  });

  it("xlsx grid CSS reads --nx-* tokens and drops legacy --xve-* tokens (#763)", () => {
    // Catches: xlsx grid headers/selection ignoring office/quiet/dark themes via legacy --xve-* vars.
    assert.equal(GRID_CSS.includes("--xve-"), false, "xlsx grid CSS still references --xve-*");
    for (const t of ["ink", "ink-muted", "bg", "bg-subtle", "border", "accent", "accent-contrast", "sel", "font-sans", "radius"])
      assert.ok(GRID_CSS.includes(`--nx-${t}`), `xlsx grid CSS does not read --nx-${t}`);
  });

  it("grid popups, tips, dropdown buttons and headers read --nx-*; the sheet surface does not", () => {
    // Catches: Excel grid overlay chrome keeping white #fff/#fffbe6 surfaces under a dark host theme (#849).
    for (const t of ["bg", "ink", "border", "bg-subtle", "ink-muted", "sel"])
      assert.ok(GRID_CSS.includes(`--nx-${t}`), `grid CSS does not read --nx-${t}`);
    assert.ok(!GRID_CSS.includes("#fffbe6;") && !/\.xg-dd\{[^}]*background:#f3f3f3/.test(GRID_CSS), "hard-coded light chrome surface");
    const root = /\.xg-root\{[^}]*\}/.exec(GRID_CSS)[0];
    assert.ok(!root.includes("--nx-"), "the sheet surface is document: no chrome token may reach it");
  });

  it("core (WASM-rendered) chrome is re-pointed at the tokens, and only while a theme is set", () => {
    // Catches: the ribbon / formula bar / pptx+docx edit ribbon staying light under a dark host theme (#849).
    for (const t of ["bg", "bg-subtle", "ink", "ink-muted", "border", "accent", "sel", "font-sans"])
      assert.ok(CORE_CHROME_CSS.includes(`--nx-${t}`), `core chrome sheet does not read --nx-${t}`);
    const style = { dataset: {}, remove() { root.sheet = null; } };
    const root = { sheet: null, querySelector: () => root.sheet, append(s) { root.sheet = s; } };
    globalThis.document = { createElement: () => style };
    try {
      const el = { ...fake(), shadowRoot: root };
      applyTheme(el, "dark");
      assert.equal(root.sheet, style);
      assert.equal(style.textContent, CORE_CHROME_CSS);
      applyTheme(el, null);
      assert.equal(root.sheet, null);
    } finally {
      delete globalThis.document;
    }
  });

  it("every v2 token resolves in every preset, and the ribbon reads each one it relies on", () => {
    // Catches: a preset missing a new token (dark ring, quiet hover) so the chrome silently falls back to the Office literal.
    for (const [name, vars] of Object.entries(THEMES))
      for (const t of NEW_TOKENS) assert.ok(vars[t], `preset ${name} does not define --nx-${t}`);
    for (const t of NEW_TOKENS) assert.ok(TOKENS.includes(t), `--nx-${t} missing from TOKENS`);
    for (const t of ["hover", "pressed", "focus", "focus-inner", "elev-1", "elev-3", "elev-4", "dur-1", "dur-2", "ease-out", "radius-sm", "radius-lg", "scrim"])
      assert.ok(RIBBON.includes(`--nx-${t}`), `ribbon CSS does not read --nx-${t}`);
  });

  it("reduced motion zeroes the chrome's private durations, not only --nx-dur-*", () => {
    // Catches: a theme's inline --nx-dur-* (always set by a preset) beating a reduced-motion rule written on that token.
    const rm = /@media\(prefers-reduced-motion:reduce\)\{\.ox\{([^}]*)\}/.exec(RIBBON);
    assert.ok(rm, "ribbon CSS has no reduced-motion rule on .ox");
    for (const d of ["--d1", "--d2", "--d3", "--d4"]) assert.ok(rm[1].includes(`${d}:.01ms`), `${d} not collapsed`);
    assert.ok(!rm[1].includes("--nx-dur"), "reduced-motion rule sets --nx-dur-*, which an inline theme overrides");
  });
});
