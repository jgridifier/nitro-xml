// SPDX-License-Identifier: MIT
/**
 * Catches: Vite + @nitro-xml/vue failing to open a format, flip dirty state,
 * apply one edit, or return valid ZIP bytes; and load failures not surfacing
 * through @error.
 */
import { test, expect } from "@playwright/test";

for (const format of ["xlsx", "docx", "pptx"]) {
  test(`opens ${format}, edits once, and saves OOXML bytes`, async ({ page }) => {
    await page.goto("/");
    if (format !== "xlsx") await page.getByTestId(`format-${format}`).click();
    await expect(page.getByTestId("status")).toContainText("ready=yes", { timeout: 90_000 });

    const box = await page.locator(`nitro-${format} .v`).first().boundingBox();
    expect(box?.height ?? 0, `${format} viewport height`).toBeGreaterThan(100);

    await page.getByTestId("edit").click();
    await expect(page.getByTestId("status")).toContainText("dirty=yes", { timeout: 15_000 });
    await page.getByTestId("save").click();
    await expect(page.getByTestId("status")).toContainText(/saved:\d+/, { timeout: 60_000 });
    await expect(page.getByTestId("status")).toContainText("dirty=no");

    const sig = await page.evaluate(() => {
      const b = window.__nitroLastSave;
      return { n: b?.byteLength ?? 0, zip: !!b && b[0] === 0x50 && b[1] === 0x4b };
    });
    expect(sig.n).toBeGreaterThan(1000);
    expect(sig.zip).toBe(true);
  });
}

test("@error fires when the document fails to load", async ({ page }) => {
  await page.route("**/fixtures/cells_1k.xlsx", (route) => route.abort("failed"));
  await page.goto("/");
  await expect(page.getByTestId("status")).toContainText("error:", { timeout: 15_000 });
});

test("extension API: Send to review button runs and the headings pane opens", async ({ page }) => {
  // Catches: the wrapper's commands/panes props never reaching the element (no ribbon button, no pane,
  // or onClick / pane-change not wired back into Vue state).
  await page.goto("/");
  await expect(page.getByTestId("status")).toContainText("ready=yes", { timeout: 90_000 });
  const send = page.locator('[data-ext="acme.send-review"], [data-hcmd="acme.send-review"]').first();
  await expect(send).toBeVisible({ timeout: 15_000 });
  await send.click();
  await expect(page.getByTestId("status")).toContainText("sent=1");
  await page.getByTestId("toggle-headings").click();
  await expect(page.locator('.xp[data-pane="acme.headings"]')).toBeVisible({ timeout: 15_000 });
  await page.getByTestId("toggle-headings").click();
  await expect(page.locator('.xp[data-pane="acme.headings"]')).toHaveCount(0);
});
