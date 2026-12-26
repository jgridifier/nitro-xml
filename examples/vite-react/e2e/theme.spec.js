// SPDX-License-Identifier: MIT
/**
 * Catches: viewer chrome (ribbon, status bar, menus, slide pane, grid popups) ignoring a host's own
 * `--nx-*` token map, i.e. hard-coded light surfaces leaking through a dark enterprise theme (#849).
 * Also: the wrapper's `style` prop carrying tokens, and the painted document staying un-themed.
 */
import { test, expect } from "@playwright/test";
import { FOREIGN_THEME as T } from "../src/foreign-theme.js";

const rgb = (hex) => {
  const n = parseInt(hex.slice(1), 16);
  return `rgb(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255})`;
};

/** Computed property of the first match of `sel` inside the viewer's shadow root. */
async function cs(page, tag, sel, prop) {
  return page.evaluate(
    ([tag, sel, prop]) => {
      const el = document.querySelector(tag).shadowRoot.querySelector(sel);
      if (!el) throw new Error(`no ${sel} in ${tag}`);
      return getComputedStyle(el)[prop];
    },
    [tag, sel, prop],
  );
}

/** The plain toolbar (`toolbar="plain"`): the chrome the engine draws. The Office frame of mode="full" has its own test below. */
async function open(page, format, query = "") {
  await page.goto(`/foreign-theme.html?format=${format}&toolbar=plain${query}`);
  await expect(page.getByTestId("app-status")).toContainText("ready=yes", { timeout: 90_000 });
  await page.locator(`nitro-${format}`).locator(".chrome").waitFor({ state: "attached" });
  await page.locator(`nitro-${format}`).locator(".xve-ribbon").first().waitFor({ state: "attached" });
}

test("foreign token map restyles the ribbon, tabs, formula bar and toolbar (xlsx)", async ({ page }) => {
  await open(page, "xlsx");
  const tag = "nitro-xlsx";
  // Catches: the core ribbon / formula bar keeping their hard-coded light surfaces under a dark host theme.
  expect(await cs(page, tag, ".xve-ribbon", "backgroundColor")).toBe(rgb(T.bg));
  expect(await cs(page, tag, ".xve-ribbon", "borderBottomColor")).toBe(rgb(T.border));
  expect(await cs(page, tag, ".chrome .b", "backgroundColor")).toBe(rgb(T["bg-subtle"]));
  expect(await cs(page, tag, ".chrome .b", "color")).toBe(rgb(T.ink));
  expect(await cs(page, tag, ".chrome .b button", "backgroundColor")).toBe(rgb(T.bg));
  expect(await cs(page, tag, ".chrome .t", "backgroundColor")).toBe(rgb(T["bg-subtle"]));
  expect(await cs(page, tag, ".xfb", "backgroundColor")).toBe(rgb(T.bg));
  expect(await cs(page, tag, ".xfb", "color")).toBe(rgb(T.ink));
  expect(await cs(page, tag, ".xfb-save", "backgroundColor")).toBe(rgb(T.bg));
  expect(await cs(page, tag, ".chrome .b", "fontFamily")).toContain("IBM Plex Sans");
  expect(await cs(page, tag, ".xg-hbox", "backgroundColor")).toBe(rgb(T["bg-subtle"]));
  // The ribbon's own variables resolve from the host tokens, including the accent.
  const acc = await page.evaluate(() =>
    getComputedStyle(document.querySelector("nitro-xlsx").shadowRoot.querySelector(".xve-ribbon")).getPropertyValue("--xl").trim(),
  );
  expect(acc.toLowerCase()).toBe(T.accent);
});

test("mode=full: the Office frame wears the host's token map, inside the wrapper's box", async ({ page }) => {
  // Catches: the frame drawn in Office colours over a dark host theme, or standing out of the box React gave it (#603).
  for (const format of ["xlsx", "docx", "pptx"]) {
    await page.goto(`/foreign-theme.html?format=${format}`);
    await expect(page.getByTestId("app-status")).toContainText("ready=yes", { timeout: 90_000 });
    const el = page.locator(`nitro-${format}:not([inert])`); // the slide pane paints its thumbnails with an inert second one
    await expect(el.getByRole("tab", { name: "Home", exact: true })).toBeVisible();
    await expect(el.locator(".rbn")).toHaveCSS("background-color", rgb(T.bg));
    await expect(el.locator(".tabs")).toHaveCSS("background-color", rgb(T["bg-subtle"]));
    await expect(el.locator(".tb")).toHaveCSS("background-color", rgb(T.titlebar));
    const [outer, frame] = [await el.boundingBox(), await el.locator(".ox").boundingBox()];
    expect(Math.abs(outer.height - frame.height)).toBeLessThanOrEqual(1);
    expect(Math.abs(outer.width - frame.width)).toBeLessThanOrEqual(1);
  }
});

test("pptx ribbon and toolbar follow the theme; the painted slide does not", async ({ page }) => {
  await open(page, "pptx");
  const tag = "nitro-pptx";
  // Catches: the pptx/docx edit ribbon (.oxe) staying a light bar with default grey buttons.
  expect(await cs(page, tag, ".oxe", "backgroundColor")).toBe(rgb(T["bg-subtle"]));
  expect(await cs(page, tag, ".oxe button", "backgroundColor")).toBe(rgb(T.bg));
  expect(await cs(page, tag, ".oxe button", "color")).toBe(rgb(T.ink));
  // The document canvas never takes a chrome token: the slide stays document-faithful.
  expect(await cs(page, tag, "canvas", "backgroundColor")).toBe("rgb(255, 255, 255)");
});

test("docx ribbon follows the theme; the page surface does not", async ({ page }) => {
  await open(page, "docx");
  expect(await cs(page, "nitro-docx", ".oxe", "backgroundColor")).toBe(rgb(T["bg-subtle"]));
  expect(await cs(page, "nitro-docx", "canvas", "backgroundColor")).toBe("rgb(255, 255, 255)");
});

test("grid popups and tips (xlsx overlay chrome) read the chrome tokens, the sheet does not", async ({ page }) => {
  await open(page, "xlsx");
  // Mount the overlay classes the grid creates on demand into the grid root and read their styles.
  const got = await page.evaluate(() => {
    const root = document.querySelector("nitro-xlsx").shadowRoot.querySelector(".xg-root");
    if (!root) return null;
    const probe = (cls) => {
      const d = document.createElement("div");
      d.className = cls;
      root.appendChild(d);
      const s = getComputedStyle(d);
      const r = { bg: s.backgroundColor, fg: s.color, border: s.borderTopColor };
      d.remove();
      return r;
    };
    return { popup: probe("xg-popup"), tip: probe("xg-popup xg-tip"), sheet: getComputedStyle(root).backgroundColor };
  });
  expect(got, "grid root present").not.toBeNull();
  expect(got.popup.bg).toBe(rgb(T.bg));
  expect(got.popup.fg).toBe(rgb(T.ink));
  expect(got.popup.border).toBe(rgb(T.border));
  expect(got.tip.bg).toBe(rgb(T["bg-subtle"]));
  expect(got.tip.fg).toBe(rgb(T.ink));
  // Sheet surface is the document: not recoloured by chrome tokens.
  expect(got.sheet).toBe("rgb(255, 255, 255)");
});

test("a token set only through the wrapper's style prop reaches the grid chrome (secondary path)", async ({ page }) => {
  await page.goto("/foreign-theme.html?format=xlsx&theme=default&styleToken=1");
  await expect(page.getByTestId("app-status")).toContainText("ready=yes", { timeout: 90_000 });
  await page.locator("nitro-xlsx").locator(".xg-root").waitFor({ state: "attached" });
  // Catches: custom properties on the wrapper div failing to inherit through the shadow root.
  const bg = await page.evaluate(() => {
    const root = document.querySelector("nitro-xlsx").shadowRoot.querySelector(".xg-root");
    const d = document.createElement("div");
    d.className = "xg-popup";
    root.appendChild(d);
    const v = getComputedStyle(d).backgroundColor;
    d.remove();
    return v;
  });
  expect(bg).toBe(rgb(T.bg));
});

test("default (unthemed) viewer is not forced onto the foreign palette", async ({ page }) => {
  await open(page, "xlsx", "&theme=default");
  expect(await cs(page, "nitro-xlsx", ".xve-ribbon", "backgroundColor")).toBe("rgb(255, 255, 255)");
  expect(await cs(page, "nitro-xlsx", ".xfb", "backgroundColor")).toBe("rgb(255, 255, 255)");
});
