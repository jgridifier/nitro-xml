// SPDX-License-Identifier: MIT
/**
 * Catches: the Node range handler not serving what a browser page needs cross-origin
 * (CORS-exposed Content-Range/ETag, 206 slices, If-Range) so the XL fixture never opens.
 */
import { test, expect } from "@playwright/test";

test("opens cells_100k.xlsx fetched via HEAD + 206 range requests", async ({ page }) => {
  const statuses = [];
  page.on("response", (r) => {
    if (r.url().includes(":4580/") && r.request().method() === "GET") statuses.push(r.status());
  });
  await page.goto("/");
  await expect(page.getByTestId("status")).toContainText("ready", { timeout: 90_000 });
  await expect(page.getByTestId("status")).toContainText(/requests=([2-9]|\d{2,})/);
  expect(statuses.length).toBeGreaterThan(1);
  expect(statuses.every((s) => s === 206)).toBe(true);
  const box = await page.locator("nitro-xlsx .v").first().boundingBox();
  expect(box?.height ?? 0).toBeGreaterThan(100);
});

test("server refuses traversal and non-document paths", async ({ request }) => {
  expect((await request.get("http://127.0.0.1:4580/..%2f..%2fetc%2fpasswd.xlsx")).status()).toBe(404);
  const denied = await request.get("http://127.0.0.1:4580/manifest.json");
  expect(denied.status()).toBe(403);
  expect((await denied.body()).length).toBe(0);
});
