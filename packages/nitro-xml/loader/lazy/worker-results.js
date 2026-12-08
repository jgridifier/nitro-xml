// SPDX-License-Identifier: MIT
// Worker replies carrying the host's measure, outline and layout answers. They sit on the worker's serial message chain,
// so loading this chunk on the first one cannot reorder them against the next message.
import { applyOutlineResults } from "./outline-worker.js";
export function results(handle, msg) {
  if (msg.type === "outline-results") return { type: "outline-acked", count: applyOutlineResults(handle, msg) };
  // The engine drops replies for older takes (it compares `gen`).
  if (msg.type === "measure-results") {
    handle.setMeasureResults(msg.widths, msg.gen);
    return { type: "measure-acked", count: msg.widths.length };
  }
  handle.setLayoutResults(msg.values, msg.gen);
  return { type: "layout-acked", count: msg.values.length };
}
