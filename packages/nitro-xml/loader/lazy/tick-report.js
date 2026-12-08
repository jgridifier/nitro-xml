// SPDX-License-Identifier: MIT
// Reports a rejected paint tick instead of dropping it (lazy chunk shared by tickBody and paintFrame).
// A burst of failing ticks (the rAF re-tick, the measure re-ticks) reports once; the next frame that paints
// re-arms it. Ticks of a disposed document reject by design and stay quiet.

/** Report `e` through the document's error path (the element's `error` / `nitro-error` and the error card). */
export function reportTick(doc, e) {
  if (!doc._worker || doc._tickErrorReported) return;
  doc._tickErrorReported = 1;
  doc.onError?.(e);
}

/** Fire a tick whose rejection is reported once per burst. Scheduling is the caller's. */
export function tickReported(doc) {
  void doc.tick().catch((e) => reportTick(doc, e));
}

/** A frame painted: a later failure is a new burst. */
export function tickPainted(doc) {
  doc._tickErrorReported = 0;
}
