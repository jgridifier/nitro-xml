// SPDX-License-Identifier: MIT
// Builds the xlsx calculation engine in idle slices once the user shows edit intent (a key, a paste), so
// the first commit (Enter) finds it ready, and a document that is only read never pays for the engine
// (it is a few hundred MiB on a large workbook). Typing a cell takes a second or more, which is the head
// start. Cooperative: each slice is a few milliseconds of wasm, then the worker yields so
// scrolling, typing and paint messages run between slices. A commit that arrives early drives the
// remaining slices itself ([`self._calcWarmCommit`], awaited by worker.js before an edit) and, once that takes more
// than a second, reports "Calculating (n%)" for the status bar, as Excel does for a long recalculation.
const turn = () => new Promise((resolve) => setTimeout(resolve, 0));
const IDLE_SLICE_MS = 8;
const COMMIT_SLICE_MS = 40;
const SHOW_AFTER_MS = 1000;

export function startCalcWarm(handle, worker) {
  const run = { done: false };
  worker._calcWarmRun = run;
  const slice = (ms) => {
    const percent = handle.warmCalc(ms);
    if (percent < 0) run.done = true;
    return percent;
  };
  worker._calcWarmCommit = async () => {
    const began = performance.now();
    let shown = false;
    while (!run.done && worker._calcWarmRun === run) {
      const percent = slice(COMMIT_SLICE_MS);
      if (run.done) break;
      if (performance.now() - began > SHOW_AFTER_MS) {
        shown = true;
        worker.postMessage({ type: "calc", p: percent });
      }
      await turn();
    }
    if (shown) worker.postMessage({ type: "calc", p: -1 });
  };
  let started = false;
  // Edit intent: begin the idle slices (once).
  worker._calcWarmIntent = () => {
    if (started) return;
    started = true;
    (async () => {
      await turn();
      try {
        while (!run.done && worker._calcWarmRun === run) {
          slice(IDLE_SLICE_MS);
          if (!run.done) await turn();
        }
      } catch (err) {
        // The first commit then builds the engine itself and reports whatever fails there.
        run.done = true;
        console.error("nitro-xml: building the calculation engine in the background failed", err);
      }
    })();
  };
}
