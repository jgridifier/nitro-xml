// SPDX-License-Identifier: MIT
// Usage: node convert.mjs input.docx output.pdf   (needs `playwright` and a built packages/nitro-xml-node)
import { readFile, writeFile } from "node:fs/promises";
import { chromium } from "playwright";
import { toPdf, PdfConvertError } from "@nitro-xml/node/convert";

const [input, output] = process.argv.slice(2);
if (!input || !output) {
  console.error("usage: node convert.mjs <input.docx|xlsx|pptx> <output.pdf>");
  process.exit(2);
}
const browser = await chromium.launch();
try {
  await writeFile(output, await toPdf(new Uint8Array(await readFile(input)), { browser }));
  console.log(`wrote ${output}`);
} catch (e) {
  console.error(e instanceof PdfConvertError ? `${e.code}: ${e.message}` : e);
  process.exitCode = 1;
} finally {
  await browser.close();
}
