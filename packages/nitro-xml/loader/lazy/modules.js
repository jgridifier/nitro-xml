// SPDX-License-Identifier: MIT
// `loadFormatModule` / `loadEditorModule` (public hooks, both already async): `bootstrap.js` re-exposes them as
// delegators, so the first call loads this chunk.
import { initCore } from "../bootstrap.js";
import { isSupportedExtension, UNSUPPORTED_FORMAT_MESSAGE } from "../formats.js";
export async function loadFormatModule(formatExt) {
  if (!isSupportedExtension(formatExt)) {
    const err = new Error(UNSUPPORTED_FORMAT_MESSAGE);
    err.code = "unsupported_format";
    throw err;
  }
  await initCore();
  return "core";
}
export async function loadEditorModule() {
  const core = await initCore();
  if (typeof core.exports.loadEditorChromeModule === "function") {
    core.exports.loadEditorChromeModule();
  }
  return "editor-chrome";
}
