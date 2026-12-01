// SPDX-License-Identifier: MIT
import { existsSync, readdirSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { chromium, defineConfig } from "@playwright/test";

function resolveExecutablePath() {
  if (process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH) {
    return process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH;
  }
  if (existsSync(chromium.executablePath())) return undefined;
  const cacheDir = join(homedir(), ".cache", "ms-playwright");
  if (!existsSync(cacheDir)) return undefined;
  for (const entry of readdirSync(cacheDir).sort().reverse()) {
    const candidate = join(cacheDir, entry, "chrome-headless-shell-linux64", "chrome-headless-shell");
    if (entry.startsWith("chromium_headless_shell-") && existsSync(candidate)) return candidate;
  }
  return undefined;
}

const port = Number(process.env.VANILLA_PORT || 4567);
const executablePath = resolveExecutablePath();

export default defineConfig({
  testDir: ".",
  testMatch: "vanilla.spec.js",
  workers: 1,
  timeout: 120000,
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    headless: true,
    launchOptions: executablePath
      ? { executablePath, args: ["--no-sandbox", "--disable-dev-shm-usage"] }
      : { args: ["--no-sandbox", "--disable-dev-shm-usage"] },
  },
  webServer: {
    command: `python3 -m http.server ${port} --bind 127.0.0.1 --directory ../..`,
    url: `http://127.0.0.1:${port}/examples/vanilla-importmap/`,
    reuseExistingServer: false,
  },
});
