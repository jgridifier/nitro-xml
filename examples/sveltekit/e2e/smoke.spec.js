// SPDX-License-Identifier: MIT
// Catches: @nitro-xml/svelte breaking SvelteKit SSR (DOM access on the server),
// failing to open a format in a production build, or save dropping the edit.
import { test, expect } from "@playwright/test";

test("server-rendered HTML contains the host div and no element or script-time DOM use", async ({ request }) => {
  const res = await request.get("/");
  expect(res.status()).toBe(200);
  const html = await res.text();
  expect(html).toContain('data-testid="status"');
  expect(html).not.toMatch(/<nitro-(xlsx|docx|pptx)/);
});

for (const format of ["xlsx", "docx", "pptx"]) {
  test(`opens ${format} in the browser`, async ({ page }) => {
    const failures = [];
    page.on("pageerror", (e) => failures.push(e.message));
    await page.goto("/");
    if (format !== "xlsx") await page.getByTestId(`format-${format}`).click();
    await expect(page.getByTestId("status")).toContainText("ready=yes", { timeout: 90_000 });
    const box = await page.locator(`nitro-${format} .v`).first().boundingBox();
    expect(box?.height ?? 0, `${format} viewport height`).toBeGreaterThan(100);
    expect(failures).toEqual([]);
  });
}

test("xlsx edit via bind:this handle saves changed OOXML bytes and flips dirty", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByTestId("status")).toContainText("ready=yes", { timeout: 90_000 });
  await page.getByTestId("edit-save").click();
  await expect(page.getByTestId("status")).toContainText(/saved:\d+/, { timeout: 60_000 });
  const saved = await page.evaluate(() => Array.from(window.__nitroLastSave ?? []));
  expect(saved.length).toBeGreaterThan(1000);
  expect(saved.slice(0, 2)).toEqual([0x50, 0x4b]);
  const original = await page.evaluate(async () => Array.from(new Uint8Array(await (await fetch("/fixtures/cells_1k.xlsx")).arrayBuffer())));
  expect(saved.length === original.length && saved.every((b, i) => b === original[i]), "edit must change saved bytes").toBe(false);
});

test("load failure reaches onError with a NitroError code", async ({ page }) => {
  await page.route("**/fixtures/cells_1k.xlsx", (route) => route.abort("failed"));
  await page.goto("/");
  await expect(page.getByTestId("status")).toContainText("error:", { timeout: 15_000 });
});

test("extension API: Send to review button runs and the headings pane opens", async ({ page }) => {
  // Catches: the wrapper's commands/panes props never reaching the element (no ribbon button, no pane,
  // or onClick / onPaneChange not wired back into Svelte state).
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
