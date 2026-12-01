// SPDX-License-Identifier: MIT
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  timeout: 120_000,
  fullyParallel: false,
  retries: 0,
  use: { baseURL: "http://127.0.0.1:4581", headless: true },
  webServer: [
    {
      command: "npm run server",
      url: "http://127.0.0.1:4580/cells_100k.xlsx",
      reuseExistingServer: false,
      timeout: 30_000,
      env: { NITRO_DOC_ROOT: process.env.NITRO_DOC_ROOT ?? "../../fixtures/generated/xlsx" },
    },
    {
      command: "npm run dev",
      url: "http://127.0.0.1:4581",
      reuseExistingServer: false,
      timeout: 120_000,
    },
  ],
});
