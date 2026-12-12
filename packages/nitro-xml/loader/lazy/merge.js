// SPDX-License-Identifier: MIT
// `mergeXlsx` (#698): three-way merge of two edited copies of one workbook. Stateless and
// format-only, so a host calls it when a save finds a newer revision in storage (an ETag or
// version mismatch) without opening a viewer. Loaded on first call; runs where it is called.
import { initCore } from "../bootstrap.js";
const u8 = (b) => (b instanceof Uint8Array ? b : new Uint8Array(b));
export async function mergeXlsx(base, mine, theirs, opts = {}) {
  const { glue } = await initCore(opts);
  try {
    const out = glue.mergeXlsx(u8(base), u8(mine), u8(theirs), opts.prefer || "theirs");
    return { bytes: out.bytes, report: JSON.parse(out.report) };
  } catch (error) {
    throw Object.assign(new Error(error.message), {
      name: "NitroError", code: error.code || "merge_failed",
    });
  }
}
