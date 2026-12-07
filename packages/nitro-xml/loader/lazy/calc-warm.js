// SPDX-License-Identifier: MIT
// Builds the xlsx calculation engine in idle slices after an editable open, so the first commit (Enter)
// finds it ready. Cooperative: each slice is a few milliseconds of wasm, then the worker yields so
// scrolling, typing and paint messages run between slices. A commit that arrives early drives the
// remaining slices itself ([`self._wm`], awaited by worker.js before an edit) and, once that takes more
// than a second, reports "Calculating (n%)" for the status bar, as Excel does for a long recalculation.
const turn = () => new Promise((resolve) => setTimeout(resolve, 0));
const IDLE_SLICE_MS = 8;
const COMMIT_SLICE_MS = 40;
const SHOW_AFTER_MS = 1000;

export function startCalcWarm(handle, worker) {
  const run = { done: false };
  worker._wc = run;
  const slice = (ms) => {
    const percent = handle.warmCalc(ms);
    if (percent < 0) run.done = true;
    return percent;
  };
  worker._wm = async () => {
    const began = performance.now();
    let shown = false;
    while (!run.done && worker._wc === run) {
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
  (async () => {
    await turn();
    try {
      while (!run.done && worker._wc === run) {
        slice(IDLE_SLICE_MS);
        if (!run.done) await turn();
      }
    } catch (err) {
      // The first commit then builds the engine itself and reports whatever fails there.
      run.done = true;
      console.error("nitro-xml: building the calculation engine in the background failed", err);
    }
  })();
}
