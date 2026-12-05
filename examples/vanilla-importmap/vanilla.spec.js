// SPDX-License-Identifier: MIT
// Catches: no-bundler importmap usage breaking docx/xlsx/pptx open or paint.
import { test, expect } from "@playwright/test";

const FORMATS = ["docx", "xlsx", "pptx"];

for (const fmt of FORMATS) {
  test(`opens ${fmt} via importmap with no build step`, async ({ page, baseURL }) => {
    const pageErrors = [];
    const consoleErrors = [];
    const unexpectedRequests = [];

    page.on("pageerror", (err) => pageErrors.push(err.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") consoleErrors.push(msg.text());
    });
    page.on("request", (req) => {
      const url = req.url();
      if (!url.startsWith(`${baseURL}/`) && !url.startsWith("data:") && !url.startsWith("blob:")) {
        unexpectedRequests.push(url);
      }
    });

    await page.goto(`/examples/vanilla-importmap/?format=${fmt}`);
    await expect(page.locator("#status")).not.toHaveText("loading", { timeout: 90000 });
    await expect(page.locator("#status")).toHaveText("ready");

    const viewer = page.locator(`nitro-${fmt}`);
    await expect(viewer).toBeVisible();

    const state = await page.evaluate(async (format) => {
      const el = document.querySelector(`nitro-${format}`);
      if (!el || !el.shadowRoot) return { ok: false, reason: "missing element or shadowRoot" };
      const dom = el.shadowRoot.querySelector(".dom");
      const canvas = el.shadowRoot.querySelector("canvas");
      const view = el.shadowRoot.querySelector(".v");
      const box = view?.getBoundingClientRect();
      const hasGridStyle = !!el.shadowRoot.querySelector("style[data-nitro-grid]");
      const pos = el.getPosition();
      const sel = await el.getSelection();
      return {
        ok: true,
        text: (dom?.textContent || "").trim(),
        canvasWidth: canvas?.width || 0,
        canvasHeight: canvas?.height || 0,
        boxWidth: box?.width || 0,
        boxHeight: box?.height || 0,
        hasGridStyle,
        pos,
        sel,
      };
    }, fmt);

    expect(state.ok).toBe(true);
    expect(state.boxWidth).toBeGreaterThan(100);
    expect(state.boxHeight).toBeGreaterThan(100);
    expect(state.text.length).toBeGreaterThan(0);
    if (fmt === "xlsx") {
      expect(state.hasGridStyle).toBe(true);
    }
    expect(typeof state.pos.scrollTop).toBe("number");
    expect(pageErrors).toEqual([]);
    expect(consoleErrors).toEqual([]);
    expect(unexpectedRequests).toEqual([]);
  });
}

test("switches between formats interactively in the same page", async ({ page }) => {
  const pageErrors = [];
  page.on("pageerror", (err) => pageErrors.push(err.message));

  await page.goto("/examples/vanilla-importmap/?format=docx");
  await expect(page.locator("#status")).toHaveText("ready", { timeout: 90000 });
  await expect(page.locator("nitro-docx")).toBeVisible();

  await page.click('button.fmt[data-format="xlsx"]');
  await expect(page.locator("#status")).toHaveText("ready", { timeout: 90000 });
  await expect(page.locator("nitro-xlsx")).toBeVisible();

  await page.click('button.fmt[data-format="pptx"]');
  await expect(page.locator("#status")).toHaveText("ready", { timeout: 90000 });
  await expect(page.locator("nitro-pptx")).toBeVisible();

  expect(pageErrors).toEqual([]);
});
