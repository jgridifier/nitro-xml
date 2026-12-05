// SPDX-License-Identifier: MIT
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./e2e",
  timeout: 120_000,
  workers: 1,
  retries: 0,
  use: { baseURL: "http://127.0.0.1:4561", headless: true },
  webServer: {
    command: "npm run build && npm run start",
    url: "http://127.0.0.1:4561",
    reuseExistingServer: false,
    timeout: 180_000,
  },
});
