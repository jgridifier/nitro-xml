// SPDX-License-Identifier: MIT
// Worker replies carrying the host's measure, outline and layout answers. They sit on the worker's serial message chain,
// so loading this chunk on the first one cannot reorder them against the next message.
import { applyOutlineResults } from "./outline-worker.js";
export function results(handle, msg) {
  if (msg.type === "outline-results") return { type: "outline-acked", count: applyOutlineResults(handle, msg) };
  // Drop replies for older takes.
  if (msg.type === "measure-results") {
    if (msg.gen === undefined || msg.gen === (self._measureGen | 0)) handle.setMeasureResults(msg.widths);
    return { type: "measure-acked", count: msg.widths.length };
  }
  if (msg.gen === undefined || msg.gen === (self._layoutGen | 0)) handle.setLayoutResults(msg.values);
  return { type: "layout-acked", count: msg.values.length };
}
