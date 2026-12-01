// SPDX-License-Identifier: MIT
// Smoke probe for Playwright browsers (#708): headless-launch each named
// browser and close it. Fails loudly when a browser binary is missing or
// will not start, so a broken `playwright install` fails the CI job here
// instead of surfacing as a misleading harness failure downstream
// (e.g. docx-pagecount reporting 0/30 with `playwright missing`).
// Run from parity/visual so `playwright` resolves from its node_modules:
//   bun probe-browsers.mjs chromium
// Launch options intentionally match the harness (plain headless launch,
// no extra args) so the probe passing means the harness can launch too.
import * as playwright from "playwright";

const browsers = process.argv.slice(2);
if (browsers.length === 0) {
  console.error("probe-browsers: no browser names given");
  process.exit(1);
}

let failed = false;
for (const name of browsers) {
  const launcher = playwright[name];
  if (!launcher) {
    console.error(`probe-browsers: unknown browser ${name}`);
    failed = true;
    continue;
  }
  try {
    const browser = await launcher.launch({ headless: true });
    await browser.close();
    console.log(`probe-browsers: ${name} launch ok`);
  } catch (err) {
    console.error(`probe-browsers: ${name} launch FAILED: ${err.message}`);
    failed = true;
  }
}
process.exit(failed ? 1 : 0);
