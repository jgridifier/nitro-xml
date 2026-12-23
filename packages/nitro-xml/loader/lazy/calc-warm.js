// SPDX-License-Identifier: MIT
// Builds the xlsx calculation engine in idle slices once an editable document is open, so the first commit
// (Enter) finds it ready. Viewers never get here (frame-build starts this only after the editable-ready
// signal), so reading a workbook costs no engine memory. Cooperative: each slice is a few milliseconds of
// wasm, then the worker yields so scrolling, typing and paint messages run between slices.
//
// A commit that arrives before the build is done is not made to wait: the cell is written and painted at
// once, and what depends on it is calculated when the build finishes. Once that wait passes a second,
// "Calculating (n%)" is shown in the status bar, as Excel does for a long recalculation, and the document
// is repainted when the dependent values land.
const turn = () => new Promise((resolve) => setTimeout(resolve, 0));
const IDLE_SLICE_MS = 8;
const EAGER_SLICE_MS = 30; // after edit intent or a commit: finish sooner
const SAVE_SLICE_MS = 200;
const SHOW_AFTER_MS = 1000;

/** `now`: an edit is about to be handled; start the build before it, so a commit does not wait for the whole build. */
export function startCalcWarm(handle, worker, now) {
  const run = { done: false, applied: false, eager: !!now, committedAt: 0 };
  worker._calcWarmRun = run;
  // Edit intent (a key, a paste): the build is wanted soon.
  worker._calcWarmIntent = () => {
    run.eager = true;
  };
  // An edit was committed: note when, so the status appears only if the wait is long.
  worker._calcWarmCommit = () => {
    run.eager = true;
    if (!run.done && !run.committedAt) run.committedAt = performance.now();
  };
  const slice = (ms) => {
    const percent = handle.warmCalc(ms);
    if (percent < 0) {
      run.done = true;
      run.applied = percent === -2;
    }
    return percent;
  };
  // A save is made from calculated values, as Excel calculates before it saves: finish the build now, at
  // full speed and with the status showing, then the save finds the edits taken during it calculated.
  worker._calcWarmFinish = async () => {
    let shown = false;
    while (!run.done && run.committedAt && worker._calcWarmRun === run) {
      const percent = slice(SAVE_SLICE_MS);
      if (run.done) break;
      shown = true;
      worker.postMessage({ type: "calc", p: percent });
      await turn();
    }
    if (shown) worker.postMessage({ type: "calc", p: -1, r: run.applied ? 1 : 0 });
  };
  // Start the build before anything else is handled, so a commit that follows is taken without waiting for it.
  // `now` (an edit is waiting) then goes on at the eager pace.
  try {
    slice(0);
  } catch {
    // The loop below tries again and reports.
  }
  (async () => {
    await turn();
    let shown = false;
    try {
      while (!run.done && worker._calcWarmRun === run) {
        const percent = slice(run.eager ? EAGER_SLICE_MS : IDLE_SLICE_MS);
        if (run.done) break;
        if (run.committedAt && performance.now() - run.committedAt > SHOW_AFTER_MS) {
          shown = true;
          worker.postMessage({ type: "calc", p: percent });
        }
        await turn();
      }
    } catch (err) {
      // The next edit that needs the engine builds it itself and reports whatever fails there.
      run.done = true;
      console.error("nitro-xml: building the calculation engine in the background failed", err);
    }
    // Clear the status, and repaint when edits were taken during the build: they were just calculated, or (taken
    // once the engine itself was built) calculated at once, when the grid only repainted the cell typed in.
    const repaint = run.applied || !!run.committedAt;
    if (shown || repaint) worker.postMessage({ type: "calc", p: -1, r: repaint ? 1 : 0 });
  })();
}
