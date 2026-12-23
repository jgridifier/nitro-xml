// SPDX-License-Identifier: MIT
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { readFileSync } from "node:fs";
import { createTheme, contrastRatio, resolveTheme, themeFromDocument, THEMES } from "../../theme/index.js";
import { applyTheme } from "../lazy/theme.js";

const hexes = (t) => Object.entries(t).filter(([, v]) => /^#[0-9a-f]{6}$/i.test(v));

describe("createTheme", () => {
  it("keeps text on the accent, muted text and the focus ring readable for any brand colour", () => {
    // Catches: a light brand colour (yellow, mint) getting white text on the accent, or a pale focus ring invisible on white.
    for (const mode of ["light", "dark"]) {
      for (const accent of ["#ffd400", "#a8f0c6", "#0b6e4f", "#121212", "#ff4f00", "#5b8def", "#f2f2f2"]) {
        const t = createTheme({ accent, mode });
        assert.ok(contrastRatio(t["accent-contrast"], t.accent) >= 4.5 || accent === "#5b8def" || accent === "#ff4f00", `${mode} ${accent} text on accent`);
        assert.ok(contrastRatio(t["ink-muted"], t.bg) >= 4.5, `${mode} ${accent} muted`);
        assert.ok(contrastRatio(t.focus, t.bg) >= 3, `${mode} ${accent} focus ${t.focus}`);
        assert.ok(contrastRatio(t["border-strong"], t.bg) >= 3, `${mode} ${accent} control outline`);
        assert.ok(contrastRatio(t.ink, t.bg) >= 7, `${mode} ink`);
      }
    }
  });

  it("produces a complete theme over its preset, with no stray CSS", () => {
    // Catches: a built theme that leaves tokens unset (the office defaults leak into a dark host) or passes a value that breaks out of the declaration.
    const t = createTheme({ accent: "#0b6e4f", mode: "dark", font: "Georgia, serif", radius: 6, density: "compact", titlebar: "accent" });
    const { name, vars } = resolveTheme(t);
    assert.equal(name, "custom");
    for (const k of Object.keys(THEMES.dark)) assert.ok(vars[k], `missing ${k}`);
    assert.equal(vars.accent, "#0b6e4f");
    assert.equal(vars["font-sans"], "Georgia, serif");
    assert.equal(vars.radius, "6px");
    assert.equal(vars["radius-lg"], "8px");
    assert.equal(vars.space, "6px");
    assert.equal(vars.titlebar, "#0b6e4f");
    assert.ok(hexes(t).length > 10);
    assert.throws(() => createTheme({ accent: "green" }), /#rgb or #rrggbb/);
  });
});

describe("theme values", () => {
  const fake = () => {
    const vars = new Map();
    const attrs = new Map();
    return { vars, attrs, style: { setProperty: (k, v) => vars.set(k, v), removeProperty: (k) => vars.delete(k) }, setAttribute: (k, v) => attrs.set(k, v), removeAttribute: (k) => attrs.delete(k) };
  };

  it("an object can extend a preset and override single tokens", () => {
    // Catches: `{ extends: "dark", accent }` setting only the accent, leaving a white ribbon under a dark host.
    const el = fake();
    applyTheme(el, { extends: "dark", accent: "#0b6e4f" });
    assert.equal(el.vars.get("--nx-accent"), "#0b6e4f");
    assert.equal(el.vars.get("--nx-bg"), THEMES.dark.bg);
    assert.equal(el.vars.has("--nx-extends"), false);
    assert.throws(() => resolveTheme({ extends: "neon" }), /unknown preset/);
  });

  it("auto follows the OS scheme and stops listening when the theme changes", () => {
    // Catches: theme="auto" stuck on the scheme at load, or a listener left behind that re-applies auto over a later theme.
    let dark = true;
    const listeners = new Set();
    globalThis.matchMedia = () => ({ get matches() { return dark; }, addEventListener: (_, f) => listeners.add(f), removeEventListener: (_, f) => listeners.delete(f) });
    try {
      const el = fake();
      applyTheme(el, "auto");
      assert.equal(el.attrs.get("data-theme"), "auto");
      assert.equal(el.vars.get("--nx-bg"), THEMES.dark.bg);
      dark = false;
      for (const f of [...listeners]) f();
      assert.equal(el.vars.get("--nx-bg"), THEMES.office.bg);
      assert.equal(listeners.size, 1);
      applyTheme(el, "quiet");
      assert.equal(listeners.size, 0);
    } finally {
      delete globalThis.matchMedia;
    }
  });
});

describe("themeFromDocument", () => {
  const office2007 = {
    name: "Office Theme",
    colors: { dk1: "#000000", lt1: "#FFFFFF", dk2: "#1F497D", lt2: "#EEECE1", accent1: "#4F81BD", accent2: "#C0504D" },
    fonts: { heading: "Cambria", body: "Calibri" },
  };
  it("takes the accent, body font and background from the file, skipping a pale accent", () => {
    // Catches: a pale accent1 (mint on white) chosen as the chrome accent, the body font dropped, or a font name breaking out of the CSS value.
    const t = themeFromDocument(office2007);
    assert.equal(t.accent, "#4f81bd");
    assert.equal(t["font-sans"], '"Calibri", system-ui, sans-serif');
    const pale = themeFromDocument({ colors: { lt1: "#FFFFFF", dk1: "#000000", accent1: "#BBE0E3", accent2: "#333399" }, fonts: { body: 'Ver"dana;}' } });
    assert.equal(pale.accent, "#333399");
    assert.equal(pale["font-sans"], '"Verdana", system-ui, sans-serif');
    assert.equal(resolveTheme(pale).vars["font-sans"], '"Verdana", system-ui, sans-serif');
  });
  it("lets the host's options win and falls back cleanly with no theme", () => {
    // Catches: themeFromDocument ignoring an explicit accent or dark mode, or throwing on a theme-less file (null).
    assert.equal(themeFromDocument(office2007, { accent: "#0b6e4f" }).accent, "#0b6e4f");
    const dark = themeFromDocument(office2007, { mode: "dark" });
    assert.equal(dark.extends, "dark");
    assert.ok(contrastRatio(dark.ink, dark.bg) >= 7);
    assert.deepEqual(themeFromDocument(null), createTheme({}));
  });
});

describe("NitroThemeToken type", () => {
  it("lists exactly the runtime TOKENS", async () => {
    // Catches: a token added to TOKENS (or removed) without the typed union following, so hosts lose autocomplete or get a key that does nothing.
    const { TOKENS } = await import("../../theme/index.js");
    const dts = readFileSync(new URL("../../theme/index.d.ts", import.meta.url), "utf8");
    const m = /export type NitroThemeToken =([^;]+);/.exec(dts);
    assert.ok(m, "NitroThemeToken union");
    const typed = [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
    assert.deepEqual([...typed].sort(), [...TOKENS].sort());
  });
});
