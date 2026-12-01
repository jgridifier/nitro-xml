// SPDX-License-Identifier: MIT
// Open cancellation (#738). Lazy: only loaded when a host passes `signal`.
import { prewarmWorker, takePrewarmedWorker } from "../bootstrap.js";
export function abortError() {
  return Object.assign(new Error("The open was aborted."), { name: "AbortError", code: "aborted" });
}
export const isAbort = (e, s) => !!s && s.aborted && e && e.name === "AbortError";
export function throwIfAborted(s) {
  if (s && s.aborted) throw abortError();
}
/** Race `run()` against `signal`. On abort the worker is terminated (a parse blocks the worker
 * thread, so it cannot observe a message) and a fresh one is parked for the next open. */
export async function withAbort(doc, signal, run) {
  throwIfAborted(signal);
  let onAbort;
  const aborted = new Promise((_, reject) => {
    onAbort = () => {
      doc._aborted = true;
      const err = abortError();
      doc._worker.terminate();
      for (const [, p] of doc._pending) p.reject(err);
      doc._pending.clear();
      // The parked slot may still reference the terminated worker; keep only a different live one.
      const parked = takePrewarmedWorker();
      if (parked && parked !== doc._worker) takePrewarmedWorker(parked);
      else prewarmWorker(doc._workerUrl);
      reject(err);
    };
    signal.addEventListener("abort", onAbort, { once: true });
  });
  try {
    return await Promise.race([run(), aborted]);
  } finally {
    signal.removeEventListener("abort", onAbort);
  }
}
